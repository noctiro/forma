use crate::{
    Bundle, Plugin, PreviewExport, cargo,
    package::{Libraries, Output, validate_index},
};
use forma_assets::{Atlas, GlyphIndex, MINECRAFT_VERSION};
use forma_preview::{
    Coverage, PreviewApp, PreviewBundle, PreviewSession, ServerConfig, Workbench, serve,
};
use std::{
    error::Error,
    path::{Path, PathBuf},
};

type AtlasBuilder = Box<dyn Fn(Coverage) -> Result<Atlas, Box<dyn Error>>>;
type Validator = Box<dyn Fn(&GlyphIndex, Coverage) -> Result<(usize, u8), Box<dyn Error>>>;
type PreviewBuilder<A> = Box<dyn Fn() -> A>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Preview,
    Check,
    Pack,
    Export,
    Package,
}

/// High-level CLI runner wiring live preview, pack-only builds, budget checks,
/// offline HTML export, and Pumpkin plugin packaging.
///
/// Unless overridden with [`Self::out_dir`] or an explicit CLI `[DIRECTORY]` argument,
/// files go directly into `dist/<project-slug>/`. A registered plugin or browser
/// player anchors this path at its Cargo workspace, otherwise it is relative to the caller.
#[must_use]
pub struct Project<A: PreviewApp + Send = Workbench> {
    name: String,
    atlas: Option<AtlasBuilder>,
    validate: Option<Validator>,
    preview: Option<PreviewBuilder<A>>,
    plugins: Vec<Plugin>,
    assets: crate::PackAssets,
    effects: Vec<forma_post::PostEffect>,
    wasm_export: Option<PreviewExport>,
    out_dir: Option<PathBuf>,
}

