# World surfaces

[Declaration examples](../crates/forma/guide/surfaces.md#declare-a-world) · [Browser controls and GLB](preview.md#preview-a-world) · [Observation and display](internals.md#world-observation-and-display)

Register a world with `Program::world`. Return a `WorldView` from the builder. Use `world::panel` for a normal view, or `world::panel_with` to specify the physical width and logical resolution. Keep the shared value in the application store. Language, theme, accessibility and scroll position come from each observer. There is no public appearance setting.

Direct builders declare static content. The workbench can reuse a frame until its observer inputs change. Put changing data and bindings in a `Program` and update its `Store`. Reading an external counter or lock from a direct builder cannot notify a mount. Pumpkin accepts static declarations through `WorldPlacement::view(&world, || world::panel(view()), handler)?`. A program placement uses the same mount and dispatch path.

For a board that only displays the score, [derive `Observable`](../crates/forma/guide/model.md#choose-the-update-granularity) and register `.world("board", |state| board(*state.score()))`. An update to the clock alone can then leave the board and its input tickets intact. Reading `state.score` through dereferencing or calling `state.model()` observes the entire model. The store retains one change set, so the mount rebuilds after a gap of two or more revisions.

If the declaration has a compact dependency that stays equal across several commits, use `.world(world::memoized("board", |state: &State| state.score), |state| board(*state.score()))`. This explicit key controls reuse across revisions. Equal keys must produce equivalent content **and bindings**. Include any model fields that affect event handlers, group membership or personal branches. Observer appearance and viewport changes are tracked separately.

For a world with several independent parts, put `world::memo(score, || score_panel(score))` inside the relevant branch. This creates a group with one deferred child. A hit reuses resolved nodes, including handlers and panel namespaces. Give the wrapper a stable sibling key when its position in a list can change. Include anything captured by a message mapper in the dependency. A constant dependency is appropriate only for static declarations.

The mount keeps the last result for each live observer. Reuse requires the same declaration site, enclosing branch, nesting depth, dependency, theme allocation and equivalent observer inputs. For a host providing per-panel sessions, only the panel namespaces read by the cached child participate in its viewport comparison. A branch split, custom layout or nested memo inside the child prevents the outer cache from skipping that work. Additional children or a custom layout on the wrapper also disable its cache. Unmounted resolution, resource discovery, bounds queries and direct per-observer builders may run the builder again. Keep builders free of side effects.

Set the number of blocks per scene unit with `WorldPlacement::scale` or `WorldHandle::set_scale`. Set each panel’s facing in its declaration with `world::PanelOptions::new().facing(world::Facing::Vertical)`. The default `Fixed` supports input. Both `Vertical` and `Camera` are read-only.

For a direct `Workbench::world` entry, supply a catalog with `Workbench::localization` and select each login’s theme with `Workbench::theme_for_viewer`. Resource discovery and replay visit every registered player slot and catalog language. The same player can change language while the entry is open.

## Share a world across players

Build the common environment once in the declaration. Use a branch for each part whose structure or actions depend on a player. A language change alone needs no explicit branch for localized panel text.

```rust
fn showroom(model: Read<'_, Model>) -> WorldView<'_, Msg> {
    world::group([
        world::block("minecraft:oak_planks"),
        world::item("minecraft:diamond")
            .identity("sample")
            .position([0.0, 1.0, 0.0])
            .pickable(),
        world::variant(
            move |viewer| model.teams().get(&viewer.player).copied(),
            move |team| team_station(model, team),
        ),
        world::for_viewer(move |viewer| personal_controls(model, viewer)),
    ])
}
```

Here the application supplies an observable model with a `teams` map, the message type and two builders taking `Read<'_, Model>`. The station builder receives an optional team ID. Every authorized member with the same team key gets the same branch. Include all inputs that affect its actions in the key or use a personal branch. Keep private data inside the branch that owns it. Validate the current player and business rules again when processing a message.

Use sibling keys for reordering and an identity for movement between parents within a branch. Pick a group with an explicit hit shape to move an assembly. A drop handler describes the intended model change. The next declaration determines the committed location. See [world architecture](world-architecture.md) for the difference between ownership and visual continuity.

## Where features work

| Feature | Browser workbench | Pumpkin program adapter |
| --- | --- | --- |
| Localized controls and independent scrolling | Yes | Yes |
| Item and block geometry | Registered preview models with a fallback and diagnostic | Native displays with registry and block property validation |
| Multiple panels in one world | Independent canvases with tiled GPU uploads | Separate canvases and interaction maps |
| Nested layout and transforms | Yes | Yes, including roll and changes to the hierarchy |
| Camera-facing panels | Read-only | Read-only |
| Per-login and grouped spatial branches | Yes | Yes |
| Spatial tracks, object actions and pickup | Camera ray and local pickup preview | Native interaction proxies with a server ray and retained capture |
| Panel input | Camera ray to a logical pixel | Server-side plane, range, visibility and interaction checks |

An item can name a resource-pack model separately from its native item ID. Register the corresponding resource name for browser rendering. A block uses its block ID for preview lookup. Pumpkin applies the state properties to the native block. Exporting a GLB does not install a Minecraft resource-pack model.

## Moving a plugin to world surfaces

1. Declare a world and move application actions into its nodes or embedded controls. Use `world::variant` for grouped branches and `world::for_viewer` for personal ones.
2. Get the placement from `host.world(id, &world)?` and set the mount origin with `.position([x, y, z])`. Pass it to `ui.place_world` and keep the returned `WorldHandle`. Multiple placements can refer to the same model.
3. Set stable keys for siblings and identities for objects moving between parents. A model update can change both the displayed resources and their poses. Set the overall transform with `WorldHandle::set_transform`.
4. Rebuild the host, native plugins and bundles together. Release, protocol and index identifiers are unchanged. Those identifiers alone cannot distinguish builds with different Rust types.

The low-level `WorldPanelFrame` represents one rasterized canvas. Direct workbench entries use `Workbench::world` with a `WorldView`. The preview wire value `WorldPanel` remains in use.

## Input and lifecycle

`WorldMount` owns its active logins and binding table. Borrow the current presentation for inspection. Keep the input ticket with the displayed frame and send gestures through the owning mount. A user who reconnects or regains access needs a fresh ticket. Use `try_activate` when a rejected drop should leave the pickup active.

A shared spatial animation starts on the declaring revision even with an empty audience. Hosts should submit a changed revision with an empty observer slice while nobody is present. The host can stop visual sampling until an observer returns.

Use `grant` and `revoke` for authorization. Pass only visible logins to `present`. At reconciliation, authorized logins participate in group and personal declarations even off screen. Keep those builders free of side effects. Only visible logins need panel composition. A group keeps its clock until its final member loses access or the declaration disappears. A login joining multiple groups observes each group at its own elapsed time.

Reduced motion displays the final pose for that observer. It leaves the underlying animation clock running. Switching back to ordinary motion resumes at the current logical time.

Each embedded view receives its panel namespace before it reads scroll positions or prepares requests. Get the namespace with `Node::panel_namespace()` and use `child` to address a keyed control. Generated names are local to the mount. Retain logical keys in the application and look up the current namespace after a node is replaced.

In both hosts, a primary press first tries the frontmost control. A covered or disabled control prevents the panel action behind it. A press on empty space can invoke the panel's own `on_press`. Leaving the entry releases a pickup without destroying the retained geometry.

Use `.on_secondary(|event| ...)` for a secondary action when nothing is held. By default, a moving target blocks input to itself and objects behind it. The same rule applies when a parent moves. Opt into `.motion_hit(world::MotionHit::Follow)` on a target that should remain interactive, such as an item rotating continuously. Inspection can still examine a blocked object.

While holding an object, right-click to cancel. Minecraft may omit the use packet for an empty hand aimed at air. In that case press the swap-hands key (F by default). Pumpkin consumes the swap while the pickup is active. Disconnecting or losing access clears the capture.

On Pumpkin, use `handle.panel_namespace("score")?` for a panel declared with `.identity("score")`. Use the returned ID to qualify a control key, then call `handle.patch_panel(&id, &patch)?`. A whole-placement patch requires a single unambiguous panel. A namespace expires when its declaration is removed.

## Pick up and place a group

Declare the source and destination in the same placement. Their branches may be shared, grouped or personal. The [typed transfer example](../crates/forma/guide/surfaces.md#move-a-value-between-regions) shows both declarations. The [station program](../crates/forma/guide/surfaces.md#commit-a-personal-object-to-a-shared-station) includes the admission check and committed update.

| Method | Meaning |
| --- | --- |
| `.pickable()` | Capture a node without a payload |
| `.pickable_with(value)` | Retain an owned, comparable value while the source stays valid |
| `.on_drop_with(handler)` | Build a message from the source and target hit |
| `.on_drop_typed::<T>(handler)` | Pass the event and a borrowed source value of exactly type T |
| `.shared_element(key)` | Match a disappearing source and a new destination in one observer's successive presentations |
| `.enter_from(offset)` | Define a public entrance relative to the destination |

The source and all descendants leave the picking candidates while held. One preview transform preserves their relative positions. Use stable values for payloads. Changing the payload while held invalidates the capture. A type match establishes compatibility only. Use `Program::admit_input` to check ownership, availability and permissions against the current model before the reducer runs. Returning false rejects the staged input with `EngineError::InvalidState`. A rejected drop retains a valid pickup. Once the model commits, an effect delivery error cannot restore that pickup.

A shared element key carries a pose only. The placing player starts at the held pose on the release ray. Other continuing observers use their own previous pose when they saw the source. The runtime matches successive live presentations for the same connection. It cannot confirm that a client displayed a particular frame. Keep keys unique within each observer's view. The destination's transition overrides the theme presentation timing. Without a match or a public entrance the destination appears at its final pose. Reduced motion skips the visual transfer. Keep private artwork and bindings out of the public destination.

## Integration checks

- In the [localization example](../examples/localization/README.md), invite a fourth member in English and a fifth in Arabic. Switch to the second player, open the board and invite a sixth in English. Switch back and verify the Arabic label and the shared count. Repeat in offline HTML.
- On Pumpkin, place a board with an item and a block. Have two eligible players view it together with different locales. Check that a scroll or hover by one leaves the other unchanged. Verify the same board after the players leave and return.
- Reconnect with the same UUID, then remove access while a control is focused. Verify that stale clicks are ignored and that the new login receives the complete display only when eligible.

## Layout and playback

Specify a fixed resolution or fit one axis with `PanelOptions::fit_height(min, max)` or `fit_width(min, max)`. The limits are logical pixels between 1 and 4096. The width and reference resolution determine physical units per pixel. For example, a two-block panel at 320 pixels has a fitted height of half a block when its content measures 80 pixels.

A `custom_layout` callback receives the measured children in declaration order and a mutable slice of placement transforms. Each measurement contains the sibling key, physical size and local transform. Return an error if the arrangement cannot be resolved. A model can set its physical dimensions with `model_size`. For a custom intersection, give `custom_hit` a centered bounding box and a pure function of a local unit ray. Return the forward distance and the outward normal. Invalid or out-of-bounds results miss.

Combine `follow_path` and `scale_by` with rotation or translation using `sequence`, `parallel` and `stagger`. Attach `layout_transition` to the parent to animate layout changes. Each child may also have a property transition and a relative animation with different durations.

Give a clip a stable node `identity` to control it. The runtime's `WorldMount::control` and Pumpkin's `WorldHandle::control` support pause, resume, seek, replay, finish and cancel. Pass the desired `WorldScope` or use `None` to target every matching branch. Pumpkin applies commands on its next scene tick. Use `Program::on_world_animation` to map completion or cancellation to a message. The reducer receives `UpdateContext::World` with its surface, mount, scope and source. Delayed messages keep the scope. A timer started by an animation handler uses `UpdateSource::AnimationTimer`. A personal input timer uses `UpdateSource::Timer`. The mount processes the remaining due messages after a failure and returns the first error without replaying the batch. Personal timers expire on logout or revocation. Group timers expire when the group disappears or loses its last authorized member. Register `on_world_effect` for external effects. Page commands require a foreground session. Programs without this mapper can consume terminal outcomes through `take_animation_events`. Use `AnimationEvent::node` to distinguish two same-named clips in different branches of the same scope. Pass it to `WorldMount::control_node` or `WorldHandle::control_node` to control only that incarnation. The runtime returns false for a retired ID. Pumpkin queues the command and ignores an expired ID at playback time.

`WorldEvent::target_node` and `WorldEvent::source_node` carry the same kind of ID for explicitly identified nodes. Use `WorldInstance::logical_id` to look up a named node from its geometry ID in the current presentation. Unnamed nodes and unmatched direct views have no logical ID. Keep durable game state keyed by application values.

A shared clip produces one outcome for its playback generation, including when the last viewer has left. A replay starts a new generation. A cancelled clip returns to its declared transform.

## Choosing the update boundary

| Application change | Declaration choice |
| --- | --- |
| Unrelated model fields change frequently | Read only the needed fields through their generated getters |
| Several revisions can pass between presentations | Use `world::memoized` if a single key covers all content and bindings |
| A large stable display sits beside a changing item | Put `world::memo` around the stable child |
| Some players share a layout | Select a group with `world::variant` and cache inside it |
| A value or action belongs to one login | Construct it inside `world::for_viewer` |
| The same object moves within a branch | Keep its explicit identity |
| A transfer changes ownership | Use distinct identities and an optional shared element key |

See the [publication contract](world-architecture.md#publication-contract) for how a single pickup affects shared resources.
