# Forma documentation

[Project overview](../README.md) · [Examples](../examples/README.md) · [Control index](../crates/forma/README.md#find-a-control) · [Rust API](#api-reference)

## Start here

| Goal | Guide |
| --- | --- |
| Understand the UI architecture | [Follow one click from a score editor to a HUD and world board](architecture.md) |
| Design a multiplayer world | [Ownership, sharing, animation and input](world-architecture.md) |
| Run a first screen | [Quickstart](../examples/quickstart/README.md) |
| Test a UI in the browser | [Create a preview project](first-project.md) |
| Run a UI in Minecraft | [Install the Demo](../examples/demo/README.md#install-on-pumpkin) or [add a UI to your plugin](plugin.md) |

## Build and test a view

| Task | Rust examples |
| --- | --- |
| Define the UI | [Model and messages](../crates/forma/guide/model.md) · [Surfaces and supported input](../crates/forma/guide/surfaces.md) |
| Share data across players | [Shared count and personal checkboxes](../crates/forma/guide/players.md) · [Translated scores](../crates/forma/guide/localization.md) |
| Place a world | [Host support and integration checks](world.md) |
| Compose controls | [Child messages](../crates/forma/guide/components.md) · [Stable keys and bindings](../crates/forma/guide/resolution.md) · [Layout and themes](../crates/forma/guide/layout.md) |
| Handle input | [Pointer, keyboard and commands](../crates/forma/guide/interaction.md) · [Menus and modals](../crates/forma/guide/overlays.md) · [Native dialogs and forms](../crates/forma/guide/native.md) |
| Browse a large roster | [Scrolling, virtual rows and selection](../crates/forma/guide/scrolling.md) |
| Draw and animate | [Text, game assets and custom drawing](../crates/forma/guide/drawing.md) · [Motion](../crates/forma/guide/motion.md) · [Resource preparation](../crates/forma/guide/resources.md) |
| Verify behavior | [Automated preview tests](../crates/forma/guide/testing.md) · [Live inspector](preview.md#inspect-a-frame) |

## Preview and deploy

- [Run a preview](preview.md) · [Validate the pack](preview.md#validate-and-build-a-resource-pack) · [Export offline HTML](preview.md#offline-html)
- [Mount a program](plugin.md#mount-a-program) · [Manage player sessions](player-sessions.md) · [Build a plugin](plugin.md#build-and-install-a-bundle) · [Deliver the pack](plugin.md#deliver-the-resource-pack)
- [Preview troubleshooting](preview.md#troubleshooting) · [Plugin troubleshooting](plugin.md#troubleshooting)

## API reference

Run from the repository root and open `target/doc/forma/index.html`.

```sh
cargo doc --locked --workspace --all-features --no-deps
```

| Look up | Rustdoc module |
| --- | --- |
| Worked examples | `forma::guide` |
| Imports and controls | `forma::prelude`, `forma::widgets` |
| Programs, state and commands | `forma::runtime` |
| Drawing primitives | `forma::drawing` |
| Preview, CLI and plugin APIs | `forma_preview`, `forma_tools`, `forma_pumpkin` |

## Internals and contributing

- [Contributor guide](../CONTRIBUTING.md) · [Commit messages](../CONTRIBUTING.md#commit-messages) · [Workspace checks](development.md#development-checks) · [Documentation tests](development.md#write-and-test-api-documentation)
- [Source map](development.md) · [Frame lifecycle and caching](internals.md) · [Layout and rendering](rendering.md) · [Preview protocol](preview-sessions.md)
