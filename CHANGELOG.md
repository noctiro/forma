# Changelog

## 1.0.0 (Unreleased)

Forma's first release targets Minecraft Java Edition 26.4.1 (protocol 779) and Pumpkin 0.3.1 ([plugin API 17](docs/plugin.md#build-requirements)). Players use the standard client with a resource pack.

### UI and state

- Build screens, HUDs, world panels, native dialogs and forms with a declarative Rust API.
- Share a model across views or keep state and language preferences separate for each player.
- Define updates with `Program::new` and `Transaction`. Derive [`Observable`](crates/forma/guide/model.md#choose-the-update-granularity) to track which fields each view reads and skip unrelated updates.
- Use `State::set` to publish only changed values or `State::replace` to force a refresh.
- Animate paths, transitions and 3D scenes. Custom drawings can share the animation clock through [`Motion::sample`](crates/forma/guide/motion.md).

### Preview and packaging

- Preview interfaces in a browser without running Minecraft or Pumpkin. Inspect layout, hit regions and keyboard focus, or export a standalone HTML preview powered by WebAssembly.
- Generate reproducible resource packs in format 104.0 and verify native font measurements against Java Edition 26.4 or 26.4.1.
- Package plugins with an embedded runtime or build them together with a shared host. Bundle verification checks the runtime, plugin role, resource index and archive.
- Explore the [examples](examples/README.md), from a single audio setting in Quickstart to a multiplayer scoreboard in the [Demo](examples/demo/README.md).
