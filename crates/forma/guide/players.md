# Shared data and personal views

When Alex checks **I am ready**, both players should see one ready player. Sam’s checkbox should stay off. Store a set of `PlayerId` values in one shared lobby and use its length as the count.

## Choose an owner for each value

| Value | Owner | Lifetime |
| --- | --- | --- |
| Lobby membership and total | The lobby’s model | Until the host is dropped or you clear the data |
| A preference for one player | Model entry keyed by `PlayerId` | Can survive a reconnect while that host lives |
| A choice specific to this login | Entry keyed by `ConnectionId` | Clear it when the connection leaves |
| Work tied to one opening of a surface | `WindowId` from `UpdateContext::window()` | Expires on close or reconnect, even when history restores the session |
| Scroll position and focus | The surface’s `Session` | A page in history can restore them on return |
| Location and visibility of a board | The plugin’s world panel handle | Until removed, the world is released or the plugin unloads |

## Identify the player at both ends of a click

`screen_for_viewer` identifies the player reading the screen. The reducer receives the initiating viewer in `UpdateContext`. The set retains disconnected players so readiness survives a reconnect.

```rust
use forma::prelude::*;
use std::collections::BTreeSet;

pub type Lobby = BTreeSet<PlayerId>;

#[derive(Clone)]
pub enum Msg { Ready(bool) }

fn update(ready: &mut Transaction<'_, Lobby>, Msg::Ready(value): Msg, context: UpdateContext) {
    let Some(viewer) = context.viewer() else { return };
    if ready.read().contains(&viewer.player) == value {
        return;
    }
    if value {
        ready.edit(|set| set.insert(viewer.player));
    } else {
        ready.edit(|set| set.remove(&viewer.player));
    }
}

fn lobby(ready: Read<'_, Lobby>, viewer: Viewer) -> View<'_, Msg> {
    column([
        row([text("Ready players"),
             text(ready.len().to_string()).font(Font::baked_charset("0123456789"))]).gap(8),
        checkbox("I am ready", ready.contains(&viewer.player), Msg::Ready).key("ready"),
    ]).key("lobby").gap(12)
}

pub fn program() -> Program<Lobby, Msg> {
    Program::new(Lobby::new, update).screen_for_viewer("lobby", lobby)
}

fn main() -> Result<(), EngineError> {
    let app = program();
    app.validate()?;
    let mut state = app.store();
    let _ = state.update(&app, Msg::Ready(true)).expect("model update");
    assert!(state.model().is_empty());

    let alex = Viewer { player: PlayerId(1), connection: ConnectionId(10) };
    let sam = Viewer { player: PlayerId(2), connection: ConnectionId(20) };
    let event = UpdateContext::Mounted {
        viewer: alex, surface: "lobby".into(), mount: MountId(1),
        session: SessionId(1), source: UpdateSource::Input,
    };
    assert_eq!(event.window(), Some(alex.window(MountId(1))));
    let _ = state.update_with(&app, Msg::Ready(true), event.clone()).expect("model update");
    let repeated = state.stage(&app, Msg::Ready(true), event)?;
    assert!(repeated.store.is_none());
    assert_eq!(state.model().len(), 1);
    assert!(state.model().contains(&alex.player));
    assert!(!state.model().contains(&sam.player));

    let surface = app.surface("lobby")?;
    let session = Session::default();
    let alex_view = surface.compose_for(state.model(), app.appearance(), &session, Some(alex))?;
    let sam_view = surface.compose_for(state.model(), app.appearance(), &session, Some(sam))?;
    assert!(alex_view.children[1].state.checked);
    assert!(!sam_view.children[1].state.checked);
    Ok(())
}
```

`Store::update` supplies `UpdateContext::Direct` with no viewer, so the guard ignores the first message. `update_with` simulates Alex’s click. On Pumpkin the host supplies the IDs. Use `ProgramHost::filter_messages` for server-side permission checks.

`Program::new` lets the reducer check the current value before requesting a write. A repeated click or a navigation command can read the model without copying the lobby, advancing its revision or waking the other players.

For a large collection like this lobby, check one entry with `read()` before calling `edit`. For a small model such as a team score, compute the next value and call `set(next)`. It returns `true` if the model changed. You can still return a command, such as closing the editor, when the score stays the same.

## Check with two players

In the preview project, copy the code above `fn main` into `src/lobby.rs`. In `src/main.rs`, replace `mod audio;` with `mod lobby;` and `audio::program()` with `lobby::program()`. Run `cargo run -- preview` and use the workbench’s player selector.

| Action | Count | Current player’s checkbox |
| --- | --- | --- |
| Start as player 1 | 0 | Off |
| Turn on **I am ready** | 1 | On |
| Select player 2 | 1 | Off |
| Turn on **I am ready** | 2 | On |
| Return to player 1 and turn it off | 1 | Off |
| Select player 2 and choose **Reconnect** | 1 | On |
| Reset the entire workbench | 0 | Off |

For an online-only count, remove the player’s entry on disconnect. Changing the key to `ConnectionId` alone leaves old entries in the set.

## Personalize other surfaces

Use `hud_for_viewer` for a personal overlay and `world::for_viewer` for player-specific data in a world. Panels automatically follow the observer’s appearance and language.

`native_dialog_for_viewer` and `native_form_for_viewer` receive the viewer when building the page. For translated field labels, use `native_form_localized_for_viewer`. Keep the field keys stable. A form already on screen retains its opening language and bindings. Viewer-specific declarations bypass shared view memoization. Use an ordinary surface when the output is identical for all players.
