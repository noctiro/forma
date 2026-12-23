//! Maintainer commands for the Forma workspace.

mod examples;
mod unifont;

use anyhow::{Context, Result, bail, ensure};
use std::{env, path::Path, process::Command};

const HELP: &str = "\
cargo xtask lint            Check formatting, Clippy, rustdoc and WASM targets
cargo xtask parity          Test exported resources in native Rust sessions
cargo xtask dist [EXAMPLE]  Publish verified previews, packs and Pumpkin plugins to dist/
cargo xtask dist demo       Build only dist/demo/, including the standalone plugin
cargo xtask unifont <BDF>   Regenerate preview glyphs
cargo xtask native-fonts vanilla <client.jar> <assets> [--check]
cargo xtask native-fonts import <pack> <config.json> <output.fonts> [--check]";

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if let [task, input] = args.as_slice()
        && task == "unifont"
    {
        return unifont::prepare(Path::new(input), root());
    }
    if let [task, command, rest @ ..] = args.as_slice()
        && task == "native-fonts"
    {
        let check = rest.last().is_some_and(|a| a == "--check");
        let rest = &rest[..rest.len() - usize::from(check)];
        let (path, data) = match rest {
            [jar, assets] if command == "vanilla" => (
                root().join("crates/engine/projection/src/native-26.4.bin"),
                forma_native_fonts::vanilla(Path::new(jar), Path::new(assets))?,
            ),
            [pack, config, out] if command == "import" => {
                let import: forma_native_fonts::Import =
                    serde_json::from_slice(&std::fs::read(config)?)?;
                (
                    std::path::PathBuf::from(out),
                    import.extract(Path::new(pack))?.encode()?,
                )
            }
            _ => bail!("{HELP}"),
        };
        if check {
            ensure!(
                std::fs::read(&path)? == data,
                "outdated metrics {}",
                path.display()
            );
        } else {
            std::fs::write(&path, &data)?;
        }
        println!("{} ({} bytes)", path.display(), data.len());
        return Ok(());
    }
    env::set_current_dir(root())?;
    match args.as_slice() {
        [] => println!("{HELP}"),
        [name] if name == "--help" || name == "-h" || name == "help" => println!("{HELP}"),
        [name] if name == "lint" => lint()?,
        [name] if name == "parity" => examples::verify(examples::Task::Parity)?,
        [name] if name == "dist" => examples::verify(examples::Task::Dist(None))?,
        [name, example] if name == "dist" => {
            let example = example.to_str().context("expected a UTF-8 example name")?;
            examples::verify(examples::Task::Dist(Some(example)))?;
        }
        _ => bail!("invalid arguments\n{HELP}"),
    }
    Ok(())
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or_else(|| Path::new("."))
}

fn cargo() -> Command {
    Command::new(env!("CARGO"))
}

fn run(command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("could not start {command:?}"))?;
    ensure!(status.success(), "{command:?} failed with {status}");
    Ok(())
}

// The low-level rasterizer still has a world_panel method. Only forbid
// registration on Workbench and the obsolete surface and scrolling APIs.
fn check_world_api(path: &Path) -> Result<()> {
    for item in std::fs::read_dir(path)? {
        let item = item?;
        let path = item.path();
        let kind = item.file_type()?;
        if kind.is_dir() && item.file_name() != "target" {
            check_world_api(&path)?;
        } else if kind.is_file()
            && matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("rs" | "md" | "toml")
            )
        {
            let text = std::fs::read_to_string(&path)?;
            for name in [
                "WorldPanelOptions",
                "WorldPanelHandle",
                "FixedScene",
                "FixedPanel",
                "FixedModel",
                "PanelPose",
                "PanelMotion",
                "into_fixed_",
                "compose_fixed_",
                "world_panel_for_viewer",
                "place_world_panel",
                "ScrollScope",
                "PerViewer",
                "forma-scene",
                "forma::scene",
                "interactive_world_panel",
                "Workbench::world_panel",
                "PreviewSurface::WorldPanel",
                "fn world_panels(",
                "fn selected_panel(",
                ".billboard(",
                ".set_facing(",
                ".width_blocks(",
                ".set_width_blocks(",
                "Request::WorldHover",
                "representative_samples",
            ] {
                ensure!(
                    !text.contains(name),
                    "retired API {name} in {}",
                    path.display()
                );
            }
            if path.starts_with("crates/preview/src/workbench") {
                ensure!(
                    !text.contains("pub fn world_panel("),
                    "retired panel registration in {}",
                    path.display()
                );
            }
        }
    }
    Ok(())
}

fn lint() -> Result<()> {
    for dir in ["crates", "docs", "examples"] {
        check_world_api(Path::new(dir))?;
    }
    run(cargo().args(["fmt", "--all", "--check"]))?;
    run(cargo().args([
        "clippy",
        "--locked",
        "--workspace",
        "--all-targets",
        "--all-features",
        "--",
        "-D",
        "warnings",
    ]))?;
    let mut flags = env::var_os("RUSTDOCFLAGS").unwrap_or_default();
    flags.push(" -D warnings");
    run(cargo().env("RUSTDOCFLAGS", flags).args([
        "doc",
        "--locked",
        "--workspace",
        "--all-features",
        "--no-deps",
    ]))?;
    let wasm = |package: &str, options: &[&str]| {
        run(cargo()
            .args([
                "clippy",
                "--locked",
                "-p",
                package,
                "--target",
                "wasm32-unknown-unknown",
            ])
            .args(options)
            .args(["--", "-D", "warnings"]))
    };
    wasm("forma", &["--all-features"])?;
    wasm("forma-preview", &["--features", "wasm"])?;
    for example in examples::discover()?.packages {
        wasm(&example.name, &["--lib", "--no-default-features"])?;
    }
    Ok(())
}
