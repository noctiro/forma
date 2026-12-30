# Plugin setup and deployment

[Documentation](README.md) · [Install the Demo](../examples/demo/README.md#install-on-pumpkin) · [Preview without a server](preview.md)

Add the [Audio panel](../examples/quickstart/src/audio.rs) to an existing Pumpkin plugin and deploy it with its resource pack.

1. Check the [build requirements](#build-requirements) and [register your program](#integrate-forma-into-a-plugin).
2. [Mount a screen](#mount-a-program) for one player.
3. [Build and install the bundle](#build-and-install-a-bundle), then [deliver the pack](#deliver-the-resource-pack) to players.

If the plugin loads but the UI is missing, start with [troubleshooting](#troubleshooting).

## Build requirements

- Use **Minecraft Java 26.4.1** (protocol 779) with the [pinned Pumpkin 0.3.1 build](../Cargo.toml). Older clients need a compatible protocol translator.
- Rebuild the native plugins and any shared host together for Pumpkin plugin API 17. The observable runtime changes the shared Rust types even when the ZIP and glyph index stay byte-for-byte identical. Use `package` to refresh the libraries. A pack-only build rejects an existing library with an incompatible runtime marker.
- Use the [same Rust toolchain](../rust-toolchain.toml), operating system and architecture for Pumpkin and its native plugins.
- The following steps assume sibling directories named `forma/` and `my-plugin/`. Run the commands from `my-plugin/`.

## Integrate Forma into a plugin

### 1. Add the crates

Merge these entries into `my-plugin/Cargo.toml`. Keep the existing Pumpkin dependencies, entry point and metadata. The `build` feature selects the preview CLI. The `plugin` feature selects the server library.

```toml
[lib]
crate-type = ["rlib", "cdylib"]

[dependencies]
forma = { path = "../forma/crates/forma" }
forma-pumpkin = { path = "../forma/crates/pumpkin", optional = true }
forma-tools = { path = "../forma/crates/tools", optional = true }

[features]
default = ["build"]
build = ["dep:forma-tools"]
plugin = ["dep:forma-pumpkin"]

[[bin]]
name = "my-plugin"
required-features = ["build"]
```

Keep UI code available in both builds. Put the Pumpkin entry point and the call to `forma_pumpkin::packaged!()` in a module gated by `#[cfg(feature = "plugin")]`. Make your server-only dependencies optional and add them to `plugin` as in the [demo manifest](../examples/demo/Cargo.toml). This keeps Pumpkin out of the default preview build. The plugin needs no build script or compiler flags.

### 2. Register one program for preview and packaging

Copy [`audio.rs`](../examples/quickstart/src/audio.rs) into the plugin's `src/` directory and declare `pub mod audio;` in `src/lib.rs`. The module contains the model, messages, update function and view. It can build without a server.

Create `src/main.rs` for the CLI. The plugin library stays in `src/lib.rs`. Rust exposes the package `my-plugin` as `my_plugin`.

```rust
use forma_tools::{Plugin, Project, Workbench};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bench = Workbench::program("Audio panel", my_plugin::audio::program())?;
    Project::workbench(bench)
        .plugin(
            Plugin::new(env!("CARGO_MANIFEST_PATH"), env!("CARGO_PKG_NAME"))
                .no_default_features(true)
                .features(["plugin"]),
        )
        .run_cli()
}
```

Run `cargo run -- check` from the plugin directory. The pack builder includes Inter by default. If you add fonts, sprites, custom layouts or samples, use [the same configuration](../crates/forma/guide/resources.md#prepare-resources-for-changing-content) for the preview, pack builder and server.

### 3. Install Forma during plugin load

In the async load hook, pass `context: &Arc<Context>` to `Forma::install`. This fragment propagates `forma_pumpkin::Error`. If the hook returns `Result<(), String>`, convert the error as in the demo.

```rust
use forma_pumpkin::prelude::*;

let package = forma_pumpkin::packaged!()?
    .with_env_url()?
    .local_pack(LocalPack::OnRequest);
let ui = Forma::install(context, package).await?;
```

Keep the returned `Forma` in plugin state. The [demo lifecycle](../examples/demo/src/plugin/mod.rs) shows how to release player data and shut down safely.

| When | What to do |
| --- | --- |
| Plugin loads | Install Forma once. Create hosts for shared data. Register a single `ui.on_leave(...)` callback for connection cleanup. |
| A player opens a screen | Find or create that player's host, then mount the requested surface. A pending screen waits for the pack. |
| A player confirms a local pack | Handle [local confirmation](#local-confirmation) before mounting the requested view. |
| A player disconnects | Drop their saved host and close any world panels that should disappear with them. |
| Plugin unloads | Call `ui.shutdown()?` before releasing plugin state. |

## Mount a program

A [`ProgramHost`](../crates/pumpkin/src/program/mod.rs) owns one model. Each `ui.program(...)` call starts a fresh model. Create one host per connection for personal settings.

```rust
let settings = ui.program(crate::audio::program())?;
```

In the open handler, reuse the saved `settings`. The screen name must match the name passed to `Program::screen`.

```rust
ui.open_page(player, settings.page("audio")?)?;
```

| Registered surface | Mount call | Handle |
| --- | --- | --- |
| Screen, native dialog or native form | `ui.open_page(player, host.page(id)?)?` | `PageHandle` |
| HUD | `ui.show_hud(player, host.hud(id)?)?` | `HudHandle` |
| World | `ui.place_world(host.world(id, world)?.position(center))?` | `WorldHandle` |

Keep the placement handle for the entire world. Physical canvas and display IDs can change during rendering. Application messages from embedded controls and spatial objects use the placement's mount identity. Use the panel namespace to address one control. A plugin sharing a host must release its own captures and placements on shutdown. Build and deploy the host and business plugins together, since matching release identifiers alone cannot verify the Rust layout.

For a scoreboard, create one host for the match and share it across players. See [player sessions](player-sessions.md) for player preferences, world panels, page handles and timers.

## Build and install a bundle

From the plugin directory, run `cargo run -- check --full` to validate the registered views. The check reports the largest drawing in bytes and the maximum sampling step across views. `Workbench::validate`, `Workbench::validate_with` and `Project::validate` return these values as `(usize, u8)`. A step of 1 means full resolution.

Then choose one packaging command. Both commands build the native libraries and the matching resource pack.

| Deployment | Command | Default directory | Libraries to install |
| --- | --- | --- | --- |
| One plugin with its own runtime | `cargo run -- package` | `dist/audio-panel/` | Plugin library |
| Separate runtime host | `cargo run -- package --shared` | `dist/audio-panel/shared/` | Forma host and all participating plugins |

The table uses the “Audio panel” project above. For the Demo, `cargo xtask dist demo` builds the standalone plugin and ZIP in `dist/demo/`. A shared build uses `dist/demo/shared/`. Each directory is relative to the Cargo workspace root. See [output locations](preview.md#output-locations) to select a different destination.

1. Build one bundle. For multiple plugins, [register them together](internals.md#share-one-runtime-across-plugins) so they share an index and ZIP hash.
2. Stop Pumpkin. Copy the libraries from that bundle into `plugins/`. Use `.so` on Linux, `.dylib` on macOS and `.dll` on Windows.
3. Configure [pack delivery](#deliver-the-resource-pack) with the same bundle's `forma.zip`. Start Pumpkin.

If you rename or remove a plugin, move its old Forma library out of the destination or choose a clean directory. Packaging reports unexpected Forma libraries and leaves them in place.

`package` embeds the index and hash in the standalone plugin or shared host. Each shared plugin embeds the hash. For file-based development, run `cargo run -- pack --with-index dist/local`. Then `Package::from_dir("dist/local")` checks `forma.zip` against `forma.zip.sha1` and its embedded index digest against `asset-lock.json`. Keep all three files together. Use `Package::new` for a separately supplied index and trusted archive hash.

## Deliver the resource pack

### Local confirmation

Leave `FORMA_PACK_URL` unset. Copy `forma.zip` into the client's `resourcepacks/` folder and enable it in Minecraft. The server cannot detect locally enabled packs. Choose the policy with `Package::local_pack`.

| Local policy | Behavior |
| --- | --- |
| `LocalPack::Explicit` (default) | Wait for `ui.confirm_local(player)?`. |
| `LocalPack::Command("/myplugin ready".into())` | Also send a clickable reminder. The plugin registers the command and calls `confirm_local` in its handler. |
| `LocalPack::OnRequest` | Trust the enabled ZIP on the first call to `open_page`, `show_hud` or `prepare`. The Demo uses this policy. |

Confirmation is shared by plugins using the same runtime and lasts for the current login. Pending screens resume when eligible. Walking past a world panel alone never opts a local player in. For a panel-only plugin, call `prepare` from a player action and check the returned readiness before creating a personal panel.

### Automatic download

Set `FORMA_PACK_URL` before starting Pumpkin to a direct HTTP or HTTPS URL for the exact `forma.zip`. Load the setting with `Package::with_env_url()` on the plugin package. Calls to `ui.open_page`, `ui.show_hud`, and `ui.prepare` can prompt the player to accept the pack. Approaching a visible world panel can also trigger the prompt.

A configured URL takes precedence over all local policies. The player has a 60-second download window. The runtime uses the Minecraft client language for pack reminders, declines, failures and timeouts. After a decline, failure, or timeout, a new menu command can retry. All participants in a shared bundle must use the same pack hash and delivery configuration.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| `missing packaged resources` | Build and deploy the output of `package`, or load an exported pack with `Package::from_dir` during development. |
| The player sees no screen | Verify pack delivery first. For a local pack, check that the ZIP is enabled and the selected policy marks the connection ready. For a remote pack, check the URL and SHA-1. |
| A new screen loses its settings | Reuse the player's `ProgramHost`. Each call to `ui.program(...)` creates a fresh model. |
| A world panel is visible but cannot be clicked | Check facing, reach, obstructions and operator permissions. Only a fixed panel accepts input. |
| A shared plugin cannot attach | Install the host and every participating library from one shared bundle and give them the same pack delivery configuration. |
| Pumpkin reports `CommandsResident` on unload | Pumpkin 0.3.1 disables the commands but keeps their native library in memory. Stop the server before replacing the library and restart it to load the new build. |
