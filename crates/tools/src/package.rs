use crate::cargo::CrateSpec;
use forma_assets::{Atlas, GlyphIndex, PackHash, PreparedPack, StagedPack};
use std::{
    collections::BTreeSet,
    error::Error,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
enum Role<'a> {
    Indexed(&'a Path),
    Shared,
}

/// One native cdylib. The default target name follows Cargo's hyphen-to-underscore rule.
#[must_use]
pub struct Plugin {
    pub(super) spec: CrateSpec,
    use_caller_target_dir: bool,
}
impl Plugin {
    /// Select a Cargo manifest and package containing a native plugin library.
    pub fn new(manifest: impl Into<PathBuf>, package: impl Into<String>) -> Self {
        Self {
            spec: CrateSpec::new(manifest, package),
            use_caller_target_dir: false,
        }
    }
    /// Override the library target name used to find the compiled artifact.
    pub fn target(mut self, name: impl Into<String>) -> Self {
        self.spec.target = name.into();
        self
    }
    /// Select the Cargo profile for this library, defaulting to `release`.
    pub fn profile(mut self, name: impl Into<String>) -> Self {
        self.spec.profile = name.into();
        self
    }
    /// Require the existing lockfile when compiling this library.
    pub fn locked(mut self, locked: bool) -> Self {
        self.spec.locked = locked;
        self
    }
    /// Disable the package's default Cargo features when enabled.
    pub fn no_default_features(mut self, enabled: bool) -> Self {
        self.spec.no_default_features = enabled;
        self
    }
    /// Replace the Cargo features requested for this library.
    pub fn features(mut self, features: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.spec.features = features.into_iter().map(Into::into).collect();
        self
    }
    fn published_in(&self, dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
        let target = &self.spec.target;
        [
            format!("lib{target}.so"),
            format!("lib{target}.dylib"),
            format!("{target}.dll"),
        ]
        .map(|name| dir.join(name))
        .into_iter()
        .filter(|path| path.is_file())
    }

    fn builtin_host() -> Self {
        let mut plugin = Self::new(crate::cargo::forma_root().join("Cargo.toml"), "forma-host")
            .profile("distribution")
            .locked(true);
        plugin.use_caller_target_dir = true;
        plugin
    }
    fn build(
        &self,
        role: Role<'_>,
        hash: PackHash,
        target_dir: Option<&Path>,
    ) -> Result<PathBuf, Box<dyn Error>> {
        let override_dir = self.use_caller_target_dir.then_some(target_dir).flatten();
        let cfg = match role {
            Role::Indexed(_) => r#"forma_package="indexed""#,
            Role::Shared => r#"forma_package="shared""#,
        };
        let mut command = self.spec.command(
            override_dir,
            &[
                "--check-cfg",
                r#"cfg(forma_package,values("indexed","shared"))"#,
                "--cfg",
                cfg,
            ],
        )?;
        // The Darwin linker defaults LC_ID_DYLIB to the absolute output path.
        // Set the ID at link time so the generated signature stays valid.
        let macos = match std::env::var("CARGO_BUILD_TARGET").as_deref() {
            Ok("host-tuple") | Err(_) => cfg!(target_os = "macos"),
            Ok(target) => target.ends_with("-apple-darwin"),
        };
        if macos {
            command
                .arg("-Clink-arg=-install_name")
                .arg(format!("-Clink-arg=@rpath/lib{}.dylib", self.spec.target));
        }
        command
            .env("FORMA_BUNDLED", "1")
            .env(
                "FORMA_BUNDLE_ROLE",
                if matches!(role, Role::Shared) {
                    "shared"
                } else {
                    "indexed"
                },
            )
            .env(
                "FORMA_INDEX_VERSION",
                forma_assets::INDEX_VERSION.to_string(),
            )
            .env("FORMA_PACK_SHA1", hash.to_string());
        if let Role::Indexed(index) = role {
            command.env("FORMA_INDEX", index);
        } else {
            command.env_remove("FORMA_INDEX");
        }
        self.spec.library(&mut command, &["so", "dylib", "dll"])
    }
}

/// All plugins in a bundle use one index, archive and Pumpkin runtime.
#[must_use]
pub struct Bundle {
    plugins: Vec<Plugin>,
    host: Option<Plugin>,
    cache_dir: Option<PathBuf>,
    shared: bool,
}
impl Bundle {
    /// Start a standalone bundle containing one plugin.
    pub fn new(plugin: Plugin) -> Self {
        Self {
            plugins: vec![plugin],
            host: None,
            cache_dir: None,
            shared: false,
        }
    }
    /// Include another plugin, enabling a shared host for the bundle.
    pub fn plugin(mut self, plugin: Plugin) -> Self {
        self.plugins.push(plugin);
        self
    }
    /// Include a separate runtime host even for a single plugin.
    pub fn shared(mut self) -> Self {
        self.shared = true;
        self
    }
    /// Choose a custom shared host library and enable shared mode.
    pub fn host(mut self, host: Plugin) -> Self {
        self.host = Some(host);
        self.shared = true;
        self
    }
    /// Override the directory used to cache build resources.
    pub fn cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cache_dir = Some(dir.into());
        self
    }

    /// Build matching libraries and pack files, then return the pack hash.
    ///
    /// # Errors
    ///
    /// Reports pack preparation, build, artifact or publication failures.
    pub fn publish(
        self,
        atlas: &mut Atlas,
        output: impl AsRef<Path>,
    ) -> Result<PackHash, Box<dyn Error>> {
        self.publish_checked(atlas, output, |_| Ok(()))
    }

    /// Validate the prepared index before building and publishing the bundle.
    ///
    /// # Errors
    ///
    /// Propagates validator, pack preparation, library build and publication errors.
    pub fn publish_checked(
        self,
        atlas: &mut Atlas,
        output: impl AsRef<Path>,
        validate: impl FnOnce(&GlyphIndex) -> Result<(), Box<dyn Error>>,
    ) -> Result<PackHash, Box<dyn Error>> {
        Output::new(output.as_ref()).publish(atlas, Libraries::Build(self), validate)
    }

    fn build(
        self,
        prepared: PreparedPack<'_>,
        output: Output<'_>,
    ) -> Result<PackHash, Box<dyn Error>> {
        let cache = match self.cache_dir {
            Some(cache) => cache,
            None => crate::cargo::workspace(&self.plugins[0].spec.manifest)?
                .target_directory
                .join("forma-package"),
        };
        fs::create_dir_all(&cache)?;
        let guard = File::options()
            .create(true)
            .read(true)
            .append(true)
            .open(cache.join("build.lock"))?;
        guard.lock()?;
        let cache = cache.canonicalize()?;
        let index = cache.join("glyphs.json");
        let bytes = prepared.index_bytes();
        if !same_index(&index, bytes)? {
            fs::write(&index, bytes)?;
        }
        let host_target_dir = cache.parent().ok_or("missing cache parent directory")?;
        let shared = self.shared || self.plugins.len() > 1;
        let dir = output.dir;
        let mut release = output.stage(prepared)?;
        let mut published = BTreeSet::new();
        let host = shared.then(|| self.host.unwrap_or_else(Plugin::builtin_host));
        let plugin_role = if shared {
            Role::Shared
        } else {
            Role::Indexed(&index)
        };
        for (plugin, role) in host
            .into_iter()
            .map(|p| (p, Role::Indexed(&index)))
            .chain(self.plugins.into_iter().map(|p| (p, plugin_role)))
        {
            let library = plugin.build(role, release.hash(), Some(host_target_dir))?;
            forma_assets::verify::plugin(&library, release.hash(), matches!(role, Role::Shared))?;
            let filename = library.file_name().ok_or("missing plugin filename")?;
            let destination = dir.join(filename);
            if !published.insert(destination.clone()) {
                return Err(format!("duplicate plugin output {}", destination.display()).into());
            }
            if !same_library(&library, &destination)? {
                release.copy(Path::new(filename), &library)?;
            }
        }
        forma_assets::verify::check_plugins(dir, |p| published.contains(p))?;
        let hash = release.publish()?;
        for library in published {
            println!(
                "Pumpkin plugin:          {} ({} bytes)",
                library.display(),
                fs::metadata(&library)?.len()
            );
        }
        Ok(hash)
    }
}

