# Changelog

## Unreleased

- Target Minecraft Java 26.4.1 (protocol 779) with Pumpkin 0.3.1. Rebuild native plugins and any shared host for [plugin API 17](docs/plugin.md#build-requirements).
- Verify the same native font advances from either Java 26.4 or 26.4.1. Existing font measurements and resource pack format 104.0 remain compatible.
- Return `Error::Expired` when a plugin tries to install Forma or start a shared host with a context retained after unload.
- Keep local build paths out of the macOS install names of packaged plugins and shared hosts.
- Preserve the exact final point of animated paths, even when the starting coordinates are much larger. Reuse each GLB node's transform across its mesh primitives.
- Advance stepped animations at the scheduled instant and finish transitions on time. Custom drawings can use [`Motion::sample`](crates/forma/guide/motion.md) to share the same timing.

## 1.0.0

Initial release of Forma, a Rust UI library for Pumpkin plugins targeting Minecraft Java Edition 26.4. Players can use the standard client with a resource pack.

### Added

- Build screens, HUDs, world panels, native dialogs and forms with a declarative Rust API.
- Share a model across multiple views or keep state and language preferences separate for each player.
- Preview interfaces in a browser without running Minecraft or Pumpkin. Inspect layout, hit regions and keyboard focus, or export a standalone HTML preview powered by WebAssembly.
- Generate and verify resource packs, then package plugins with an embedded or shared Forma runtime.
- Explore the [examples](examples/README.md), from a single audio setting in Quickstart to a multiplayer scoreboard in the [Demo](examples/demo/README.md).
