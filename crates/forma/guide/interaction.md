# Interaction and navigation

Bind input to messages in the view. Handle each message in `update`, where you can change the model, ask the host to open a page or do both.

| Binding | Use it for |
| --- | --- |
| `.on_press(msg)` | A fixed message cloned on primary activation |
| `.on_input(f)` | A primary activation whose message depends on the event |
| `.on_secondary(msg)` | A separate secondary action |
| `.on_drag(f)` | A `DragEvent` with its phase, start, current position and control size |
| `.on_drag_end(f)` | A completed drag with local start and end coordinates |

`.on_press` and `.on_input` set the same primary binding. Secondary and drag bindings are independent. A secondary-only target ignores primary clicks. `Input::local()` returns the press position or current drag position when available. `Input::size()` returns the input area before visual transforms.

For a slider, primary pointer coordinates use the measured track. Pressing the track sets an absolute value. Grabbing the thumb keeps its exact starting value in `thumb_value` and measures movement against the original travel, even after a redraw. Returning to the grab point restores that value. A change in range limits or direction ends the capture.

A view can borrow labels. The host can retain its callbacks after that borrow ends, so capture owned values such as a row ID.

## React to a pointer or keyboard activation

A press carries the position inside the control and its allocated size. `Input::Confirm` from the keyboard has no pointer position. Decide what keyboard activation should do before indexing a grid. Here clicking selects a cell, confirming keeps the current cell and the secondary button clears it.

```rust
use forma::prelude::*;
use forma::model::Response;

#[derive(Clone, Debug, PartialEq)]
enum Msg { Pick(i32), Confirm, Clear, Move([i32; 2], [i32; 2]) }

fn pick(input: &Input) -> Msg {
    match (input.local(), input.size()) {
        (Some([x, _]), Some([width, _])) if width > 0 => {
            Msg::Pick((x.clamp(0, width - 1) * 4) / width)
        }
        _ => Msg::Confirm,
    }
}

let strip = button("Choose one of four slots").size(200, 32)
    .on_input(pick).on_secondary(Msg::Clear).on_drag_end(Msg::Move);
let resolved = strip.resolve(&Theme::dark())?;
let primary = resolved.tree().action.and_then(|id| resolved.bindings().get(id));
assert_eq!(primary.map(|b| b.dispatch(&Input::Confirm)), Some(Response::Message(Msg::Confirm)));
assert_eq!(pick(&Input::Press {
    thumb_value: None, local: [155, 10], size: [200, 32], button: MouseButton::Primary,
    modifiers: Modifiers::default(),
}), Msg::Pick(3));
# Ok::<(), EngineError>(())
```

For a resize handle, record the initial length on `DragPhase::Start`. On `Move`, add the displacement from `event.start` to that length. Commit on `End` or restore on `Cancel`. Captured coordinates can leave the control, so clamp them before indexing pixels.

## Choose a cursor

Clickable controls get a pointing hand. A drag handle shows an open hand, then a closed hand for the duration of capture. Override either hint on a `View` or a `Node`.

```rust
use forma::prelude::*;

let brush = text("Draw")
    .cursor(CursorIcon::Crosshair)
    .drag_cursor(CursorIcon::Crosshair)
    .on_drag(|event| event.position);
let theme = Theme::dark().with_cursor(CursorStyle {
    size: CursorSize::Large,
    palette: CursorPalette::Light,
});
let resolved = brush.resolve(&theme)?;
assert_eq!(resolved.tree().cursor, Cursor::Icon(CursorIcon::Crosshair));
# Ok::<(), EngineError>(())
```

`Cursor::Auto` restores inference. `Cursor::Hidden` hides the free cursor and leaves the binding and focus indicator intact. A cursor hint by itself adds no action, keyboard stop or wheel blocker. Disabled and loading states take precedence over explicit shapes.

Use `Program::theme` for appearance and `Program::pointer` for rotation sensitivity. At the default gain a degree of rotation moves the pointer eight logical pixels on either axis. Use smaller positive values for precise movements. The browser supplies coordinates directly, so test rotation sensitivity in Minecraft.

```rust
use forma::prelude::*;

let gain = PointerSettings::default().with_sensitivity(6.0, 4.0)?;
let app = Program::new(|| (), |_, (), _| {}).pointer(gain)
    .screen("editor", |_| button("Draw").on_press(()));
assert_eq!(app.pointer_settings().sensitivity(), [6.0, 4.0]);
assert!(gain.with_sensitivity(0.0, 4.0).is_err());
# Ok::<(), EngineError>(())
```

The screen cursor anticipates steady movement over empty space. Hover, clicks, drags and scrolling always use the measured position. Reduced motion disables the visual lead.

## Run a command after updating

