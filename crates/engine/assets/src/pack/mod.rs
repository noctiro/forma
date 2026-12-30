use super::{Atlas, GLYPH_START, Glyph, PackHash, RESOURCE_PACK_FORMAT, spaces};
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fs,
    io::{self, BufReader, BufWriter, Read, Seek, Write},
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter, write::SimpleFileOptions};

mod hud;

const FONT: &str = "assets/forma/font/ui.json";
const INDEX_DIGEST: &str = "forma.index.sha1";

// The plugin embeds the ZIP hash. A dependency enabling serde_json's
// preserve_order feature must not change the bytes of generated resources.
fn resource_json(mut value: Value) -> io::Result<Vec<u8>> {
    value.sort_all_objects();
    Ok(serde_json::to_vec(&value)?)
}

fn font_json(providers: Vec<Value>) -> io::Result<Vec<u8>> {
    // Move the provider table, including any large glyph arrays, into the font.
    let mut font = json!({});
    font["providers"] = Value::Array(providers);
    resource_json(font)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Output {
    Archive,
    HudArchive,
    ClientArchive,
    WithSources,
}

/// Additional client resources, ordered by their path inside the pack.
/// Resources participate in the archive hash without changing the glyph index.
#[derive(Clone, Debug, Default)]
pub struct PackAssets(BTreeMap<String, Arc<[u8]>>);

impl PackAssets {
    /// Whether there are any additional client resources to stage.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn conflicts(&self, name: &str) -> bool {
        if self.is_empty() {
            return false;
        }
        let prefix = format!("{name}/");
        self.0.contains_key(name)
            || self
                .0
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(key, _)| key.starts_with(&prefix))
            || name
                .match_indices('/')
                .any(|(at, _)| self.0.contains_key(&name[..at]))
    }

    /// Add one resource beneath `assets/<namespace>/`.
    ///
    /// # Errors
    /// Rejects invalid resource names, traversal, duplicate and conflicting paths.
    pub fn insert(
        &mut self,
        namespace: &str,
        path: &str,
        bytes: impl Into<Arc<[u8]>>,
    ) -> io::Result<()> {
        fn valid(s: &str) -> bool {
            !matches!(s, "" | "." | "..")
                && s.bytes().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.')
                })
        }
        let name = format!("assets/{namespace}/{path}");
        if !valid(namespace) || !path.split('/').all(valid) || self.conflicts(&name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid or duplicate resource {name}"),
            ));
        }
        self.0.insert(name, bytes.into());
        Ok(())
    }
}

/// A single encoding of an atlas, held exclusively through validation and staging.
pub struct PreparedPack<'a> {
    atlas: &'a mut Atlas,
    index: Vec<u8>,
    assets: PackAssets,
}

impl<'a> PreparedPack<'a> {
    /// Include these resources in each staged client archive.
    #[must_use]
    pub fn with_assets(mut self, assets: PackAssets) -> Self {
        self.assets = assets;
        self
    }

    /// Stage the unpacked sources alongside the archive.
    ///
    /// # Errors
    /// Reports resource collisions and staging errors.
    pub fn stage_sources(self, directory: &Path, format: [u16; 2]) -> io::Result<StagedPack<'a>> {
        self.stage(directory, format, Output::WithSources)
    }

    /// Borrow the encoded runtime index used to validate this pack.
    pub fn index_bytes(&self) -> &[u8] {
        &self.index
    }

    /// Borrow the immutable atlas that supplied these bytes.
    pub fn atlas(&self) -> &Atlas {
        self.atlas
    }
    /// Stage the HUD archive using the prepared index.
    ///
    /// # Errors
    ///
    /// Reports archive encoding, output path and staging I/O errors.
    pub fn stage_hud_archive(self, directory: &Path) -> io::Result<StagedPack<'a>> {
        self.stage(directory, RESOURCE_PACK_FORMAT, Output::HudArchive)
    }

    /// Stage just the client ZIP, including HUD shaders, for an embedded runtime.
    ///
    /// # Errors
    ///
    /// Reports archive encoding, output path and staging I/O errors.
    pub fn stage_client_archive(self, directory: &Path) -> io::Result<StagedPack<'a>> {
        self.stage(directory, RESOURCE_PACK_FORMAT, Output::ClientArchive)
    }
}

/// Pending pack files held until [`Self::publish`] succeeds or the staging area is dropped.
pub struct StagedPack<'atlas> {
    atlas: &'atlas mut Atlas,
    directory: PathBuf,
    staging: tempfile::TempDir,
    files: BTreeMap<PathBuf, Option<PathBuf>>,
    hash: PackHash,
    output: Output,
}

