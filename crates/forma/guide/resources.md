# Prepare view resources

The resource pack must cover what players can see after they interact with a view. Register fixed artwork once and supply sample models for content that appears later.

## Precompute a decorative layer

Use a static layer for a fixed-size background, frame or other decoration that appears in many views. The pack builder runs its factory with the program theme and stores the local drawing commands. Each use is one layout leaf. Regular controls can still sit above it.

```rust
use forma::prelude::*;

const PLATE: StaticLayerRef = StaticLayerRef::new("example:plate", 200, 60);

fn plate() -> Visual<'static> {
    canvas(|p| {
        p.fill(Rect::new(0, 0, 200, 60), 0x173044);
        p.fill(Rect::new(0, 0, 4, 60), 0x66e3bf);
    })
    .size(200, 60)
}

fn menu(muted: Read<'_, bool>) -> View<'_, bool> {
    stack([
        static_layer(PLATE),
        switch("Mute music", *muted, |value| value),
    ])
    .size(200, 60)
}

let app = Program::new(|| false, |muted, value, _| { muted.set(value); })
    .static_layer(&PLATE, plate)
    .screen("audio", menu);
assert!(app.validate().is_ok());
assert_eq!(app.static_layers().len(), 1);
```

Use this same program with `Workbench::program` for resource discovery. A manual workbench has a matching `static_layer` registration method. At the drawing level use `Node::static_layer` or `painter.static_layer(x, y, PLATE)`.

- **Size.** Use a unique `namespace:name` key and dimensions of 1 to 4,096 logical pixels. A smaller allocation clips the artwork. A larger one preserves its size.
- **Content.** The host resolves the decoration with `Capabilities::STATIC_LAYER`. Place labels, controls, focus, interactive scrolling and animations on live views. Static layers cannot nest. A fixed `scroll_offset` can shift clipped content.
- **Resources.** Add samples for placements that appear only after input so the pack includes their glyphs.

## Prepare resources for changing content

The default theme uses Inter at 15 logical pixels with a 20-pixel line height. Use `.title()` or `.text_style(TextStyle::Caption)` for semantic sizing. Set the base with `Theme::with_typography`, replace the family with `Theme::with_font`, or override one role with `Theme::with_text_style`. A local `.font(...)` keeps the inherited size and weight.

Register additional scripts with `Workbench::font` before building. Select a specific family with `Font::baked_family`. For a raw drawing, use `Engine::new(&fonts)` while building and `Engine::new(index.text())` at runtime. The runtime only needs the prepared catalog and glyphs.

The pack builder visits the initial model and each `Program::sample`. Use `Font::baked_charset("0123456789")` for changing digits and `Font::Native` or `Font::Uniform` for arbitrary player text.

## Include states the first frame cannot show

The initial model shows only **Delete**. `.sample(true)` includes the open prompt in the pack while keeping it closed on startup.

```rust
use forma::prelude::*;

fn view(open: Read<'_, bool>) -> View<'_, bool> {
    let mut layers = vec![button("Delete").on_press(true)];
    if *open {
        layers.push(modal(card(column([
            text("Delete this entry?"),
            button("Cancel").on_press(false),
            button("Confirm").on_press(false),
        ]))));
    }
    stack(layers)
}

let app = Program::new(|| false, |open, next, _| { open.set(next); })
    .screen("entries", view).sample(true);
assert_eq!(app.samples(), &[true]);
assert!(!*app.store().model());
let prompt = app.surface("entries")?.resolve(&true, app.appearance(), &Session::default())?;
assert_eq!(prompt.tree().children.len(), 2);
# Ok::<(), EngineError>(())
```

| What is missing? | Supply it through | Then check |
| --- | --- | --- |
| A menu, modal, success label or conditional drawing | `Program::sample(model)` | Open that state in the preview after rebuilding. |
| A special row outside the initial window | `Program::sample_viewport` with a surface ID and full list path | Scroll to the row and run `check --full`. |
| A bitmap | `Workbench::image` using the same `ImageRef` as the view | Match the logical dimensions. Use `PixelRegistration::new(image).dense()` for 3× source bitmaps. |
| A translated font or additional script | `Workbench::font` with the font bytes and `Program::localization` with the catalog | Switch locales and inspect wrapping in the narrowest layout. |
| Custom graphics compiled outside program views | `Workbench::configure_atlas` to set up the atlas or `precompile` to compile extra states | Use the same registrations for preview, export and the plugin. |

Run `cargo run -- check` in the package directory. `check --full` visits every window of each registered scrollable document. Both commands depend on the model states you supply.
