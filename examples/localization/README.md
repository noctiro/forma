# Localization

This example shares an expedition party between two players. Each player can read the same count in a different language.

```sh
cargo run -p forma-localization -- preview
```

1. Choose `ar-EG` as the first player's client language. Try removing and inviting explorers. Arabic has distinct messages for zero, one, two and larger counts.
2. Press **English** inside the panel. The simulated client still uses Arabic. Press **Follow client** to restore Arabic.
3. Open the world board and switch to player two. Invite an explorer, then switch back. The count changes for both players. The language stays local to each login.
4. Open the settings form. Its labels follow the current language while the field key stays `public`. Close it before changing the client language.

Run `cargo xtask dist localization` for a standalone `dist/localization/index.html` and `forma.zip`. The command tests the embedded resources in a native Rust session before publishing.

## Add a language

[The example](src/lib.rs) registers [English](locales/en-US.ftl) and [Arabic](locales/ar-EG.ftl) with `catalog!`. Paths are relative to the crate's Cargo manifest. Add another resource and a font covering its characters, then rebuild the pack and the application together. The included Arabic font is a subset of DejaVu Sans under its [font license](fonts/LICENSE.txt).

```rust,ignore
use forma::prelude::*;

catalog! {
    pub mod strings {
        strict;
        default "en-US" => "locales/en-US.ftl",
        "ar-EG" => "locales/ar-EG.ftl",
    }
}
```

The default file defines the public API. A message like `party` produces `strings::party()`. A hyphen becomes an underscore. An attribute such as `title.hint` becomes `title_hint()`. Variables become positional arguments sorted by variable name. Translators can reorder them freely. For example, `welcome = Welcome, { $name }!` gives `text(strings::welcome("Alex"))`.

Use `strict;` to require every translation. Remove it to allow missing entries and inspect `strings::CATALOG.missing()` during a build. Unknown messages and incompatible argument types fail compilation. Use `CATALOG.lookup` for dynamic keys and handle the returned error.

## Formatting and rendering

Forma compiles a subset of Fluent into static Rust data. It supports literal messages, attributes, simple term and message references, variables, string and plural selects, and the functions `NUMBER`, `PERCENT`, `ORDINAL`, `DATE` and `TIME`. Pass a ratio to `PERCENT`. Dates and times use validated calendar fields. The application supplies the time zone conversion. Formatting uses compact locale profiles generated from CLDR data.

Attach `.localization(&strings::CATALOG)` to a program. Pass messages directly to widgets so pack preparation can discover alternatives and numeric glyphs. Use `locale.text` for constant labels and `locale.plain` for formatted native form labels or chat. Arbitrary player text uses native glyphs and may look different from the baked font. Interpolated text is isolated and filtered for direction controls and private-use characters.

Use logical start and end for flow layout. Canvas coordinates and pointer positions stay physical. Test mixed text, punctuation and long translations with the actual fonts. World panels always use each observer’s negotiated language and theme.

## Player settings

Minecraft tags such as `ar_eg` resolve against the registered locales. Unsupported languages use the catalog default. `Command::SetLocale(LocalePreference::Fixed(tag))` overrides the client language for the current program host and connection. `LocalePreference::Auto` follows the latest client setting. The plugin owns persistence across reconnects.

Low-level Pumpkin views can call `Forma::localizer`, set a plugin-wide default for one connection with `Forma::set_locale`, and subscribe to automatic changes with `Forma::on_locale_change`. An explicit program preference takes precedence. Keep action IDs, field keys, saved values and model data independent of translated labels.
