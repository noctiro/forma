# Components and state

Pass each control its current value and decide how to handle the next one in `update`.

| Control | What you pass in | What it sends |
| --- | --- | --- |
| `button`, `icon_button` | `.on_press(Msg::Save)` | A copy of the message on each activation |
| `switch`, `checkbox`, `toggle_button` | Current `bool` and a message constructor | The next `bool` |
| `slider`, `stepper` | Inclusive range, current `u32` and a message constructor | A value within the range |
| `tabs`, `radio_group`, `segmented_control` | Keyed labels, selected key and a message constructor | The chosen key |
| `accordion` | Header, expanded flag, body and a message constructor | The next expanded flag |

A slider defaults to 128 logical pixels. Set `.width(180)`, `.width(Size::Percent(75))` or `.width(Size::Fr(1))` to resize the track and its hit region together. An optional `SliderStyle::thumb` travels inside the content box. Grabbing its edge preserves the distance to its center as the model updates. A track with no remaining travel ignores pointer adjustments. A fixed world panel accepts clicks. A screen also accepts drags and directional keys. A switch, checkbox or toggle button follows the same rule: dragging it toward the other state changes its value, while a release before the drag crosses the threshold behaves like a click. Dragging across a tab, segmented control or radio option selects the adjacent choice in the drag direction. Use a stepper in a native dialog.

Set `.enabled(false)` to disable a subtree or `.loading(true)` to mark it busy. `.selected(true)` marks a selected control. `.visible(false)` hides content while retaining its layout. Omit the view from the child iterator to reclaim its space.

## Wire controls to an update

A checkbox proposes the next `bool`. The model stores it. On the next frame, the view reads that value and enables or disables the team size stepper.

```rust
use forma::prelude::*;

#[derive(Clone)]
struct Rules { teams: bool, size: u32, ranked: bool }

#[derive(Clone)]
enum Msg { Teams(bool), Size(u32), Ranked(bool) }

fn update(rules: &mut Rules, msg: Msg) {
    match msg {
        Msg::Teams(on) => rules.teams = on,
        Msg::Size(n) if rules.teams => rules.size = n.clamp(2, 8),
        Msg::Size(_) => {},
        Msg::Ranked(on) => rules.ranked = on,
    }
}

fn rules_view(rules: &Rules) -> View<'_, Msg> {
    column([
        checkbox("Use teams", rules.teams, Msg::Teams),
        stepper(2..=8, rules.size, Msg::Size).enabled(rules.teams),
        toggle_button("Ranked", rules.ranked, Msg::Ranked),
    ]).gap(8)
}

let app = Program::new(|| Rules { teams: true, size: 4, ranked: false }, update)
    .screen("rules", rules_view);
let mut store = app.store();
let _ = store.update(&app, Msg::Teams(false)).expect("model update");
let _ = store.update(&app, Msg::Size(8)).expect("model update");
assert_eq!(store.model().size, 4);
let _ = rules_view(store.model()).resolve(app.appearance())?;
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

## Compose custom controls

Use `.customize::<SwitchStyle>(...)` or another widget style to change the built-in artwork. Use a behavior adapter when the control needs its own drawing or layout. Give the adapter a root view with a semantic label. The adapter owns primary activation and leaves the root’s geometry and child controls intact.

- `toggleable` takes a `ToggleRole` and a boolean. Its root keeps its key and reads the effective value through `ctx.control.checked`.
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

Use `tabs` to change the visible page of a panel, `segmented_control` for a compact mode selector and `radio_group` for a vertical list. These controls mark a choice. Your view still chooses the content that follows it.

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
