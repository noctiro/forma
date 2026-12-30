# Components and state

Pass each control its current value and decide how to handle the next one in `update`.

| Control | What you pass in | What it sends |
| --- | --- | --- |
| `ui.button`, `ui.icon_button` | A message such as `Msg::Save` | A copy of the message on each activation |
| `switch`, `checkbox`, `toggle_button` | Current `bool` and a message constructor | The next `bool` |
| `slider`, `stepper` | Inclusive range, current `u32` and a message constructor | A value within the range |
| `picker` | Keyed text labels, selected key and a message constructor | The chosen key in any presentation |
| `tabs`, `radio_group`, `segmented_control`, `choice_list` | Keyed labels, selected key and a message constructor | The chosen key |
| `accordion` | Header, expanded flag, body and a message constructor | The next expanded flag |

A slider defaults to 128 logical pixels. Set `.width(180)`, `.width(Size::Percent(75))` or `.width(Size::Fr(1))` to resize the track and its hit region together. An optional `SliderStyle::thumb` travels inside the content box. Grabbing its edge preserves the distance to its center as the model updates. A track with no remaining travel ignores pointer adjustments. A fixed world panel accepts clicks. A screen also accepts drags and directional keys. Use a stepper in a native dialog.

Set `.enabled(false)` to disable a subtree or `.loading(true)` to mark it busy. `.selected(true)` marks a selected control. `.visible(false)` hides content while retaining its layout. Omit the view from the child iterator to reclaim its space.

## Wire controls to an update

A checkbox proposes the next `bool`. The model stores it. On the next frame, the view reads that value and enables or disables the team size stepper.

```rust
use forma::prelude::*;

#[derive(Clone, Observable)]
struct Rules { teams: bool, size: u32, ranked: bool }

#[derive(Clone)]
enum Msg { Teams(bool), Size(u32), Ranked(bool) }

fn update(rules: &mut Transaction<'_, Rules>, msg: Msg, _: UpdateContext) {
    match msg {
        Msg::Teams(on) => { rules.set_teams(on); }
        Msg::Size(n) if *rules.teams() => { rules.set_size(n.clamp(2, 8)); }
        Msg::Size(_) => {},
        Msg::Ranked(on) => { rules.set_ranked(on); }
    }
}

fn rules_view(rules: Read<'_, Rules>) -> View<'_, Msg> {
    let teams = *rules.teams();
    column([
        checkbox("Use teams", teams, Msg::Teams),
        stepper(2..=8, *rules.size(), Msg::Size).enabled(teams),
        toggle_button("Ranked", *rules.ranked(), Msg::Ranked),
    ]).gap(8)
}

let app = Program::new(|| Rules { teams: true, size: 4, ranked: false }, update)
    .screen("rules", rules_view);
let mut store = app.store();
let _ = store.update(&app, Msg::Teams(false)).expect("model update");
let _ = store.update(&app, Msg::Size(8)).expect("model update");
assert_eq!(store.model().size, 4);
let _ = rules_view(store.model().into()).resolve(app.appearance())?;
# Ok::<(), EngineError>(())
```

Disabling teams preserves the previous size. The guard in `update` ignores size changes while teams are off, including messages sent directly to the store.

## Reuse one component in several places

A channel only needs to report a boolean. Its parent knows which channel changed and maps that boolean into an application message.

```rust
use forma::prelude::*;

enum Msg {
    Mute(u8, bool),
}

fn channel(name: &str, muted: bool) -> View<'_, bool> {
    column([text(name), switch("Mute", muted, |next| next).key("mute")])
}

fn mixer(lines: &[(u8, String, bool)]) -> View<'_, Msg> {
    row(lines.iter().map(|(id, name, muted)| {
        let id = *id;
        channel(name, *muted)
            .key(id)
            .map(move |value| Msg::Mute(id, value))
    }))
    .key("mixer")
}

let lines = [(7, String::from("Music"), false)];
let mixer = mixer(&lines).resolve(&Theme::dark())?;
let mute = &mixer.tree().children[0].children[1];
assert_eq!(mute.key, "mixer/7/mute");
let action = mute.action.and_then(|id| mixer.bindings().get(id));
assert!(matches!(action.map(|b| b.dispatch(&Input::Confirm)),
    Some(forma::model::Response::Message(Msg::Mute(7, true)))));
# Ok::<(), EngineError>(())
```