impl StagedPack<'_> {
    /// Return the SHA-1 of the staged client archive.
    pub fn hash(&self) -> PackHash {
        self.hash
    }

    /// Check whether the destination already contains this client archive.
    ///
    /// # Errors
    ///
    /// Reports failures reading an existing archive or the staged file.
    pub fn matches_existing_archive(&self) -> io::Result<bool> {
        let existing = match fs::File::open(self.directory.join("forma.zip")) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let staged = fs::File::open(self.staging.path().join("forma.zip"))?;
        if existing.metadata()?.len() != staged.metadata()?.len() {
            return Ok(false);
        }
        same_contents(existing, staged)
    }

    /// Stage additional bytes under a relative output path.
    ///
    /// # Errors
    ///
    /// Reports file write failures and invalid or duplicate output paths.
    pub fn write(&mut self, path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
        let staged = self.staging.path().join(self.files.len().to_string());
        fs::write(&staged, bytes)?;
        self.register(path, Some(staged))
    }

    /// Stage a copy of an existing file under a relative output path.
    ///
    /// # Errors
    ///
    /// Reports copy failures and invalid or duplicate output paths.
    pub fn copy(&mut self, path: &Path, source: &Path) -> io::Result<()> {
        let staged = self.staging.path().join(self.files.len().to_string());
        fs::copy(source, &staged)?;
        self.register(path, Some(staged))
    }

    /// Schedule a relative output path for deletion on publication.
    ///
    /// # Errors
    ///
    /// Rejects empty, nonlocal or duplicate output paths.
    pub fn remove(&mut self, path: &Path) -> io::Result<()> {
        self.register(path, None)
    }

    fn register(&mut self, path: &Path, source: Option<PathBuf>) -> io::Result<()> {
        if path.as_os_str().is_empty()
            || !path
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
            || self.files.contains_key(path)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid or duplicate output path",
            ));
        }
        self.files.insert(path.to_owned(), source);
        Ok(())
    }

    // The preceding archive is the inventory of generated files. Compare
    // only obsolete entries, immediately before taking the publish backups.
    fn retire_sources(&mut self) -> io::Result<()> {
        let archive = self.directory.join("forma.zip");
        if !archive.is_file() || archive.is_symlink() {
            return Ok(());
        }
        let Ok(mut previous) = ZipArchive::new(BufReader::new(fs::File::open(archive)?)) else {
            return Ok(());
        };
        if previous.index_for_name(FONT).is_none() {
            return Ok(());
        }
        for i in 0..previous.len() {
            let entry = previous.by_index_data(i)?;
            let Some(name) = entry.enclosed_name() else {
                continue;
            };
            if !entry.is_file()
                || !(name.starts_with("assets")
                    || name == Path::new(INDEX_DIGEST)
                    || name == Path::new("forma.layers.sha1"))
                || !name
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
            {
                continue;
            }
            let relative = Path::new("pack").join(name);
            if self.files.contains_key(&relative)
                || relative
                    .ancestors()
                    .any(|p| self.directory.join(p).is_symlink())
            {
                continue;
            }
            let path = self.directory.join(&relative);
            let metadata = match path.symlink_metadata() {
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                result => result?,
            };
            if metadata.is_file()
                && metadata.len() == entry.size()
                && same_contents(fs::File::open(path)?, previous.by_index(i)?)?
            {
                self.remove(&relative)?;
            }
        }
        Ok(())
    }

    /// Install the staged files and record the archive hash on the atlas.
    ///
    /// # Errors
    ///
    /// Reports failures while backing up or replacing output files.
    pub fn publish(mut self) -> io::Result<PackHash> {
        if self.output == Output::WithSources {
            self.retire_sources()?;
        }
        let mut changes = Vec::with_capacity(self.files.len());
        let backups = self.staging.path().join("backups");
        for (relative, source) in &self.files {
            let target = self.directory.join(relative);
            if let Some(parent) = relative.parent() {
                let mut folder = self.directory.clone();
                for name in parent {
                    folder.push(name);
                    if folder.is_symlink() {
                        return Err(io::Error::other(format!(
                            "linked output folder: {}",
                            folder.display()
                        )));
                    }
                }
                if source.is_some() {
                    fs::create_dir_all(folder)?;
                }
            }
            let backup = match target.symlink_metadata() {
                Ok(metadata) if metadata.is_file() => {
                    let backup = backups.join(relative);
                    if let Some(parent) = backup.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::copy(&target, &backup)?;
                    Some(backup)
                }
                Ok(_) => {
                    return Err(io::Error::other(format!(
                        "not a regular file: {}",
                        target.display()
                    )));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if source.is_none() {
                        continue;
                    }
                    None
                }
                Err(error) => return Err(error),
            };
            changes.push((target, source, backup));
        }
        for (index, (target, source, _)) in changes.iter().enumerate() {
            let result = match source {
                Some(path) => fs::rename(path, target),
                None => fs::remove_file(target),
            };
            if let Err(error) = result {
                let mut recovery = None;
                for (path, _, backup) in changes[..index].iter().rev() {
                    let restored = match backup {
                        Some(old) => fs::rename(old, path),
                        None => fs::remove_file(path),
                    };
                    if let Err(failure) = restored {
                        recovery = Some(failure);
                    }
                }
                if let Some(failure) = recovery {
                    let saved = self.staging.keep();
                    return Err(io::Error::other(format!(
                        "{error}; rollback failed: {failure}; backups: {}",
                        saved.display()
                    )));
                }
                return Err(error);
            }
        }
        self.atlas.seal();
        self.atlas.published = Some(self.hash);
        Ok(self.hash)
    }
}

