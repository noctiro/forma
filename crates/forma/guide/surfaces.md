# Choose a surface

A surface is where a player sees or interacts with a view. Start with the kind of input you need. For example, put a score editor on a screen, keep the score visible on a HUD and show it to nearby players on a world panel.

| Registration | Content | Standard Java client interaction |
| --- | --- | --- |
| `.screen(id, view)` | `View<'_, M>` | Primary and secondary activation, local coordinates, drag, scrolling, focus, shortcuts and tooltips |
| `.hud(id, placement, view)` | `Visual<'_>` | Passive HUD anchored to the viewport |
| `.world(id, view)` | `WorldView<'_, M>` | A spatial hierarchy with embedded views, native models and regions. |
| `.native_dialog(id, mode, view)` | `View<'_, M>` | Minecraft cursor with primary confirmation. Select `NativeDialogMode::Snapshot` or `NativeDialogMode::Live { exit }`. |
| `.native_form(id, build, submit)` | `NativeForm` | Native fields. The callback receives `Some(FormValues)` on submit and `None` on cancel. |

A **page** occupies the foreground navigation slot. Open a screen, native dialog or native form with `Command::OpenPage`. A HUD is a passive display pinned to the viewport with `HudPlacement`. A world panel is mounted at a position in a dimension. Both can outlive the page that configured them.

Use `modal(body)` to isolate input within the current view. Its `Scrim` shades the background. Use `canvas(draw)` to draw inside a view. Neither widget creates a new page.

A snapshot native dialog keeps its opening bindings. A live native dialog redraws with the model and requires a visible exit identified by its full `NodeId`. Activating the exit closes the page directly. Native forms use Minecraft's own input fields. Use `native_form_localized` to receive the active localizer. For personal world content, use `world::for_viewer` inside the world declaration. Other registrations offer a `_for_viewer` variant.

## Share a model across surfaces

Consider one match with three surfaces. A player presses **Edit** on the world panel to open a screen. **Add point** changes the score. The screen, HUD and panel all read that score. The player who opened the screen owns its navigation history.

This small program uses one counter. `score` returns a passive `Visual` that the HUD accepts directly. `.into_view()` embeds the same label next to a button on the two interactive surfaces.

```rust
use forma::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Edit,
    AddPoint,
}

fn update(points: &mut Transaction<'_, u8>, msg: Msg, _: UpdateContext) -> Effects<Msg> {
    match msg {
        Msg::Edit => Command::OpenPage("match".into()).into(),
        Msg::AddPoint => {
            if *points.read() < 99 {
                points.set(*points.read() + 1);
            }
            Effects::none()
        }
    }
}

fn score(points: Read<'_, u8>) -> Visual<'_> {
    text(points.to_string()).font(Font::baked_charset("0123456789"))
}

pub fn program() -> Program<u8, Msg> {
    let board = world::PanelOptions::new().resolution([180, 96]);
    Program::new(|| 0, update)
        .screen("match", |points| {
            column([
                score(points).into_view(),
                button("Add point").enabled(*points < 99).on_press(Msg::AddPoint),
            ]).gap(8)
        })
        .hud("score", HudPlacement::default(), score)
        .world("board", move |points| world::panel_with(
            column([score(points).into_view(), button("Edit").on_press(Msg::Edit)]).gap(8), board
        ))
}

fn main() -> Result<(), EngineError> {
    let app = program();
    app.validate()?;
    let mut game = app.store();
    let other_game = app.store();

    let commands = game.update(&app, Msg::Edit).expect("model update");
    commands.validate(&app, app.surface("board")?.id())?;
    assert_eq!(commands.into_iter().next(), Some(Command::OpenPage("match".into())));
    assert_eq!(*game.model(), 0);
    assert_eq!(game.revision(), 0);

    let _ = game.update(&app, Msg::AddPoint).expect("model update");
    assert_eq!(*game.model(), 1);
    assert_eq!(game.revision(), 1);
    assert_eq!(*other_game.model(), 0);
    Ok(())
}
```

The `main` function tests two decisions directly. `Edit` requests navigation without waking other players. `AddPoint` requests a write only while the score is below 99. A direct `Store::update` returns commands to its caller. In a running app the host stages and validates the whole batch before publishing a new score.

### Try the same program in the workbench