pub(super) enum Libraries<'a> {
    Build(Bundle),
    Keep(&'a [Plugin]),
}

/// Files that must be published together, whether or not a native library is built.
pub(super) struct Output<'a> {
    dir: &'a Path,
    pub preview: Option<&'a crate::PreviewExport>,
    pub with_index: bool,
    pub assets: crate::PackAssets,
    pub post: forma_preview::post::Resources,
}

impl<'a> Output<'a> {
    pub fn new(dir: &'a Path) -> Self {
        Self {
            dir,
            preview: None,
            with_index: false,
            assets: crate::PackAssets::default(),
            post: Default::default(),
        }
    }

    fn stage<'atlas>(
        self,
        prepared: PreparedPack<'atlas>,
    ) -> Result<StagedPack<'atlas>, Box<dyn Error>> {
        use forma_preview::PreviewBundle;
        let preview = if let Some(export) = self.preview {
            let bytes = PreviewBundle::prepared_with_post(&prepared, &self.post)?;
            let html = export.document(&bytes)?;
            PreviewBundle::verify_html(&html, prepared.index_bytes(), Some(&bytes))?;
            Some(html)
        } else {
            let path = self.dir.join("index.html");
            if path.is_file() {
                let html = fs::read_to_string(path)?;
                if html.contains(r#"id="resources""#)
                    || html.contains("data-module=\"data:application/wasm")
                {
                    PreviewBundle::verify_html(
                        &html,
                        prepared.index_bytes(),
                        Some(&PreviewBundle::prepared_with_post(&prepared, &self.post)?),
                    )
                    .map_err(|e| {
                        io::Error::other(format!(
                            "invalid or stale preview, rebuild with --with-preview: {e}"
                        ))
                    })?;
                }
            }
            None
        };
        // Keep previously requested runtime files in sync when refreshing the ZIP.
        let indexed =
            self.dir.join("asset-lock.json").is_file() || self.dir.join("forma.zip.sha1").is_file();
        let mut release = if self.with_index || indexed {
            prepared.stage_hud_archive(self.dir)?
        } else {
            prepared.stage_client_archive(self.dir)?
        };
        if let Some(html) = preview {
            release.write(Path::new("index.html"), html)?;
        }
        Ok(release)
    }

    pub fn publish(
        self,
        atlas: &mut Atlas,
        libraries: Libraries<'_>,
        validate: impl FnOnce(&GlyphIndex) -> Result<(), Box<dyn Error>>,
    ) -> Result<PackHash, Box<dyn Error>> {
        let glyphs = atlas.glyphs().len();
        let prepared = atlas.prepare_pack()?.with_assets(self.assets.clone());
        validate_index(glyphs, prepared.index_bytes(), validate)?;
        let dir = self.dir;
        let preview = self.preview.is_some();
        let hash = match libraries {
            Libraries::Build(bundle) => bundle.build(prepared, self)?,
            Libraries::Keep(plugins) => {
                let release = self.stage(prepared)?;
                let published = plugins
                    .iter()
                    .flat_map(|plugin| plugin.published_in(dir))
                    .collect::<Vec<_>>();
                if !published.is_empty() && !release.matches_existing_archive()? {
                    return Err(format!(
                        "a plugin in {} needs its matching forma.zip, run `package` or choose a separate directory for `pack`",
                        dir.display()
                    ).into());
                }
                let hosts = Plugin::builtin_host().published_in(dir).collect::<Vec<_>>();
                let shared = !hosts.is_empty();
                forma_assets::verify::check_plugins(dir, |p| {
                    published.iter().chain(&hosts).any(|x| x == p)
                })?;
                if (shared || !published.is_empty())
                    && plugins.iter().any(|p| p.published_in(dir).next().is_none())
                    || shared && published.is_empty()
                    || !shared && !published.is_empty() && plugins.len() > 1
                {
                    return Err("incomplete plugin bundle, rebuild with `package`".into());
                }
                for library in hosts {
                    forma_assets::verify::plugin(&library, release.hash(), false)?;
                }
                for library in published {
                    forma_assets::verify::plugin(&library, release.hash(), shared)?;
                }
                release.publish()?
            }
        };
        let zip = dir.join("forma.zip");
        println!(
            "Client resource pack:    {} ({} bytes)",
            zip.display(),
            fs::metadata(&zip)?.len()
        );
        println!("Pack SHA-1:              {hash}");
        if preview {
            println!(
                "Offline preview:         {}",
                dir.join("index.html").display()
            );
        }
        Ok(hash)
    }
}

