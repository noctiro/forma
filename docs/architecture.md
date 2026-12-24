# How a Forma UI works

[Run the scoreboard](../crates/forma/guide/surfaces.md#share-a-model-across-surfaces) · [State ownership](#where-state-belongs) · [Deployment](#preview-package-and-deploy) · [Engine internals](internals.md)

Alex adds a point on the score editor. Sam’s HUD and the world board show the new score. Only Alex has the editor open. **The match owns the score. Each player owns their page, focus and navigation history.**

## From a program to a running UI

A `Program` defines the initial model, update function and named surfaces. A **surface** presents the model as a screen, HUD, world, dialog or form. A **host** runs the program and owns a `Store` containing the current model. Each live presentation of a surface is a **mount**.

```mermaid
flowchart TD
    program["Program · initial score, update, surfaces"] --> host["Host for one match"]
    host --> store["Store · current score"]
    store --> editor["Screen · Alex edits"]
    store --> hud["HUD · Sam watches"]
    store --> board["World panel · nearby players watch"]
    editor -->|AddPoint| update["update"]
    update -->|changes score| store
    board -->|Edit| update
    update -->|OpenPage for the player who clicked| editor
```

Create one host per match. Mount all three surfaces through it. A second host starts a separate match with its own score.

## What you write

The [scoreboard program](../crates/forma/guide/surfaces.md#share-a-model-across-surfaces) uses `Program<u8, Msg>`. The `u8` stores the score. `Msg` describes the two player actions.

| Message | Model change | Host command |
| --- | --- | --- |
| `Msg::AddPoint` | Increment the score up to 99 | None |
| `Msg::Edit` | None | `Command::OpenPage("match".into())` opens the editor for the player who clicked the board. |

The editor combines a passive score label and a button in a column. `score` returns a `Visual` for the HUD. `.into_view()` lets the editor reuse it alongside a control that emits `Msg`.

```rust
column([
    score(points).into_view(),
    button("Add point").enabled(*points < 99).on_press(Msg::AddPoint),
]).gap(8)
```

The view derives the button’s enabled state from the score. `update` enforces the same limit for messages from any source.

## Follow one click through a frame

1. **Declare.** The editor reads 98 and returns a `View` with **Add point** enabled.
2. **Resolve.** Forma selects the observer’s [design](../crates/forma/guide/layout.md#start-from-a-design-system) at the surface boundary, then applies theme, locale and surface capabilities. It separates the controls into an owned tree and a [table of actions](../crates/forma/guide/resolution.md).
3. **Lay out and draw.** Layout assigns rectangles. The renderer uses them for both pixels and hit regions. The host publishes the frame with its bindings.
4. **Dispatch.** Alex clicks the button. The host checks that the target still belongs to the current mount and frame. The binding produces `Msg::AddPoint`.
5. **Update.** The host runs `update`, validates any returned commands and accepts the change. All three surfaces now read 99. The editor disables the button. Sam keeps the same page and focus.

[Check the next frame in a Rust test](../crates/forma/guide/testing.md#click-a-control-and-verify-the-next-frame) or [inspect its hit regions in the browser](preview.md#inspect-a-frame).

## Where state belongs

| Value | Owner | Lifetime |
| --- | --- | --- |
| Shared score | One `Store` in the match’s `ProgramHost` | Until the host is dropped or the match resets |
| Personal settings | A host per connection, or an entry keyed by `ConnectionId` | Until the plugin clears it on disconnect |
| A preference that survives reconnects | An entry keyed by `PlayerId` | While the host lives. Save it in the plugin for persistence across restarts. |
| Pending work for one opening | The `WindowId` returned by `UpdateContext::window()` | A new mount or connection gets a different window, including on `Back`. |
| Focus, control drafts and scroll position | The page’s `Session` and stable control keys | `Back` restores the saved session. A new mount starts fresh. |
| Board visibility and edit permissions | The plugin’s panel access rules and message filter | Checked on the server |

Both `Program::with_context` and `Program::with_model` identify who sent a message. Choose `with_model` when a message can return commands without changing shared data. In the scoreboard, `Edit` opens one player’s page and `AddPoint` writes to the match.

A viewer-specific builder such as `screen_for_viewer` identifies who reads the result. In the [two-player lobby](../crates/forma/guide/players.md), a click changes Alex’s checkbox and the shared count. Sam’s checkbox stays off.

## Choose the right surface

| Need | Surface | How it opens on Pumpkin |
| --- | --- | --- |
| Custom pointer input, dragging or keyboard navigation | Screen | `ui.open_page(player, host.page(id)?)?` |
| Minecraft’s cursor and primary actions | Native dialog | Same foreground slot as a screen |
| Text entry or typed fields | Native form | Same foreground slot as a screen |
| A passive overlay during play | HUD | `ui.show_hud(player, host.hud(id)?)?` |
| Panels, items and blocks in a dimension | World | `ui.place_world(host.world(id, world)?.position(center))?` |

`Command::OpenPage` navigates between foreground pages. HUDs and boards stay mounted independently. A [modal](../crates/forma/guide/overlays.md#confirm-a-destructive-action) blocks input behind it within the current page.

Panels use the observer’s preferences and retain independent scroll positions. Use `world::for_viewer` for player-specific business data.

## Compose a world

The board above is a world with one panel. A world builder can also return an item, a block, a region or a group of components. Any node can have children. Use a group to move several visuals together. Give the group a hit shape when the assembly should act as one object.

A panel embeds a normal two-dimensional view. Layout measures the controls in logical pixels. The panel converts this measurement to a physical extent. Spatial layout then places the panel alongside the other objects. Moving the group changes the world pose while the controls retain their local coordinates.

A shared store can drive several placements. Use a single placement when users should move objects between regions. Use separate placements when the worlds need independent lifetimes, access rules or playback controls. See [world design and implementation boundaries](world-architecture.md).

## Extend the editor

| Change | Implementation |
| --- | --- |
| Add teams | Give each row a [stable team key](../crates/forma/guide/resolution.md#follow-a-row-through-a-reorder). Use [`View::map`](../crates/forma/guide/components.md#reuse-one-component-in-several-places) to attach the team ID to a child’s message. |
| Fit a narrow panel | Use [`at_width`](../crates/forma/guide/layout.md#adapt-to-the-width-the-parent-assigns) to switch layouts while reading the same model. |
| Edit a team name | Open a [native form](../crates/forma/guide/native.md#handle-submission-and-cancellation). Update the model on submit and preserve the name on cancel. |
| Save a match | Define the request type `E` in `Program<S, M, E>`. Return [`Command::External`](../crates/forma/guide/interaction.md#run-a-command-after-updating). Handle it in `ui.program_with` on Pumpkin and [simulate it with `Workbench::program_with`](../crates/forma/guide/testing.md#simulate-an-external-action-and-a-timer). |

## Preview, package and deploy

Keep the model, messages, views and `program()` in one Rust module. The preview CLI and the plugin call the same `program()` and each creates its own store.

1. [Preview](preview.md#run-a-preview) with `Workbench::program`. Switch players and compare the score on all three surfaces.
2. [Prepare resources](preview.md#validate-and-build-a-resource-pack). `Font::baked_charset("0123456789")` prepares every digit even when the score starts at zero. Register [conditional content](../crates/forma/guide/resources.md#include-states-the-first-frame-cannot-show) with `Program::sample`. Run `cargo run -- check --full` in the project.
3. [Build the plugin and matching resource pack](plugin.md#build-and-install-a-bundle) with `cargo run -- package`. The client installs the pack once. The server runs callbacks and sends [display updates](player-sessions.md#what-minecraft-receives) as the score changes.

## Find the same design in the Demo

Run `/forma demo match` on Pumpkin for the shared two-team score. The dashboard’s **Match control** card uses a separate personal match.

[Match program](../examples/demo/src/matchday/mod.rs) · [Team controls](../examples/demo/src/matchday/controls.rs) · [Host and permissions](../examples/demo/src/plugin/mod.rs) · [HUD and board mounts](../examples/demo/src/plugin/surfaces.rs)
