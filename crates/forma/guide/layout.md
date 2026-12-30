# Layout and appearance

Choose the parent layout first. `row` runs horizontally and `column` vertically. `justify` positions children along the main axis. `align` works across it. `stack` overlays children in one rectangle. Use `.at(x, y)` for a fixed offset within the parent.

| Change | Example |
| --- | --- |
| Space between children | `column(items).gap(8)` |
| Space inside or outside a container | `card(body).padding(16).margin(8)` |
| Center children on both axes | `stack([body]).align(Align::Center).justify(Align::Center)` |
| Give a child the remaining width | `body.width(Size::Fr(1))` |
| Supply a wider alternative | `compact.at_width(300, wide)` |
| Change the theme for one subtree | `card(body).theme(Theme::light())` |

## Allocate space from the outside in

| Need | Use | Watch for |
| --- | --- | --- |
| A known button or icon size | `Size::Px(40)` or `40` | Lengths are logical pixels. A fixed child can run out of room. |
| Part of the available length | `Size::Percent(50)` or `Size::BasisPoints(5000)` | Give the parent a bounded size on that axis. |
| A share of leftover space | `Size::Fr(1)` or `.grow(1)` on a flexible child | Two `Fr` tracks of weights 1 and 2 split the remainder one third to two thirds. |
| A natural label size | `Size::Auto`, `MinContent`, `MaxContent` or `Fit(limit)` | Wrapping and the chosen font affect the measured height. |
| Spacing within a panel | `padding`, `gap`, `spacer()` | `panel` has no implicit padding. `card` starts with theme spacing. `margin` reserves space outside. |

The grid below leaves `320 − 80 − 8 = 232` logical pixels for its flexible column. Cells fill each row from the first column onward. `table` adds table semantics to the same layout.

```rust
use forma::prelude::*;

let tracks = [Size::Px(80), Size::Fr(1)];
let summary = grid(tracks, [text("Mode"), text("Team"), text("Map"), text("Harbor")])
    .width(320).gap(8);
let scores = table(tracks, [text("North"), text("12"), text("South"), text("8")])
    .width(320).gap(8);
let header = row([text("Round 1"), spacer(), button("Close").on_press("close")]);
let page = panel(column([header, divider(), summary, scores]).gap(10)).padding(12);
let tree = page.resolve(&Theme::light())?;
assert_eq!(tree.tree().children.len(), 1);
# Ok::<(), EngineError>(())
```

## Adapt to the width the parent assigns

`flow` wraps items onto more lines. `at_width` switches layouts. Below 360 pixels the filters sit above the results. From 360 pixels, `split_pane` gives the filters 35% of the width.

```rust
use forma::prelude::*;

fn filters() -> View<'static, &'static str> {
    flow([button("All").on_press("all"), button("Online").on_press("online")]).gap(4)
}
fn results() -> View<'static, &'static str> {
    text("Players").key("results")
}
let compact = column([filters(), results()]);
let wide = split_pane(filters(), results(), 35);
let resolved = compact.key("roster").at_width(360, wide).resolve(&Theme::dark())?;
assert_eq!(resolved.tree().resolve(359).role, Role::Generic);
assert_eq!(resolved.tree().resolve(360).role, Role::SplitPane);
# Ok::<(), EngineError>(())
```

The threshold uses the allocated width of `roster`, which can be smaller than the screen. The largest matching threshold wins. Keep the key, placement and width on the outer declaration. Keep important child paths stable across both branches so focus can follow them. Forma checks both branches against the surface capabilities.

If a control is cut off, inspect the parent’s content box after padding, then the child's bounds and clip. The default overflow clips content. A scrollable child needs a bounded viewport. A canvas needs an explicit size because drawing commands do not contribute to measurement.

## Follow the measured box of a sibling

`Position::Cover { target }` uses the qualified key of a direct sibling with `Flow` or `Relative` positioning. It copies the measured rectangle after relative offsets. The cover consumes no flow space, adds no scroll extent and scrolls together with the sibling. Missing targets, self references, indirect descendants and other positioning modes cause a layout error. A decorative cover should pass pointer input through to its siblings.

## Style a component

Choose `Theme::dark()` or `Theme::light()` for the program. Use `.primary()` for emphasis, `.tone(...)` for intent and `.selected(...)` for selection. Small, medium and large buttons have minimum heights of 24, 30 and 36 logical pixels. An explicit height takes priority.

`Metrics::control_padding` supplies the shared content insets. Override a component's padding and size class independently. `TabsStyle` and `SegmentedControlStyle` each configure the track, indicator, item paint, gap and insets. `RadioGroupStyle` and `MenuItemStyle` use the same `ChoiceItemStyle` fields. The selected part merges over the common item paint. Each style is resolved at its own component, so changing buttons leaves a menu's geometry and selection unchanged.

The button below uses accent colors at rest. Focus adds a border, hover changes the colors and a press lowers opacity. Each patch changes only the specified properties.