fn same_contents(mut source: impl Read, mut archived: impl Read) -> io::Result<bool> {
    let mut bytes = [0; 8192];
    let mut expected = [0; 8192];
    loop {
        let n = source.read(&mut bytes)?;
        if n == 0 {
            return Ok(archived.read(&mut expected[..1])? == 0);
        }
        archived.read_exact(&mut expected[..n])?;
        if bytes[..n] != expected[..n] {
            return Ok(false);
        }
    }
}

impl Atlas {
    fn strips(&self) -> io::Result<Vec<Vec<(char, &Glyph)>>> {
        let mut bands = BTreeMap::new();
        for (index, glyph) in self.glyphs().iter().enumerate() {
            let code = char::from_u32(GLYPH_START + index as u32)
                .ok_or_else(|| io::Error::other("invalid code point"))?;
            bands
                .entry((
                    glyph.texture_height(),
                    glyph.ascent(),
                    self.density(glyph),
                    glyph.ink.is_rgba(),
                ))
                .or_insert_with(Vec::new)
                .push((code, glyph));
        }
        for (code, glyph) in self.index().tiles() {
            bands
                .entry((glyph.texture_height(), glyph.ascent(), 1, false))
                .or_default()
                .push((code, glyph));
        }
        let mut strips = Vec::new();
        for mut band in bands.into_values() {
            band.sort_by_key(|(_, glyph)| Reverse(glyph.width));
            let mut rest = band.as_slice();
            while let Some((_, first)) = rest.first() {
                let count = (256 / usize::from(first.width * self.density(first))).min(rest.len());
                let (strip, remaining) = rest.split_at(count);
                strips.push(strip.to_vec());
                rest = remaining;
            }
        }
        Ok(strips)
    }

    fn encode_strip(&self, strip: &[(char, &Glyph)]) -> io::Result<Vec<u8>> {
        let first = strip[0].1;
        let density = self.density(first);
        let is_rgba = first.ink.is_rgba();
        let cell = usize::from(first.width * density);
        let width = cell * strip.len();
        let height = usize::from(first.texture_height() * density);
        let mut data = Vec::new();
        let mut encoder = png::Encoder::new(&mut data, width as u32, height as u32);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_filter(png::Filter::NoFilter);
        if is_rgba {
            let mut pixels = vec![0; 4 * width * height];
            for (column, (_, glyph)) in strip.iter().enumerate() {
                let rgba = self.rgba(glyph);
                for (row, source) in rgba
                    .chunks_exact(usize::from(glyph.width * density) * 4)
                    .enumerate()
                {
                    let offset = (row * width + column * cell) * 4;
                    pixels[offset..offset + source.len()].copy_from_slice(source);
                }
            }
            encoder.set_color(png::ColorType::Rgba);
            encoder.write_header()?.write_image_data(&pixels)?;
        } else {
            let mut pixels = vec![0; 2 * width * height];
            for (column, (_, glyph)) in strip.iter().enumerate() {
                let alpha = self.texture(glyph);
                for (row, source) in alpha
                    .chunks_exact(usize::from(glyph.width * density))
                    .enumerate()
                {
                    let offset = (row * width + column * cell) * 2;
                    for (pixel, opacity) in pixels[offset..]
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .zip(source)
                    {
                        *pixel = [255, *opacity];
                    }
                }
            }
            encoder.set_color(png::ColorType::GrayscaleAlpha);
            encoder.write_header()?.write_image_data(&pixels)?;
        }
        Ok(data)
    }

