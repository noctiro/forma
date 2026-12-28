//! Offline Minecraft Java native font importer. No font parsing runs on a server.
use anyhow::{Context, Result, bail, ensure};
pub use forma_projection::native_metrics::{FontFace, GlyphMetrics, NativeFonts};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};
use zip::ZipArchive;
mod verify;
pub use verify::verify_pack;
mod freetype;
mod providers;
use providers::Metrics;
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}
type Map = BTreeMap<char, Metrics>;
const LIMIT: u64 = 64 << 20;
fn read(input: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "font input exceeds 64 MiB");
    Ok(bytes)
}
enum Files {
    Directory(PathBuf),
    Archive(Box<ZipArchive<fs::File>>),
}
impl Files {
    fn open(path: &Path) -> Result<Self> {
        Ok(if path.is_dir() {
            Self::Directory(path.canonicalize()?)
        } else {
            Self::Archive(Box::new(ZipArchive::new(fs::File::open(path)?)?))
        })
    }
    fn get(&mut self, name: &str) -> Result<Vec<u8>> {
        match self {
            Self::Directory(root) => {
                let file = root.join(name).canonicalize()?;
                ensure!(
                    file.starts_with(root),
                    "font path escapes resource directory"
                );
                read(fs::File::open(file)?)
            }
            Self::Archive(zip) => read(zip.by_name(name)?),
        }
    }
}
fn path(id: &str, dir: &str, extension: &str) -> Result<String> {
    let (ns, name) = id.split_once(':').unwrap_or(("minecraft", id));
    let valid = |s: &str| {
        !matches!(s, "" | "." | "..")
            && s.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-.".contains(&c))
    };
    ensure!(
        valid(ns) && name.split('/').all(valid),
        "invalid font resource {id}"
    );
    Ok(format!("assets/{ns}/{dir}{name}{extension}"))
}
enum Visit {
    Active,
    Complete,
}
struct Source {
    ft: freetype::FreeType,
    files: Files,
    vanilla: Option<(PathBuf, Value)>,
    digest: Sha1,
    seen: BTreeMap<String, Visit>,
    japanese: bool,
    uniform: bool,
}
impl Source {
    fn bytes(&mut self, name: &str) -> Result<Vec<u8>> {
        let bytes = if let Some((root, index)) = &self.vanilla
            && let Some(hash) = index["objects"][&name[7..]]["hash"].as_str()
        {
            ensure!(
                hash.len() == 40 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
                "invalid asset hash"
            );
            let data = read(fs::File::open(
                root.join("objects").join(&hash[..2]).join(hash),
            )?)?;
            ensure!(hex(&Sha1::digest(&data)) == hash, "corrupt asset {name}");
            data
        } else {
            self.files
                .get(name)
                .with_context(|| format!("loading {name}"))?
        };
        self.digest.update(name.as_bytes());
        self.digest.update(Sha1::digest(&bytes));
        Ok(bytes)
    }
    fn load(&mut self, id: &str, depth: usize, map: &mut Map) -> Result<()> {
        // First provider wins. A completed reference can add nothing on its
        // second visit, but only while resolving this particular face.
        if depth == 0 {
            self.seen.clear();
        }
        let name = path(id, "font/", ".json")?;
        match self.seen.get(&name) {
            Some(Visit::Complete) => return Ok(()),
            Some(Visit::Active) => bail!("cyclic font reference {id}"),
            None => {}
        }
        ensure!(depth < 64, "deeply nested font reference {id}");
        self.seen.insert(name.clone(), Visit::Active);
        let json: Value = serde_json::from_slice(&self.bytes(&name)?)?;
        let providers = json["providers"].as_array().context("missing providers")?;
        for (i, p) in providers.iter().enumerate() {
            if let Some(filters) = p.get("filter") {
                let mut enabled = true;
                for (key, value) in filters.as_object().context("invalid font filter")? {
                    let flag = match key.as_str() {
                        "jp" => self.japanese,
                        "uniform" => self.uniform,
                        _ => bail!("unknown font filter {key}"),
                    };
                    enabled &= value.as_bool().context("expected boolean font filter")? == flag;
                }
                if !enabled {
                    continue;
                }
            }
            self.provider(p, depth, map)
                .with_context(|| format!("{id} provider {i}"))?;
        }
        self.seen.insert(name, Visit::Complete);
        Ok(())
    }
    fn provider(&mut self, p: &Value, depth: usize, map: &mut Map) -> Result<()> {
        let kind = p["type"].as_str().context("missing provider type")?;
        match kind.strip_prefix("minecraft:").unwrap_or(kind) {
            "reference" => {
                let id = p["id"].as_str().context("missing reference")?;
                let qualified;
                let id = if id.contains(':') {
                    id
                } else {
                    qualified = format!("minecraft:{id}");
                    &qualified
                };
                if self.vanilla.is_none()
                    && matches!(
                        id,
                        "minecraft:default"
                            | "minecraft:uniform"
                            | "minecraft:include/default"
                            | "minecraft:include/unifont"
                            | "minecraft:include/space"
                    )
                {
                    if self.seen.insert(id.into(), Visit::Complete).is_none() {
                        providers::builtin(id, self.uniform, self.japanese, map);
                    }
                } else {
                    self.load(id, depth + 1, map)?;
                }
            }
            "space" => {
                for (c, v) in p["advances"].as_object().context("missing advances")? {
                    let ch = c.parse::<char>()?;
                    let width = v.as_f64().context("invalid space width")? as f32;
                    map.entry(ch).or_insert(Metrics(width, 1.));
                }
            }
            "bitmap" => providers::bitmap(
                map,
                p,
                &self.bytes(&path(
                    p["file"].as_str().context("missing file")?,
                    "textures/",
                    "",
                )?)?,
            )?,
            "unihex" => providers::unihex(
                map,
                p,
                self.bytes(&path(
                    p["hex_file"].as_str().context("missing hex_file")?,
                    "",
                    "",
                )?)?,
            )?,
            "ttf" => {
                let data = self.bytes(&path(
                    p["file"].as_str().context("missing file")?,
                    "font/",
                    "",
                )?)?;
                providers::ttf(&mut self.ft, map, p, &data)?
            }
            _ => bail!("unsupported font provider {kind}"),
        }
        Ok(())
    }
}