```rust
use forma::prelude::*;

let theme = Theme::dark()
    .with_color(Color::Accent, 0x83edcc)
    .with_style(ButtonStyle::default().radius(6));
let border = theme.rgba(Color::Focus, 255);
let save = button("Save").customize::<ButtonStyle>(move |style| {
    style.merge(&ButtonStyle::default()
        .variant(ButtonVariant::Filled)
        .size(ControlSize::Large)
        .base(PaintPatch::default().background(Color::Accent)
            .foreground(Color::OnAccent))
        .focused(PaintPatch::default().border(2, border))
        .hovered(PaintPatch::default().background(Color::Success)
            .foreground(Color::OnSuccess))
        .pressed(PaintPatch::default().opacity(210)));
}).on_press("save");

let page = card(column([
    text("Audio").text_style(TextStyle::Heading),
    text("Save to apply your changes").foreground(Color::Muted),
    save,
])).theme_with(|t| t.with_color(Color::Muted, 0xb8cdda));
let frame = page.resolve(&theme)?;
# Ok::<(), EngineError>(())
```

- `.customize::<T>(|style| ...)` applies edits in call order to this component. Children and width alternatives have their own scope. Resolution returns `EngineError::UnusedStyle` with the component path when the component never reads that type. A custom component opts in by calling `ctx.style::<T>()`.
- `.theme_with(|t| ...)` derives a subtree theme. `.theme(theme)` replaces it. Siblings keep their own settings. High contrast and reduced motion follow the player across both boundaries.
- `.background(...)` accepts a color role, RGB value or drawing background. `.foreground(...)` overrides inherited text. A span with its own color keeps it during interaction. `.style_with(|theme, style| ...)` edits the resolved layout or paint.
- `ThemeLayer` holds serializable settings. Apply it with `theme.with_layer(&layer)`. Colors and typography merge by role. A supplied section such as `metrics` or `feedback` replaces that section. Use `Some(Feedback::default())` to remove a click sound. Set a single control's sound with `.sound(cue)`.
- `forma::theme` contains the complete set of component styles. A switch has independent `track`, `thumb` and `label` parts. Use `LabelStyle` for caption colors and `PartStyle` for the base paint and optional focused, hovered and pressed patches. Patches apply in that order, with later values winning per property. To preserve a textured surface, put its image in the base patch and change its tint or opacity on interaction.
- `TextStyle` selects a title, heading, body, label or caption. Customize a role with `with_text_style`. Native Minecraft text keeps its client metrics. Packaged fonts support distinct sizes and line heights.

## Start from a design system

