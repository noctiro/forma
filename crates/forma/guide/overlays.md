# Menus, modals and feedback

A tooltip explains a control. A menu offers actions. A modal blocks the rest of the page until dismissed. A toast reports a result without blocking input.

For a short list of choices, [`picker`](crate::guide::components#let-a-design-choose-the-interaction) can manage a menu in the current screen session. The workbench samples the open menu when building the pack. Use `select` when you need to store the open state, position a custom trigger or include arbitrary controls.

## Open and close a dropdown

`select` shows the popup when it receives `Some(menu(...))`. Picking a value updates the caption and closes the menu.

```rust
use forma::prelude::*;

#[derive(Clone, Observable)]
struct Filter { open: bool, choice: &'static str }
#[derive(Clone)]
enum Msg { Toggle, Pick(&'static str) }

fn update(filter: &mut Transaction<'_, Filter>, msg: Msg, _: UpdateContext) {
    match msg {
        Msg::Toggle => { filter.set_open(!*filter.open()); }
        Msg::Pick(value) => {
            filter.set_choice(value);
            filter.set_open(false);
        }
    }
}

fn view(filter: Read<'_, Filter>) -> View<'_, Msg> {
    let choice = *filter.choice();
    let popup = filter.open().then(|| menu(["All", "Online"].map(|value| {
        menu_item(value).key(value).selected(choice == value).on_press(Msg::Pick(value))
    })));
    select(button(choice).key("trigger").on_press(Msg::Toggle), popup)
        .key("filter")
}

let app = Program::new(|| Filter { open: false, choice: "All" }, update)
    .screen("roster", view)
    .sample(Filter { open: true, choice: "All" })
    .sample(Filter { open: false, choice: "Online" });
let mut store = app.store();
let _ = store.update(&app, Msg::Toggle).expect("model update");
let opened = view(store.model().into()).resolve(app.appearance())?;
assert!(opened.tree().state.expanded);
let _ = store.update(&app, Msg::Pick("Online")).expect("model update");
assert_eq!(store.model().choice, "Online");
assert!(!store.model().open);
# Ok::<(), EngineError>(())
```

The two samples prepare the open menu and the **Online** caption. For a personal filter in a shared model, key the filter state by player.

Use `MenuStyle` for the container and `MenuItemStyle` for commands. A `menu_item` accepts any composed label. Mark a destructive command with `.tone(Tone::Danger)` or the current option with `.selected(true)`. A menu can also contain ordinary buttons, switches or custom rows.

## Choose where a popup appears

`select` anchors its menu below the trigger by default. Use `popover` for a different anchor and `context_menu` when the application already knows a canvas position.

```rust
use forma::prelude::*;
use forma::model::Side;

fn actions(at: Option<[i16; 2]>) -> View<'static, &'static str> {
    let trigger = button("Player").key("player").on_press("toggle");
    let invite = menu_item("Invite").on_press("invite");
    let popup = match at {
        Some(point) => context_menu(point, [invite]),
        None => popover(&NodeId::new("page").child("player"), Side::End, menu([invite])),
    };
    stack([trigger, popup]).key("page")
}

let _ = actions(None).resolve(&Theme::dark())?;
let _ = actions(Some([80, 48])).resolve(&Theme::dark())?;
# Ok::<(), EngineError>(())
```

`Side::End` follows the reading direction. `Side::Right` always uses the right edge. Pass a full `NodeId` to `popover`. For `context_menu`, translate `Input::local()` from control coordinates to canvas coordinates.

## Confirm a destructive action

One `Phase` determines the visible overlay. **Cancel** gets initial focus. The stable `reset` key lets the host restore focus after dismissal.

```rust
use forma::prelude::*;

#[derive(Clone, Copy)]
enum Phase { Idle, Confirm, Saving, Saved, Failed }
#[derive(Clone)]
enum Msg { Ask, Cancel, Confirm, Retry }

fn panel_view(phase: Phase) -> View<'static, Msg> {
    let reset = button("Reset scores").key("reset").on_press(Msg::Ask)
        .enabled(!matches!(phase, Phase::Saving))
        .tooltip(tooltip("Clears both teams"));
    let mut layers = vec![reset];
    match phase {
        Phase::Idle => {},
        Phase::Confirm => layers.push(modal(card(column([
            text("Reset both scores?"),
            button("Cancel").autofocus().on_press(Msg::Cancel),
            button("Reset").on_press(Msg::Confirm),
        ]).gap(8))).on_press(Msg::Cancel)),
        Phase::Saving => layers.push(loading("Saving").at(0, 48)),
        Phase::Saved => layers.push(toast("Scores reset").at(0, 48)),
        Phase::Failed => layers.push(alert(row([
            text("Save failed"), button("Retry").on_press(Msg::Retry),
        ])).at(0, 48)),
    }
    stack(layers).key("page").size(360, 240)
}

for phase in [Phase::Idle, Phase::Confirm, Phase::Saving, Phase::Saved, Phase::Failed] {
    let _ = panel_view(phase).resolve(&Theme::dark())?;
}
# Ok::<(), EngineError>(())
```

In `update`, map `Ask` to `Confirm` and `Cancel` to `Idle`. Clicking the backdrop sends `Cancel`. On `Msg::Confirm`, enter `Saving` and request a save from the host. Use its result to select `Saved` or `Failed`. Schedule a message to return to `Idle` because a toast has no dismissal timer.
