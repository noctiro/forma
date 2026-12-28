# Third-party notices

The [MPL 2.0](LICENSE) covers Forma source files. Keep the notices and licenses below with the corresponding third-party material when redistributing it.

## Fonts and data

| Material | Where Forma uses it | License and source |
| --- | --- | --- |
| Inter | Default text shaping and baked glyphs | [SIL OFL 1.1](crates/engine/layout/fonts/OFL.txt) · [Inter](https://github.com/rsms/inter) |
| GNU Unifont 17.0.04 | Compressed BMP bitmap for native text in the preview | [SIL OFL 1.1 and upstream source](crates/preview/fonts/OFL.txt). The exported HTML includes this notice. |
| Noto Sans CJK SC subset | Text in Demo and Design | [SIL OFL 1.1](examples/demo/fonts/OFL.txt) · [Noto CJK](https://github.com/notofonts/noto-cjk) |
| DejaVu Sans subset | Arabic text in the localization example | [DejaVu font license and credits](examples/localization/fonts/LICENSE.txt) · [DejaVu](https://dejavu-fonts.github.io/) |
| Unicode CLDR data via ICU 78.3 | Locale profiles compiled into message catalogs | [Unicode License v3](crates/engine/i18n-macros/UNICODE-LICENSE.txt) · [CLDR](https://cldr.unicode.org/) · [Maintenance notes](docs/development.md#locale-profiles) |

The [native font metrics](crates/engine/projection/src/native-26.4.bin) record advance widths measured in Minecraft Java Edition 26.4 and verified against 26.4.1. The [importer](crates/native-fonts/) reads a local game installation. Keep the client JAR and downloaded game assets out of releases. The [Demo illustrations](examples/demo/art/README.md) were generated with ImageGen.

## Redistributing builds

The pinned [Pumpkin 0.3.1 revision](https://github.com/Pumpkin-MC/Pumpkin/tree/07c5eb107981e8d8128d55bffa96ed9d1b480b6d) declares GPL-3.0 for the Pumpkin crates. Review the [GPLv3 distribution terms](https://www.gnu.org/licenses/gpl-3.0.html) for linked plugins and shared runtimes before publishing binaries. Provide the applicable license texts and corresponding source, including the exact revisions and build instructions for distributed components.

For a release, record the Forma commit, [toolchain](rust-toolchain.toml) and [lockfile](Cargo.lock). Use `cargo metadata --locked --format-version 1` to inspect the resolved packages and their license declarations. Check the actual dependency licenses and notices for each distributed target and feature set.