In the Audio panel preview project, copy everything above `fn main` into `src/score.rs`. In `src/main.rs`, replace `mod audio;` with `mod score;` and pass `score::program()` to `Workbench::program`. Keep the CLI’s existing `main` function.

Run `cargo run -- preview`. Select **board** in **Views**, press **Edit**, then press **Add point**. Select **score** and **board** to confirm that both display `1`. Switch players to inspect the same score from another connection.

On Pumpkin, keep one `ProgramHost` per match. Mounting `match`, `score` and `board` through that host shares the model. The plugin still chooses which players see the HUD, who may edit and where to place the board.

## Check the bindings

`Program::validate` checks registrations without constructing every model and view. When a surface resolves, Forma checks its actual bindings, including inactive width alternatives. An unsupported binding or paint feature produces `EngineError::Unsupported` with the node path, feature and surface.

The button below works on a screen. Reusing it in a native dialog would leave **Details** unreachable because the dialog only supports primary confirmation. This test catches the problem before starting a server.

```rust
use forma::prelude::*;

fn actions(_: Read<'_, ()>) -> View<'_, &'static str> {
    button("Join").key("join").on_press("join").on_secondary("details")
}

let app = Program::new(|| (), |_, _, _| {})
    .screen("lobby", actions)
    .native_dialog("invite", NativeDialogMode::Snapshot, actions);
app.validate()?;
let session = Session::default();
let _ = app.surface("lobby")?.resolve(&(), app.appearance(), &session)?;
let invite = app.surface("invite")?.resolve(&(), app.appearance(), &session);
assert!(matches!(invite, Err(EngineError::Unsupported { node, .. }) if node == "join"));

let dialog = row([
    button("Join").on_press("join"),
    button("Details").on_press("details"),
]);
let _ = dialog.resolve_for(app.appearance(), session.viewports(), Capabilities::NATIVE_DIALOG)?;
# Ok::<(), EngineError>(())
```

Give an essential action a reachable control on every surface, as the two-button dialog does here. Some enhancements can disappear without changing the action. `.optional_tooltip(...)` omits a hint on a surface without hover. `.optional_focus_group()` groups controls only when the host supports keyboard navigation. Use `.tooltip(...)` and `.focus_group()` when those capabilities are required.

`View::resolve` alone checks a fresh screen. Use `Surface::resolve` for a registered surface or `View::resolve_for` when testing capabilities directly.

## Localized views

Register a Fluent catalog with `Program::localization`. Use typed messages directly in widgets, such as `text(strings::members(party.count))`. A localized form receives a `Localizer` for its title, field labels and buttons. Keep the submission keys stable across languages.

Run `cargo run -p forma-localization -- preview` to compare the same world panel in English and Arabic. The `examples/localization` walkthrough covers catalog generation, font preparation, right-to-left layout and language preferences per connection.

## Declare a world

A fixed panel can borrow its content from the application model. Its resolution is independent of its physical width.

```rust
use forma::prelude::*;

let app: Program<String, ()> = Program::new(|| "Leaderboard".to_owned(), |_, (), _| {})
    .world("ranking", |title| {
        world::panel_with(
            text(title.model().as_str()),
            world::PanelOptions::new().width(2.5).resolution([320, 180]),
        )
    });
app.validate()?;
# Ok::<(), EngineError>(())
```

In Pumpkin, mount this panel with `ui.place_world(host.world("ranking", &world)?.position([100., 64., 200.]))?`. Keep the returned handle to change the scene origin or visibility.

Combine items, blocks and panels with `world::group`. Pumpkin uses native display entities. Each panel follows the observer’s locale, theme and viewport. Give each panel its own key so reordering preserves its local controls.

The browser uses WebGL2 for world hierarchies. Drag to orbit, use Ctrl-wheel to zoom and click an object or embedded control. Register preview geometry with `Workbench::preview_glb` or `Workbench::preview_model`.

```rust
use forma::prelude::*;

fn showroom(title: &str) -> WorldView<'_, ()> {
    world::group([
        world::block("minecraft:oak_planks").key("base"),
        world::item("minecraft:diamond")
            .identity("product")
            .position([0., 1., 0.])
            .scale(0.8)
            .transition(Motion::ease_out_ms(300))
            .on_press(()),
        world::panel(text(title)).position([0., 1.8, 0.]),
    ])
}
```