/// Font IDs are references to the separately installed pack. Overrides are
/// maps from single Unicode characters to [regular advance, bold increment].
#[derive(Debug, Default, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Import {
    /// Source font for Native.
    pub native: Option<String>,
    /// Source font for Uniform.
    pub uniform: Option<String>,
    /// Resolve Japanese variant conditions.
    pub japanese: bool,
    /// Resolve the client's uniform-font condition.
    pub force_uniform: bool,
    /// Last-wins measurement corrections for Native and Uniform respectively.
    pub overrides: [BTreeMap<char, [f32; 2]>; 2],
}
impl Import {
    /// Read a font resource pack or a directory, in client provider order.
    /// # Errors
    /// Rejects missing resources, recursion, malformed fonts and conflicts.
    pub fn extract(&self, pack: &Path) -> Result<NativeFonts> {
        let mut source = Source {
            ft: freetype::FreeType::default(),
            files: Files::open(pack)?,
            vanilla: None,
            digest: Sha1::new(),
            seen: BTreeMap::new(),
            japanese: self.japanese,
            uniform: self.force_uniform,
        };
        source.digest.update(serde_json::to_vec(self)?);
        let mut faces = [None, None];
        for (i, id) in [&self.native, &self.uniform].into_iter().enumerate() {
            let mut map = Map::new();
            if let Some(reference) = id {
                source.load(reference, 0, &mut map)?;
            }
            if self.japanese {
                providers::japanese(&mut map);
            }
            let label = id.as_deref().unwrap_or("vanilla");
            for (&ch, &[width, bold]) in &self.overrides[i] {
                ensure!(
                    forma_projection::native_metrics::sanitize(ch) == Some(ch),
                    "reserved override U+{:04X} in {label}",
                    u32::from(ch)
                );
                map.insert(ch, Metrics(width, bold));
            }
            let mut glyphs = BTreeMap::new();
            for (ch, Metrics(width, bold)) in map {
                if forma_projection::native_metrics::sanitize(ch) != Some(ch) {
                    continue;
                }
                let metric = GlyphMetrics::new(width, bold)
                    .with_context(|| format!("{label} U+{:04X}", u32::from(ch)))?;
                if metric != NativeFonts::default().glyph(ch, i == 1) {
                    glyphs.insert(ch, metric);
                }
            }
            faces[i] = match id {
                Some(id) => Some(FontFace::new(id.clone(), glyphs)?),
                None if !glyphs.is_empty() => Some(FontFace::overrides(glyphs)?),
                None => None,
            };
        }
        let [native, uniform] = faces;
        if native.is_none() && uniform.is_none() {
            return Ok(NativeFonts::default());
        }
        Ok(NativeFonts::external(
            format!(
                "26.4/{}/jp={}/uniform={}",
                hex(&source.digest.finalize()),
                self.japanese,
                self.force_uniform
            ),
            native,
            uniform,
        )?)
    }
}