`.map` translates the child's boolean into a message that identifies the channel. `.key(id)` keeps that channel's focus and scroll position attached to its identity when the list moves.

- The switch in channel 7 has the path `mixer/7/mute`. Build it with `NodeId::new("mixer").child(7).child("mute")`.
- Give siblings unique, nonempty keys. Different channels can each have a child named `mute`. An empty key or a duplicated active path fails resolution.
- Unkeyed children use positions such as `@0`. Use them when order is fixed. Explicit key segments escape `%`, `/` and `@` automatically.

## Let a design choose the interaction

The free functions in the examples above use the standard controls. To follow the player’s selected design, pass a copyable [`Ui`](crate::design::Ui) to each page. The application owns the value and receives one typed message when a change is accepted. A design can rearrange borrowed content, change the gesture, or present the same choices in another layout.

```rust
use forma::{prelude::*, design::{material, liquid_glass}};

#[derive(Clone)]
enum Msg { Music(bool), Quality(u8) }

fn settings(ui: Ui<impl Design>, music: bool, quality: u8) -> View<'static, Msg> {
    ui.card(column([
        ui.switch("Music", music, Msg::Music).key("music"),
        ui.picker([(0, "Low"), (1, "Medium"), (2, "High")], quality, Msg::Quality)
            .key("quality"),
    ]).gap(8))
}

let system = material::dark();
let page = settings(system.ui(), true, 1).resolve(system.theme())?;
let glass = liquid_glass::system()?;
let page = settings(glass.ui(), true, 1).resolve(glass.theme())?;
# Ok::<(), EngineError>(())
```

| System | Switch | Picker |
| --- | --- | --- |
| `design::standard(Theme::dark())` or `Theme::light()` | Click | Inline radio group |
| `material::light()` or `material::dark()` | Click and drag | Connected button group |
| `liquid_glass::system()` or `liquid_glass::solid()` | Click and drag | Anchored menu |

All switches accept primary activation and keyboard confirmation. A captured switch follows the pointer. Release after a horizontal drag of four logical pixels toward the opposite value to commit. Adjust the threshold using `.customize::<switch::DragThreshold>(|t| t.0 = 8)`. Cancel restores the controlled value. Hosts without capture keep primary activation.

Use unique, stable keys and plain, rich or localized labels. The menu shows the active label or a dash for a missing key. Empty menus disable the trigger. Click outside or press Left (Right in right-to-left layouts) to dismiss. Escape also works in the web preview. Native dialogs and world panels use inline choices when the host lacks keyboard navigation.

The same keyed choices can use a moving surface, an underline or a connected group through `StripShape`. Connected groups paint each choice using `ChoiceItemStyle::body` and `ChoiceItemStyle::selected`. The selected item keeps its full corner radius. The remaining items share smaller inner corners. `RadioGroupStyle::mark` adds a leading ring or filled circle to vertical choices.

Use `StepperStyle::Joined` to place both buttons after the value. For a slider with a thumb, `SliderStyle::thumb_gap` leaves space on each side of the handle without changing its input range. A nonzero `stop_size` marks the upper limit. A progress bar can use the same end marker and a gap between its two sections.

### Extend a system

Override individual methods on [`Design`](crate::design::Design). Pass the incoming UI through to the base or to a composed implementation. This lets a replacement button appear inside inherited menus, steppers and disclosures.

```rust
use forma::{prelude::*, design::{liquid_glass, LiquidGlass, Switch}};

struct Studio;
impl Design for Studio {
    type Base = LiquidGlass;
    fn switch<'a, M: 'static>(_: Ui<impl Design>, control: Switch<'a, M>) -> View<'a, M> {
        switch::click(control, switch::indicator)
    }
}
let studio = liquid_glass::system()?.derive::<Studio>()
    .theme_with(|t| t.edit_style::<SwitchStyle>(|style| style.track_size = Some([68, 30])));
let view = studio.ui().switch("Music", true, |on| on).resolve(studio.theme())?;
assert!(view.tree().drag_action.is_none());
# Ok::<(), EngineError>(())
```

