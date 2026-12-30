//! Native commands for previewing, validating and packaging Forma applications.
//!
//! Start with [`Project::workbench`]. It wires up `preview`, `check` and `pack`
//! using the same resources and views. For a custom [`preview::PreviewApp`],
//! configure [`Project::new`] with an atlas builder and application factory.
//!
//! # Examples
//!
//! ```
//! use forma_tools::{Project, Workbench};
//!
//! let project = Project::workbench(Workbench::new("Audio"));
//! assert!(project.help_text().contains("preview"));
//! project.run_args(["help"])?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! In an executable, pass a populated workbench to [`Project::workbench`] and
//! call [`Project::run_cli`] to read command-line arguments.
//!
//! | Command | Configuration | Output |
//! | --- | --- | --- |
//! | `check` | [`Project::validate`] | Resource and drawing checks |
//! | `pack` | [`Project::atlas`] | Client resource pack (`forma.zip`) |
//! | `preview` | [`Project::preview`] | Local browser workbench |
//! | `export-html` | [`Project::wasm_export`] | Self-contained browser player (`index.html`) |
//! | `package` | [`Project::plugin`] | Native libraries and matching pack |
//!
//! Outputs share `dist/<project-slug>/`. Add `--with-preview` to `pack` or `package`
//! to include the offline player, or `--with-index` to export a file-based runtime
//! index and SHA-1. Shared libraries go into a separate `shared/` directory.
//!
//! Use [`Bundle`] directly to build multiple plugins against one shared runtime.
#![cfg(not(target_arch = "wasm32"))]
mod cargo;
mod export;
mod package;

mod project;

pub use export::PreviewExport;
pub use forma_assets::{NativeFonts, PackAssets};
pub use forma_native_fonts as native_fonts;
pub use forma_preview as preview;
pub use forma_preview::{ActionContext, Workbench};
pub use forma_render::catalog::{Catalog, Views};
pub use package::{Bundle, Plugin};
pub use project::Project;

#[cfg(test)]
mod native_pack_tests {
    use forma_assets::{Atlas, GlyphIndex};
    use forma_native_fonts::{Import, verify_pack};
    use std::fs;

    #[test]
    fn generated_pack_json_keeps_the_same_key_order_with_serde_preserve_order()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let mut assets = forma_assets::PackAssets::default();
        let custom = br#"{ "z": 0, "a": 1 }"#;
        assets.insert("test", "custom.json", custom.as_slice())?;
        let blur = forma_post::PostEffect::new("test:blur", |fx| {
            fx.source().blur(forma_post::Blur::new(2.0))
        });
        forma_post::compile(&[blur])?.write_pack(&mut assets)?;
        Atlas::default()
            .prepare_pack()?
            .with_assets(assets)
            .stage_sources(dir.path(), forma_assets::RESOURCE_PACK_FORMAT)?
            .publish()?;
        let pack = dir.path().join("pack");
        assert_eq!(fs::read(pack.join("assets/test/custom.json"))?, custom);
        for path in [
            "pack.mcmeta",
            "assets/forma/font/ui.json",
            "assets/forma/font/native.json",
            "assets/test/post_effect/blur.json",
        ] {
            let bytes = fs::read(pack.join(path))?;
            let mut value: serde_json::Value = serde_json::from_slice(&bytes)?;
            value.sort_all_objects();
            assert!(
                bytes == serde_json::to_vec(&value)?,
                "unstable keys in {path}"
            );
        }
        Ok(())
    }

    #[test]
    fn final_archive_matches_its_index_and_contains_no_external_font_files()
    -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("assets/demo/font");
        fs::create_dir_all(&source)?;
        fs::write(
            source.join("menu.json"),
            r#"{"providers":[{"type":"space","advances":{" ":5,"A":5.333333,"\ue012":900}}]}"#,
        )?;
        let config = Import {
            native: Some("demo:menu".into()),
            ..Import::default()
        };
        let fonts = config.extract(temp.path())?;
        let mut atlas = Atlas::with_native_fonts(fonts.clone());
        let dir = temp.path().join("export");
        atlas.export(&dir, forma_assets::RESOURCE_PACK_FORMAT)?;
        let archive = dir.join("forma.zip");
        let lock = fs::read(dir.join("asset-lock.json"))?;
        verify_pack(&archive, lock.as_slice())?;
        let index = GlyphIndex::decode(&lock)?;
        let mut missing: serde_json::Value = serde_json::from_slice(&lock)?;
        missing
            .as_object_mut()
            .ok_or("invalid index")?
            .remove("native_fonts");
        let incomplete = serde_json::to_vec(&missing)?;
        assert!(GlyphIndex::decode(&incomplete).is_err());
        assert!(verify_pack(&archive, incomplete.as_slice()).is_err());
        assert_eq!(index.native_fonts().source(), fonts.source());
        assert_eq!(index.native_fonts().measure(" ", false, false).ceil(), 5);
        assert_eq!(index.native_fonts().measure(" ", true, false).ceil(), 4);
        assert!(!dir.join("pack/assets/demo").exists());
        assert!(verify_pack(&archive, Atlas::default().index().encode()?.as_slice()).is_err());
        Ok(())
    }
}