fn vanilla_index(files: &mut Files, assets: &Path) -> Result<Value> {
    let version: Value = serde_json::from_slice(&files.get("version.json")?)?;
    // Both releases ship the same font providers and use asset index 36.
    ensure!(
        matches!(version["id"].as_str(), Some("26.4" | "26.4.1")),
        "expected Minecraft 26.4 or 26.4.1"
    );
    let index = fs::read(assets.join("indexes/36.json")).context("reading asset index 36")?;
    Ok(serde_json::from_slice(&index)?)
}

/// Regenerate the font pages shared by Java 26.4 and 26.4.1.
/// # Errors
/// Requires either supported client archive and its matching assets directory.
pub fn vanilla(jar: &Path, assets: &Path) -> Result<Vec<u8>> {
    let mut files = Files::open(jar)?;
    let index = vanilla_index(&mut files, assets)?;
    let mut src = Source {
        ft: freetype::FreeType::default(),
        files,
        vanilla: Some((assets.into(), index)),
        digest: Sha1::new(),
        seen: BTreeMap::new(),
        japanese: false,
        uniform: false,
    };
    let mut pages = BTreeMap::<[u8; 256], u16>::new();
    let mut indices = Vec::new();
    let mut values = Vec::new();
    let mut uniform = Map::new();
    src.load("minecraft:include/space", 0, &mut uniform)?;
    src.load("minecraft:include/unifont", 0, &mut uniform)?;
    let mut normal = Map::new();
    src.load("minecraft:include/space", 0, &mut normal)?;
    src.load("minecraft:include/default", 0, &mut normal)?;
    ensure!(
        normal.len() > 2000 && uniform.len() > 65000,
        "incomplete vanilla fonts"
    );
    let mut jp = Map::new();
    src.japanese = true;
    src.load("minecraft:include/space", 0, &mut jp)?;
    src.load("minecraft:include/unifont", 0, &mut jp)?;
    jp.retain(|ch, metric| uniform.get(ch) != Some(metric));
    let mut expected = Map::new();
    providers::japanese(&mut expected);
    ensure!(
        jp == expected && jp.keys().all(|ch| !normal.contains_key(ch)),
        "unexpected Japanese provider differences: {jp:?}"
    );
    for default in [true, false] {
        let mut data = vec![127u8; 0x110000];
        for (&ch, &Metrics(w, bold)) in uniform.iter().chain(normal.iter().filter(|_| default)) {
            ensure!(
                (0.0..128.0).contains(&w) && w.fract() == 0.0,
                "invalid vanilla width"
            );
            data[ch as usize] = w as u8 | if bold == 0.5 { 128 } else { 0 };
        }
        for &page in data.as_chunks::<256>().0 {
            let next = u16::try_from(pages.len())?;
            let id = pages.entry(page).or_insert_with(|| {
                values.extend_from_slice(&page);
                next
            });
            indices.extend_from_slice(&id.to_le_bytes());
        }
    }
    indices.extend(values);
    Ok(indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_verified_clients_share_vanilla_index_36() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::create_dir(root.join("indexes"))?;
        let index = serde_json::json!({"objects": {}});
        fs::write(root.join("indexes/36.json"), serde_json::to_vec(&index)?)?;
        let mut files = Files::open(root)?;
        for id in ["26.4", "26.4.1"] {
            fs::write(root.join("version.json"), format!(r#"{{"id":"{id}"}}"#))?;
            assert_eq!(vanilla_index(&mut files, root)?, index);
        }
        for version in [r#"{"id":"26.4.2"}"#, "{}"] {
            fs::write(root.join("version.json"), version)?;
            assert!(vanilla_index(&mut files, root).is_err());
        }
        Ok(())
    }

    #[test]
    fn references_filters_and_explicit_overrides_follow_provider_order() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("assets/qa/font");
        fs::create_dir_all(&root)?;
        fs::write(
            root.join("main.json"),
            r#"{"providers":[
            {"type":"space","filter":{"jp":true},"advances":{"i":99}},
            {"type":"space","advances":{"i":3.125," ":5,"\ue020":74}},
            {"type":"reference","id":"qa:rest"}
        ]}"#,
        )?;
        fs::write(
            root.join("rest.json"),
            r#"{"providers":[
            {"type":"space","advances":{"i":7,"U":8,"\ue100":11}}
        ]}"#,
        )?;
        let mut config = Import {
            native: Some("qa:main".into()),
            uniform: Some("qa:rest".into()),
            ..Import::default()
        };
        config.overrides[0].insert('U', [4.5, 0.5]);
        let font = config.extract(dir.path())?;
        assert_eq!(font.measure("i U", false, false).units(), 827392);
        assert_eq!(font.measure("U", false, true).ceil(), 5);
        assert_eq!(font.measure("i", true, false).ceil(), 7);
        assert_eq!(font.measure("\u{e100}", false, false).ceil(), 11);
        assert_eq!(font.measure("\u{e020}", false, false).ceil(), 8);
        assert_eq!(font.encode()?, config.extract(dir.path())?.encode()?);
        config.overrides[0].insert('\u{e001}', [1., 0.]);
        assert!(config.extract(dir.path()).is_err());
        config.overrides[0].clear();
        fs::write(
            root.join("rest.json"),
            r#"{"providers":[{"type":"reference","id":"qa:main"}]}"#,
        )?;
        assert!(config.extract(dir.path()).is_err());
        Ok(())
    }

    #[test]
    fn shared_references_resolve_once_per_face_with_default_namespace() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("assets/qa/font");
        fs::create_dir_all(&root)?;
        fs::write(
            root.join("base.json"),
            r#"{"providers":[
            {"type":"reference","id":"include/space"},
            {"type":"space","advances":{" ":12,"X":11}}
        ]}"#,
        )?;
        fs::write(
            root.join("main.json"),
            r#"{"providers":[
            {"type":"reference","id":"qa:base"},
            {"type":"reference","id":"qa:base"}
        ]}"#,
        )?;
        let fonts = Import {
            native: Some("qa:main".into()),
            uniform: Some("qa:main".into()),
            ..Import::default()
        }
        .extract(dir.path())?;
        for uniform in [false, true] {
            assert_eq!(fonts.measure("X ", uniform, false).ceil(), 15);
        }
        Ok(())
    }

    #[test]
    fn japanese_fallback_and_manual_metrics_do_not_add_client_references() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut config = Import {
            japanese: true,
            ..Import::default()
        };
        config.overrides[0].insert('\u{fe45}', [3., 1.]);
        let font = config.extract(dir.path())?;
        assert_eq!(font.reference(false), None);
        assert_eq!(font.reference(true), None);
        assert_eq!(font.measure("\u{fe45}", false, false).ceil(), 3);
        assert_eq!(font.measure("\u{fe45}", true, false).ceil(), 5);
        assert_eq!(font.measure("\u{3106c}", false, false).ceil(), 8);
        Ok(())
    }

    #[test]
    fn bitmap_advance_includes_bearing_and_rounds_scaled_ink() -> Result<()> {
        let mut data = Vec::new();
        let mut encoder = png::Encoder::new(&mut data, 8, 2);
        encoder.set_color(png::ColorType::GrayscaleAlpha);
        encoder.set_depth(png::BitDepth::Eight);
        let mut pixels = [0; 32];
        pixels[5] = 255;
        pixels[25] = 255;
        encoder.write_header()?.write_image_data(&pixels)?;
        let mut map = Map::new();
        providers::bitmap(
            &mut map,
            &serde_json::json!({"chars":["AB"],"height":3,"ascent":2}),
            &data,
        )?;
        assert_eq!(map[&'A'].0, 6.);
        assert_eq!(map[&'B'].0, 3.);
        Ok(())
    }
}
