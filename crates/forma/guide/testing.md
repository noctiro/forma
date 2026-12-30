# Test a UI without a browser

Test model rules with `Store`, bindings with `View::resolve` and rendered results with `Workbench::into_session`.

The examples in this chapter run natively with `cargo test --locked -p forma --features preview-build --doc`. To use them in your own integration tests, enable `preview-build` on the `forma` dependency and add `serde_json` to your development dependencies.

## Click a control and verify the next frame

Find **Join** by its key. Use the current frame’s `generation` and target index to click it. The next frame should say **Joined** and disable the button.

```rust
use forma::prelude::*;
use forma::preview::Workbench;
use serde_json::Value;

fn node<'a>(frame: &'a Value, key: &str) -> Result<&'a Value, &'static str> {
    frame["frame"]["semantics"].as_array().ok_or("missing semantics")?
        .iter().find(|n| n["key"] == key).ok_or("missing control")
}

let app = Program::new(|| false, |joined, (), _| { joined.set(true); })
    .screen("lobby", |joined| column([
        text(if *joined { "Joined" } else { "Waiting" }).key("status"),
        button("Join").key("join").enabled(!*joined).on_press(()),
    ]).key("page"))
    .sample(true);
let mut session = Workbench::program("Lobby", app)?.into_session()?;
let before: Value = serde_json::from_str(&session.render()?)?;
assert_eq!(node(&before, "page/status")?["label"], "Waiting");
let generation = before["generation"].as_u64().ok_or("missing generation")?.try_into()?;
let index = node(&before, "page/join")?["target"]["index"]
    .as_u64().ok_or("missing action")?.try_into()?;
session.dispatch(generation, index)?;
let after: Value = serde_json::from_str(&session.render()?)?;
assert_eq!(node(&after, "page/status")?["label"], "Joined");
assert!(node(&after, "page/join")?["target"].is_null());
assert!(session.dispatch(generation, index).is_err());
# Ok::<(), Box<dyn std::error::Error>>(())
```

Disabling the button removes its target and invalidates the old activation. A paint-only change can leave the generation unchanged. After `switch_player(1)`, render the second slot before sending input.

## Simulate an external action and a timer

`Workbench::program_with` records each save request. Advance the clock by 500 ms to clear the status label and verify that only one request was sent.

```rust
use forma::prelude::*;
use forma::preview::Workbench;
use serde_json::Value;
use std::{sync::{Arc, Mutex}, time::Duration};

#[derive(Clone)]
enum Msg { Save, Clear }
struct SaveRequest(u8);

fn update(saved: &mut Transaction<'_, bool>, msg: Msg, _: UpdateContext) -> Effects<Msg, SaveRequest> {
    match msg {
        Msg::Save => {
            saved.set(true);
            Effects::none()
                .then(Command::External(SaveRequest(75)))
                .then(Command::After(Duration::from_millis(500), Msg::Clear))
        }
        Msg::Clear => { saved.set(false); Effects::none() }
    }
}

let app = Program::new(|| false, update).sample(true)
    .screen("settings", |saved| {
        if *saved { text("Requested") } else { button("Save").on_press(Msg::Save) }
    });
let requests = Arc::new(Mutex::new(Vec::new()));
let log = Arc::clone(&requests);
let mut session = Workbench::program_with("Settings", app, move |_, request| {
    log.lock().map_err(|_| "save log unavailable")?.push(request.0);
    Ok(())
})?.into_session()?;
let first: Value = serde_json::from_str(&session.render()?)?;
let generation = first["generation"].as_u64().ok_or("missing generation")?.try_into()?;
let button = &first["frame"]["semantics"][0];
let index = button["target"]["index"].as_u64().ok_or("missing action")?.try_into()?;
session.dispatch(generation, index)?;
let status: Value = serde_json::from_str(&session.render()?)?;
assert_eq!(status["frame"]["semantics"][0]["label"], "Requested");
session.advance(500)?;
let restored: Value = serde_json::from_str(&session.render()?)?;
assert_eq!(restored["frame"]["semantics"][0]["label"], "Save");
assert_eq!(*requests.lock().map_err(|_| "save log unavailable")?, vec![75]);
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Supply actual image pixels

Resolving a view only checks the reference. This test gives a HUD a 4 × 2 sheet containing two 2 × 2 frames. At two frames per second the red square should turn blue after 500 ms. It also checks that the workbench rejects a bitmap with the wrong dimensions.

```rust
use forma::drawing::{Image, PixelSheet};
use forma::prelude::*;
use forma::preview::Workbench;

const SHEET: ImageRef = ImageRef::new("team:badge", 4, 2);
let corner = HudPlacement { anchor: Anchor::TopLeft, ..Default::default() };
let app = Program::new(|| (), |_, (), _| {})
    .hud("team", corner, |_| canvas(|p| {
        p.image(Rect::new(0, 0, 20, 20), PixelSheet::new(SHEET, 2, 1).play(2).unwrap());
    }).size(20, 20));
let bench = Workbench::program("Badge", app)?;
let wrong = Image::from_rgba(1, 1, vec![255; 4])?;
assert!(bench.clone().image(&SHEET, wrong).is_err());
let red = [255, 0, 0, 255];
let blue = [0, 0, 255, 255];
let row = [red, red, blue, blue].concat();
let sheet = Image::from_rgba(4, 2, row.repeat(2))?;
let mut session = bench.image(&SHEET, sheet)?.into_session()?;
session.render()?;
let first = session.pixels(5, 5, 1, 1)?;
assert_eq!(first.len(), 3 * 3 * 4);
assert_eq!(&first[..4], &red);
session.advance(500)?;
session.render()?;
let second = session.pixels(5, 5, 1, 1)?;
assert_eq!(&second[..4], &blue);
# Ok::<(), Box<dyn std::error::Error>>(())
```

`ImageRef` describes the entire sheet. The painter scales each frame to 20 × 20. One logical pixel in `session.pixels` covers 3 × 3 RGBA pixels. Use `PixelRegistration::new(image).dense()` for a source bitmap at three times the reference width and height.

## Locate a failure

| Symptom | First check | Why |
| --- | --- | --- |
| The model changed but the label did not | Confirm the view reads that model and the host published a new frame. | A rejected draw can leave the previous pixels visible. |
| A key is missing in the snapshot | Check its full path, active width branch, modal and scroll window. | A virtual row may have no current node. |
| An action worked once and then failed | Re-read `generation` and `target.index`. | The control may have moved, closed or become disabled. |
| A new state fails on its first appearance | Add the missing font, bitmap or sample model, then run `check --full`. | Full viewport coverage cannot infer unregistered model states. |
| The preview works but the client shows missing artwork | Install the exact pack generated with the plugin and check delivery. | The browser and server each use their own bundle. |
