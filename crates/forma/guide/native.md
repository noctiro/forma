# Native dialogs and forms

Use a screen for dragging, hover tooltips or keyboard shortcuts. For Minecraft’s own controls, choose a dialog or form.

| Player task | Registration | Lifetime |
| --- | --- | --- |
| Read a notice or choose an action | `native_dialog` with `Snapshot` | Keeps the opening content and bindings. Esc closes it without sending a dismissal message. |
| Follow a changing status | `native_dialog` with `Live` | Rebuilds from the model. The player needs a dedicated visible exit button. |
| Edit a profile | `native_form` | Uses the opening field definitions until the player submits or cancels. |

## Show a live status and schedule an update

Pressing **Start** schedules `Msg::Ready` one second later. The live dialog redraws. The snapshot rejects the timer command.

```rust
use forma::prelude::*;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Msg { Start, Ready, Exit }

fn update(ready: &mut Transaction<'_, bool>, msg: Msg, _: UpdateContext) -> Effects<Msg> {
    match msg {
        Msg::Start => Command::After(Duration::from_secs(1), Msg::Ready).into(),
        Msg::Ready => { ready.set(true); Effects::none() }
        Msg::Exit => Effects::none(),
    }
}

let app = Program::new(|| false, update)
    .sample(true)
    .native_dialog("notice", NativeDialogMode::Snapshot, |_| text("Match rules"))
    .native_dialog("status", NativeDialogMode::Live {
        exit: NodeId::new("dialog").child("exit"),
    }, |ready| {
        row([
            button(if *ready { "Ready" } else { "Start" }).on_press(Msg::Start)
                .enabled(!*ready).width(96),
            button("Exit").key("exit").on_press(Msg::Exit).width(72),
        ]).key("dialog").gap(8)
    });
app.validate()?;
let mut store = app.store();
let commands = store.update(&app, Msg::Start).expect("model update");
commands.validate(&app, app.surface("status")?.id())?;
assert!(commands.validate(&app, app.surface("notice")?.id()).is_err());
assert!(!*store.model());
let _ = store.update(&app, Msg::Ready).expect("model update");
assert!(*store.model());
# Ok::<(), EngineError>(())
```

The test sends `Ready` manually. The host delivers one message per click while the page stays mounted. Leaving cancels pending messages.

A live dialog disables Esc. Keep `dialog/exit` visible and enabled at every width. Activating it closes the page directly and bypasses `update`.

## Build and validate a native form

Keep field keys stable when translating labels. Each form has 1 to 32 fields and a width of 1 to 1024 logical pixels. Keys must be unique and contain 1 to 64 ASCII letters, digits or underscores.

```rust
use forma::prelude::*;

let form = NativeForm::new("Team settings")
    .width(300)
    .text("name", "Name", "North", 24)
    .multiline_text("note", "Instructions", "", 120)
    .toggle("open", "Open to everyone", false)
    .range("level", "Minimum level", 0.0, 20.0, 5.0, 10.0)
    .choice("region", "Region", ["East", "West"], 0)
    .submit_label("Save")
    .cancel_label("Discard");
form.validate()?;

let mut values = FormValues([
    ("name".into(), FormValue::Text("South".into())),
    ("note".into(), FormValue::Text("Meet at spawn\nBring food".into())),
    ("open".into(), FormValue::Bool(true)),
    ("level".into(), FormValue::Number(15.0)),
    ("region".into(), FormValue::Choice(1)),
].into());
form.validate_values(&values)?;
assert_eq!(values.text("name")?, "South");
assert!(values.bool("open")?);
assert_eq!(values.choice("region")?, 1);
assert_eq!(values.number("level")?, 15.0);

values.0.insert("level".into(), FormValue::Number(12.0));
assert!(form.validate_values(&values).is_err());
values.0.remove("level");
assert!(form.validate_values(&values).is_err());
# Ok::<(), EngineError>(())
```

`validate()` checks the declaration and initial values. `validate_values()` checks a complete response against it. The example rejects 12 because the allowed steps start at 0 and advance by 5. It also rejects an incomplete response.

| Builder | Reader | Common mistake |
| --- | --- | --- |
| `text`, `multiline_text` | `values.text(key)` | Lengths count UTF-16 units. Set a limit from 1 to 1024. Only multiline fields accept newlines and tabs. |
| `toggle` | `values.bool(key)` | A missing field is an error. `false` is a valid value. |
| `range` | `values.number(key)` | The step must be positive. The maximum is also allowed when the final step is shorter. |
| `choice` | `values.choice(key)` | The result is a zero-based index into the options shown at opening. Preserve that order when mapping it back to domain IDs. |

## Handle submission and cancellation

`Program::native_form` sends `Some(values)` after validation and `None` on cancel. Empty text passes field validation, so `update` enforces the nonblank name rule.

```rust
use forma::prelude::*;

#[derive(Clone)]
enum Msg { Edit, Submitted(Option<FormValues>) }

fn update(name: &mut Transaction<'_, String>, message: Msg, _: UpdateContext) -> Effects<Msg> {
    match message {
        Msg::Edit => Command::OpenPage("edit".into()).into(),
        Msg::Submitted(values) => {
            if let Some(values) = values
                && let Ok(value) = values.text("name")
                && !value.trim().is_empty()
            {
                name.set(value.trim().to_owned());
            }
            Command::Back.into()
        }
    }
}

let app = Program::new(|| String::from("North"), update)
    .screen("team", |name| column([
        text(name.model().as_str()).font(Font::Native),
        button("Rename").on_press(Msg::Edit),
    ]))
    .native_form("edit", |name| NativeForm::new("Team")
        .text("name", "Name", name.as_str(), 24), Msg::Submitted);
let mut state = app.store();
let open = state.update(&app, Msg::Edit).expect("model update");
open.validate(&app, app.surface("team")?.id())?;
let editor = app.surface("edit")?;
let form = editor.fields(state.model()).expect("registered native form");
form.validate()?;
let back = state.update(&app, editor.submit(None).expect("cancel message")).expect("model update");
back.validate(&app, editor.id())?;
assert_eq!(state.model(), "North");

// Reopen the form and submit an edited name.
let _ = state.update(&app, Msg::Edit).expect("model update");
let response = FormValues([("name".into(), FormValue::Text(" South ".into()))].into());
form.validate_values(&response)?;
let _ = state.update(&app, editor.submit(Some(response)).expect("submit message")).expect("model update");
assert_eq!(state.model(), "South");
# Ok::<(), EngineError>(())
```

Cancel and blank input preserve the old name. `Command::Back` restores the team page. Custom hosts must validate a submission against the fields shown at opening before calling `Surface::submit`.
