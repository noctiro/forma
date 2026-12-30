# World architecture

[Application model](architecture.md) · [World API and examples](world.md) · [Current adapters](internals.md#world-observation-and-display)

A world is one placement of a surface in a dimension. Its root can be a single component. A panel embeds a two-dimensional view and has its own control namespace. An item, a block and an invisible region use the same hierarchy, layout and input rules. Games supply rules and state through the application model.

This document defines the design contract. The [implementation boundaries](#implementation-boundaries) identify work still needed to meet it. Use the [world guide](world.md) for available APIs.

## Composition and backend boundaries

```mermaid
flowchart TD
    app["Program and Store"] --> surfaces["Surface registry"]
    surfaces --> screen["Screen or HUD"]
    surfaces --> world["WorldView"]
    surfaces --> form["Native form or dialog"]
    screen --> view["View"]
    world --> branch["Resolve shared, grouped and personal branches"]
    branch --> panel["Panel"]
    branch --> object["Item, block, group or region"]
    panel --> view
    view --> layout["2D measurement and projection"]
    layout --> frame["Canvas or panel frame"]
    layout -->|measured panel extent| space["Spatial layout and motion"]
    object --> space
    space --> poses["Poses and picking index"]
    frame --> host["Presentation and input"]
    poses --> host
    form --> host
    host --> pumpkin["Pumpkin"]
    host --> preview["Preview"]
```

The arrows show data flow. A fixed-size panel can move without a second measurement. A content-sized panel reports its measured extent before spatial layout. Resizing its parent in world units changes the physical scale. A new logical resolution changes the two-dimensional layout. Native forms keep their host-specific submission route.

| Responsibility | Source |
| --- | --- |
| Borrowed declarations and owned node data | [WorldView](../crates/engine/runtime/src/world.rs) |
| Observer membership, publication and sampling | [WorldMount](../crates/engine/runtime/src/world/mount.rs) |
| Logical playback, event ownership and node generations | [Scopes](../crates/engine/runtime/src/world/scopes.rs) |
| Subtree dependency checks and parent remapping | [Memoization](../crates/engine/runtime/src/world/memo.rs) |
| Hierarchical transforms and dirty poses | [SpatialInstance](../crates/engine/spatial/src/tree.rs) |
| Ray lookup and gesture capture | [Picking](../crates/engine/runtime/src/world/picking.rs) and [interaction](../crates/engine/runtime/src/world/interaction.rs) |
| Host visibility, panels and native entities | [Pumpkin scene](../crates/pumpkin/src/api/scene.rs) |
| Browser projection and input simulation | [Preview world](../crates/preview/src/world.rs) and [workbench](../crates/preview/src/workbench/program.rs) |

## Follow a change through the engine

1. The application reads a Store snapshot and returns a borrowed WorldView. Resolve it before releasing the snapshot. Retain owned resources and action bindings only.
2. The mount matches logical nodes, updates authorized branch membership and retires removed nodes. This step also runs when the audience is empty.
3. For visible logins, resolve the theme, locale, accessibility settings and panel viewport. Share equivalent results. Measure fixed or content-sized panels with the two-dimensional layout engine.
4. Spatial layout consumes the ordered child measurements. A custom layout writes one local frame per visible child. Changes to a measured extent propagate only to dependent layouts. A parent pose never feeds back into the same measurement pass.
5. Sample active motion at a single host time. Propagate parent transforms before children. Compute hit volumes from the same poses used for display.
6. Prepare changed drawing data, bindings and membership. Publish to each observer against their last successful version. Acknowledge only the session requests included in the published result.

The runtime coordinates these steps. The spatial crate owns geometry, transform propagation and ray intersection. Motion owns time and interpolation. Layout and projection own panel geometry and control hits. Render owns the resulting drawings. Discovery visits resources before deployment. Pumpkin and Preview supply the environment and perform transport.

## Ownership and lifetime

| Owner | Retained data | Retirement |
| --- | --- | --- |
| Program host | Business model and committed revision | Application shutdown |
| World mount | Placement, logical hierarchy, shared playback and timers | Close the placement |
| Branch | Members, named nodes and grouped playback | Remove the declaration or its final authorized member |
| Login | Access, interaction eligibility, publication and capture | Disconnect or revoke access |
| Login and panel | Scroll position, feedback, control bindings and pending requests | Retire the panel or login |
| Backend | Entity pairings, textures and delivery state | Remove the final consumer or invalidate the device |

A world input carries the root mount identity. A physical display ID belongs to the backend. A panel namespace identifies the canvas within the mount. A control key identifies a target inside that namespace. Two panels can reuse the same component with identical keys.

A sibling key survives reorder. An explicit identity survives reparenting within a branch. A branch is identified by its enclosing branches, the declaration site and the selected key. The public event scope describes who owns the event. Several declaration sites can belong to the same personal scope. Include the specific node generation when targeting an individual playback.

A player can be authorized while outside the viewing radius or waiting for a resource pack. Retain logical clocks during that period. Retire local input and release unused displays. Losing operator access invalidates input immediately while preserving permitted viewing. Reconnecting with the same UUID creates a new login. A revoke followed by a grant cannot revive earlier tickets.

### Choosing an identity

| Value | Lifetime and use |
| --- | --- |
| Sibling key | Match children under one parent when they reorder |
| Explicit identity | Match a named declaration across parents within one branch |
| `WorldNodeId` | Address one logical incarnation in one mount, including its branch and slot generation |
| `SpatialId` | Locate geometry in one presentation. The same number can mean something else in a different view |
| `WorldInput` | Validate a published set of bindings for a login |
| Shared element key | Associate poses across a change of ownership for an eligible observer |
| Application value | Identify the business object and validate the operation against the Store |

For example, a personal tool and the shared tool placed at a station can carry the same application value and visual key. Their logical IDs differ. An animation command for the old ID cannot affect the new one. If the application replaces a tool with a different one at the same site, give the replacement a distinct identity or payload so that a pending gesture expires.

## Reuse and invalidation

Eight people can share one moving object, read three localized descriptions and maintain eight independent scroll positions. Whether they can press a control is a separate decision for each connection.

| Change | Work to perform | Data to retain |
| --- | --- | --- |
| Object motion | Update affected poses and bounds | Panel drawings and bindings |
| One new translation | Resolve affected panels and measure changed extents | Unrelated branches and playback |
| New action with identical pixels | Replace binding and retire old input | Drawing and texture |
| One scroll | Update that viewport and its projection | Other panel sessions |
| New observer | Attach matching resources and send initial state | Existing display identities |
| No visible observers | Process logical deadlines and declaration changes | Authorized scopes |
| No changes or deadlines | Sleep until an input or wakeup | Last publication |

Store revisions establish freshness. The runtime records fields read while resolving a declaration, including its deferred branches. On the next revision it checks those reads against the changed fields. An explicit dependency key can allow reuse across a longer gap and must cover both display and actions. A presentation built directly by a host has its own revision and cannot establish the freshness of a program binding. Keep caches bounded and release references when their owner retires. Never cache a closure borrowing a model snapshot beyond resolution.

Store frequent values in traversal order and keep optional tracks sparse. Stable slots carry generations independently of traversal order. The hierarchy already fixes the order of measurement, propagation and picking. A general ECS would still need to model those dependencies and the independent sharing criteria above. An application can use its own ECS behind the Store boundary.

## Motion and visual continuity

Compose parent pose, child layout, local transform and relative animation in that order. Interpolate local translation, rotation, scale and pivot before composing the pivot translations. A layout retarget starts from the current sample. A relative clip can continue while the layout changes.

Shared playback starts at declaration time. A group starts when it has an authorized member. Revoking its final member retires the group clock and panel namespaces. A later group with the same selection key starts a fresh session. Reduced motion changes the displayed sample for one observer. Logical completion still occurs at its original deadline. Deduplicate terminal events by mount, branch, node generation and playback generation. Replaying a clip supersedes undelivered results from its previous generation.

Cross-branch transfers create new logical ownership. An optional visual match may carry a pose between successive publications for the same authorized login. Use the current held preview as the origin when available. Only a viewer who saw both endpoints may see the continuous path. Everyone else sees the destination's public entrance or its final pose. Never copy private source content, bindings, clocks or viewport state. Discard the match on disconnect, loss of access or ambiguous keys.

## Input and commit

Use the camera or player ray to search nearby mounts, then intersect local geometry. Keep the closest exact intersection and use declaration order for ties. A branch whose bounds lie beyond the current hit can be skipped. A panel maps the hit to logical pixels before resolving controls. A disabled foreground control blocks a panel action beneath it. Pumpkin additionally checks world, reach, chunk readiness and block occlusion.

Capture belongs to one connection. Hold a subtree as a unit and exclude it from drop targets. The preview is local. Dropping proposes a business action within the same mount. The reducer checks ownership and current destination availability. Two simultaneous proposals for the same object must be decided against successive model states.

Validate the source, target, login and active binding before accepting an action. Stage model changes and validate commands before committing. A rejected placement keeps a valid capture. A committed placement consumes it even if a subsequent external effect fails. Stop that event's remaining effects on failure and continue with other events. Retry a failed presentation without rerunning the reducer. A cache hit still requires individual session acknowledgement.

## Publication contract

Both adapters follow the same publication contract. See [implementation boundaries](#implementation-boundaries) for the costs and limits of each adapter.

```mermaid
sequenceDiagram
    participant App as Store
    participant Mount as World mount
    participant Session as Login and panel
    participant Backend as Adapter
    App->>Mount: Snapshot and revision
    Mount->>Mount: Reconcile scopes and sample active clocks
    Mount->>Session: Read viewport and request sequence
    Session-->>Mount: Immutable session sample
    Mount->>Backend: Changed observers and retired identities
    alt Published
        Backend-->>Mount: Installed version and visible objects
        Mount->>Session: Acknowledge only the sampled requests
    else Failed
        Backend-->>Mount: Invalidate affected routes
        Mount->>Mount: Keep pending requests for recovery
    end
```

### What counts as a change

Separate declaration freshness, input validity and transport state. A model revision requires checking dependencies. A new closure can invalidate a binding even when every pixel matches. A movement can change the ray intersection while leaving that binding and the panel drawing intact. A backend rebuild can require a full send without a model change.

A publication may replace the output of a subset of logins. For a full replacement, an empty output removes everything for that login. For a motion update, the sampled set defines which native models and targets can be replaced. Objects outside that set retain their previous output. An omitted login retains its installed output only while still eligible. Process revoked connections independently of the changed set. Within a retained scene distinguish updates to membership, resources, world pose, panel content, bindings and transient feedback. Never interpret a missing delta as a deletion.

Keep a complete snapshot for first publication and recovery. Coalesce writes before presentation, while preserving reducer order and the order of effects already accepted. A failed publication cannot undo an accepted model change. Keep an old drawing only when its continued visibility is known. Otherwise detach it and block input until the replacement succeeds.

### Panel state and resource ownership

The logical owner of a viewport is the tuple of mount, connection and panel namespace. A resource resize may replace a canvas while this tuple stays unchanged. A new connection or a deleted and recreated panel changes the tuple. A physical canvas, proxy or texture can disappear at any time. Its replacement must derive from the current logical state.

Sample requests separately for each panel. A pending request submitted during preparation survives the acknowledgement of an older sample. A paint-only tick consumes no requests. Reusing a prepared frame still requires each participating session to acknowledge its own sample.

Keep mutable input state local. A renderer may share immutable drawing data when equivalent. Sharing a display requires equal resource, pose and transport properties. Remove departing observers from a tracker before changing its data. Preserve the tracker for remaining observers when possible. Retire its last pairing and route when the final observer leaves.

### Reuse across revisions

A resolved fragment owns its bound nodes, parent relationships and local placement inputs. It can be attached at a different traversal offset. Moving its parent must leave its internal identities intact. Recompute a dependent layout when child measurements change. Keep playback state outside the fragment so a cache hit cannot restart an animation.

An explicit dependency is a promise by the application. For example, a label and its click handler can depend on different model fields. Include both fields. Keep viewer selection live across cache hits. A cache can discard a fragment at any time, so constructing it must never schedule work or mutate the model.

### Example trace

Eight viewers watch a display. One viewer picks up a group while a shared sign remains still. The pickup changes that login’s ray exclusions, preview poses and visible memberships. The other seven remain paired to the original models. Cancel restores the original membership. A successful placement can instead update all eight views. Only observers with a visible predecessor can use its pose. The public entrance supplies the other starting poses. Only one logical completion reaches the application.

## Verify the design

Run `cargo test -p forma-runtime --test world` for the mount and `cargo test -p forma-preview --features build` for the browser adapter’s Rust paths. Run `cargo test -p forma --doc` to check the declaration examples. The [integration checks](world.md#integration-checks) cover live host behavior.

Run `cargo bench -p forma-preview --features build --bench session -- "world publication"` to compare updates with and without `world::memo`. Groups of 1, 8 and 32 observers see a moving block and a stable subtree containing 64 items and one panel. The three configurations share a single subtree, split observers into two teams or resolve one subtree per login. Each measurement starts after the first publication. It covers CPU work through the mount update and excludes rasterization, network traffic and rendering on the client.

For a performance comparison, keep the scene, observer count and tick sequence fixed. Compare one shared branch, a few equal groups and one branch per login. Repeat with idle input, a moving parent, a changed label, one private scroll and an observer leaving and returning. Count builder calls, sampled timelines, panel compilations, changed displays and bytes sent alongside tick time and retained memory. Record cold publication separately. A shared builder count alone cannot establish network or frame cost.

## Implementation boundaries

The current runtime supports shared clocks, nested branches, observer-specific panels and selection using a spatial index. The picker refits bounds after motion. A published picker snapshot retains its old geometry. Capture and declaration changes invalidate the selection. When the audience is already sorted, idle validation scans it once without constructing a new observer batch. A change to one panel session invalidates only the memo entries that depend on that panel, provided the other appearance inputs are equal. A settled placement can survive a content-only publication.

Pumpkin stores panel sessions in a directory owned by the placement. A canvas replacement retains its namespace. Input and timer delivery still require a live route. A failed install clears the placement’s physical outputs and forces a rebuild. Recovery is currently placement-wide.

Pumpkin merges sampled handles with changes in viewing distance and capture. Changing the held source includes the former and current assemblies. Starting or ending capture also updates panel input eligibility for that login. A new ticket, forced refresh or playback reset requests a full observer projection. Initial visibility computes the clearance to the nearest boundary. After the observer travels that far, a lazy index finds possible crossings and an exact sphere test selects the changed memberships. All panel gates for one login and placement read the same published picker. A moving blocker can change the result on a stationary panel without resending its document.

Preview packs panel rectangles into a logical address space for transport. Within a ticket, stable panels keep their unmodified drawing while animated siblings advance. The adapter compares panel namespaces, rectangles and drawing planes to choose repaint regions. Repacking, scroll and feedback changes can request a complete repaint. A new ticket rebuilds the panel binding set. Each WebGL stage owns its mesh buffers and page textures and retires them on a window change.

Typed transfers, shared element matching and explicit dependencies at surface and subtree level are available. A subtree hit skips construction and panel resolution. It still copies references into traversal order and participates in clock reconciliation. Named gesture sources and targets can carry logical IDs alongside their local geometry IDs. When a direct observer declares a hierarchy that cannot be matched to the logical declaration, the runtime keeps its independent poses and omits the logical IDs. A published scene establishes the runtime’s continuity history. Pumpkin reports shared elements omitted by distance through `WorldMount::record_culled` or `WorldMount::patch_culled` and discards input history when installation fails. The adapters cannot verify whether the client actually drew each object. Check the world guide before using an extension in a plugin.

Build the host and plugins together from the same source, toolchain and dependency configuration. Existing release and protocol identifiers do not distinguish arbitrary Rust layouts. Deploy complete matching bundles.

## Incremental publication

Run `cargo bench --locked -p forma-preview --features build --bench session -- "world sparse"` for a warm scene with 1, 16, 100, 1,000 or 10,000 interactive objects. One object moves. The benchmark retains the previous picker, advances the mount and exports the new picker. It excludes initial resolution, installation, serialization and GPU work. Measure cold creation, motion and removal separately. An idle scene may check the audience and deadlines. It should avoid walking objects to discover changes.

Keep four independent facts in a backend. The declaration revision determines which model inputs need resolution. The input ticket protects bindings. A spatial sample may change a pose or restore interaction without changing a ticket. The last successfully installed publication determines which changes the backend may apply. A lost baseline requires a full replacement. Always process access loss even on an idle tick.

A dense update can use sequential iteration. A sparse update looks up live handles with generation checks. A captured assembly occupies a contiguous interval in the resolved world traversal. The lower-level spatial API also accepts interleaved parent-first orders, so only the resolved world can assume contiguous descendants in declaration order.

Use the full projection as a reference when testing narrow updates. Compare visible memberships, resulting poses, hit order, binding freshness and released resources. Include a late join on the final animation sample and a stationary panel occluded by a moving model. Keep diagnostic counts aggregate and omit player data.

### Work per publication

| Change | Work |
| --- | --- |
| An active track advances | Sample its scheduled descendants once per equivalent timeline. Update materialized indices only for affected handles. |
| A track completes | Rebase the active schedule and publish the last input state even if the final pose was unchanged. |
| A peer joins | Preserve pending changes for continuing presentations, including a last sample that removed a track. Retire pending changes on suspension, replacement or revocation. |
| An observer moves | Use the remaining clearance first. Query the old and new viewing spheres when needed. Include moving objects separately. |
| A model leaves view | Remove its login from the display group and retire its input route. The same resource may remain live for other viewers. |
| Preview advances one sample | Reuse the ticket’s panel ordering and update object slots in an exclusively owned scene. A retained reader keeps its immutable snapshot. |
| The declaration changes | Reconcile the affected observer trees. A memo hit still contributes an ordered range to its tree. A new input ticket resets projection history. |

The [index](../crates/engine/spatial/src/index.rs) partitions along the longest axis and stores at most eight objects in a leaf. A single change uses the reverse map directly. Larger sets sort and deduplicate live slots. Broad updates can use a linear marking pass. Published snapshots share unchanged branches. The first query builds its index, and overlapping bounds can still visit all leaves. The static resource-interest index stores only spheres and needs no handle map.

Preview sends complete object lists with its current snapshot protocol. A shared reader, missed sample or changed ticket can require a full projection. The WebGL stage still visits the list to prepare drawing. It batches repeated fixed opaque and cutout models by mesh and updates the changed range of each retained matrix buffer. Panels, held objects and camera-facing models use separate draws. Blended parts keep camera-dependent depth order. Each stage owns and retires its buffers.
