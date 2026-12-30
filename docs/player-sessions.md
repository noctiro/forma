# Player sessions

[Documentation](README.md) · [Plugin setup](plugin.md) · [Rust API](README.md#api-reference)

Choose who owns the data when you create a `ProgramHost`. Choose who can see and interact with a surface when you mount it. A shared score can appear on every player’s HUD while each player keeps an independent scroll position.

| Goal | How to do it |
| --- | --- |
| Keep settings private | [Create a host for each player](plugin.md#mount-a-program) and reuse it when they reopen the page. |
| Share a score | [Create one host](#reuse-work-across-players) and mount its views for multiple players. |
| Personalize a shared view | Select a [theme](#player-appearance) and [language](#player-languages) for each viewer. |
| Let players scroll independently | Use a [managed viewport](#scrollable-world-panels) in the panel. |
| Control a mounted surface | Use [handles](#direct-screens-and-handles) and [timers](#page-lifetime-and-timers). |
| Understand update traffic | Check [what Minecraft receives](#what-minecraft-receives) for each surface. |

## Reuse work across players

For shared state, create one host when the plugin loads and keep it in plugin state. The [matchday demo](../examples/demo/src/matchday/mod.rs) registers a screen, a HUD and two world surfaces. These calls mount the screen, the HUD and one board on the same host.

```rust
let host = ui.program(matchday::program())?;
ui.open_page(player, host.page("match")?)?;
let hud = ui.show_hud(player, host.hud("score")?)?;
let board = ui.place_world(host.world("board", &player.world())?.position(center).scale(3.6))?;
```

The page belongs to a player. The board belongs to a world. Its placement defines the origin of the hierarchy. A single untranslated panel is centered there. Configure rotation, audience and operator access before placement. See [world placement](../examples/demo/src/plugin/surfaces.rs) and [world interaction rules](rendering.md#world-panels).

Opening or closing the editor returns a navigation command without writing the score. Other players’ HUDs stay idle. Two players can both see 1–0 and press the same minus button. The [score reducer](../examples/demo/src/matchday/mod.rs) computes the next score from `read()` and calls `set(next)`. The first message takes the score to 0–0. The second leaves the revision unchanged. Both messages still go through permission and command checks.

Use `ui.program_with(program, handler)?` for server-specific effects. The handler receives an `EventContext` and the typed effect. Use `Workbench::program_with` to simulate the same operation in a preview.

Use `ProgramHost::filter_messages` before creating any mounts to check player permissions on each message. Returning `false` skips the update and its effects. This covers actions reached from panels, screens, forms and timers. Visibility, panel input and modifying the underlying model are independent decisions. `WorldHandle::set_access` changes visibility and panel operators in one update.

### Reuse a view declaration

Sharing a host shares the model. Use `SurfaceSpec::memoized` to let the host also reuse a pure view declaration. The following registration assumes an existing `layout` and view functions.

```rust
let program = Program::new(initial, update)
    .hud(SurfaceSpec::memoized("hud"), layout, public_hud)
    .screen("menu", menu);
let app = ui.program(program)?;
```

On each connection, use `ui.show_hud(player, app.hud("hud")?)?`. Equivalent mounts of the public HUD can reuse the resolved declaration and prepared frame. A plain `.screen("menu", menu)` on this host still reads the same public model. To show personal settings, open the screen from that player's settings host.

| Declaration | Work shared within one Forma client |
| --- | --- |
| Plain surface or `State::bind` | Each mount calls its view function. Equal live declarations can reuse a prepared frame. |
| `SurfaceSpec::memoized("hud")` | Equivalent sessions on one host also share view construction and pure message bindings for a model snapshot. |
| [Static layer](../crates/forma/guide/resources.md#precompute-a-decorative-layer) | The pack supplies the local drawing commands for every placement, including in personal views. |

Use `SurfaceSpec::memoized` only when the view and its bindings depend entirely on the immutable model, theme and session. Keep time, randomness, player identity, permissions and side effects in the model update or event handler. The host can skip a view call on a cache hit. Custom layout callbacks run separately. Forms keep their own submission state.

[Observable field getters](../crates/forma/guide/model.md#choose-the-update-granularity) let even a plain program surface skip changes to unrelated fields. When a view switches branches, Pumpkin follows the fields read by the new branch. If building that declaration fails, the next model change retries it. A successful read restores field filtering.

Each mount keeps its own session. A local scroll updates only the affected page. Opening a new page creates a fresh session and saves the previous one in navigation history. See [frame preparation and ownership](internals.md#sharing-a-prepared-frame) for the worker and lifetime rules.

## Player appearance

Register presets and a pure `theme_for_viewer` selector on the program used for both packaging and mounting. The [Design model](../examples/design/src/model.rs) keys design choices and control values by `PlayerId`. Its [Pumpkin plugin](../examples/design/src/plugin.rs) drops the session on disconnect. Persist the settings in plugin data to keep them across reconnects or server restarts. A shared declaration requires matching theme preferences as well as equivalent sessions and model snapshots.

Every panel follows its observer’s language, theme and accessibility preferences. Hover, press and tooltip changes stay private. Include fonts and images for every registered preset in the resource pack.

## Validate an application action

Use `Program::admit_input` for a rule that depends on the application model and should run in both hosts. The predicate receives the current model, update context and borrowed message. A false result rejects staging before the reducer writes state. A rejected drop leaves the object held while its source remains valid. Timers and animation notifications have separate lifetimes and skip this predicate.

Use the connection from the context for permissions. Treat a typed payload as an object reference and check that it is still movable. A plugin can also apply its server-side message filter before staging. See [world ownership](world-architecture.md#ownership-and-lifetime).

## Scrollable world panels

Each connection has an independent viewport. The [component guide](../crates/forma/guide/scrolling.md) includes a complete roster example.

The adapter checks pack readiness, visibility, operator access, reach, front face and block occlusion. A foreground page takes priority. A fixed panel can scroll without clickable rows. Java sends selected hotbar slots for wheel and number-key changes, so the server cannot distinguish them. One slot moves 24 logical pixels. Sneaking selects horizontal movement. At an end stop, the game keeps the selection change. Scrolling does not capture player movement.

A personal frame is created when a viewer needs different content. Leaving range releases the display entities, frame and plugin bindings. The connection retains its positions for re-entry. Disconnecting, losing audience access or removing the panel discards them. The [world runtime](../crates/pumpkin/src/world/viewer.rs) handles geometry and numbered actions. The owning plugin builds typed bindings and applies messages.

For a two-player check, place a fixed panel with a list longer than its viewport and give both players operator access to it.

1. Scroll from the first player and confirm that the second player’s position stays unchanged. Hover a control with a tooltip and check that only the first player sees the hint.
2. Scroll each player to a different row. Open a foreground screen for one player. The other player should still be able to scroll the panel.
3. Move out of range and return. Check that the position survives. Reconnect and confirm that the new connection starts at the declared position.
4. Aim through a solid block or from the back of the panel. Scrolling should change the hotbar selection and leave the list in place.

## Player languages

Attach a [compiled catalog](../examples/localization/README.md) with `Program::localization`. Forma reads the Minecraft locale on mounting and observes client language changes. Return `Command::SetLocale` to change a preference for one connection on this host. Clones of the same host share the preference. A newly created host inherits the plugin default until a player makes a choice.

For a custom mount, use `ui.localizer(player, &strings::CATALOG)?`. Set a default per login with `ui.set_locale(player, preference)?`. Use `ui.on_locale_change` to update custom state that caches a resolved language. Persist a choice in plugin data if it should survive reconnects.

World panels always use each observer’s negotiated language and theme. Forms retain the labels and input mapping sent when they opened.

## Direct screens and handles

For a custom host or live native dialog, the Pumpkin adapter also accepts resolved `Node<A>` declarations through `Page::screen`, `Page::native_dialog` and `Hud::new`. Use `WorldPlacement::view` for a static spatial declaration. Import screen and handle types from `forma_pumpkin::prelude` and resolved drawing types from `forma::drawing`.

Use `State::bind` to derive a node from a snapshot or `State::try_bind` for fallible drawing. `State::set` publishes only when the value changes. Repeated publications before the next tick share one pending render. `State::read` releases the lock before calling the reader.

For a HUD that shows whole seconds, keep the precise clock in the game and publish only the number the HUD displays. Create the state once and reuse it across samples.

```rust
let seconds = ui.state(0_u64);
let clock = Hud::new(seconds.bind(|n| Node::text("elapsed", n.to_string())));
let handle = ui.show_hud(player, clock)?;

// In the timer callback, elapsed is a Duration.
seconds.set(elapsed.as_secs());
```

`set` compares the old and new values with `PartialEq` before scheduling any bindings. Include every value the view or its actions depend on. If a binding also reads external data, use `replace` to refresh it even when the stored value is equal.

Configure presentation before attaching `.on_action(...)` to a screen. Use `Page::native_form_actions(form, submit, cancel)?` for a shared action enum or `Page::native_form(form)?` for separate callbacks. The [demo session](../examples/demo/src/plugin/session.rs) exercises this API.

`ctx.player` identifies the player who acted. Match `ctx.input()` on the same `Input` used in a workbench callback. A press includes its button, modifiers, local pixel and allocated size. A drag includes its phase, the original local press point, the current local position and the control size. `ctx.local()` returns the press point or current drag position. Keyboard confirmation has no pointer position.

A submitted form produces `Input::Submit(values)`. Read the typed fields with `ctx.input().values()`. Dismissing the form produces `Input::Cancel`. A scheduled callback receives `Input::Timer`. Use `ctx.open_page` to open a foreground screen for the player and `ctx.close` to close the originating surface, which may be shared.

### Page lifetime and timers

Handles are weak references. Dropping a handle leaves the surface running. `close` is idempotent. Use `replace` to present another screen. Replacing a screen keeps the camera and pointer position, clears pending clicks and drags, and applies the new screen's initial focus.

The [mount](../crates/pumpkin/src/api/mount/mod.rs) waits for the resource pack before presenting its first frame. Bound content is read again when the pack is ready. The pending screen is discarded if another screen has taken its place.

Use `PageHandle::after` for one callback on a screen or live native dialog and `HudHandle::after` for a HUD. The delay starts at first presentation if the pack is still loading. A later call replaces the callback. Calling `cancel_after` or closing the mount clears it. A HUD's callback still runs while a screen hides its drawing. The [music player](../examples/demo/src/plugin/surfaces.rs) uses this to keep time across menu changes.

For several independent delayed messages, use [program commands](../crates/forma/guide/interaction.md#run-a-command-after-updating) on a screen or live native dialog.

The program host moves timer messages into `update` without requiring `Clone`. Consecutive `Command::After` commands share one wake for the earliest deadline. Replacing or closing the screen cancels pending delivery.

A world control can return `Command::After` without opening a page. Pumpkin ties the message to the initiating login and session. Leaving range preserves the deadline. Disconnecting or losing audience access invalidates it. The callback receives `UpdateContext::World` with a personal scope.

HUD and world panel handles support `hide` and `show`. Disconnect releases player surfaces. A panel lives until closed, its world is released or the plugin unloads. The demo explicitly removes panels owned by a departing player.

## What Minecraft receives

Forma can update layout and input independently of network output. The unit of a visual update depends on the Minecraft presentation.

| Presentation | When something changes |
| --- | --- |
| Screen and HUD | Visible layers compose into one [title](../crates/pumpkin/src/screen/compositor.rs). A changed composition replaces the title. Equal content skips the send. |
| Pointer, focus corners and pressed state | A separate [subtitle](../crates/pumpkin/src/screen/draw.rs) can change while the title stays in place. Opening a tooltip can also change the title. |
| World panel | Each depth plane uses its own [text display](../crates/pumpkin/src/world/display.rs). An existing plane receives text metadata only when its glyph stream changes. Adding or removing planes changes the entities. |
| Timed native dialog | Changed content, height or input revision sends a [replacement dialog](../crates/pumpkin/src/runtime/update.rs). Each action must refer to the published revision. |

The [packet encoder](../crates/pumpkin/src/text.rs) borrows glyph runs and writes Java NBT directly into the title or entity metadata buffer. Players with the same ordered title segments can [share encoded bytes](rendering.md#screens-and-huds). Each connection still has its own queue and protocol conversion. Dialog components use the same field definitions and own their payloads.

The preview can [request pixel rectangles](preview-sessions.md#reuse-a-pixel-buffer). Minecraft titles and dialogs carry complete components. A small rectangle in the preview therefore does not predict the number of network bytes.

## World session lifetime

A login can keep its viewport while temporarily out of range. Losing audience membership retires the login’s state for that placement. Losing operator permission ends interaction while permitted viewing can continue. Regranting access requires a new input publication. A model can outlive all these events.

Use the logical panel namespace when addressing a control. Keep physical canvas identifiers inside the adapter. See [panel state and resource ownership](world-architecture.md#panel-state-and-resource-ownership).