For a multi-stage interaction call `ctx.local::<Draft>()` from `View::compose`. Bind `draft.set(value)`, `draft.clear()` or `draft.commit(message)` with `ui.button_with` and [`Binding::new`](crate::model::Binding::new). Each stable owner has one slot per Rust type, scoped to its mount and design. Use a distinct type for each independent draft. Publishing a frame without the owner or with a disabled owner retires the draft. Use `ctx.sample_local(&draft, || example)` for each resource-bearing alternative from the initial state. The pack builder never runs an input handler. Use `ctx.compose(view)` to replace the current control without adding a child key.

## Compose custom controls

Use `.customize::<SwitchStyle>(...)` or another widget style to change the built-in artwork. Use a behavior adapter when the control needs its own drawing or layout. Give the adapter a root view with a semantic label. The adapter owns primary activation and leaves the root’s geometry and child controls intact.

- `toggleable` takes a `ToggleRole` and a boolean. Its root keeps its key and reads the effective value through `ctx.control.checked`. Use `switch::drag` to add horizontal tracking to a custom switch body.
- `choice_group` takes a `ChoiceRole`, keyed views and the current key. Each key identifies the corresponding view root across reorders. The root reads `ctx.control.selected`. The group handles keyboard focus when the host supports it. Add your own spacing and selection artwork.
- `slider_with` keeps its root key and also owns drag input and the horizontal adjustment shortcuts.

A slider receives a clamped fraction, follows the resolved reading direction and disables a single-value range. By default `slider_with` maps the full content width to the range. Use `.range_insets(leading, trailing)` to align the endpoints with custom artwork. Insets are measured after padding and swap sides in right-to-left layouts. It replaces the root’s left and right bindings even at the end of the range. Other shortcuts, including shifted arrows, stay available. The numeric value and limits are exposed through `Semantics::range` independently of the label.

```rust
use forma::prelude::*;

let lamp = View::compose(|ctx| {
    let ink = if ctx.control.checked { Color::Accent } else { Color::Control };
    Ok(ctx.node().size(28, 16).rounded(8).bg_rgb(ctx.theme.color(ink)))
});
let pin = toggleable(ToggleRole::Switch, lamp.key("pin"), false, |on| on)
    .label("Pin trail").checked(true).resolve(&Theme::dark())?;
assert_eq!(pin.tree().role, Role::Switch);
assert_eq!(pin.tree().key, "pin");
assert!(pin.tree().state.checked);

let pages = choice_group(ChoiceRole::MenuItem, [
    ("all", menu_item("All trails")),
    ("saved", menu_item("Saved trails")),
], "saved", |page| page).gap(8).resolve(&Theme::dark())?;
assert!(pages.tree().children[1].state.selected);

let level = slider_with(10..=90, 50, |value| value, |fraction| {
    stack([progress_bar(fraction).size(180, 6)])
        .justify(Align::Center).size(180, 34)
}).label("Volume");
assert_eq!(level.resolve(&Theme::dark())?.tree().role, Role::Slider);
# Ok::<(), EngineError>(())
```