impl<A> Project<A>
where
    A: PreviewApp + Send,
    A::Action: Send + Sync,
{
    /// Create an unconfigured CLI with the given project name.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            atlas: None,
            validate: None,
            preview: None,
            plugins: Vec::new(),
            assets: crate::PackAssets::default(),
            effects: Vec::new(),
            wasm_export: None,
            out_dir: None,
        }
    }

    /// Supply the resource builder used by pack, validation and preview commands.
    pub fn atlas(mut self, build: impl Fn() -> Result<Atlas, Box<dyn Error>> + 'static) -> Self {
        self.atlas = Some(Box::new(move |_| build()));
        self
    }

    /// Check the compiled index and return the largest drawing size in bytes and maximum sampling step.
    pub fn validate(
        mut self,
        check: impl Fn(&GlyphIndex) -> Result<(usize, u8), Box<dyn Error>> + 'static,
    ) -> Self {
        self.validate = Some(Box::new(move |index, _| check(index)));
        self
    }

    /// Supply a fresh application for the live preview.
    pub fn preview(mut self, app: impl Fn() -> A + 'static) -> Self {
        self.preview = Some(Box::new(app));
        self
    }

    /// Include additional client resources in pack and package output.
    pub fn pack_assets(mut self, assets: crate::PackAssets) -> Self {
        self.assets = assets;
        self
    }

    /// Register a cross-platform post chain for validation, packaging and preview.
    pub fn post_effect(mut self, effect: forma_post::PostEffect) -> Self {
        self.effects.push(effect);
        self
    }

    /// Add a native library to the package command.
    pub fn plugin(mut self, plugin: Plugin) -> Self {
        self.plugins.push(plugin);
        self
    }

    /// Enable offline HTML export with the given browser build.
    pub fn wasm_export(mut self, export: PreviewExport) -> Self {
        self.wasm_export = Some(export);
        self
    }

    /// Set the destination for exported files. Shared bundles use its `shared/` subdirectory.
    /// An explicit CLI directory always names the final destination.
    pub fn out_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.out_dir = Some(dir.into());
        self
    }

    fn base_out_dir(&self) -> PathBuf {
        self.out_dir
            .clone()
            .unwrap_or_else(|| Path::new("dist").join(slug(&self.name)))
    }

    fn destination(
        &self,
        directory: Option<String>,
        shared: bool,
    ) -> Result<PathBuf, Box<dyn Error>> {
        if let Some(dir) = directory {
            return Ok(dir.into());
        }
        let mut dir = self.base_out_dir();
        if self.out_dir.is_none()
            && let Some(spec) = self
                .plugins
                .first()
                .map(|p| &p.spec)
                .or_else(|| self.wasm_export.as_ref().map(|export| &export.spec))
        {
            dir = cargo::workspace(&spec.manifest)?.workspace_root.join(dir);
        }
        if shared {
            dir.push("shared");
        }
        Ok(dir)
    }

    /// List the commands available for this project configuration.
    pub fn help_text(&self) -> String {
        let mut lines = vec![format!(
            "{} · Minecraft Java Edition {MINECRAFT_VERSION}",
            self.name
        )];
        if self.preview.is_some() {
            lines.push("  preview [--port PORT]          Start the live browser workbench".into());
        }
        if self.atlas.is_some() {
            lines.push(
                "  check [--full]                 Validate sample views or all list windows".into(),
            );
            lines.push(
                "  pack [DIRECTORY]               Build the client resource pack (forma.zip)"
                    .into(),
            );
        }
        if self.wasm_export.is_some() {
            lines.push(
                "  export-html [DIRECTORY]        Build the offline player (index.html)".into(),
            );
        }
        if !self.plugins.is_empty() {
            lines.push(
                "  package [--shared] [DIRECTORY] Build the Pumpkin plugin and forma.zip".into(),
            );
        }
        if self.atlas.is_some() {
            let commands = if self.plugins.is_empty() {
                "pack"
            } else {
                "pack and package"
            };
            lines.push(format!("Options for {commands}"));
            if self.wasm_export.is_some() {
                lines.push(
                    "  --with-preview                 Also build index.html from the same atlas"
                        .into(),
                );
            }
            lines.push(
                "  --with-index                   Also write asset-lock.json and forma.zip.sha1"
                    .into(),
            );
        }
        lines.push(format!(
            "Default output: {}/",
            self.base_out_dir().display()
        ));
        if !self.plugins.is_empty() {
            lines.push("Shared bundles use shared/ under the default output.".into());
        }
        lines.join("\n")
    }

    /// Run a command using process arguments after the executable name.
    ///
    /// # Errors
    ///
    /// Propagates argument and command failures from [`Self::run_args`].
    pub fn run_cli(self) -> Result<(), Box<dyn Error>>
    where
        A::Local: Send,
        A::Shared: Send,
    {
        self.run_args(std::env::args().skip(1))
    }

    /// Run a command from an argument list beginning with the command name.
    ///
    /// # Errors
    ///
    /// Rejects invalid arguments or missing configuration and propagates build,
    /// validation, preview and filesystem errors.
    pub fn run_args<I, S>(mut self, args: I) -> Result<(), Box<dyn Error>>
    where
        A::Local: Send,
        A::Shared: Send,
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut args = args.into_iter().map(Into::into);
        let usage = || self.help_text();
        let command = args.next();
        let command = match command.as_deref() {
            None | Some("help" | "--help" | "-h") if args.next().is_none() => {
                println!("{}", usage());
                return Ok(());
            }
            Some("check") => Command::Check,
            Some("preview") if self.preview.is_some() => Command::Preview,
            Some("export-html") if self.wasm_export.is_some() => Command::Export,
            Some("pack") => Command::Pack,
            Some("package") if !self.plugins.is_empty() => Command::Package,
            _ => return Err(usage().into()),
        };
        let mut shared = false;
        let mut with_preview = false;
        let mut with_index = false;
        let mut coverage = match command {
            Command::Preview | Command::Check => Coverage::Quick,
            Command::Export | Command::Pack | Command::Package => Coverage::Full,
        };
        let mut port = 4173;
        let mut directory = None;
        while let Some(arg) = args.next() {
            match (command, arg.as_str()) {
                (Command::Check, "--full") if coverage == Coverage::Quick => {
                    coverage = Coverage::Full
                }
                (Command::Package, "--shared") if !shared => shared = true,
                (Command::Pack | Command::Package, "--with-index") if !with_index => {
                    with_index = true
                }
                (Command::Pack | Command::Package, "--with-preview")
                    if self.wasm_export.is_some() && !with_preview =>
                {
                    with_preview = true
                }
                (Command::Preview, "--port") => port = args.next().ok_or_else(usage)?.parse()?,
                (Command::Preview, arg) if arg.starts_with("--port=") => port = arg[7..].parse()?,
                (Command::Pack | Command::Package | Command::Export, path)
                    if !path.starts_with('-') && directory.is_none() =>
                {
                    directory = Some(arg)
                }
                _ => return Err(usage().into()),
            }
        }

        let post = forma_post::compile(&self.effects)?;
        if !matches!(command, Command::Preview)
            && (!matches!(command, Command::Export)
                || self
                    .destination(directory.clone(), false)?
                    .join("forma.zip")
                    .try_exists()?)
        {
            post.write_pack(&mut self.assets)?;
        }
        let validate = |index: &GlyphIndex| -> Result<(), Box<dyn Error>> {
            if let Some(check) = &self.validate {
                let (largest, step) = check(index, coverage)?;
                println!("Maximum sampling step:   {step}");
                println!("Largest drawing JSON:    {largest} bytes");
            }
            Ok(())
        };
        let export = || {
            self.wasm_export
                .as_ref()
                .ok_or("offline WASM export is not configured on Project")
        };
        let mut atlas = self
            .atlas
            .as_ref()
            .ok_or("missing atlas builder on Project")?(coverage)?;
        match command {
            Command::Preview => {
                let preview = self
                    .preview
                    .as_ref()
                    .ok_or("missing preview app on Project")?;
                let bundle = PreviewBundle::from_atlas(&atlas)?.with_post(post.into_preview());
                let session = PreviewSession::with_app(preview(), bundle);
                serve(session, ServerConfig { port })?;
            }
            Command::Check => {
                let glyphs = atlas.glyphs().len();
                let pack = atlas.prepare_pack()?;
                validate_index(glyphs, pack.index_bytes(), validate)?;
                if !self.assets.is_empty() {
                    let staging = tempfile::tempdir()?;
                    pack.with_assets(self.assets)
                        .stage_client_archive(staging.path())?;
                }
            }
            Command::Export => {
                validate(atlas.index())?;
                let file = export()?.write_with_assets(
                    &mut atlas,
                    self.destination(directory, false)?,
                    self.assets,
                    &post.into_preview(),
                )?;
                println!("Offline preview:         {}", file.display());
            }
            Command::Pack | Command::Package => {
                let packaged = command == Command::Package;
                let dir =
                    self.destination(directory, packaged && (shared || self.plugins.len() > 1))?;
                let mut output = Output::new(&dir);
                output.with_index = with_index;
                output.assets = self.assets;
                output.post = post;
                if with_preview {
                    output.preview = Some(export()?);
                }
                let libraries = if packaged {
                    let mut plugins = self.plugins.into_iter();
                    let first = plugins
                        .next()
                        .ok_or("no Pumpkin plugin configured on Project")?;
                    let bundle = plugins.fold(Bundle::new(first), Bundle::plugin);
                    Libraries::Build(if shared { bundle.shared() } else { bundle })
                } else {
                    Libraries::Keep(&self.plugins)
                };
                output.publish(&mut atlas, libraries, validate)?;
            }
        }
        Ok(())
    }
}

