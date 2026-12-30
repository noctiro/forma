# Engine internals

[UI architecture](architecture.md) · [Layout and rendering](rendering.md) · [Source map](development.md)

This reference follows the work the host and engine do after you declare a program. For the application code that drives these stages, start with [one match and three surfaces](architecture.md#from-a-program-to-a-running-ui).

| Question | Read |
| --- | --- |
| How does a click update a view? | [Frame lifecycle](#frame-lifecycle) · [Identity and bindings](#identity-and-binding-lifetime) |
| Which state belongs to each player? | [Mount lifecycle](#mount-lifecycle) · [Localization](#localization) · [Scroll routing](#scroll-routing) |
| When can players share rendering work? | [Memory and updates](#memory-and-updates) · [Frame sharing](#sharing-a-prepared-frame) |
| How does a plugin get its fonts and artwork? | [Resource preparation](#resource-preparation) · [Shared runtime](#share-one-runtime-across-plugins) |

## Frame lifecycle

The [Quickstart switch](../examples/quickstart/src/audio.rs) isolates the same steps as the [score editor](architecture.md#follow-one-click-through-a-frame) on a single surface. Initialization happens when the host creates the store. A later update reuses that store.

1. **Initialize.** The host calls `program.store()`. The Audio model starts at `false`.
2. **Declare.** The host calls `view` with a borrowed `Read` handle. The switch reads `false` and the reset button is disabled.
3. **Resolve.** The host consumes the view with a theme, viewport state and [surface capabilities](../crates/forma/guide/surfaces.md). `Surface::compose` creates an owned `Node<Binding<M>>`. `Surface::resolve` also separates the layout tree from the corresponding action table.
4. **Present.** [Layout and rendering](rendering.md) produce geometry, input targets and the drawing for this surface. The host publishes them together.
5. **Dispatch.** Activating the switch emits `Msg::SetMuted(true)`. The update function changes the model. The next view enables **Reset**.

Other events can change only the local session. An update can also return commands, for example to [open a form and handle cancellation](../crates/forma/guide/native.md#handle-submission-and-cancellation).

| Type | Owner and lifetime |
| --- | --- |
| `Program<S, M, E>` | Immutable declarations, theme, initial model factory and update function. Hosts can share the declaration. |
| `Store<S>` | One model, revision and the last committed changes. `program.store()` creates a fresh instance. An accepted change increments the revision once per update. |
| `Session` | Local state for a mounted surface, including virtual viewport positions and the open popup owner. Independent of the model. |
| `View<'a, M>` | A single-use declaration. It can borrow from the current model and resolves into an owned `Resolved<Binding<M>>`. |
| `Binding<M>` | Converts an `Input` into a message, a local viewport or popup change, or an ignored event. A menu choice can close the popup and emit a message together. It can outlive the view function. `Binding::fixed()` borrows a stored message without calling an event handler. |
| `Effects<M, E>` | Ordered commands for the host. Return `()` for a plain update. |

### Theme resolution and feedback

The [font book](../crates/engine/layout/src/text.rs) registers Inter once per build catalog, then loads project fonts. It stores shaped lines and prepares glyph masks only for the build. Sealing discards the masks from the text catalog. The runtime finds a paragraph by text, typography and constraint. A complete single line can reuse its glyph ID at a new width. Wrapped and truncated text requires a matching sample.

The [theme model](../crates/engine/model/src/theme.rs) owns semantic tokens, typed style registrations and accessibility constraints. The [widget crate](../crates/widgets/src/styles.rs) supplies the built-in style types and interprets their parts. A plugin can register another Rust type without extending either crate. Cloning a theme shares its settings. The first style registration allocates the type map. Fixed styles are borrowed during resolution.

[Design implementations](../crates/widgets/src/design.rs) select structure and input when a page calls `ui.switch` or `ui.picker`. [Installation](../crates/forma/src/design.rs) binds a surface builder per distinct design type and reuses that builder across color variants. The observer's resolved root theme carries the builder index. Local style edits leave the bound UI unchanged.

`Context::local` reads a session draft at a stable owner and Rust type. Inputs produce `Response::Local` with an optional message. Successful publication drops unread drafts while late frames preserve newer requests. Explicit local samples let resource discovery compile alternate states on a cloned session without executing a callback. The anchored picker shares modal focus, dismissal shortcuts and button implementations with the rest of the design.

A [program](../crates/engine/runtime/src/lib.rs) selects the default or a registered preset and applies the viewer's preferences. Preview caches that selection for one model snapshot and viewer. The game host includes the resulting preferences in the declaration cache key. World panels also inherit each observer’s settings. The [resource pass](../crates/preview/src/workbench/build.rs) visits preset and contrast variants with the declared samples. Static layers keep their fixed design.

[Interaction patches](../crates/engine/render/src/plan/states.rs) match the owning control and each painted part by stable key. Layout measures the base once and projects distinct paint combinations on the same rectangles. Each part has at most eight combinations, including rest. The renderer shares the table across frame clones and changes fragments for the previous and next owners. The number of combinations per part is independent of the other controls.

### Surface lifetimes

A program registers five kinds of surface. A player has one foreground page, which can be a screen, a native dialog or a native form. The host mounts HUD layers independently for each player and places world surfaces in a dimension. A panel can open a page without joining its navigation history.

`CanvasFrame` is the shared drawing representation for screens and HUDs. `HudPlacement` validates passive content before placement. The screen routes pointer and keyboard input. A world panel uses a separate ray and `WorldPanelFrame`. A native dialog projects primary actions to hotspots in a `NativeDialogFrame`. A `NativeForm` sends field definitions directly to Minecraft.

### World observation and display

The following describes the current adapters. See [world architecture](world-architecture.md) for the ownership model, design constraints and remaining differences between the adapters.

A [world mount](../crates/engine/runtime/src/world/mount.rs) belongs to one store and surface. Grant a login before presenting it. Use the current connection as well as the player ID. Leaving the observation radius preserves the timeline, clears capture and drops the resolved bindings. Revocation also discards the saved instance. A later login with the same player ID needs a fresh grant.

The runtime groups equivalent theme preferences, accessibility settings, language and viewport state before resolving panels. A declaration can then split a group by a typed key or by login. Equivalent placements with the same motion history share a timeline. A late observer can join a running timeline. Each observer still gets an independent input token.

For resource-pack eligibility, the server can query geometry bounds before composing a panel. The bounds include motion envelopes. When layout or motion has no reliable finite envelope, the query stays conservative. Each published world builds its picking index on demand. Inspection includes visible decorations, while input uses the interactive candidates. Changing a presentation or capture invalidates the affected selection. Motion refits affected leaves and ancestors in the existing index. The [bounds hierarchy](../crates/engine/spatial/src/index.rs) refits shared ancestors once per batch. A separate static hierarchy tests resource interest without retaining bindings. A retained picker snapshot keeps its original volumes through copy-on-write.

Pumpkin queues delayed world messages on the placement. A message originating on a panel carries the logical namespace, connection and original session identity. Delivery resolves the current canvas, verifies the session and rechecks access. Replacing a canvas can preserve the session. Removing its namespace or revoking access retires the corresponding work. Application code sees the root mount identity. Closing a placement retires pending work and captures.

The [spatial schedule](../crates/engine/spatial/src/tree.rs) lists active nodes and descendants in parent-first order. Sampling stages all candidate transforms before publishing them. When a track completes, the scheduler removes branches that no longer move. A generation-checked reverse map finds the current traversal slot. Resolved trees record each subtree’s exclusive end, panel indices and entrance indices. The low-level scheduler accepts interleaved siblings and descendants.

The [preview adapter](../crates/preview/src/workbench/program.rs) measures and renders each panel independently. Each rectangle in the raster transport addresses a panel. The browser rasterizes panel-local pages of at most 1024 pixels per side and keeps separate caches for the two views. A stable panel can retain its baseline drawing while another animates. Scroll continuity follows panel namespaces across reordering. WebGL reuses textures when the backing canvas is unchanged and updates the atlas coordinates independently. The stage releases unused meshes and textures, including resources acquired before an upload failed. Repeated opaque and masked models can share an instance buffer. A camera change alone does not require a new matrix upload for a fixed model. The browser sends a camera ray and generation. The session checks the current ticket and dispatches to a panel using local pixel coordinates. Inspection can intersect a billboard even when ordinary input passes through it.

The [Pumpkin adapter](../crates/pumpkin/src/api/scene.rs) drives one logical mount per program placement. Each published panel has a scoped ID and its own canvas for the current login. The placement holds a copy-on-write session directory indexed by connection and logical panel namespace. A physical child borrows that scope. Matching sets of native item and block displays share trackers. Sampling supplies one changed-node set per shared timeline. A partial publication keeps unaffected members and input routes, then detaches obsolete pairings before updating a display group. A transform-only update preserves the panel document. The [panel grid](../crates/pumpkin/src/world/grid.rs) queries public cells and cells belonging to the current connection. Input gates share a picker within that connection and placement. A pending replacement disables the old snapshot. The host rechecks snapshot identity after running custom geometry outside panel locks. The shared host routes interaction entity IDs to the owning plugin. The plugin checks login, visibility, operator access, reach, block occlusion and the current spatial hit before dispatch.

### HUD projection

Layout records the viewport fit, viewport anchor and animated effect separately in `PaintOptions`. The HUD shader and preview project the same logical drawing after clipping. Only the fitted canvas participates in foreground input. A static fit has no animation clock. Preview damage accounts for the possible projections and anchors before requesting pixels.

A uniform full-canvas fill can use one white 2 × 2 glyph. The pen encodes the alpha byte in the horizontal position and the vertex shader expands the corners. This keeps opacity changes independent of the atlas and avoids seams between translucent tiles. Transformed and clipped artwork uses the compositor when direct emission cannot preserve its geometry.

### Identity and binding lifetime

`resolved.tree()` holds the `Node<ActionId>` tree for layout. `resolved.bindings().get(action)` retrieves the corresponding handler. [`Resolved::bind`](../crates/engine/model/src/view/resolved.rs) lets a host wrap callbacks as it assigns IDs.

### Motion and retained layers

Resource discovery visits every animation frame. `MotionLayout` records the widths allocated by layout at responsive slots. Tracks and `MotionPlan` use those decisions for clips, events and sprite deadlines. A linked scrollbar routes to the document slot published with its viewport. The mount records the original offset at drag start. Each movement uses the displacement from the grab point, so republishing or changing the visible rows cannot accumulate pointer deltas. The renderer starts tooltip clips and state sprites on activation and drops their clocks when hidden. Each viewer owns a separate playback state and shares the immutable paint recipes. A matching declaration can reuse the previous layout and drawing with new handlers.

Each mount owns its `Tracks`. The host stages a new target, samples the active properties and binds layout transitions to measured destination boxes. A removed element with an exit clip retains a drawing snapshot without its actions. The host publishes the frame before delivering completion messages. Visual updates can patch retained transforms and opacity without invoking the application view again.

A viewport in motion holds both a displayed offset and a destination. The destination determines how much additional input a nested viewport can consume. The displayed offset determines painting and hit testing. Both screen and world panel frames use the same scroll calculations. A world panel keeps a viewer’s private bindings while its clip is paused or playing, even when the view has no scroll region. Detaching the viewer releases those bindings and clocks.

### Matching input to the right frame

| Identity | Meaning | When to keep it |
| --- | --- | --- |
| `NodeId` | Escaped path through keyed component scopes | Across frames, including row reordering and width changes |
| `TargetId` | Hit or focus region assigned before clipping | Within one projected scene |
| `ActionId` | Slot in the matching binding table | While dispatching against that table |
| `SurfaceId` | Named surface registered on a program | For the life of that program |
| `MountId` | Instance of a surface in a host | Until the host remounts or closes it |
| `Revision` | Separate visual and interaction counters | Compare the interaction counter before accepting input |

A hint can have a target without an action. A button can have distinct primary, secondary, drag and shortcut actions. Two targets can invoke the same handler. Always obtain the binding from the target and the requested input kind.

`Visual::into_view` embeds a passive declaration into a message-producing view. At the drawing layer, `PassiveNode::into_node` embeds an already resolved node into a tree with any action type. Neither conversion installs a handler.

`Node::on_shortcut` binds a key in a subtree. `Node::on_page_shortcut` provides a fallback within the current page or modal. Both accept a `Direction` or an exact `Shortcut` such as `ShiftLeft`. Use `CanvasFrame::resolve_shortcut` to inspect a binding and `forma::runtime::input::key` to route a key, including scrolling and focus movement.

## Localization

The [catalog compiler](../crates/engine/i18n-macros/src/lib.rs) checks Fluent messages and generates typed functions. The [runtime](../crates/engine/i18n/src/lib.rs) resolves the language for the current viewer. A shared model stores data such as a party count. The view resolves that count into labels, accessibility text and a layout direction.

Pack preparation visits registered locales and collects alternative literals and formatted glyphs. At runtime the layout engine measures the selected spans, wraps lines and [orders grapheme clusters](../crates/engine/layout/src/rich/bidi.rs). Absolute drawing coordinates stay physical. Input follows the final geometry. See the [English and Arabic example](../examples/localization/README.md) for the boundaries between baked text and native substitutions.

## Scroll routing

The [shared interaction map](../crates/engine/render/src/plan/scroll.rs) selects one path using paint order, active modal, clipping, inverse transforms, hit shapes and blockers. Each viewport consumes only the pixels available on its axes. Remaining motion travels up the scroll parent chain. A sibling behind the active list never receives those pixels, even when the front list fits without scrolling. Layout computes the parent chain and sticky limits once. Retained movement changes the scroll translation independently of the component transform.

Use `scroll_route(point, delta)` on a screen or world panel to check a wheel event before dispatch. The target index is local to the current interaction map. A hit at an end stop can have `can_scroll == false`. The host only needs a callback when a viewport that consumes pixels has a binding. An unrelated bound list leaves the local path available.

Pumpkin batches adjacent wheel packets for one connection, mount, interaction revision and target. It combines steps in the same direction and keeps reversals in order. `scrolled_batch_at` clamps each step against the preceding destination and produces one retained frame. Each bound movement carries its own starting document offset.

Regular viewports move retained layers. A virtual list binds a document-level action and builds only its visible rows plus overscan. An application-controlled viewport emits a `ScrollRequest`. A session stores logical coordinates and keyed anchors. The renderer owns the short-lived offset of the materialized window. An explicit position from a session takes precedence over a previous frame when a command resets the offset.

The [session](../crates/engine/runtime/src/session.rs) commits offsets, anchors and one-shot requests when the host publishes a frame. A failed draw leaves requests available for retry. Take a `SessionSample` with `Session::sample_requests()` when resolving a declaration. After accepting a screen, call `Session::publish_screen(sample, frame, focus)` to clear any popup whose owner has left the active layout. Other surfaces use `Session::publish(sample, regions, focus)`. The sample belongs to one session and one publication and can acknowledge only the requests it observed. A cache hit still acknowledges a new declaration. Animation samples, input feedback and retransmissions of older frames do not acknowledge requests or reopen failed input routes. Inspect `Session::diagnostics()` for missing targets, missing viewports, missing focus and requests directed at application-controlled positions.

Declared viewports retain their position even behind a modal. Each session also keeps up to 32 inactive positions by default. Use `set_retention` to adjust the limit or `clear_inactive` to discard all absent positions.

### Pointer and cursor ownership

The [layout pass](../crates/engine/layout/src/pass/hit.rs) resolves cursor declarations against the same clipped geometry and modal scope as picking. Bound controls keep their effective icons alongside their hit regions. Only unbound hints and blockers need separate coverage. A visual-only declaration has no target ID. Appearance changes can update a stationary cursor without invalidating pending input.

The [runtime](../crates/engine/runtime/src/pointer.rs) keeps measured coordinates separate from a fixed-size cursor predictor. `PointerSettings` controls rotation sensitivity. Canvas hosts automatically predict steady movement through open space and recheck the projected path when the hit map changes. Action dispatch uses only the measured pixel.

Pumpkin supplies tick arrival times and the player's smoothed round-trip time. It handles rotation wrapping, capture and subtitle deduplication. Preview feeds browser coordinates into the same estimator with a selectable round-trip time. World panels use the actual ray and share [focus geometry](../crates/engine/font-compiler/src/pen/focus.rs) with Preview.

## Mount lifecycle

A surface describes what to draw. A mount is one presentation of that surface. Two players can share a `Store` while scrolling, focusing controls and scheduling messages independently.

| Operation | What survives |
| --- | --- |
| Refresh the current mount | Its session, pending messages and animation tracks. Focus follows a surviving key. A canvas tests the pointer against the new geometry. |
| Open another page | The shared model and the previous page's session in navigation history. The destination gets a fresh session and animation clock even when it has the same `SurfaceId`. |
| Go back | The saved session, including viewport offsets, keyed anchors, focus and modal history. The host renders the current model and restarts animations. An empty history closes the page. |
| Close or replace a screen | The host's model. The outgoing screen loses its input route, pending gestures and timers. |
| Reset the workbench | The initial model and first entry. History and pending messages are cleared. |

The host checks the mount identity before the interaction revision. A paint-only update can keep its interaction revision. A change to target geometry, input scope or bindings invalidates pending activations. Navigation also stops delivery of messages already due for the outgoing page.

The shared [session](../crates/engine/runtime/src/session.rs), [navigation stack](../crates/engine/runtime/src/navigation.rs) and [timers](../crates/engine/runtime/src/timers.rs) hold application-independent state. The [workbench](../crates/preview/src/workbench/runtime.rs) stages changes in a snapshot. [Pumpkin](../crates/pumpkin/src/api/phase.rs) waits for client resources and starts the mount clock with the first presentation.

### Application and host boundaries

Use `Workbench::program(title, program())?` in a preview and `ui.program(program())?` on a server. Each host creates its own model. Multiple surfaces on one host see the same store. Synchronizing separate processes requires application code.

Both program hosts use `Store::stage` to validate the command batch before publishing a model update. One wheel event can produce several actions. Validate their staged changes before delivering commands, and stop at navigation. A failed external handler stops the remaining commands. The accepted model and earlier effects remain, including scheduled callbacks. A later drawing failure leaves the accepted model in place. On the same connection the old pixels can remain visible, with input disabled until a successful publication. Changing connections clears the previous presentation. Retrying the drawing does not repeat reducer calls or external effects. Both program adapters use cloneable, thread-safe models. Callbacks and delayed messages support `Send` messages without requiring `Clone`. Fixed values on reusable controls still require `Clone`.

The third argument of a `Program::new` reducer identifies the viewer and message source. A mounted update carries the player, connection, surface, mount and session identifiers. A direct store update has no viewer. Use a player ID for persistent model data, a connection ID for login state and a session ID for state tied to a specific presentation. Back navigation restores the original session.

Use `world::for_viewer` for individual content and `world::variant` for team content. Even the shared branches resolve their panels with each observer’s language, theme and viewport.

Application code normally imports `forma::prelude::*`. The lower-level `forma::drawing` module exposes owned `Node<A>` trees, drawing types and rendering entry points. Use `View::from_node` when embedding a custom drawing inside a component. See [custom controls](../crates/forma/guide/components.md#compose-custom-controls) and [direct screens and handles](player-sessions.md#direct-screens-and-handles).

## Memory and updates

The `Transaction` passed to `Program::new` borrows the current store. Read-only actions can navigate, move focus or schedule messages while preserving the snapshot and revision.

Use `set(next)` for a cheap comparable replacement, `replace(next)` to move in a value without comparing it, and field setters for structured models. `#[derive(Observable)]` generates typed descriptors and borrowing accessors. A staged transaction clones the original model on the first effective in-place change. If a model owns a large `Vec`, even changing a separate counter will clone the vector. Keep large read-only collections in `Arc<[T]>`. For editable collections, use `Arc<Vec<T>>` and call `Arc::make_mut` when the data changes.

`SurfaceId` stores short route names inline and shares longer names. Cloning the mounted update context can reuse the route without allocating. Commands, model data and host snapshot publication can have their own allocation costs.

### Field subscriptions

The [runtime tracker](../crates/engine/runtime/src/observe.rs) lives for one synchronous composition, including deferred children. A getter marks its field in a bit set. The first 64 fields fit inline. A read beyond that range allocates additional words, shared on clone. Direct field access through dereferencing `Read` or calling `model()` observes the whole model. A declaration with no model reads has no model subscription to wake.

The [Pumpkin adapter](../crates/pumpkin/src/state.rs) groups mounts by inbox and identical sets of fields. Each group stores one field mask shared by all its subscriptions. A commit checks each group once and wakes only groups whose fields intersect the changes. A memoized declaration carries its own dependencies. The host merges each viewer’s theme and post-effect reads after the cache lookup, so another viewer cannot inherit them. A wheel gesture combines all reducer changes before notifying listeners.

The mount checks its version before installing a read. An expired read leaves the newer subscription intact. When a declaration fails, its new branch may depend on a field the previous view never read. The mount temporarily observes every commit so a change to that field can repair the view. The next successful read restores field filtering. If a commit races a branch change, the host joins the new group and schedules another read. Switching groups takes the same inbox lock that protects tick dispatch.

A declaration that stops reading the model leaves the group until a local change makes it read the model again. A plain `State<T>` binding observes all publications. After the first read checks for concurrent writes, its reader can drop the listener registry and keep only the view callback. Dropping the mount removes its subscription even if a reader is still running.

A [world mount](../crates/engine/runtime/src/world/mount.rs) records separate dependencies for the declaration and the audience’s theme choices. An idle tick or an unrelated adjacent commit can keep the current input tickets without calling the theme selector again. If a theme input changes, the mount checks the resulting preferences and refreshes the viewers whose appearance changed. A partial refresh keeps the reads of hidden branches that still own animation timers. Reordering the same logins preserves their tickets. Duplicate or unauthorized logins still fail validation.

An explicit `world::memoized` key must cover every model input to the declaration. An equal key can reuse the content, but the mount still checks the store revision, audience and theme dependencies. It rejects older snapshots and forgets program dependencies when a host supplies a direct declaration.

While a login awaits its resource pack, the [geometry cache](../crates/pumpkin/src/program/bounds.rs) tracks the fields used by that login’s theme and bounds query. Movement still tests the player’s current position against the cached geometry.

[Preview](../crates/preview/src/workbench/runtime.rs) can reuse an idle program screen or HUD when its locale and environment match and there is no personal builder, viewer theme, post effect or local session input. Active motion and retained animation samples prevent reuse. The check belongs to each entry, so a hand-written screen sharing the workbench still rebuilds after a program update. Custom hosts can call `store.unchanged_since(revision, &fields)` on the same store history. A gap of two or more revisions triggers a fresh read because a store only retains its latest change set.

### Measure updates

| Command | Work measured |
| --- | --- |
| `cargo bench -p forma-runtime --bench transactions` | Staging and field reads on a model with 1 MiB of immutable shared data |
| `cargo test --release -p forma-pumpkin --lib state::benchmarks -- --ignored --nocapture --test-threads=1` | Publication and queue dispatch for 1 to 1,000 mounts, including two groups of 500 |
| `cargo test --release -p forma-pumpkin --lib measure_shared_hud_refresh -- --ignored --nocapture --test-threads=1` | A validated update, dispatch, declaration reads, shared frame selection and preparation for 500 score HUDs and 500 clocks |

The HUD measurement checks how many mounts run after each change. It warms up for 25 updates, then reports the median and 95th percentile over 250 samples for each case. The timer stops before Minecraft publication and network delivery. Compare builds with the same profile and an idle machine.

### Copy-on-write storage

| Data | Reuse | What triggers a copy |
| --- | --- | --- |
| Session and history | `Arc<Session>` and saved routes | A viewport, focus request or modal stack changes while shared |
| [Retained layers](../crates/engine/render/src/plan/snapshot.rs) | State and paint use separate 32-entry pages | A patch copies the page table and changed pages. Moving a parent keeps its children's paint. |
| Virtual lists | Keys, display names and the row-height index | Changing a height copies the affected pages. Setting the same height leaves the index intact. |
| [Preview timers](../crates/engine/runtime/src/timers.rs) | One local queue per mount and a sorted index of hidden deadlines | Each callback moves its message out once. Navigation releases pending callbacks and queue capacity. |
| [Input feedback](../crates/preview/src/session/input.rs) | Focus, hover and press reuse layout and bindings | Shared semantic data detaches on change. A state patch, tooltip or scroll can also change the drawing. |
| [Glyph runs](../crates/engine/font-compiler/src/stream.rs) | `SmolStr` keeps short text inline and shares longer text | The encoder compares each run with the previous frame and uses the current style and advances. |

### Preview memory

- **Native.** The bundle shares the atlas index, masks and textures. The CLI drops the atlas before serving. A pixel request holds a snapshot while the [server draws bands](preview-sessions.md#native-server-lifetime).
- **Offline.** The decoder releases the encoded index before reading textures into their final storage. Uncompressed records are limited to 128 MiB. Constant masks use one alpha value.
- **Output.** The live server shares the latest encoded [JSON snapshot](../crates/preview/src/snapshot.rs) across readers. Reuse an [RGBA buffer](preview-sessions.md#reuse-a-pixel-buffer) for repeated pixel reads of the same size.

## Sharing a prepared frame

[Sharing a model](player-sessions.md#reuse-work-across-players) determines who sees updates. Frame reuse depends on the stage.

| Stage | Shared work | Local state |
| --- | --- | --- |
| Resolve | `SurfaceSpec::memoized` lets a [program host](../crates/pumpkin/src/program/shared.rs) reuse a pure declaration for the same model snapshot, surface, placement, theme preferences and equivalent session. | Page, event context and handler |
| Prepare | A [frame directory](../crates/pumpkin/src/api/prepare/mod.rs) matches the full tree and rendering configuration within one Forma client and resource index. | Custom layouts bypass the directory. A manual patch detaches the edited frame. |
| Publish | Unchanged drawing data survives a binding change. | The mount checks its route and revision before committing. A changed action table invalidates pending input. |

The directory uses fingerprints to locate candidates and full equality to confirm them. It stores up to four weak entries per bucket, with 256 buckets across 16 locks. Eviction leaves active frames usable. A failed automatic patch falls back to a full render. Explicit patches return errors to the caller.

### Scheduling and cancellation

1. A commit marks each [matching subscriber group](../crates/pumpkin/src/schedule/subscribers.rs) dirty once per tick. The [scheduler](../crates/pumpkin/src/schedule/mod.rs) processes events before due tasks and calls handlers outside the inbox lock. Each mount belongs to one model group at a time. Moving between groups is atomic with respect to draining a tick. A pending frame job can overlap a model group, so the scheduler deduplicates keys when jobs join the batch.
2. First presentation and local patches run synchronously. A shared full render that previously took at least 1 ms can use one [worker](../crates/pumpkin/src/api/prepare/worker.rs) per client with eight queue slots.
3. A [mount](../crates/pumpkin/src/api/mount/render.rs) can join pending work while showing its previous frame. View construction and layout run outside the mount lock. On completion the host reads the latest state and checks the revision again.
4. Hiding, closing, patching or replacing a surface invalidates pending results. Two successive replacements force synchronous progress. Shutdown joins the worker before the plugin unloads.

### What changes on screen

Bindings, semantics and pixels can change independently. The preview requests [damaged rectangles](../crates/engine/render/src/plan/damage.rs). Pumpkin sends [changed Minecraft components](player-sessions.md#what-minecraft-receives). Both hosts can replace a binding without redrawing the frame.

## Resource preparation

Hosts exchange resource indexes, diagnostic snapshots and transport requests. Runtime nodes, hit targets and callbacks stay in memory. Each surface's `Capabilities` governs both view resolution and direct frame compilation.

### Compile a pack

A native form or a panel drawn entirely with Minecraft text can produce a valid index with zero custom glyphs. Use the same packaging path for these views. A workbench session needs at least one registered entry. Entry IDs must be unique when building an atlas or validating a decoded index. The [native surface tests](../crates/preview/tests/native.rs) compare live and offline output and publish a pack to a temporary directory.

[Quickstart](../examples/quickstart/src/lib.rs) uses `Project::workbench`. The workbench compiles each surface with the initial model and every sample. Resource discovery and validation traverse the same lazy windows at the selected [coverage](preview.md#validate-and-build-a-resource-pack).

For explicit compilation, use [`forma_tools::Catalog`](../crates/engine/render/src/catalog.rs) as in the [demo pack builder](../examples/demo/src/pack.rs).

1. Register fonts, custom layouts, sprites and textures.
2. Call `catalog.views()` and register screen, HUD, native dialog and world panel content. Include every size, crop and material that needs packaged glyphs.
3. Call `catalog.finish()` to seal the atlas.

[Static layers](../crates/forma/guide/resources.md#precompute-a-decorative-layer) store local display lists in the v1 index. Asset preparation validates their names, dimensions and passive content. Each placement supplies its own clip and origin, so glyph collection still sees actual HUD, dialog and world positions. All packs include an index digest in the ZIP to keep the host and its participants in sync.

### Prepare and publish a bundle

Plugins identify a resource pack by its exact ZIP bytes. Forma sorts object keys in generated fonts, metadata and post effects so a dependency enabling `serde_json/preserve_order` cannot change the hash. Array order still determines font priority and effect execution order. Resources supplied through `PackAssets::insert` keep their original bytes.

`Atlas::prepare_pack()` borrows the atlas and encodes its index once. The [packager](../crates/tools/src/package.rs) validates those bytes, updates its cache under Cargo’s target directory only when they change and embeds them in the native runtime. The CLI exports an external copy and the ZIP checksum on request with `--with-index`. Staging consumes the prepared pack. Publishing commits the libraries and pack files together. A failed build leaves the previous release available.

The [adapter build script](../crates/pumpkin/build.rs) checks only whether packaging is active. The packager passes the role to the final library through `cargo rustc --lib`. The [packaged! macro](../crates/pumpkin/src/package.rs) reads the hash there and includes the index only for a runtime owner. A shared plugin tracks the hash. The [delivery service](../crates/pumpkin/src/resources.rs) tracks pack readiness separately for each connection.

### Share one runtime across plugins

After adding all participating views to the same `Catalog`, finish the atlas once and publish it with both plugin manifests. The following fragment assumes the catalog is named `catalog`.

```rust
use forma_tools::{Bundle, Plugin};

let mut atlas = catalog.finish()?;
Bundle::new(Plugin::new("arena/Cargo.toml", "arena"))
    .plugin(Plugin::new("music/Cargo.toml", "music"))
    .publish(&mut atlas, "dist/server")?;
```

If each plugin already supplies a workbench, use `build_shared_atlas` to compile their samples together. Entry IDs stay local to each plugin. Use unique pack resource names, the same locale and identical baked and native font configurations. Each participant should validate the prepared index before publication.

```rust
use forma_tools::{Bundle, Plugin, preview::Coverage};

let mut atlas = arena.build_shared_atlas(&[&music], Coverage::Quick)?;
Bundle::new(Plugin::new("arena/Cargo.toml", "arena"))
    .plugin(Plugin::new("music/Cargo.toml", "music"))
    .publish_checked(&mut atlas, "dist/server", |index| {
        arena.validate(index)?;
        music.validate(index)?;
        Ok(())
    })?;
```

In a standalone bundle, the plugin embeds the v1 index and ZIP hash. A shared bundle embeds the index in the host and the hash in each participant. The [packaging check](../crates/engine/assets/src/verify.rs) matches the ZIP hash, library role, index schema and native runtime identifier. The runtime identifier also forms part of the payload name for the `forma:runtime/v1` Pumpkin service. Change it when the shared Rust types change. A different runtime can use an identical client archive.

At load time, participants check the pack hash and delivery configuration against the service. Each plugin retains its callbacks and state. The runtime routes input to the plugin that owns the surface.

[Build and install the plugin libraries and resource pack](plugin.md#build-and-install-a-bundle).