A width alternative replaces the entire view at that slot, including its bindings. To vary only the artwork, place the alternative inside a stable interactive root, for example `toggleable(ToggleRole::Checkbox, row([compact.at_width(180, wide)]), checked, change)`. To switch between different controls, declare each branch with its own behavior as in the [responsive picker](#choose-by-key-or-by-position).

The role identifies what the user can do. The model supplies persistent values, while the frame tracks hover, focus and press.

| Widget | Role | Persistent state |
| --- | --- | --- |
| `switch`, `checkbox` | `Switch`, `Checkbox` | `checked` |
| `toggle_button` | `Toggle` | `checked` |
| `toggleable` | `Toggle`, `Switch` or `Checkbox` | `checked` |
| `tabs`, `menu_item` | `Tab`, `MenuItem` | `selected` |
| `picker` | `RadioGroup` or `Select` | Inline and segmented choices use `checked`. The menu trigger exposes `expanded` and the active menu item uses `selected`. |
| `segmented_control`, `radio_group` | `Radio` in a `RadioGroup` | `checked` identifies the current value. The built-in choices also set `selected` for styling. |
| `choice_group` | `Tab`, `Radio` or `MenuItem` | `selected` for each role and `checked` for radio and segment choices |
| `slider`, `slider_with` | `Slider` | `range` carries `min`, `max` and `value`. |

Use `View::try_modify_with` for custom behavior that needs the resolved control state, capabilities or layout direction.

A label can itself be a view. The row and count badge below form one button. The explicit label includes the current unread count.

```rust
use forma::prelude::*;

#[derive(Clone)]
enum Msg {
    OpenInbox,
}

fn inbox(count: u16) -> View<'static, Msg> {
    let caption = row([text("Inbox"), badge(count.to_string())]).gap(6);
    button(caption)
        .label(format!("Inbox, {count} unread"))
        .primary()
        .on_press(Msg::OpenInbox)
        .optional_tooltip(text("Show unread messages"))
}

let button = inbox(3).resolve(&Theme::dark())?;
assert_eq!(button.tree().semantic_label().as_deref(), Some("Inbox, 3 unread"));
assert!(button.tree().action.is_some());
# Ok::<(), EngineError>(())
```

Use `Visual<'_>` for decorations and HUD content. Embed it in an interactive parent with `visual.into_view()`.

| Component needs | API |
| --- | --- |
| Custom paint | `.draw(...)` |
| Inherited theme, control state, identity or viewport | `View::compose` with `ctx.node()` for a leaf or `ctx.child(slot, view)?` for a child |
| An existing owned drawing | `View::from_node` scopes the node’s local references |

## Choose by key or by position

`tabs`, `radio_group`, `segmented_control` and `choice_group` receive pairs of keys and views, the selected key and a message constructor. Keys can be any owned, comparable, cloneable value that implements `Display` and is safe to share between threads. Ensure their displayed forms are unique. Use numeric positions when order is fixed.

```rust
use forma::prelude::*;

enum Msg {
    Choose(&'static str),
}

fn folders(active: &'static str, unread: u16) -> View<'static, Msg> {
    tabs(
        [
            (
                "inbox",
                row([text("Inbox"), badge(unread.to_string())]).gap(4),
            ),
            ("archive", text("Archive")),
        ],
        active,
        Msg::Choose,
    )
}

let tabs = folders("archive", 3).resolve(&Theme::dark())?;
assert!(!tabs.tree().children[0].state.selected);
assert!(tabs.tree().children[1].state.selected);
# Ok::<(), EngineError>(())
```

Use `tabs` to change the visible page of a panel, `segmented_control` for a compact mode selector and `radio_group` for labeled radio buttons. For a persistent list of selectable rows, use `ui.choice_list`. Each row has a radio binding. The design chooses how to mark the active row through `ChoiceListStyle`. Wrap the list in `ui.scroll_view` to constrain its height.

```rust
use forma::prelude::*;

#[derive(Clone)]
enum Msg { Mode(&'static str), Details(bool) }

fn settings(mode: &'static str, expanded: bool) -> View<'static, Msg> {
    let choices = || [("solo", text("Solo")), ("team", text("Team"))];
    let picker = radio_group(choices(), mode, Msg::Mode)
        .at_width(240, segmented_control(choices(), mode, Msg::Mode));
    let hint = if mode == "team" { "Invite a teammate" } else { "Play alone" };
    column([
        picker,
        tree([accordion("Rules", expanded, text(hint), Msg::Details).key("rules")]),
    ])
}

let tree = settings("team", true).resolve(&Theme::dark())?;
assert_eq!(tree.tree().children.len(), 2);
# Ok::<(), EngineError>(())
```

Each width needs fresh labels because resolution consumes each `View`. Both pickers read `mode`. Save the `bool` from `Msg::Details` to keep the disclosure open. For multiple branches, store the expanded IDs in a set.

A collapsed accordion omits its body. Supply a `Program::sample` with each distinct hint visible so the pack includes both labels.

## Present a message

Use `ui.alert(text("Storage full")).tone(Tone::Warning)` for feedback that needs no action. For a decision, pass a title, a message and action views to `ui.dialog`. The design arranges the actions and styles the panel. The application chooses which messages close it.

```rust
use forma::prelude::*;

#[derive(Clone)]
enum Msg { Cancel, Apply }

fn confirmation(ui: Ui<impl Design>) -> View<'static, Msg> {
    ui.dialog("Apply settings?", "This affects all players.", [
        ui.button("Cancel", Msg::Cancel),
        ui.button("Apply", Msg::Apply).primary().autofocus(),
    ]).on_page_shortcut(Shortcut::Escape, Msg::Cancel)
}
```

Include the dialog in your stack while it is open. Use `ui.modal` directly when the content needs its own layout, such as a form.