impl Project<Workbench> {
    /// Construct a `Project` directly from a `Workbench`, sharing its atlas compilation,
    /// entry replay validation, and live preview views.
    pub fn workbench(workbench: Workbench) -> Self {
        let effects = workbench.post_resources().to_vec();
        let title = workbench.title().to_owned();
        let atlas_wb = workbench.clone();
        let validate_wb = workbench.clone();
        let mut project = Self::new(title).preview(move || workbench.clone());
        project.effects = effects;
        project.atlas = Some(Box::new(move |coverage| {
            Ok(atlas_wb.build_atlas_with(coverage)?)
        }));
        project.validate = Some(Box::new(move |index, coverage| {
            Ok(validate_wb.validate_with(index, coverage)?)
        }));
        project
    }
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut sep = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if sep && !out.is_empty() {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
            sep = false;
        } else {
            sep = true;
        }
    }
    if out.is_empty() {
        "project".into()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forma_model::Node;
    use std::fs;

    fn sample_project() -> Project<Workbench> {
        let wb = Workbench::new("Audio Panel").hud("home", "Home", Default::default(), |_| {
            Node::new("card").size(40, 20).bg_rgb(0x161c24)
        });
        Project::workbench(wb)
    }

    #[test]
    fn slug_normalizes_project_names() {
        assert_eq!(slug("Forma Demo"), "forma-demo");
        assert_eq!(slug("Audio Panel"), "audio-panel");
        assert_eq!(slug("My_Plugin 42!"), "my-plugin-42");
        assert_eq!(slug("中文"), "project");
    }

    #[test]
    fn failed_player_build_preserves_existing_pack() {
        let output = tempfile::tempdir().unwrap();
        let archive = output.path().join("forma.zip");
        fs::create_dir_all(archive.parent().unwrap()).unwrap();
        fs::write(&archive, b"previous").unwrap();
        let result = sample_project()
            .wasm_export(PreviewExport::new(
                output.path().join("missing.toml"),
                "sample",
            ))
            .out_dir(output.path())
            .run_args(["pack", "--with-preview"]);
        assert!(result.is_err());
        assert_eq!(fs::read(archive).unwrap(), b"previous");
    }

    #[test]
    fn export_rejects_an_incomplete_archive_before_building_the_player()
    -> Result<(), Box<dyn Error>> {
        let out = tempfile::tempdir()?;
        let dir = out.path();
        sample_project()
            .out_dir(dir)
            .run_args(["pack", "--with-index"])?;
        let archive = dir.join("forma.zip");
        let mut bytes = fs::read(&archive)?;
        // Remove the pack manifest without changing the index marker or ZIP layout.
        for pos in 0..bytes.len() {
            if bytes[pos..].starts_with(b"pack.mcmeta") {
                bytes[pos] = b'x';
            }
        }
        assert_ne!(bytes, fs::read(&archive)?);
        fs::write(&archive, &bytes)?;
        let page = dir.join("index.html");
        fs::write(&page, "preserve me")?;
        let error = sample_project()
            .out_dir(dir)
            .wasm_export(PreviewExport::new(dir.join("missing.toml"), "sample"))
            .run_args(["export-html"])
            .unwrap_err();
        assert!(error.to_string().contains("forma.zip differs"));
        assert_eq!(fs::read(&archive)?, bytes);
        assert_eq!(fs::read_to_string(page)?, "preserve me");
        Ok(())
    }

    #[test]
    fn pack_checks_existing_previews_against_the_current_post_effects() -> Result<(), Box<dyn Error>>
    {
        let out = tempfile::tempdir()?;
        let dir = out.path();
        let effect = forma_post::PostEffect::new("test:glass", |fx| {
            fx.source().blur(forma_post::Blur::new(2.0))
        });
        let mut atlas = sample_project().atlas.unwrap()(Coverage::Full)?;
        let post = forma_post::compile(std::slice::from_ref(&effect))?.into_preview();
        let bytes = PreviewBundle::prepared_with_post(&atlas.prepare_pack()?, &post)?;
        let module = dir.join("empty.wasm");
        fs::write(&module, b"\0asm\x01\0\0\0")?;
        let html = forma_preview::web::offline_html(&module, &bytes)?;
        let page = dir.join("index.html");
        fs::write(&page, &html)?;

        sample_project()
            .post_effect(effect)
            .out_dir(dir)
            .run_args(["pack"])?;
        let zip = dir.join("forma.zip");
        let archive = fs::read(&zip)?;
        let error = sample_project()
            .out_dir(dir)
            .run_args(["pack"])
            .unwrap_err();
        assert!(error.to_string().contains("invalid or stale preview"));
        assert_eq!(fs::read(&zip)?, archive);
        assert_eq!(fs::read_to_string(page)?, html);
        Ok(())
    }

    #[test]
    fn pack_cannot_replace_a_plugins_matching_zip() -> Result<(), Box<dyn Error>> {
        let out = tempfile::tempdir()?;
        let project = || {
            sample_project()
                .out_dir(out.path())
                .plugin(Plugin::new("Cargo.toml", "audio-panel"))
        };
        let zip = out.path().join("forma.zip");
        project().run_args(["pack", "--with-index"])?;
        let (_, hash) = forma_assets::verify::directory(out.path())?;
        let library = out.path().join("libaudio_panel.so");
        fs::write(&library, b"plugin")?;
        assert!(
            project()
                .run_args(["pack"])
                .unwrap_err()
                .to_string()
                .contains("mismatched plugin")
        );
        let previous = format!(
            "forma:bundle/{hash}/indexed/index-{}/",
            forma_assets::INDEX_VERSION
        );
        fs::write(&library, &previous)?;
        let error = project().run_args(["pack"]).unwrap_err();
        assert!(error.to_string().contains("mismatched plugin"));
        assert_eq!(fs::read_to_string(&library)?, previous);
        let marker = format!("{previous}{}/", forma_assets::verify::PLUGIN_RUNTIME);
        fs::write(&library, &marker)?;
        project().run_args(["pack"])?;

        let stale = out.path().join("old.dll");
        fs::write(&stale, &marker)?;
        assert!(
            project()
                .run_args(["pack"])
                .unwrap_err()
                .to_string()
                .contains("unexpected Forma plugin")
        );
        assert_eq!(fs::read_to_string(&stale)?, marker);
        let old = out.path().join("renamed.DLL");
        fs::write(&stale, b"unrelated")?;
        for marker in ["forma:runtime/v1/old", "forma:runtime/v2/old"] {
            fs::write(&old, marker)?;
            let error = project().run_args(["pack"]).unwrap_err();
            assert!(error.to_string().contains("renamed.DLL"));
            assert_eq!(fs::read_to_string(&old)?, marker);
        }
        fs::remove_file(old)?;
        fs::write(&library, marker.replace("/indexed/", "/shared/"))?;
        assert!(project().run_args(["pack"]).is_err());
        fs::write(&library, &marker)?;
        project().run_args(["pack"])?;
        fs::write(&zip, b"different pack")?;
        let error = project().run_args(["pack"]).unwrap_err();
        assert!(error.to_string().contains("package"));
        assert_eq!(fs::read_to_string(&library)?, marker);
        assert_eq!(fs::read(&zip)?, b"different pack");
        Ok(())
    }

    #[test]
    fn explicit_directory_overrides_project_output_and_keeps_other_files()
    -> Result<(), Box<dyn Error>> {
        let out = tempfile::tempdir()?;
        let base = out.path().join("base");
        let direct = out.path().join("custom");
        fs::create_dir(&direct)?;
        fs::write(direct.join("keep.txt"), b"keep")?;
        sample_project()
            .out_dir(&base)
            .run_args(["pack", &direct.to_string_lossy()])?;
        assert!(direct.join("forma.zip").is_file());
        assert!(!base.exists());
        assert_eq!(fs::read(direct.join("keep.txt"))?, b"keep");
        Ok(())
    }

    #[test]
    fn cli_runs_help_check_pack_and_rejects_bad_flags() {
        sample_project().run_args(["--help"]).expect("--help");
        sample_project().run_args(["check"]).expect("check");

        let out = tempfile::tempdir().expect("tempdir");
        sample_project()
            .out_dir(out.path())
            .run_args(["pack"])
            .expect("pack default destination");
        assert!(out.path().join("forma.zip").is_file());
        assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
        sample_project()
            .out_dir(out.path())
            .run_args(["pack", "--with-index"])
            .unwrap();
        assert!(out.path().join("asset-lock.json").is_file());
        assert!(out.path().join("forma.zip.sha1").is_file());

        for args in [
            vec!["unknown"],
            vec!["preview", "--port"],
            vec!["package"],
            vec!["export-html"],
            vec!["pack", "--shared"],
            vec!["pack", "--with-preview"],
            vec!["pack", "--with-index", "--with-index"],
        ] {
            let project = sample_project();
            let usage = project.help_text();
            assert_eq!(project.run_args(args).unwrap_err().to_string(), usage);
        }
    }
}