A host validates the complete command batch before applying the model update. Commands run in order. A failed external operation stops the remaining commands and keeps the accepted model and earlier effects. For example, a failed save followed by `Back` leaves the editor open. If your UI needs to distinguish a pending save from a confirmed save, represent that explicitly in your model.

Return `()` when an update only changes the model. Return `Effects<Msg>` when the host must also perform work. To request a server-specific operation, add a type for the external data. This editor requests a save before returning to the previous page.

```rust
use forma::prelude::*;

#[derive(Clone, Debug, PartialEq)]
enum Msg { Save }
#[derive(Debug, PartialEq)]
struct SaveTeam(String);

fn update(name: &mut Transaction<'_, String>, _: Msg, _: UpdateContext) -> Effects<Msg, SaveTeam> {
    Effects::none()
        .then(Command::External(SaveTeam(name.read().clone())))
        .then(Command::Back)
}

let app = Program::new(|| String::from("North"), update)
    .screen("edit", |_| button("Save").on_press(Msg::Save));
let mut state = app.store();
let commands = state.update(&app, Msg::Save).expect("model update");
assert_eq!(state.revision(), 0);
let source = app.surface("edit")?.id();
commands.validate(&app, source)?;
let mut iter = commands.into_iter();
assert_eq!(iter.next(), Some(Command::External(SaveTeam("North".into()))));
assert_eq!(iter.next(), Some(Command::Back));

let invalid: Effects<Msg, SaveTeam> = Effects::none()
    .then(Command::Back).then(Command::ClosePage);
assert!(invalid.validate(&app, source).is_err());
# Ok::<(), EngineError>(())
```

`Store::update` returns the batch to its caller. The save command owns a copy of the name. Reading it leaves the shared model and its revision intact. Use `Workbench::program_with` to record `SaveTeam` in a test and `ui.program_with` to perform it on Pumpkin. For an asynchronous save, wait for the result before displaying success.

`Command::OpenPage` opens a screen, native dialog or native form. The host places HUDs and world panels. `Command::Back` returns to the previous page, or ends the mount if its history is empty. `Command::ClosePage` ends the mount and clears its history. The workbench displays **Closed** until you select another entry or reset.

Place navigation last. Both hosts reject a batch with commands after navigation before accepting the model change.

Schedule `Command::After(delay, msg)` on a screen or live native dialog. Messages with equal deadlines run in declaration order. Leaving the page cancels the remaining messages, including any still waiting in the current tick. Going back restores the saved session with a fresh timer queue.

## Compose keyboard behavior

Set `.autofocus()` on the initial action and `.focus_group()` on a group of controls that should prefer each other when navigating. `.focusable(false)` leaves a control clickable while excluding it from keyboard traversal. Focus follows a stable key when the view changes. Closing a modal can restore the previously covered focus.

To move focus after an update, return `Command::Focus` with the full path to a focusable control on the screen. The request runs once. Later repaints preserve the user's choice.

```rust
use forma::prelude::*;

#[derive(Clone)]
enum Msg {
    Edit,
    Save,
}

fn update(_: &mut Transaction<'_, ()>, message: Msg, _: UpdateContext) -> Effects<Msg> {
    match message {
        Msg::Edit => Command::Focus(NodeId::new("profile").child("save")).into(),
        Msg::Save => Effects::none(),
    }
}

fn view(_: Read<'_, ()>) -> View<'_, Msg> {
    column([
        button("Edit").autofocus().on_press(Msg::Edit)
            .on_shortcut(Shortcut::ShiftRight, Msg::Save),
        button("Save").key("save").on_press(Msg::Save),
    ])
    .key("profile").focus_group()
    .on_page_shortcut(Shortcut::ShiftLeft, Msg::Edit)
}

let resolved = view((&()).into()).resolve(&Theme::dark())?;
assert_eq!(resolved.tree().children[1].key, "profile/save");
# Ok::<(), EngineError>(())
```

Bind a direction with `.on_shortcut(Direction::Right, msg)` or an exact combination with `.on_shortcut(Shortcut::ShiftRight, msg)`. For example, **Right** opens a collapsed `accordion` and **Left** closes it.

The host checks the focused control, then its ancestors up to the modal root. The nearest binding wins. Use `.on_page_shortcut(...)` as a fallback. Unhandled directions can scroll or move focus.

## Tooltips and modals

Attach a styled hint with `.tooltip(tooltip("Show details"))` or pass any `Visual` to `.tooltip(...)`. The popup follows the active width variant. Its children resolve with `Capabilities::TOOLTIP` restricted to the parent surface’s local effect support. Canvas hints can draw local effects. World hints cannot. Neither can take focus, block input, scroll interactively or open another tooltip. An optional tooltip inside a hint is omitted.

`modal(body)` restricts input to its contents and blocks the backdrop. Attach a dismissal message to the backdrop with `.on_press(...)`. Store the open state in the model.