    /// Publish the pack and unpacked sources. Obsolete sources are removed only
    /// when they still match the copy in the preceding archive.
    ///
    /// # Errors
    ///
    /// Reports index encoding, archive generation and filesystem failures during staging
    /// or publication.
    pub fn export(&mut self, directory: &Path, format: [u16; 2]) -> io::Result<PackHash> {
        self.stage_export(directory, format)?.publish()
    }

    /// Encode once for validation and publication. Dropping this value leaves the atlas editable.
    ///
    /// # Errors
    ///
    /// Rejects an already published atlas and propagates index serialization errors.
    pub fn prepare_pack(&mut self) -> io::Result<PreparedPack<'_>> {
        if self.published().is_some() {
            return Err(io::Error::other("atlas already published"));
        }
        let index = self.index().encode().map_err(io::Error::other)?;
        Ok(PreparedPack {
            atlas: self,
            index,
            assets: PackAssets::default(),
        })
    }

    /// Stage the archive, index, hash and unpacked pack sources.
    ///
    /// # Errors
    ///
    /// Reports index preparation, archive creation and staging I/O errors.
    pub fn stage_export(
        &mut self,
        directory: &Path,
        format: [u16; 2],
    ) -> io::Result<StagedPack<'_>> {
        self.prepare_pack()?.stage_sources(directory, format)
    }

    /// Stage the archive and runtime files without unpacking sources.
    ///
    /// # Errors
    ///
    /// Reports index preparation, archive creation and staging I/O errors.
    pub fn stage_archive(
        &mut self,
        directory: &Path,
        format: [u16; 2],
    ) -> io::Result<StagedPack<'_>> {
        self.prepare_pack()?
            .stage(directory, format, Output::Archive)
    }

    /// Stage the HUD resource archive and its runtime files.
    ///
    /// # Errors
    ///
    /// Reports index preparation, archive creation and staging I/O errors.
    pub fn stage_hud_archive(&mut self, directory: &Path) -> io::Result<StagedPack<'_>> {
        self.prepare_pack()?.stage_hud_archive(directory)
    }
}

