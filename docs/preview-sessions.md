# Preview sessions

[Documentation](README.md) · [Using the workbench](preview.md) · [Rust API](README.md#api-reference)

Use this reference when writing a custom preview, testing player input from Rust or consuming frames outside the browser. For a local development server, start with [Run a preview](preview.md#run-a-preview).

[Session ownership](#session-ownership) · [Players and timing](#player-slots-and-timing) · [Navigation](#navigation-in-the-workbench) · [Input](#route-input) · [Server limits](#native-server-lifetime) · [Pixel buffers](#reuse-a-pixel-buffer) · [Benchmarks](#measure-session-updates)

## Session ownership

Live and offline previews use the same [Leptos components](../crates/preview/src/web/client/workbench.rs). The [canvas](../crates/preview/src/web/client/canvas.rs) places accessible controls over the frame. The [client](../crates/preview/src/web/client/runtime.rs) queues input and ignores stale events.

| Mode | Session | [Document and assets](../crates/preview/src/web/native.rs) |
| --- | --- | --- |
| Live | One native session per server, shared by all tabs | The server renders the page once and serves a separate WebAssembly module with a content hash in its URL. |
| Offline | One session per open page | The HTML file embeds the program, browser player and assets. |

`Workbench::program` runs the same `Program` as Pumpkin. For a custom preview built from owned `Node` trees, start with `Workbench::new` and register entries directly.

The first live tab may choose a remembered entry and host motion preference. Joining tabs adopt the current player, page, clock and environment. Pausing or stepping in one tab updates all of them. Each tab controls its own backdrop, zoom, viewport, carrier grid and alpha inspection. Drafts belong to that tab and window.

The live worker advances one monotonic clock while at least one visible tab subscribes to `/api/events`. The last unsubscribe stops automatic advancement. Returning to the page resumes without counting time spent away. Offline pages drive the same simulation locally. An input arriving between two scheduled frames first accounts for the visible time already spent waiting. A timer created by that input starts at the input time, while existing timers keep their deadlines.

Drawing callbacks receive `&PreviewEnvironment`. For example, use `|env| if env.reduced_motion { still() } else { animated() }` to change the layout or assets, or `|_| draw()` for a single layout. Workbench collects resources for both branches and suppresses remaining standard motion before measuring the drawing. Native forms keep their zero-argument builders. Open forms and snapshot dialogs keep their content until reopened.

`PreviewSession::reduce_motion` sets a host constraint across player switches, reconnects and resets. Implement `PreviewState::set_environment` to store it separately from each player's preference. Report the combined result in `PreviewTiming::reduced_motion`. Business timers keep running. Use the screen's accessibility context to decide which custom post effects remain active.

| Entry | Registration | Input |
| --- | --- | --- |
| Screen | `screen` | Action handler with `ActionContext` |
| HUD | `hud` for one layer or `hud_stack` for several | Passive |
| Native dialog | `native_dialog` or `interactive_native_dialog` | Passive or primary actions |
| World | `world` | Spatial actions, pickup and embedded panel controls |
| Native form | `native_form` | `Some(FormValues)` on submit, `None` on cancel |

Use `on_reset` to clear state stored outside the program, such as a simulated server’s request log. See [Rust preview tests](../crates/forma/guide/testing.md) for dispatch, timers and pixels.

## Player slots and timing

`Workbench::program("Example", program)?.players(4)` increases the default player count from two to four. Use `PreviewSession::switch_player`, `reconnect` and `disconnect` with zero-based slots. Render after changing players and use the new generation for input. The snapshot reports the simulated Minecraft language in `clientLocale` and the program’s effective language and text direction in `locale` and `direction`.

A custom [`PreviewApp`](../crates/preview/src/app.rs) provides immutable configuration and two factories. `create_shared` initializes one model for the simulation. `connect(viewer)` creates each player's local state. Implement `PreviewState<App>` on that local type. The [Demo](../examples/demo/src/preview.rs) shares a score and keeps navigation, language and playback local.

Read the current model through `ctx.shared()`. During an action, `ctx.shared_mut()` copies the model on the first write. Returning an error discards the staged writes and the local checkpoint. Keep large values behind copy-on-write handles. Side effects outside these values, such as an external service call, cannot be rolled back.

Return absolute business deadlines from `PreviewState::timing` without drawing a view or building inspector data. Use the simulation time `ctx.now` when you create a task. Store its deadline so querying it again cannot restart it. For a duration remaining at the last local step, add it to `ctx.advanced_at`. A connection can own several independent tasks. Its accumulated step duration can include time before the newest task started. When `ctx.background()` is true, only the local business deadline matters. If that calculation reads `ctx.shared()`, a shared write rechecks the deadline before the next snapshot. An ordinary visual step never scans all idle players.

| Schedule | When it wakes the preview | What advances |
| --- | --- | --- |
| `local_deadline` | A connection has work due | The visible connection advances each step. A hidden connection receives accumulated time when due or when restored. |
| `PreviewApp::shared_deadline` | A session task is due | The host calls `advance_shared` once with the elapsed time since the last shared step. |
| `frame_update` | The visible surface needs another sample | Only the visible player renders. Use `frame_interval` to limit the rate of scrolling and interaction feedback. |

Visual delays are relative. The host converts each absolute deadline to its remaining delay and takes the minimum. A hidden game or music sequencer can wake a static foreground page. A hidden decorative animation cannot. Between frames, an unhandled input consumes elapsed time without restarting the scheduled delay or forcing a redraw. Disconnecting removes the player's deadlines. Pausing the preview stops automatic steps for everyone.

By default, the preview samples motion at the surface cadence. Use `Workbench::smooth_preview(true)` for a visual target of about 60 frames per second. Each `on_tick` hook keeps its own interval. A late wake calls each due hook once with the time since its previous call. Extra redraws for scrolling, materials or transitions do not advance the simulation early.

For a musical example, implement [`PreviewState::notes`](../crates/preview/src/app.rs) and start playback from a user action. Return `PreviewNotes` with up to eight MIDI pitches and a new ID for each attack. Keep the ID stable across repaints and return `None` to silence the player. The browser creates its Web Audio context on the first note. The [Demo](../examples/demo/src/preview.rs) schedules the next beat through `PreviewTiming::local_deadline`.

## Navigation in the workbench

The **Views** selector and `PreviewSession::open(index)` can inspect any registered surface. In a workbench callback, use `ctx.open_page(id)` to open a screen, native dialog or native form. Use `ctx.back()` and `ctx.close_page()` only on a foreground page. A world panel can open a page without joining its history.

The host assigns every snapshot a zero-based `player`, a login-specific `connection` and a `mount`. Together the last two identify a `WindowId`. The window survives player switches and repaints. Reopening the same entry changes its mount. Reconnecting or resetting changes the connection. Use `ctx.remount()` when an action or timer replaces the current view. Sidebar opens and dialog dismissal already request a fresh mount.

Every `PreviewState` implements `interaction_revision() -> u64`. Return `0` for fixed bindings. Change the value when an existing target would handle the same input differently, for example when the same button now edits a different record. The host compares the rendered input map separately. Pure animation and hover feedback should keep the revision stable. If a time sample changes a binding before the next scheduled frame, the host publishes the new generation before validating the queued input.

Native forms and snapshot dialogs keep their opening content, language and action bindings until reopened. Changing the client language updates `clientLocale` immediately. A live dialog can redraw in the new language. The browser keeps unsent field values only for the same connection and mount.

If publication fails on the same connection, the previous pixels and their animation time remain available. Input is blocked. The browser clears the old presentation, audio and scene when changing connections, even if the incoming frame fails. Retry with `render()` and use the new generation. This keeps accepted model changes and avoids repeating an action, timer or external effect.

For a custom app, implement `PreviewState::exit_native_dialog` when presenting a live native dialog. The dedicated exit bypasses the action handler. Workbench closes the page and clears history. The Demo preview returns to Home so you can keep exploring.

## Route input

Live clients send JSON to `POST /api/input`. Offline clients call the same [request handler](../crates/preview/src/protocol.rs) in WebAssembly. Use the same numeric `client` identifier for the lifetime of a document. The browser assigns a distinct ID to each live tab. Include the `connection` and `mount` of the originating snapshot even for navigation, preferences and player controls.

```json
{"client":42,"connection":1,"mount":1,"request":{"kind":"dispatch","generation":3,"index":0}}
```

The server applies input and publishes the result in one worker operation. HTTP 200 returns a snapshot. HTTP 204 indicates an unhandled input. On a 409 conflict, read the current snapshot with `POST /api/render?client=42` and discard the stale event. A failed publication may follow a committed model change. Retry publication without repeating the action. The equivalent Rust API returns `Result<Option<String>, RequestError>`.

Each visible tab subscribes to `GET /api/events?client=42`. A `revision` event signals the latest available publication. A `failed` event carries the affected connection and suspends interaction. The browser can skip intermediate notifications and fetch the latest snapshot. Use `pause` with `paused` to change the shared clock and `advance` with `millis` for a manual step while paused. The server owns automatic steps.

- Use the current `generation` for targeted input. A change to `visualRevision` alone leaves the target valid.
- Send `focus` with a target `index` when keyboard focus changes externally. The snapshot's `focused` field identifies the active control.
- Wheel over a list on a screen or world panel to scroll. Hold **Shift** for horizontal motion. `PreviewSession::scroll` takes a generation, a point and a two-axis delta in logical pixels. `PreviewSession::hover` changes canvas hover independently. A wheel event at an end stop leaves hover unchanged. The browser uses `ScrollHint::accepts` to check the top viewport and its ancestors before cancelling page scrolling. The frame performs the final hit test, including controls that block input.
- A wheel burst may arrive before the browser paints the first response. The session accepts an earlier generation only within an uninterrupted chain of wheel publications from the same client, window and point. The frontmost viewport key must still match. Direct calls to `PreviewSession::scroll` always require the current generation.
- Send `drag` with the original `generation`, target `index`, `start`, current `end` and `phase`. Start with `Start`, send zero or more `Move` samples and finish with `End` or `Cancel`. Use the snapshot returned by each phase and keep the original generation for the entire capture. The browser releases press feedback and cancels a started drag on focus loss, a hidden document, pointer cancellation, lost capture or a viewport change. Only the matching pointer or activation key releases ordinary press feedback. After a window replacement, the browser discards the old gesture locally.

The host sends `Cancel` to the active binding before parking a player, recovering the owner's session or retrying a failed frame with an active drag. Losing the owner's event subscription also triggers recovery. Use `Cancel` to discard transient edits and `End` to commit them. An accepted cancellation is never replayed on a render retry. If the handler rejects cancellation, switching players fails and the previous gesture remains active. Destroying a connection or losing the original binding drops the capture without invoking another target.
- Send `navigate` with a value from the target's `keys` list. The session checks control and page bindings, scrolling and focus movement in order. Handled input returns a snapshot. Unhandled input returns HTTP 204 or `None` in Rust.
- Send `submit` with `values` to confirm a form or `cancel` to dismiss it.

The session publishes focus, pointer state and revisions together after encoding succeeds. If rendering fails after a model update, the previous pixels can remain visible. [Input resumes after a successful frame](internals.md#application-and-host-boundaries).

## Native server lifetime

A [session worker](../crates/preview/src/server/render.rs) applies input, runs callbacks and publishes frames in queue order. The asynchronous I/O loop serves the page, module, favicon and event streams directly. It decodes and validates input envelopes before queueing the operation. The worker validates the window and generation against its current state.

Pass `client` and the required `visualRevision` to `/api/pixels` with the region `x`, `y`, `w` and `h`. A client can finish reading its last snapshot while the clock advances. The worker bounds these retained drawings to 32 clients and discards them on a window change. Each request can select a `viewport` plus `grid` and `cutoff` flags (0 or 1). Rust callers pass `PreviewRasterOptions` to `viewport_pixels_into`. HTTP 409 means the frame changed before the request was captured. Fetch a fresh snapshot before repainting. The worker captures the published drawing streams, resources and visual settings together. Background tasks [draw full-width bands](../crates/preview/src/server/pixels.rs) from this snapshot. A slow reader can keep receiving one frame while the session handles input and publishes the next one.

Each transfer reuses one buffer of up to 1 MiB, or one logical row if a row is wider. The server writes each band before drawing the next. Cancellation lets a running band finish and releases its slot without starting another. An application export runs on the session worker and returns a complete image. Supply `id`, `connection`, `mount` and `visualRevision` to `/api/export`. Only IDs advertised by the current successful publication are available. Pending changes and stale windows reject the download.

A frame that advertises downloads retains one clone of its local state. The host calls `export_rgba` on that clone only when requested, so input time sampled after publication cannot change the exported pixels. Use owned or copy-on-write export data. A clone that still reads a shared mutable buffer cannot preserve the earlier image. Frames without downloads retain no export state.

| Limit per server | Behavior at capacity |
| --- | --- |
| 32 active connections | The listener waits for a connection to finish. |
| 16 event streams | Additional streams receive HTTP 503. |
| 8 pixel or export requests combined | Additional image requests receive HTTP 503. Two requests at a time can hold image buffers through the socket write. |
| 8 queued session operations | Socket tasks wait for room in the worker queue. |

On HTTP 503, close unused tabs or wait for outstanding transfers to finish. Request reads and response writes each time out after five seconds. Pixel responses include drawing time. Event streams use a separate heartbeat.

Dropping the handle returned by `spawn` closes connections and waits for the current render to finish.

## Reuse a pixel buffer

Apply `damage` only when the displayed version equals `baseVisualRevision` and the window, viewport, scale and inspection options still match. Otherwise fetch a complete image. Display the new pixels and controls together after every region succeeds.

| `damage.kind` | Pixel work |
| --- | --- |
| `none` | Keep the previous pixels. Still apply focus, interaction state and other snapshot data. |
| `regions` | Request each rectangle in logical coordinates and replace its pixels at the scaled offset. |
| `full` | Replace the entire image. |

Focus, hover and press can reuse pixels until they change a part’s paint or show a tooltip. `PreviewSession::set_pressed` changes presentation only. Dispatch the action separately. Moving a layer invalidates its old and new bounds. Clock updates include pulsing content. Forma combines nearby rectangles to keep requests bounded and switches to a full repaint when the requested area reaches the canvas area.

In Rust, call `PreviewSession::pixels_hd` for a whole frame or `PreviewSession::pixels` for a region. Both return owned RGBA bytes. Pass the same buffer to `PreviewSession::pixels_into` on later frames. See the complete render and update sequence under `forma_preview::Workbench::into_session` in the [local API reference](README.md#api-reference).

The region uses logical pixels. Each logical pixel covers 3 × 3 physical pixels, so a 128 × 72 region needs `128 * 72 * 3 * 3 * 4` bytes. Invalid bounds or a wrong slice length leave the buffer untouched. Drawing clears the previous contents, including areas that became transparent. Discard the result if drawing fails partway through.

## Measure session updates

Run the native [Criterion benchmark](../crates/preview/benches/session.rs) from the repository root.

```sh
cargo bench --locked -p forma-preview --features build --bench session
# Isolate input updates or painted layers
cargo bench --locked -p forma-preview --features build --bench session -- "retained input"
cargo bench --locked -p forma-preview --features build --bench session -- "painted layers"
```

The benchmarks exclude HTTP and browser drawing. Only the RGBA group samples pixels.

| Group | Measures |
| --- | --- |
| Frame updates | Advance 16 ms and encode a snapshot. Compare the two eight-control cases to isolate 4 MiB of unused images. |
| Idle connections | Advance and encode a single visible control with 1, 32, 128 or 512 connected players. |
| Read-only action | Decode the current generation, dispatch a read against a 1 MiB model and publish the next frame at the same player counts. |
| Retained input | Move, hide or fade one of 400 controls with and without tooltips. |
| Painted layers | Move, redraw or fade retained tiles in 8- and 256-tile scenes. |
| Input map | Resolve 768 targets or compute their keyboard hints. |
| Local feedback | Change focus or hover and serialize the response for 8 or 768 controls. |
| Themed feedback | Alternate hover or press paints on a retained screen with 8 or 192 controls, excluding serialization and display. |
| Pending timers and timer delivery | Render with 4,096 pending messages or measure delivery separately. |
| 100k rows | Build a keyed list, resize shared rows or retain 100 snapshots. |
| World scroll | Move a 32-row hit map by 24 pixels. Compare sharing one resulting frame with independently scrolling 1, 10 or 100 frames. The benchmark excludes Pumpkin, network traffic and display entities. |
| Preview resources | Build, encode and decode the resource bundle. |
| RGBA | Compare owned output, a reusable full buffer and a reusable 128 × 72 region. |

For memory profiling, measure the [native bundle](../crates/preview/src/bundle/mod.rs) before and after dropping the atlas. Count pixel buffers separately. A 2,880 × 1,620 RGBA frame occupies 18,662,400 bytes. One server band at that width uses 1,036,800 bytes.

## Checking world isolation

Use simulated data in the trusted workbench. Compare two players, scroll one panel, pick up an assembly and switch entries. Check the other player’s panel, pose and active controls. Reconnect the first player and confirm that the previous capture and pending callbacks are gone. Repeat with the offline page. All tabs attached to one live workbench intentionally control the same simulation.

A texture upload depends on both the changed pixels and their mapping into the current atlas. When panels move between atlas rectangles, recheck texture coordinates even for a retained image.
