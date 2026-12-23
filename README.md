# Forma

[![CI](https://github.com/noctiro/forma/actions/workflows/ci.yml/badge.svg)](https://github.com/noctiro/forma/actions/workflows/ci.yml) [![Rust 1.98+](https://img.shields.io/badge/Rust-1.98%2B-934d18)](rust-toolchain.toml) [![MPL 2.0](https://img.shields.io/badge/license-MPL--2.0-blue)](LICENSE)

Forma is a Rust UI library for [Pumpkin plugins](docs/plugin.md) targeting **Minecraft Java Edition 26.4**. Build screens, HUDs, [world surfaces](docs/world.md), native dialogs and forms. Combine interactive panels, items and blocks in one [spatial hierarchy](docs/world-architecture.md). Players use the standard client with a resource pack. No client mod is required.

[Getting started](docs/first-project.md) · [UI architecture](docs/architecture.md) · [Documentation](docs/README.md) · [Rust API](docs/README.md#api-reference)

## Examples

You can [run all seven examples in a browser](examples/README.md) without Minecraft or Pumpkin. The [preview workbench](docs/preview.md) supplies the backgrounds behind transparent menus.

| Preview | Example |
| --- | --- |
| [<img src="docs/screenshots/demo.png" width="460" alt="Dashboard with a world map, skill tree, market, games and drawing tools">](docs/screenshots/demo.png) | [**Demo**](examples/demo/README.md)<br>A dashboard with an interactive map, skill tree, market, pixel editor and multiplayer score controls. |
| [<img src="docs/screenshots/material.png" width="460" alt="Wayfinder navigation rail and the selected Sunrise Ridge trail">](docs/screenshots/material.png) | [**Material**](examples/material/README.md)<br>A Material 3 trail browser with a navigation rail, saved routes and light and dark themes. |
| [<img src="docs/screenshots/liquid-glass.png" width="460" alt="Translucent trail picker over a mountain scene">](docs/screenshots/liquid-glass.png) | [**Liquid Glass**](examples/liquid-glass/README.md)<br>A translucent menu with sliding tabs, interruptible switch animations and adjustable contrast. |
| [<img src="docs/screenshots/post-effects.png" width="460" alt="Frosted controls with distant hills blurred by depth of field">](docs/screenshots/post-effects.png) | [**Post effects**](examples/post-effects/README.md)<br>A scene with layered effects for frosted glass, depth of field and motion trails. |
| [<img src="docs/screenshots/quickstart.png" width="460" alt="Audio panel with a Mute music switch and Reset button">](docs/screenshots/quickstart.png) | [**Quickstart**](examples/quickstart/README.md)<br>A small audio panel that shows how a switch and a reset button update the same model. |
| [<img src="docs/screenshots/themes.png" width="460" alt="Appearance panel with a custom meter and four color swatches">](docs/screenshots/themes.png) | [**Themes**](examples/themes/README.md)<br>A custom meter and color palette that follow each player’s theme preference. |
| [<img src="docs/screenshots/localization.png" width="460" alt="Right-to-left Arabic party panel with an explorer count and language controls">](docs/screenshots/localization.png) | [**Localization**](examples/localization/README.md)<br>A shared party panel with English and Arabic layouts, right-to-left text and localized plural forms. |

## Contributing

[Changelog](CHANGELOG.md) · [Report a security issue](SECURITY.md) · [Contributor guide](CONTRIBUTING.md) · [Source map](docs/development.md) · [Workspace checks](docs/development.md#development-checks)

## License

Forma source code is licensed under the [Mozilla Public License 2.0](LICENSE). See [third-party notices](THIRD_PARTY_NOTICES.md) for fonts, data and plugin distribution requirements.