pub(super) fn validate_index(
    glyphs: usize,
    bytes: &[u8],
    validate: impl FnOnce(&GlyphIndex) -> Result<(), Box<dyn Error>>,
) -> Result<(), Box<dyn Error>> {
    let decoded = GlyphIndex::decode(bytes)?;
    println!(
        "Atlas glyphs:            {glyphs} / {}",
        forma_assets::LIMIT
    );
    println!("Standard tiles:          {}", decoded.tiles().len());
    println!("Runtime index:           {} bytes", bytes.len());
    validate(&decoded)
}

fn same_index(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    let mut file = match File::open(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    if file.metadata()?.len() != bytes.len() as u64 {
        return Ok(false);
    }
    let mut buffer = [0; 16384];
    for chunk in bytes.chunks(buffer.len()) {
        file.read_exact(&mut buffer[..chunk.len()])?;
        if &buffer[..chunk.len()] != chunk {
            return Ok(false);
        }
    }
    Ok(true)
}

fn same_library(source: &Path, destination: &Path) -> io::Result<bool> {
    let published = match destination.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let mut source = File::open(source)?;
    let metadata = source.metadata()?;
    if metadata.len() != published.len() || metadata.permissions() != published.permissions() {
        return Ok(false);
    }
    let mut destination = File::open(destination)?;
    let mut original = [0; 16384];
    let mut existing = [0; 16384];
    loop {
        let count = source.read(&mut original)?;
        if count == 0 {
            return Ok(true);
        }
        destination.read_exact(&mut existing[..count])?;
        if original[..count] != existing[..count] {
            return Ok(false);
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn plugin_install_name_uses_the_library_target_without_the_build_directory()
-> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let manifest = dir.path().join("Cargo.toml");
    fs::write(
        &manifest,
        r#"[workspace]
[package]
name = "sample-plugin"
version = "0.1.0"
edition = "2024"
[lib]
name = "custom_plugin"
path = "lib.rs"
crate-type = ["cdylib"]
"#,
    )?;
    fs::write(dir.path().join("lib.rs"), "")?;
    let mut plugin = Plugin::new(manifest, "sample-plugin").target("custom_plugin");
    plugin.use_caller_target_dir = true;
    let hash = "0123456789abcdef0123456789abcdef01234567".parse()?;
    let library = plugin.build(Role::Shared, hash, Some(&dir.path().join("target")))?;
    let output = std::process::Command::new("otool")
        .arg("-D")
        .arg(library)
        .output()?;
    assert!(
        output.status.success(),
        "otool failed with {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::str::from_utf8(&output.stdout)?.lines().nth(1),
        Some("@rpath/libcustom_plugin.dylib")
    );
    Ok(())
}

#[test]
fn cached_library_requires_identical_bytes_including_the_last_partial_block() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let source = directory.path().join("build");
    let destination = directory.path().join("release");
    let mut bytes = vec![0; 32769];
    std::fs::write(&source, &bytes)?;
    assert!(!same_library(&source, &destination)?);
    std::fs::copy(&source, &destination)?;
    assert!(same_library(&source, &destination)?);
    bytes[32768] = 1;
    std::fs::write(&destination, bytes)?;
    assert!(!same_library(&source, &destination)?);
    Ok(())
}

#[test]
fn index_cache_compares_full_chunks_and_tail() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("glyphs.json");
    let mut bytes = vec![0; 32769];
    assert!(!same_index(&path, &bytes)?);
    fs::write(&path, &bytes)?;
    assert!(same_index(&path, &bytes)?);
    bytes[32768] = 1;
    assert!(!same_index(&path, &bytes)?);
    assert!(!same_index(&path, &bytes[..32768])?);
    Ok(())
}

#[test]
fn failed_validation_or_build_keeps_the_last_release() -> Result<(), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let cache = dir.path().join("cache");
    let output = dir.path().join("release");
    let bundle =
        || Bundle::new(Plugin::new(dir.path().join("missing.toml"), "absent")).cache_dir(&cache);
    let mut atlas = Atlas::default();
    fs::create_dir(&output)?;
    let pack = output.join("forma.zip");
    fs::write(&pack, b"previous")?;
    assert!(
        bundle()
            .publish_checked(&mut atlas, &output, |_| Err("invalid".into()))
            .is_err()
    );
    assert!(!cache.exists());
    assert!(bundle().publish(&mut atlas, &output).is_err());
    assert_eq!(fs::read(pack)?, b"previous");
    assert!(atlas.published().is_none());
    Ok(())
}