Use `.key()` for sibling reordering and `.identity()` for moving between parents. A `SpatialId` is local to one instance and expires upon removal. Group viewers by an equality key with `world::variant`. A nested `world::for_viewer` receives only the viewers selected by its enclosing group.

### Reuse a subtree

Keep the audience selection outside the cached child. This example updates a scoreboard independently of the item rotation. The dependency covers the displayed score and the message returned on press.

```rust
use forma::prelude::*;

fn exhibit(score: u32, yaw: f64) -> WorldView<'static, u32> {
    world::group([
        world::memo(score, move || {
            world::panel(text(score.to_string())).on_press(score)
        }).key("score"),
        world::item("minecraft:diamond")
            .position([0., 1., 0.])
            .rotation([yaw, 0., 0.])
            .transition(Motion::ease_out_ms(200))
            .motion_hit(world::MotionHit::Follow)
            .on_secondary(move |_| score),
    ])
}
```

### Move a value between regions

The source supplies an owned value. The destination borrows it to construct a message. In this example a group can carry several visual children. The destination accepts only a captured `u32`. The application can use a domain-specific ID type instead.

```rust
use forma::prelude::*;

fn station(id: u32) -> WorldView<'static, u32> {
    world::group([
        world::group([world::item("minecraft:diamond")])
            .identity(format!("sample-{id}"))
            .shared_element(format!("transfer-{id}"))
            .hit_shape(world::Shape::Box([0.5; 3]))
            .pickable_with(id),
        world::region(world::Shape::Box([1.0, 0.15, 1.0]))
            .position([2.0, 0.0, 0.0])
            .on_drop_typed::<u32>(|_, sample| *sample),
    ])
}
```

After accepting a drop, remove the source and declare the destination in the same model update. Give the destination the same shared element key. Each observer who saw the source can see a continuous move. Use a different logical identity for the new owner. Keep the shared element key unique among objects visible to each login.

For a public entrance, supply an offset relative to the target pose. An observer without the source sees this entrance, even when another observer sees the private path.

```rust
use forma::prelude::*;

let offset = world::Transform3::new([0., 0.3, 0.], [0.; 3], 1., [0.; 3])?;
let public: WorldView<'_, u32> = world::item("minecraft:diamond")
    .identity("display")
    .shared_element("transfer-42")
    .enter_from(offset)
    .transition(Motion::ease_out_ms(250));
# Ok::<(), Box<dyn std::error::Error>>(())
```

### Commit a personal object to a shared station

The owner can pick up the item on the left. Everyone sees the station on the right. The application checks the acting player and the latest station state before accepting the drop. One write removes the personal source and publishes the shared destination.

```rust
use forma::prelude::*;

#[derive(Clone, Observable)]
struct Station {
    owner: PlayerId,
    occupied: bool,
}

fn station(owner: PlayerId) -> Program<Station, u32> {
    Program::new(
        move || Station { owner, occupied: false },
        |state, _, _| { state.set_occupied(true); },
    )
    .admit_input(|state, ctx, id| {
        !state.occupied && *id == 42
            && ctx.viewer().is_some_and(|v| v.player == state.owner)
    })
    .world("station", |state| {
        let personal = world::for_viewer(move |viewer| {
            if viewer.player == *state.owner() && !*state.occupied() {
                world::item("minecraft:diamond")
                    .identity("inventory-item")
                    .shared_element("sample-42")
                    .position([-1., 0., 0.])
                    .pickable_with(42_u32)
            } else {
                world::group([])
            }
        });
        let station = if *state.occupied() {
            world::item("minecraft:diamond")
                .identity("display-item")
                .shared_element("sample-42")
                .transition(Motion::ease_out_ms(250))
        } else {
            world::group([
                world::block("minecraft:stone").position([0., -0.75, 0.]),
                world::region(world::Shape::Box([1., 0.5, 1.]))
                    .on_drop_typed::<u32>(|_, id| *id),
            ])
        };
        world::group([personal, station.position([1., 0., 0.])])
    })
}

let app = station(PlayerId(1));
app.validate()?;
# Ok::<(), EngineError>(())
```

The owner sees the transfer from the held pose. With no public offset configured, other viewers see the item appear at the station. Keep authoritative checks in the application even if the client never offers an invalid target. Admission covers mounted input and native form responses. Direct updates and timers need their own business validation.