impl<'a> PreparedPack<'a> {
    fn stage(
        self,
        directory: &Path,
        format: [u16; 2],
        output: Output,
    ) -> io::Result<StagedPack<'a>> {
        let Self {
            atlas,
            index,
            assets,
        } = self;
        fs::create_dir_all(directory)?;
        let staging = tempfile::tempdir_in(directory)?;
        let pack = staging.path().join("pack");
        if output == Output::WithSources {
            fs::create_dir_all(pack.join("assets/forma/font"))?;
            fs::create_dir_all(pack.join("assets/forma/textures/ui"))?;
        }
        let archive_path = staging.path().join("forma.zip");
        let mut file = fs::File::create_new(&archive_path)?;
        let mut archive = ZipWriter::new(BufWriter::new(&mut file));
        // Release the encoded index before allocating texture and vector buffers.
        let index_digest = PackHash(Sha1::digest(&index).into());
        let mut files = BTreeMap::new();
        if output != Output::ClientArchive {
            let index_path = staging.path().join("asset-lock.json");
            fs::write(&index_path, &index)?;
            files.insert(PathBuf::from("asset-lock.json"), Some(index_path));
        }
        drop(index);
        let options = SimpleFileOptions::default().last_modified_time(DateTime::default());
        let mut write_entry = |path: &str, bytes: &[u8]| -> io::Result<()> {
            if output == Output::WithSources {
                let staged = pack.join(path);
                if let Some(parent) = staged.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&staged, bytes)?;
                files.insert(Path::new("pack").join(path), Some(staged));
            }
            let method = if path.ends_with(".png") {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            archive.start_file(path, options.compression_method(method))?;
            archive.write_all(bytes)
        };
        for (name, bytes) in &assets.0 {
            write_entry(name, bytes)?;
        }
        let mut write = |path: &str, bytes: &[u8]| -> io::Result<()> {
            if assets.conflicts(path) {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("generated resource collision: {path}"),
                ));
            }
            write_entry(path, bytes)
        };
        {
            let mut advances: serde_json::Map<String, Value> = spaces()
                .map(|(code, amount)| (code.to_string(), json!(amount)))
                .collect();
            for (i, code) in crate::positioning::FRACTIONS.into_iter().enumerate() {
                advances.insert(code.to_string(), json!(1.0 / f64::from(2u32 << i)));
            }
            write(
                "assets/forma/font/spaces.json",
                &font_json(vec![json!({"type":"space","advances":advances})])?,
            )?;
            for delta in atlas.index().native_fonts().corrections() {
                if let Some(code) = crate::positioning::correction_code(delta) {
                    advances.insert(code.to_string(), json!(f64::from(delta) / 65536.));
                }
            }
            let mut providers = vec![json!({"type":"space","advances":advances})];
            let mut textures = BTreeMap::new();
            for strip in &atlas.strips()? {
                let data = atlas.encode_strip(strip)?;
                let next = textures.len();
                let index = match textures.entry(data) {
                    std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        write(&format!("assets/forma/textures/ui/{next}.png"), entry.key())?;
                        entry.insert(next);
                        next
                    }
                };
                let codes: String = strip.iter().map(|(code, _)| *code).collect();
                let glyph = strip[0].1;
                providers.push(json!({"type":"bitmap","file":format!("forma:ui/{index}.png"),"height":glyph.texture_height(),"ascent":glyph.ascent(),"chars":[codes]}));
            }
            if matches!(output, Output::HudArchive | Output::ClientArchive) {
                for i in 0..atlas.index().values.len() {
                    let code = char::from_u32(crate::positioning::VALUE_START + i as u32)
                        .ok_or_else(|| io::Error::other("invalid value template"))?;
                    providers.push(json!({"type":"bitmap","file":"forma:ui/overlay.png","height":2,"ascent":-3-crate::positioning::VALUE_TAG-4*i as i32,"chars":[code.to_string()]}));
                }
            }
            write(FONT, &font_json(providers)?)?;
        }
        for (uniform, path) in [
            (false, "assets/forma/font/native.json"),
            (true, "assets/forma/font/uniform.json"),
        ] {
            let mut refs = vec!["forma:spaces"];
            if let Some(id) = atlas.index().native_fonts().reference(uniform) {
                refs.push(id);
            }
            refs.push("minecraft:include/space");
            if !uniform {
                refs.push("minecraft:include/default");
            }
            refs.push("minecraft:include/unifont");
            let providers = refs
                .into_iter()
                .map(|id| json!({"type":"reference","id":id}))
                .collect::<Vec<_>>();
            write(path, &font_json(providers)?)?;
        }
        let vector_support = atlas.index().vector_support;
        if vector_support.any() {
            let char_rows: Vec<Vec<String>> =
                (0..4).map(forma_vector::provider_char_rows).collect();
            for level in 0..4_u8 {
                let (cw, ch, rgba) = forma_vector::build_codebook_rgba(level);
                let mut png_bytes = Vec::new();
                let mut encoder = png::Encoder::new(&mut png_bytes, u32::from(cw), u32::from(ch));
                encoder.set_depth(png::BitDepth::Eight);
                encoder.set_filter(png::Filter::NoFilter);
                encoder.set_color(png::ColorType::Rgba);
                encoder.write_header()?.write_image_data(&rgba)?;
                write(
                    &format!("assets/forma/textures/ui/codebook_{level}.png"),
                    &png_bytes,
                )?;
            }
            let carrier_font_json = |height: u8, ascent: i32| -> io::Result<Vec<u8>> {
                let mut font_providers = vec![json!({"type":"reference","id":"forma:spaces"})];
                for (level, rows) in char_rows.iter().enumerate() {
                    font_providers.push(json!({
                        "type": "bitmap",
                        "file": format!("forma:ui/codebook_{level}.png"),
                        "height": height,
                        "ascent": ascent,
                        "chars": rows,
                    }));
                }
                font_json(font_providers)
            };
            if vector_support.hud {
                for mat_idx in 0..atlas.index().materials.len().max(1) {
                    let mat_id = crate::positioning::MaterialId::try_from(mat_idx)
                        .map_err(|err| io::Error::other(err.to_string()))?;
                    let ascent = crate::GlyphPlacement::Hud(mat_id).ascent();
                    for size in [8_u8, 4, 2] {
                        let font = crate::CarrierFont {
                            surface: crate::CarrierSurface::Hud,
                            size,
                            variant: mat_id.raw(),
                        };
                        let path = format!("assets/forma/font/{}.json", font.path());
                        write(&path, &carrier_font_json(size, ascent)?)?;
                    }
                }
            }
            if vector_support.world || vector_support.dialog {
                let stride: u8 = if vector_support.world { 10 } else { 9 };
                for size in [8_u8, 4, 2] {
                    for variant in 0..stride {
                        let ascent = crate::positioning::flat_carrier_ascent(size, variant);
                        let font = crate::CarrierFont {
                            surface: crate::CarrierSurface::Flat,
                            size,
                            variant,
                        };
                        write(
                            &format!("assets/forma/font/{}.json", font.path()),
                            &carrier_font_json(size, ascent)?,
                        )?;
                    }
                }
            }
        }
        if matches!(output, Output::HudArchive | Output::ClientArchive) {
            hud::write(
                &mut write,
                &atlas.index().materials,
                &atlas.index().values,
                atlas.index().object_templates(),
            )?;
        }
        // A change to server-side placement data must also invalidate the
        // bundle hash used by shared plugin participants.
        write(INDEX_DIGEST, index_digest.to_string().as_bytes())?;
        write(
            "pack.mcmeta",
            &resource_json(
                json!({"pack":{"description":"Forma UI","min_format":format,"max_format":format}}),
            )?,
        )?;
        archive.finish()?.flush()?;
        file.rewind()?;
        let mut hash = Sha1::new();
        let mut buffer = [0; 16384];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        let digest = PackHash(hash.finalize().into());
        let mut zip = ZipArchive::new(fs::File::open(&archive_path)?)?;
        let mut marker = String::new();
        zip.by_name(INDEX_DIGEST)?
            .take(41)
            .read_to_string(&mut marker)?;
        if marker != index_digest.to_string() {
            return Err(io::Error::other("archive index mismatch"));
        }
        drop(zip);
        files.insert(PathBuf::from("forma.zip"), Some(archive_path));
        let mut staged = StagedPack {
            atlas,
            directory: directory.to_owned(),
            staging,
            files,
            hash: digest,
            output,
        };
        if output != Output::ClientArchive {
            staged.write(Path::new("forma.zip.sha1"), digest.to_string())?;
        }
        Ok(staged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_assets_validate_paths_and_preserve_the_index() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut atlas = Atlas::default();
        let original = atlas.prepare_pack()?.index_bytes().to_vec();
        let empty = atlas.stage_hud_archive(dir.path())?.hash();
        let mut assets = PackAssets::default();
        for path in [
            "",
            "/absolute",
            "../x",
            "a/./b",
            "a//b",
            "a/",
            "a:b",
            "a\\b",
            "A",
        ] {
            assert!(assets.insert("demo", path, Vec::new()).is_err(), "{path}");
        }
        for namespace in ["", ".", "..", "demo/test", "Demo"] {
            assert!(assets.insert(namespace, "effect", Vec::new()).is_err());
        }
        let path = "post_effect/glass.json";
        assets.insert("demo", path, b"{}".to_vec())?;
        assert!(assets.insert("demo", path, vec![1]).is_err());
        assert!(assets.insert("demo", "post_effect", vec![1]).is_err());
        assert!(
            assets
                .insert("demo", "post_effect/glass.json/x", vec![1])
                .is_err()
        );
        let prepared = atlas.prepare_pack()?.with_assets(assets.clone());
        assert_eq!(prepared.index_bytes(), original);
        let hash = prepared.stage_client_archive(dir.path())?.hash();
        assert_ne!(empty, hash);
        assert_eq!(
            atlas
                .prepare_pack()?
                .with_assets(assets.clone())
                .stage_hud_archive(dir.path())?
                .hash(),
            hash
        );
        atlas
            .prepare_pack()?
            .with_assets(assets)
            .stage_sources(dir.path(), RESOURCE_PACK_FORMAT)?
            .publish()?;
        let source = dir.path().join("pack/assets/demo").join(path);
        assert_eq!(fs::read(&source)?, b"{}");
        Atlas::default().export(dir.path(), RESOURCE_PACK_FORMAT)?;
        assert!(!source.exists());
        let mut atlas = Atlas::default();
        for path in ["font/ui.json", "font", "font/ui.json/extra"] {
            let mut collision = PackAssets::default();
            collision.insert("forma", path, Vec::new())?;
            assert!(
                atlas
                    .prepare_pack()?
                    .with_assets(collision)
                    .stage_client_archive(dir.path())
                    .is_err(),
                "{path}"
            );
        }
        Ok(())
    }

    #[test]
    fn runtime_only_artwork_changes_bundle_identity() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let hash = |red| -> Result<PackHash, Box<dyn std::error::Error>> {
            let mut atlas = Atlas::default();
            let image = crate::Image::from_rgba(1, 1, vec![red, 0, 0, 255])?;
            atlas.register_image(
                &forma_model::ImageRef::new("icon", 1, 1),
                crate::PixelRegistration::new(image).strategy(crate::PixelStrategy::Runtime),
            )?;
            let pack = atlas.stage_hud_archive(dir.path())?;
            Ok(pack.hash())
        };
        assert_eq!(hash(125)?, hash(125)?);
        assert_ne!(hash(125)?, hash(222)?);
        Ok(())
    }
    #[test]
    fn client_archive_matches_the_hud_pack_without_runtime_files() -> io::Result<()> {
        let runtime = tempfile::tempdir()?;
        let output = tempfile::tempdir()?;
        let mut atlas = Atlas::default();
        let prepared = atlas.prepare_pack()?;
        let validated = prepared.index_bytes().to_vec();
        let expected = prepared.stage_hud_archive(runtime.path())?.publish()?;
        assert_eq!(validated, fs::read(runtime.path().join("asset-lock.json"))?);
        assert!(atlas.prepare_pack().is_err());
        let published = Atlas::default()
            .prepare_pack()?
            .stage_client_archive(output.path())?
            .publish()?;
        assert_eq!(published, expected);
        assert_eq!(fs::read_dir(output.path())?.count(), 1);
        assert_eq!(
            fs::read(output.path().join("forma.zip"))?,
            fs::read(runtime.path().join("forma.zip"))?
        );
        Ok(())
    }

    #[test]
    fn archive_and_plugin_publish_together_without_unpacked_sources() -> io::Result<()> {
        let output = tempfile::tempdir()?;
        let reference = tempfile::tempdir()?;
        let expected = Atlas::default().export(reference.path(), RESOURCE_PACK_FORMAT)?;
        let path = output.path();
        let plugin = Path::new("libforma_demo.so");
        let source = reference.path().join(plugin);
        fs::write(path.join(plugin), b"old plugin")?;
        fs::write(path.join("forma.zip"), b"old pack")?;
        let mut atlas = Atlas::default();
        {
            let mut release = atlas.stage_archive(path, RESOURCE_PACK_FORMAT)?;
            assert!(release.copy(plugin, &source).is_err());
        }
        assert_eq!(fs::read(path.join(plugin))?, b"old plugin");
        assert_eq!(fs::read(path.join("forma.zip"))?, b"old pack");
        fs::write(&source, b"new plugin")?;
        let mut release = atlas.stage_archive(path, RESOURCE_PACK_FORMAT)?;
        release.copy(plugin, &source)?;
        assert_eq!(release.publish()?, expected);
        assert_eq!(fs::read(path.join(plugin))?, b"new plugin");
        for name in ["forma.zip", "forma.zip.sha1", "asset-lock.json"] {
            assert_eq!(
                fs::read(path.join(name))?,
                fs::read(reference.path().join(name))?
            );
        }
        assert!(!path.join("pack").exists());
        Ok(())
    }

    #[test]
    fn reexport_retires_only_unchanged_generated_sources() -> Result<(), Box<dyn std::error::Error>>
    {
        let output = tempfile::tempdir()?;
        let path = output.path();
        let mut atlas = Atlas::default();
        let target = forma_model::StaticLayerRef::new("test:panel", 8, 8);
        atlas.register_layer(
            &target,
            forma_projection::StaticLayer::bake(&target, vec![])?,
        )?;
        atlas.enable_vectors(crate::VectorSupport::all())?;
        atlas.export(path, RESOURCE_PACK_FORMAT)?;
        let marker = path.join("pack/forma.index.sha1");
        let generated = path.join("pack/assets/forma/font/vf2/9.json");
        let edited = path.join("pack/assets/forma/font/vh2/0.json");
        let private = path.join("pack/assets/forma/textures/ui/custom.png");
        assert!(marker.is_file() && generated.is_file() && edited.is_file());
        let mut changed = fs::read(&edited)?;
        changed[0] ^= 1;
        fs::write(&private, b"custom")?;
        let mut plain = Atlas::default();
        let stage = plain.stage_export(path, RESOURCE_PACK_FORMAT)?;
        assert!(marker.exists() && generated.exists());
        fs::write(&edited, &changed)?;
        stage.publish()?;
        assert!(marker.exists() && !generated.exists());
        assert!(
            !path
                .join("pack/assets/forma/textures/ui/codebook_0.png")
                .exists()
        );
        assert_eq!(fs::read(edited)?, changed);
        assert_eq!(fs::read(private)?, b"custom");
        Ok(())
    }

    #[test]
    fn checksum_failure_leaves_archive_lock_and_unpacked_files_unchanged() {
        let output = tempfile::tempdir().unwrap();
        let path = output.path();
        let mut atlas = Atlas::default();
        fs::create_dir(path.join("pack")).unwrap();
        fs::create_dir(path.join("forma.zip.sha1")).unwrap();
        let existing = ["forma.zip", "asset-lock.json", "pack/pack.mcmeta"];
        for name in existing {
            fs::write(path.join(name), name).unwrap();
        }
        assert!(atlas.export(path, RESOURCE_PACK_FORMAT).is_err());
        assert_eq!(atlas.published(), None);
        for name in existing {
            assert_eq!(fs::read_to_string(path.join(name)).unwrap(), name);
        }
        assert!(!path.join("pack").join(FONT).exists());
        fs::remove_dir(path.join("forma.zip.sha1")).unwrap();
        let hash = atlas.export(path, RESOURCE_PACK_FORMAT).unwrap();
        assert_eq!(
            fs::read_to_string(path.join("forma.zip.sha1")).unwrap(),
            hash.to_string()
        );
    }

    #[test]
    fn failed_publish_restores_replaced_and_retired_files() {
        let output = tempfile::tempdir().unwrap();
        let path = output.path();
        let mut atlas = Atlas::default();
        fs::write(path.join("asset-lock.json"), b"old lock").unwrap();
        fs::write(path.join("obsolete"), b"old file").unwrap();
        let mut stage = atlas.stage_export(path, RESOURCE_PACK_FORMAT).unwrap();
        stage.remove(Path::new("obsolete")).unwrap();
        stage.write(Path::new("preview.json"), b"preview").unwrap();
        fs::remove_file(stage.files[Path::new("preview.json")].as_ref().unwrap()).unwrap();
        assert!(stage.publish().is_err());
        assert_eq!(atlas.published(), None);
        assert_eq!(fs::read(path.join("asset-lock.json")).unwrap(), b"old lock");
        assert_eq!(fs::read(path.join("obsolete")).unwrap(), b"old file");
        assert!(!path.join("forma.zip").exists());
        assert!(!path.join("forma.zip.sha1").exists());
        assert!(!path.join("pack").join(FONT).exists());
        atlas.export(path, RESOURCE_PACK_FORMAT).unwrap();
    }

    #[test]
    fn failed_export_preserves_the_published_archive_and_can_be_retried() {
        let output = tempfile::tempdir().unwrap();
        let path = output.path();
        let archive = path.join("forma.zip");
        let lock = path.join("asset-lock.json");
        fs::write(&archive, b"previous").unwrap();
        fs::create_dir(&lock).unwrap();
        let mut atlas = Atlas::default();
        assert!(atlas.export(path, RESOURCE_PACK_FORMAT).is_err());
        assert_eq!(fs::read(&archive).unwrap(), b"previous");
        assert_eq!(atlas.published(), None);
        fs::remove_dir(lock).unwrap();
        let hash = atlas.export(path, RESOURCE_PACK_FORMAT).unwrap();
        assert_eq!(atlas.published(), Some(hash));
        let digest = Sha1::digest(fs::read(archive).unwrap());
        assert_eq!(hash, PackHash(digest.into()));
    }

    #[test]
    fn vector_pack_writes_codebooks_fonts_shaders_and_valid_flat_ascents()
    -> Result<(), Box<dyn std::error::Error>> {
        let output = tempfile::tempdir()?;
        let path = output.path();
        let mut atlas = Atlas::default();
        atlas.enable_vectors(crate::VectorSupport::all())?;
        atlas.stage_hud_archive(path)?.publish()?;
        let archive = fs::File::open(path.join("forma.zip"))?;
        let mut zip = zip::ZipArchive::new(archive)?;
        for expected in [
            "assets/forma/shaders/include/vector.glsl",
            "assets/forma/font/spaces.json",
            "assets/forma/textures/ui/codebook_0.png",
            "assets/forma/textures/ui/codebook_1.png",
            "assets/forma/textures/ui/codebook_2.png",
            "assets/forma/textures/ui/codebook_3.png",
            "assets/forma/font/vh8/0.json",
            "assets/forma/font/vh4/0.json",
            "assets/forma/font/vh2/0.json",
            "assets/forma/font/vf8/0.json",
            "assets/forma/font/vf2/9.json",
        ] {
            zip.by_name(expected)?;
        }
        for size in [8_u8, 4, 2] {
            for variant in 0..10_u8 {
                let name = format!("assets/forma/font/vf{size}/{variant}.json");
                let mut entry = zip.by_name(&name)?;
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes)?;
                let json: Value = serde_json::from_slice(&bytes)?;
                let providers = json["providers"].as_array().ok_or("missing providers")?;
                for provider in &providers[1..] {
                    let height = provider["height"].as_i64().ok_or("missing height")?;
                    let ascent = provider["ascent"].as_i64().ok_or("missing ascent")?;
                    assert!(
                        ascent <= height,
                        "{name}: ascent {ascent} > height {height}"
                    );
                }
            }
        }
        Ok(())
    }
}