A [design](crate::guide::components#let-a-design-choose-the-interaction) supplies controls, a theme and pack resources. Use `Program::design` for one system and `Program::views` for a runtime choice. Declare the surfaces once. Presets with the same `Design` type share their component implementations. Keep `Views::register` focused on view builders. Register samples, native forms and application settings on the outer program. The builder validates that each design declares the same routes in the same order.

```rust
use forma::{prelude::*, design::{liquid_glass, material}};

struct Settings;
impl Views<bool, bool> for Settings {
    fn register<D: Design>(&self, app: Program<bool, bool>, ui: Ui<D>) -> Program<bool, bool> {
        app.screen("settings", move |on| ui.switch("Music", *on, |next| next))
    }
}

let brand = material::light().theme_with(|theme| theme.with_color(Color::Accent, 0x3341ab));
let app = Program::new(|| false, |on, value, _| { on.set(value); })
    .views(Settings, brand)
    .preset("night", material::dark())
    .preset("glass", liquid_glass::system()?)
    .build()?
    .theme_for_viewer(|_, viewer| {
        if viewer.player == PlayerId(2) {
            ThemePreferences::preset("glass")
        } else {
            ThemePreferences::default()
        }
    });
# Ok::<(), EngineError>(())
```

Keep shared colors, type, spacing and motion in `Theme`. Add a typed extension with `with_style` or compute a state-dependent value with `with_style_fn`. Both replace a registration. Use `edit_style` to change a field while preserving an inherited factory and its high-contrast behavior. Use `.theme_with(...)` for a subtree and `.customize::<T>(...)` for a single component. These edits preserve the selected design.

The workbench registers assets for all installed systems when building the pack. The [Design example](../../../examples/design/README.md#liquid-glass) supplies its own world effect. Standalone drawings outside a program can call `liquid_glass::register(&mut atlas)?` directly.

## Adjust a switch without resizing its label

`.width(...)` sizes the whole row. `SwitchStyle::track_size(width, height)` sizes just the track. Music inherits the theme’s track size. Voice overrides it and places its caption first.

The thumb keeps the `OnAccent` color while the track changes from neutral to `Accent`. It follows the reading direction. A second activation reverses travel from the current position. Use `SwitchStyle::track` and `SwitchStyle::thumb` for custom paint.

Built-in hover, focus and press feedback mixes a color into the current solid fill on each frame. Use `PaintPatch::default().mix_background(Color::Text, 10)` to add 10% of the text color while preserving an ongoing transition. Use `.background(...)` for a fixed replacement. Both set the same `BackgroundPatch` field, so the last call wins. Mixing leaves images, gradients and opacity unchanged.

```rust
use forma::prelude::*;

let theme = Theme::dark().with_style(SwitchStyle::default().track_size(40, 20));
let music = switch("Music", true, |on| ("music", on));
let voice = switch("Voice", false, |on| ("voice", on))
    .customize::<SwitchStyle>(|style| {
        style.track_size = Some([32, 16]);
        style.label_first = true;
    });
let controls = column([music, voice]).gap(8).resolve(&theme)?;
let rows = &controls.tree().children;
let music_track = &rows[0].children[0].style;
let voice_track = &rows[1].children[1].style;
assert_eq!((music_track.width, music_track.height), (Size::Px(40), Size::Px(20)));
assert_eq!((voice_track.width, voice_track.height), (Size::Px(32), Size::Px(16)));
# Ok::<(), EngineError>(())
```

The default track measures 30 × 16 logical pixels. Height is at least 5 and width is at least the height. The default thumb travels the track width minus its height. A custom thumb travels the remaining inner width after the two insets and its own width. `thumb_outset` adds space for artwork such as a shadow around the thumb and leaves the travel distance unchanged.

## Add a third-party style

A style is a Rust value identified by its type. Register a fixed value with `with_style` or derive it from the theme and model state with `with_style_fn`. The nearest registration for that type wins. Give each independent component its own style type. Keep factories pure and avoid requesting the same style recursively.

```rust
use forma::prelude::*;

#[derive(Clone, Default)]
struct MeterStyle {
    fill: Option<Color>,
}

fn meter() -> View<'static, ()> {
    View::compose(|ctx| {
        let style = ctx.style::<MeterStyle>();
        let color = ctx.theme.color(style.fill.unwrap_or(Color::Accent));
        Ok(ctx.node().size(96, 6).rounded(3).bg_rgb(color))
    })
}

let theme = Theme::light().with_style_fn::<MeterStyle>(|cx| MeterStyle {
    fill: cx.control.selected.then_some(Color::Success),
});
let frame = meter().selected(true).resolve(&theme)?;
# Ok::<(), EngineError>(())
```

A custom component can call `part.apply(ctx, node)` on a painted part and use `part.label_context(ctx, fallback_rgb).child(0, label)?` for its content. These parts share the control's qualified key. Transient input can then update paint without rebuilding the view, changing geometry or dispatching a message.

Labels default to `TextStyle::Label`. For a smaller quantity or hint, call `.with_default_text_style(TextStyle::Caption)` on the label context before creating its child. Explicit roles, typography and font choices from the caller still take precedence. Use `ctx.typography()` to read the resulting metrics.

## Choose a theme per player

Store preferences in the model, register presets with `theme_preset` and select one with `theme_for_viewer`. A model update can change the theme on an open surface. Stable keys preserve focus and scrolling. World panels use the same theme selection as screens. Native forms keep Minecraft's appearance.

```rust
use forma::prelude::*;
use std::collections::BTreeSet;

let program = Program::<BTreeSet<PlayerId>, ()>::new(BTreeSet::new, |_, (), _| {})
    .theme(Theme::dark())
    .theme_preset("day", Theme::light())
    .theme_for_viewer(|day, viewer| {
        if day.contains(&viewer.player) {
            ThemePreferences::preset("day")
        } else {
            ThemePreferences::default()
        }
    })
    .screen("settings", |_| button("Save").on_press(()));
program.validate()?;
let alex = Viewer { player: PlayerId(1), connection: ConnectionId(10) };
let day = BTreeSet::from([alex.player]);
let screen = program.surface("settings")?;
assert!(program.uses_viewer_theme(screen));
let prefs = program.preferences(screen, &day, Some(alex));
let chosen = program.try_resolve_theme(&prefs)?;
assert_eq!(chosen.color(Color::Text), Theme::light().color(Color::Text));

// A player may have saved a preset that the program no longer registers.
let missing = ThemePreferences::preset("old-preset");
assert!(program.try_resolve_theme(&missing).is_err());
let fallback = program.resolve_theme(&missing);
assert_eq!(fallback.color(Color::Text), Theme::dark().color(Color::Text));
# Ok::<(), EngineError>(())
```

Use `program.theme_presets()` to populate a preset picker in registration order. In the `theme_for_viewer` callback, set `prefs.accessibility.high_contrast` to request the contrast palette or `prefs.accessibility.reduced_motion` to suppress motion. Both preferences apply across the player’s entire view, including subtrees that replace the theme.

A `modal(body)` gets a full-screen shade from `ModalStyle`. The default `Scrim` uses `Color::Scrim` with opacity 112/255, or 155/255 in high contrast. Use `theme.with_style(ModalStyle { scrim: None })` to keep modal input isolation without a shade.

Blank or duplicate preset IDs fail validation. Live hosts fall back to the default when a saved ID is missing and retain the player’s other preferences. Register fonts and images for all presets, including resources used only during interaction. Use program samples for additional model states and viewport positions. Static layers are compiled once with the program default.

Run `cargo run -p forma-design -- preview` for a two-player example with an image used only on hover. Replace `preview` with `check --full` to validate its resources.
