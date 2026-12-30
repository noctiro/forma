# Translate a shared score

Store the score as a number. Each connection formats that number in its own language.

## Create a catalog

Copy `crates/forma/guide/locales/` into the preview project as `guide/locales/`. The `catalog!` paths are relative to the project’s `Cargo.toml`.

The default `en-US.ftl` defines the message names and arguments. Its `score` message selects a plural form using `$points`.

```ftl
score = { $points ->
    [one] One point
   *[other] { $points } points
    }
add-point = Add point
```

`es-ES.ftl` uses the same names with Spanish translations. The two files also define the `english` and `follow` buttons. `catalog!` turns `add-point` into `strings::add_point()` and `score` into `strings::score(points)`. Hyphens become underscores. `strict;` makes a missing translation a compile error. Without it, use `strings::CATALOG.missing()` to check which translations need work.

## Register the catalog and respond to language changes

Pass messages directly to widgets so the build can discover labels and digits. `Command::SetLocale` changes only the initiating connection’s language.

```rust
use forma::prelude::*;

catalog! {
    mod strings {
        strict;
        default "en-US" => "guide/locales/en-US.ftl",
        "es-ES" => "guide/locales/es-ES.ftl",
    }
}

#[derive(Clone)]
pub enum Msg { Add, English, Follow }

fn update(points: &mut Transaction<'_, u32>, msg: Msg, _: UpdateContext) -> Effects<Msg> {
    match msg {
        Msg::Add => { points.set(points.read().saturating_add(1)); Effects::none() }
        Msg::English => Command::SetLocale(LocalePreference::Fixed("en-US".into())).into(),
        Msg::Follow => Command::SetLocale(LocalePreference::Auto).into(),
    }
}

pub fn program() -> Program<u32, Msg> {
    Program::new(|| 0, update)
        .localization(&strings::CATALOG)
        .screen("match", |points| column([
            text(strings::score(*points)).title(),
            button(strings::add_point()).on_press(Msg::Add),
            button(strings::english()).on_press(Msg::English),
            button(strings::follow()).on_press(Msg::Follow),
        ]).gap(8).width(240))
}

fn main() -> Result<(), EngineError> {
    let app = program();
    let screen = app.surface("match")?;
    let es = app.localizer(screen, &LocalePreference::Auto, "es_es").expect("catalog");
    let en = app.localizer(screen, &LocalePreference::Fixed("en-US".into()), "es_es")
        .expect("catalog");
    assert_eq!(es.tag(), "es-ES");
    assert_eq!(es.plain(strings::score(1)), "Un punto");
    assert_eq!(es.plain(strings::score(2)), "2 puntos");
    assert_eq!(en.plain(strings::score(2)), "2 points");
    assert_eq!(es.text(strings::add_point()), "Sumar punto");
    Ok(())
}
```

## Check both players

Copy the code above `fn main` into `src/audio.rs`. Keep `src/main.rs` unchanged and run `cargo run -- preview`.

1. Set player 1’s **Client language** to `es-ES`. Click **Sumar punto** twice. The label changes from **Un punto** to **2 puntos**.
2. Switch to player 2. The English client shows **2 points**.
3. Return to player 1. Choose **Inglés**, then **Follow client**. The label returns to **2 puntos**.

## Keep translations separate from identity

- Screens, HUDs and world panels use the negotiated language for each connection.
- A native form takes plain strings. Use `native_form_localized` and call `locale.text(...)` for constants or `locale.plain(...)` for formatted messages. Keep submission keys, row IDs and saved choices independent of wording. A presented form retains its opening labels until it closes.
- `LocalePreference::Auto` follows the latest client language. An unknown language falls back to the catalog default. Save and restore preferences in the plugin when they should survive a reconnect.
- Add fonts for any additional scripts before building the pack. In a right-to-left layout, use logical start and end for alignment. `.direction(LayoutDirection::Ltr)` can keep a numeric keypad in a fixed order. Canvas coordinates and input positions stay physical. For an owned `Node` tree, `inherit_direction` fills in unspecified directions on descendants, width alternatives and tooltips.

Run `cargo run -p forma-localization -- preview` from the repository root for the English and Arabic example. It includes a localized world board, native form, additional font and plural rules for zero, one, two and larger counts.
