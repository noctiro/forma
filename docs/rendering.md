# Layout and rendering

[Documentation](README.md) · [Building views](../crates/forma/README.md) · [UI architecture](architecture.md) · [Frame lifecycle](internals.md#frame-lifecycle)

A frame combines the drawing, control geometry and input targets for one surface. Use this reference to trace how a view becomes a frame and what Minecraft receives.

| Question | Read |
| --- | --- |
| How is a width alternative selected? | [Layout and width alternatives](#layout-and-width-alternatives) |
| Which changes need a new layout? | [Painting and updates](#painting-and-updates) |
| How does a pixel map to a control? | [Pointer input](#resolve-pointer-input) · [Clipping and occlusion](#clipping-and-occlusion) |
| What reaches the client? | [Screens and HUDs](#screens-and-huds) · [World panels](#world-panels) · [Native dialogs and forms](#native-dialogs-and-forms) |
| Which assets need a pack entry? | [Text](#native-and-baked-text) · [Images](#packaged-images) · [Vectors](#runtime-vectors) |
| How do I verify a shader change? | [Vector calibration](#vector-calibration) |

## Geometry and budgets

Layout and input use logical pixels. The HUD is 960 × 540. At the preview's density of three physical pixels per axis, a full HUD image is 2,880 × 1,620. A world panel also has a physical width in blocks. Its logical aspect ratio determines its physical height.

HUD decoration can extend into the margins around the fitted canvas. Use `modal(body)` for a modal window or draw a solid shade with `p.backdrop(Rgba::rgba(0x000000, 112))` at the canvas origin. For other artwork use `.background_viewport(fit)` on a view or `p.viewport(fit, |p| { /* draw artwork */ })` in a painter.

| ViewportFit | Projection of the 960 × 540 canvas |
| --- | --- |
| `Contain` (default) | Keep the full canvas visible at a uniform scale. |
| `Cover` | Keep proportions and crop excess artwork at the screen edges. |
| `Fill` | Scale each axis independently to reach all four edges. |

Mapping projects the whole canvas. A small rectangle still covers only its fraction of that canvas. Clips and translations apply in logical space. A nested viewport scope overrides the enclosing fit for its own commands. Motion effects compose independently and reduced motion preserves the mapping. Keep labels and interactive content in the fitted canvas. A view's background setting leaves its border, children, focus and hit targets unchanged. World panels keep their physical bounds.

| Limit | Applies to |
| --- | --- |
| 8,192 glyphs and 24 KiB of component JSON | Default [render budget](../crates/engine/model/src/profile.rs) for a drawing |
| 7,200 procedural rectangles | Separate reserved characters for 10 flat offsets and 62 HUD materials |
| 6,144 custom glyphs and 62 HUD materials | Pack resources shared by all registered views and samples |

If a particular state fails to render, check both the drawing budget and [resource coverage](../crates/forma/guide/resources.md#prepare-resources-for-changing-content). The preview's [`check` command](preview.md#validate-and-build-a-resource-pack) reports glyph count, index size and the largest drawing JSON and the maximum sampling step.

## Layout and paint

### Layout and width alternatives

The parent positions its children. Layout measures intrinsic content before distributing flexible space. See the [layout modifiers](../crates/forma/guide/layout.md) for common calls.

For a custom layout, import `Layout` from `forma::drawing`. The style carries `Layout::Grid` for tracks, `Layout::Template` for named cells or `Layout::AutoGrid` for a minimum cell width. Register any custom layout with both the build engine and `Package::layout`. The default `Overflow::Clip` clips children to their container.

The parent allocates width before `at_width` chooses content. Put the key, placement, width and grid cell on the outer view. For example, `compact.width(160).at_width(100, wide)` chooses `wide`. The largest matching threshold wins and a later declaration breaks ties. Nested alternatives use the same allocation.

The active branch supplies its height, internal layout, appearance, children and bindings. It keeps the outer path and respects the outer visibility, disabled state and focus restrictions. Child keys must be unique within the active tree. Use a parent for a shared visual transform or opacity.

`Style` groups sizing limits and flex rules in `constraints`, paint in `appearance` and text settings in `typography`. The declaration's `Control` carries availability, selection, checked and expanded state and tone. The frame keeps hover, focus and press keys separately from its shared semantic tree. Use `frame.interaction(key)` to query one control or `frame.feedback()` to project the current input over a set of controls. The preview inspector combines these values when it serializes a snapshot.

Measurement and painting use the same [rich text layout](../crates/engine/layout/src/rich/mod.rs) rules. For inline text, explicit newlines and automatic wraps both count toward `Typography::max_lines`. Use `None` for unlimited lines. A limit of zero is invalid. A single baked paragraph delegates shaping and line breaking to its font provider.

### Painting and updates

On a resolved node, `paint` sets the primary content. `display_list(list)` replaces the recorded commands behind children and `draw` appends to them. Both preserve the primary content. `foreground` draws over children. Reuse a `DisplayList` for the initial view and a later `FramePatch::redraw`.

Drawing does not affect intrinsic size. Give a draw-only leaf explicit dimensions. The painter supports rich text, native assets, masks, sprites, nine-slices, gradients and clipped drawing. Use `try_draw` for fallible lines and paths. Hit testing respects clips, transforms, modal scope and stacking order. See [custom controls](../crates/forma/guide/components.md#compose-custom-controls) for binding actions to a drawing.

`dynamic()` retains a layer. `transition(Motion::new().duration_ms(240))` animates its transform, opacity, paint tint and background. Changing a target mid-animation starts from the sampled pose. Responsive transitions use the measured width of the active layout slot. Tooltip clips start when their owner becomes active and use a separate clock for each viewer. Transform interpolation follows the shortest rotation when decomposable. Use `theme.motion` to configure control transitions, focus duration, scrolling and reduced motion. A Pumpkin screen accepts the same settings through `Page::screen(view).motion(theme.motion)`. Set `focus_ms` to zero to disable focus interpolation alone. Set `reduced` to suppress motion across the canvas. `Timeline` and `FixedStep` support explicit animation and simulation.

A [frame patch](../crates/engine/render/src/plan/patch.rs) directly changes retained layers. It can redraw a local display list, transform a layer, change opacity or visibility, or update a label. The next declaration replaces explicit overrides. A failed render keeps the last published frame. The adapter maintains action bindings and interaction revisions internally.

When managing a canvas directly, use `CanvasFrame::reconcile` to apply a new declaration. It keeps scroll offsets by viewport key unless the initial offset changes, and keeps a tooltip open while its owner remains a visible target. A change inside a width alternative requires layout, since an inactive branch can share a key with the active one.

Use [component styles](../crates/forma/guide/layout.md#style-a-component) to change paint on focus, hover or press. On a screen, `CanvasFrame::with_interaction` stages a new frame and `set_interaction` updates an owned frame. After the glyph index, pass a monotonic time followed by hover, focus and press target IDs. Layout, hit testing and bindings stay fixed even for a fully transparent state. Reconciliation restores feedback by key after a layout change. A world panel accepts hover and press through `WorldPanelFrame::with_interaction`. The server sends that drawing only to the viewer and restores hover on the next aim sample because a Java entity interaction carries no release event. Dialog hotspots and native forms have no continuous pointer feedback.

Custom hosts can use `next_interaction_change()` to schedule a sample. A zero delay requests the next presentation tick. No delay means the host may wait for input. When replacing the base frame, use `with_interaction_from` with the same viewer’s previous frame to preserve compatible fades, sprite clocks and tooltip playback. World target IDs refer to the new frame. Keep the shared panel free of viewer state.

### Motion clocks and retained layers

Use [state transitions and clips](../crates/forma/guide/motion.md) for ordinary controls. A property override has its own start time. Updating opacity during movement preserves the original movement deadline. Compatible gradient stops, rich text colors, borders, corner radii and shadows can transition. Structural changes such as adding a border take effect immediately. Transform, opacity, and eligible opaque fill and border colors use retained patches. Shape changes, inline content and responsive branches can require a full sample. When a background changes during interaction, the renderer samples the current state mixture against the new colors. At most eight combinations of focus, hover and press contribute, regardless of how often the animation reverses.

For a moving layer that should stay aligned with the logical pixel grid, set `layer.snap_translation = true` inside `.with_layer(...)`. The switch thumb uses this option. Composition rounds the local displacement of a pure translation, preserving fractional samples for interrupted transitions. Parent transforms, rotation and scale remain unchanged.

| Surface | Default visual cadence |
| --- | --- |
| Screen and HUD | 50 ms |
| World content and physical trajectories | 100 ms at the economy cadence |
| Live native dialog | 200 ms |
| Snapshot native dialog and native form | No animation wakeups |

Clocks use elapsed time. A delayed frame samples the current position without replaying missed frames. `MotionPolicy::Reduced` settles transitions and selects the first sprite frame. Application timers are scheduled separately.

For retained viewports, select `ScrollBehavior::Immediate`, `Smooth(Motion)` or `Inertia(Decay)` with `.scroll_behavior(...)`. Consecutive wheel inputs accumulate at the destination. Hit testing follows the displayed offset. Custom hosts can use `scrolled_at` and advance the frame with `advance_scroll` while `scrolling` is true. On a redraw, pass the previous frame into `advance_scroll` even if the offset has yet to change. A pending destination can exist before the first visible movement.

Virtual lists and controlled viewports route wheel deltas through document actions. These actions remain immediate. Applications that own a virtual window can drive its playback with `ScrollMotion`.

For custom hosts, import the following types from `forma::motion`.

- `Animator<T>` controls a `Timeline` with pause, resume, seek, replay, cancel, finish and retarget operations. `Keyframes<T>` maps progress to values.
- `LayoutMotion::between` matches a key across two layout snapshots. `LayoutMotion::shared` accepts a different source and destination key. Use a center-pivoted dynamic destination with an identity transform in the same coordinate system. Sample into a `FramePatch` and apply it to the destination frame, including the last sample. Keep interaction bound to the destination.
- `ScrollMotion::seek` resolves a virtual row or pixel destination once. `ScrollMotion::fling` uses a velocity in pixels per second and a `Decay`. Call `advance` on the owning window until it returns false. Direct scrolling or an extent change interrupts playback.
- `Tracks` belongs to one mount. Use `retarget_in` with the available width and open tooltip owner. The `retarget` shorthand uses HUD width and a closed tooltip. Bind measured bounds with `bind_layout`, sample a fresh declaration or use `patch`, then call `settle` after successful publication to release completed interpolation sources.

HUD drawing can use `Painter::effect` with `Effect::opacity(Oscillator { wave, ticks, phase, range })`. Choose a cosine, triangle or square wave, a nonzero period in ticks, an initial phase in 256ths of a cycle and two alpha endpoints. Preview uses elapsed seconds. The game uses its shared shader clock, which wraps every 24,000 ticks. Choose a period that divides 24,000 to avoid a discontinuity. Each distinct material consumes a pack slot. Keep distinct effects outside the same translucent group. Use `with_color` for an independent RGB multiplier and `Effect::pulse()` for a two-second opacity cycle. Canvas compilation also records static ink for reduced motion.

### Continuous values

`Progress` represents either a measurement or a finite application clock. `MotionSettings::value` controls retargeting between measurements. Running clocks use elapsed time, so late frames skip ahead. Reduced motion samples clocks at most once a second plus their endpoint. The scheduler stops at the endpoint. Use `Tracks::retains_sample()` when redrawing a completed clock or a paused clip.

Progress bars and rings use their measured content area. Rings occupy a centered square. Value layers using `ValueTarget::Content` resolve the same bounds for initial drawing, retained updates and client interpolation. Styled bar fills participate in layout. A custom `ValuePaint` can fill horizontally or vertically, draw a ring, fade a rectangle or move it by a fixed displacement. These drawings never move the hit target.

With `Interpolation::Auto`, Pumpkin can present the last unobscured clock on a passive screen drawing or HUD using the resource pack. The pack records up to 128 distinct paint templates. One glyph carries two 12-bit fractions, a start tick and a duration of up to 16 ticks. The client samples Minecraft game time across the 24,000-tick wrap. The host normally refreshes the segment after 10 ticks and restores ordinary paint at completion. The music HUD in the demo uses this path.

Use `.interpolation(Interpolation::Host)` on a drawing or ancestor to require host sampling. Missing templates, unstable server ticks, interaction targets, clipping through the drawing, competing motion and insufficient component budgets also select the host path. Browser previews, world panels and dialogs sample on the host. Client interpolation never schedules application events.

Within a screen, use `.key(route).crossfade()` on a child of a stable container. The theme supplies `MotionRole::Presentation` timing. Pumpkin skips page fades that fit within one visual tick. On a Pumpkin canvas replacement, only the incoming page owns input. A short fade retains the outgoing glyph stream until completion. Both pages use the same horizontal coordinate range throughout the fade. The pack reads eight opacity levels from the low bit of each RGB channel. Each channel keeps seven bits of color during the transition and returns to eight bits on the final frame. Native text, objects, active client clock glyphs, reduced motion and insufficient space for both pages cause an immediate switch.

### Encode the drawing

The canvas finishes at zero pen advance. Dialogs append retained drawing to the static glyph stream with a 9-pixel row stride. World panels use a 10-pixel row stride and place retained drawing in front of the static planes.

The [HUD writer](../crates/engine/font-compiler/src/pen/hud.rs) accepts borrowed recipes and newly placed glyphs in paint order. For CPU composition, the [rasterizer](../crates/engine/render/src/composite/mod.rs) can join adjacent, matching solid tiles within a draw run. Native content ends the group.

Dialogs and world panels sort overlay tiles by row in a single [scratch buffer](../crates/engine/render/src/flat.rs). A local edit can still require rebuilding the output stream for the surface.

## Input and presentation

### Resolve pointer input

In a Pumpkin handler or workbench callback, use `ctx.input()` for the full event and `ctx.local()` for the activation point. Keyboard activation and native dialogs have no local pointer coordinates.

A custom [`PreviewState`](../crates/preview/src/app.rs) handles actions in `input(ctx, action, input)`. Match on `Input` to distinguish a press, drag, scroll, shortcut or confirmation. The [demo](../examples/demo/src/preview.rs) uses `input.local()` for controls that only need coordinates. Native forms use `submit_form` for submission and cancellation.

When driving frames directly, use the same calls for `CanvasFrame` and `WorldPanelFrame`.

| Intent | Call | Result |
| --- | --- | --- |
| Find a hover target | `frame.target_at(x, y)` | The frontmost visible target, including tooltip-only regions on screens and interactive world panels |
| Handle a primary click | `frame.pick(x, y)` | The borrowed action and local pixel |
| Handle either button | `frame.pick_for(x, y, button)` | A `PointerHit` with the target, borrowed action and local pixel |
| Activate a focused control | `frame.action_for(index, button)` | The binding on that visible target in the current frame |

Use continuous surface coordinates for ray intersections. For integer pixel coordinates, add 0.5 to each axis to sample the center. The engine applies inverse transforms before rounding to the control's local pixel.

A drag starts on the frontmost control. Capture follows its key through reordering and keeps the initial local press point. The pointer can leave the control. `Input::local()` reports the current local position and `Input::size()` gives the allocation before transforms. If the frontmost control lacks the requested binding, the click ends there. See the [input tests](../crates/forma/tests/composition/input.rs) and [workbench tests](../crates/preview/tests/input.rs).

### Clipping and occlusion

Control IDs are assigned before clipping and stacking. [Targets and shortcut scopes](../crates/engine/render/src/bindings.rs) use their position directly when IDs match the storage order. Reordered or clipped data uses either a compact position table or sorted pairs for sparse IDs. Changing a layer or scroll position updates visible targets while keeping the original action IDs.

The renderer keeps hit regions in paint order. The [occlusion pass](../crates/engine/layout/src/pass/occlusion.rs) indexes clipped bounds in the active modal. Only later, overlapping regions can hide a control. Exact coverage uses the original shape and transform. The pass reuses row buffers while computing coverage. A fully hidden control has no active target.

Picking borrows transforms and clip chains from the current layer snapshot. Each [hit target](../crates/engine/projection/src/input.rs) has a `HitBox` with its key, bounds and clip. Read the layout snapshot for constraints, padding and styling. `HitRegions` stores a single rectangle inline and allocates more space for split or curved regions.

The tooltip lives in an anchored layer keyed by the owner. The `HitSource::has_tooltip` and `Hit::has_tooltip` flags tell the input handler when to show it. A tooltip alone never creates a click binding.

A patch that moves a control can keep the shared semantic array when its target stays reachable. Hiding a control or covering it completely clears its semantic target in the new frame. Hit keys, semantic keys, labels and descriptions use `SmolStr`. Short strings fit inside the field and longer strings share storage across snapshots. The serialized values remain plain strings.

### Screens and HUDs

The [compositor](../crates/pumpkin/src/screen/compositor.rs) combines the screen and visible HUD layers in a single title. HUD order is stable by order and creation ID. Each surface owns its HUD layers. Updating one entry holds the previous value until budget validation and queue admission succeed. A failed update restores the entry.

[Segments](../crates/pumpkin/src/screen/segments/mod.rs) borrow every glyph run from its frame. For each [viewport anchor](../crates/pumpkin/src/screen/segments/runs.rs), the encoder writes spacing characters around the original text without building a combined string. Native objects keep their own fields and use separate spacing runs. Budget checks, comparisons and serialization all read the same sequence.

A [bounded directory](../crates/pumpkin/src/directory.rs) matches a segment by stream identity and anchor. It matches a complete title by the ordered identities of all its segments. The directories hold weak references. Eviction can cost a cache hit, but active surfaces keep their titles.

The first send encodes directly into a packet buffer. On reuse, a title can retain the canonical Java packet as immutable `Bytes`. Different titles can also reuse NBT list elements for common segments of at least four runs. These two caches share a limit of 2 MiB per compositor and 64 KiB per entry. Queue handles can outlive the cache. Pumpkin still handles queue capacity, protocol conversion, compression and framing separately for each connection.

The subtitle carries the pointer and focus marks. Only a screen attaches the [camera](../crates/pumpkin/src/screen/camera.rs). On exit, Forma dismounts the client from the virtual seat before synchronizing the player’s feet position and view with Pumpkin. It restores the client mode and abilities. Teleports, world changes and death take precedence over this position correction.

By default HUD layers hide while a screen is active. Use `DuringScreen::Show` to keep one visible. Set an explicit size for a compact HUD. `HudPlacement` controls anchor, inset and offset. The shader accounts for spare space around the fitted canvas to align overlays to the physical viewport. Compile and display with the same layout. Other plugins that write Minecraft titles can overwrite this output.

A screen supports pointer motion, primary and secondary clicks, and keyboard control with **WASD** and **Space**. Tap **Shift** to exit. Hold **Shift** during a click to set `Modifiers::shift`. Hold **Shift + Space** over a control to start a drag. Movement is sampled once per tick. Release **Space** to finish. Use `.on_drag(...)` for `DragEvent` phases or `.on_drag_end(...)` for the final position.

Enable `.paging_keys(true)` on a Pumpkin `ProgramHost` or `ScreenPage` to map **Shift + W/S** to Page Up/Down and **Shift + A/D** to Home/End. Explicit Shift shortcuts take priority. The browser preview accepts the four navigation keys directly.

For shortcut priority, focus groups, modals and scrolling, see [interaction and navigation](../crates/forma/guide/interaction.md).

### Cursor presentation

The screen keeps a floating-point pointer on a 960 × 540 logical grid. A rotation changes its position by 8 logical pixels per degree on each axis by default. Configure positive finite gains with `PointerSettings::default().with_sensitivity(7.0, 6.0)?`. Pass the settings to `Program::pointer` or `Page::screen(view).pointer(settings)`. Keyboard navigation hides the free cursor until the next real movement.

`CanvasFrame::pointer_at(x, y)` and `WorldPanelFrame::pointer_at(x, y)` return a control, a visual hint or the background. Only actual targets can own bindings or tooltips. A hint respects shape, clipping, transforms and the active modal. It yields to a real target and never intercepts clicks or scrolling. `HitBehavior::PassThrough` suppresses a node's own hint. A captured drag uses the declared `.drag_cursor(...)` of its source key even outside its bounds.

| Declaration or state | Default visual |
| --- | --- |
| Empty space, tooltip only or a plain blocker | `Arrow` |
| Primary or secondary click | `Pointer` |
| Drag binding, then capture | `Grab`, then `Grabbing` |
| Disabled or loading | `NotAllowed` or `Wait` |
| Explicit `.cursor(icon)` on a ready control | The requested shape, including `Text`, `Crosshair`, `Move`, `Progress` and four resize directions |

`Theme::with_cursor` and `ScreenPage::cursor_style` take a `CursorStyle`. Choose `Normal`, `Large` or `ExtraLarge` for 1×, 1.5× or 2× scale about the same hotspot. Palettes are `Light`, `Dark` and `HighContrast`. High contrast in the accessibility settings overrides the palette while preserving scale. Native dialogs and forms keep the Java cursor. Validation rejects custom cursor declarations on passive surfaces, native dialogs and forms. Drag cursor overrides require a canvas.

The pack stores 14 shapes in three palettes. One subtitle glyph carries the shape and palette. Its color encodes scale and the center of a half-pixel cell. The host sends a new subtitle only when the encoded cursor or focus marks change. A cursor move alone needs no title redraw. Build the resource pack and asset index together so the feedback font and shader match.

The screen cursor automatically anticipates steady movement through open space. This visual lead affects only the displayed cursor. Clicks, drags, hover and scrolling always use the measured pixel.

The predictor estimates the tick period over two intervals so a delayed packet followed by an early one has less effect. Two consistent movements allow an initial lead of up to 12 ms and 3 logical pixels. Sustained motion allows 16 ms plus one eighth of Pumpkin's smoothed round-trip time, capped at 24 ms, half a sample interval and 6 logical pixels before quantization. Two consecutive increases or decreases in travel allow a small acceleration or braking adjustment.

The lead tapers on turns and abrupt speed changes. A swept rectangle protects thin controls, hints and scroll viewports. When a layout changes, the cursor keeps its lead only if the path is still clear. A reversal, stationary sample, press, active scroll, capture or reduced motion cancels the lead. If samples stop arriving, the first server tick at or after 100 ms corrects the display.

Movement is sampled at client tick boundaries. Prediction cannot add display frames. The material shader's periodic game clock does not identify the arrival time of a subtitle. Using its fractional tick as an interpolation factor can replay the last movement when a packet is late.

### World panels

The [world adapter](../crates/pumpkin/src/world/) indexes panels in 32-block cells. It checks world identity, audience, pack readiness, distance and chunk delivery before pairing a viewer. The mount position is the scene origin. A panel’s local position gives its center relative to its parent. The canvas aspect ratio and physical width determine its height. `Facing::Fixed` supports interaction. `Vertical` and `Camera` are read-only billboard modes.

Use `WorldHandle::pose()` to read the current origin and `set_transform` to move the entire placement. Put motion on the relevant spatial nodes. A parent’s `layout_transition` governs changes to the placement of its direct children. A child’s `transition` governs its own property changes. A relative `animation` runs after both transforms. The server uses the sampled pose for picking.

Java draws all glyphs in a text display at one depth. To prevent z-fighting, the [compiler](../crates/engine/font-compiler/src/pen/flat.rs) groups non-overlapping drawings into planes in paint order. Each plane uses a full-bright virtual `TextDisplayEntity`. Adjacent planes are spaced 1/1024 block apart along the panel normal. Native text and client sprites use separate planes from baked text, shapes and scroll indicators. A difference in a client font can shift a label but cannot move its scrollbar. Overlapping drawings preserve paint order. Each plane has a stable identity based on static or retained content, kind and ordinal. The adapter can keep an unchanged plane and its packet when a different plane changes. Hiding the last drawing on a plane releases that display. A fully hidden panel can have zero text planes.

Pumpkin handles pairing, movement and removal through a private `TrackedEntity` per display. Each display retains one [encoded text packet](../crates/pumpkin/src/world/packet.rs) for its current content. Newly paired viewers share those bytes. A change replaces the packet and goes through Pumpkin's tracker, which broadcasts only to current viewers. Each connection still handles its own queue, protocol conversion and framing.

Virtual entities stay out of the world’s entity list and save data. When the last viewer leaves, the panel releases all display and interaction entities and keeps its model for the next viewer. Bytes already queued remain valid until the connection releases them.

Use `audience` to limit visibility and `operators` to restrict interaction among viewers. Both default to `Audience::All`. Each player’s entity interaction range sets the maximum reach. Set `interaction_distance` to impose a shorter limit.

For nearby operators, virtual `InteractionEntity` boxes cover the clickable area. The demo’s **View match** button needs one box. Wide or tilted areas may use several to limit their depth. [Picking](../crates/pumpkin/src/world/geometry.rs) checks the front face, distance to the point under the crosshair, visible control regions and block occlusion. Both mouse buttons repeat these checks on click.

The wheel uses the same ray and visibility checks. [Scrolling](player-sessions.md#scrollable-world-panels) requires no interaction boxes. Tooltip content belongs to the viewer who is aiming at the control.

The nearest eligible control under the native crosshair gets focus corners. The same display includes a small semantic icon when the visible bounds are at least 36 × 24 pixels. An arrow or hidden cursor leaves only the corners on a real target. A standalone hint never creates a click proxy. The panel uses the theme palette or `WorldPlacement::cursor_palette` and always follows the measured ray. Viewers with the same marker share the display. Moving within that target sends no new metadata. The display is released when the last viewer looks away.

### Native dialogs and forms

Native dialog hotspots send primary actions. A secondary binding, even on a control with a primary action, fails validation. Use a screen or a fixed world panel for two-button controls. The renderer validates [flat surface capabilities](../crates/engine/render/src/flat.rs) before compiling or presenting a frame.

A clickable control's semantic node and all its hotspot tiles share one frame-local `TargetId`. Use `frame.action(target.0)` to look up the active branch's action or `frame.at(x, y)` to pick by pixel. The preview and Pumpkin both send target indices. Live native dialogs also check the interaction revision before dispatching a click.

| Mode | Dismissal and updates |
| --- | --- |
| Snapshot native dialog | **Esc** closes the dialog. Java sends no dismissal event. |
| Live native dialog | `Page::native_dialog(NativeDialogMode::Live { exit: NodeId::new("exit") }, content).size(800, 360)` disables **Esc** and removes the footer. Keep the exit control visible and reachable. Scheduled updates are limited to five per second. |
| Native form | `Page::native_form(form)?` closes on submit or cancel by default. Override these actions with `.on_submit` and `.on_cancel`. |

Use `forma_pumpkin::prelude::*` in a plugin handler with a `Forma` client and player.

```rust
let form = NativeForm::new("Guild profile")
    .text("name", "Name", "", 24)
    .toggle("public", "Public recruitment", true)
    .range("level", "Minimum level", 1.0, 100.0, 1.0, 10.0)
    .choice("region", "Region", ["Asia", "Europe", "North America"], 0);

let screen = Page::native_form(form)?.on_submit(|ctx, values| {
    let name = values.text("name")?;
    let public = values.bool("public")?;
    // Save the values in plugin state here.
    let _ = (name, public);
    ctx.close()
});
ui.open_page(player, screen)?;
```

## Text, images and vectors

### Native and baked text

Inter is the default baked family. The build tool shapes text and packages the used glyphs. Plugins and offline previews read the resulting catalog. Register a project font for scripts outside Inter’s coverage, as in the [demo](../examples/demo/src/pack.rs). A complete single line can be realigned in another width if it still fits. Provide samples for wrapping or truncation at other widths.

| Content | Font | Client behavior |
| --- | --- | --- |
| Player names or arbitrary text | `Font::Native` or `Font::Uniform` | Uses the client's built-in glyphs. |
| Known characters in changing text | `Font::baked_charset("0123456789")` for digits | Packages the character set once. |
| Fixed labels or shaped paragraphs | Baked font without a character set | Packages each shaped paragraph. Supports custom sizes and gradual fades. |

`text` accepts strings and `RichText`. Inline items and mixed font sizes share a baseline. Dialogs and world panels place native text on 9 and 10 logical pixel rows respectively. A clipped client character is hidden as a unit. A world image has its own transform and can share a row with compatible images. Its placement travels separately from the glyph stream so the packet can be reused during motion.

Native text follows its layer position. Use baked fonts for text inside an opacity group or path mask. Item sprites and player heads support layer opacity on screens, HUDs and world panels. Choose packaged artwork for partial world clipping or effects requiring pixel access. Unsupported geometry reports the surface and node unless the image requests hiding. The preview uses [GNU Unifont](https://unifoundry.com/unifont/index.html) for native text and placeholders for items and skins.

### External native fonts

A pack has one immutable `NativeFonts` configuration. The default uses the advance widths shared by Minecraft Java 26.4 and 26.4.1 for `Font::Native` and `Font::Uniform`. The layout engine carries 16 fractional bits through wrapping and inline spans. The encoder aligns each origin to the nearest half pixel on a HUD or 1/32 pixel on a flat surface. Client-side glyph appearance still depends on the enabled packs. The offline preview draws its own glyphs with the configured advances.

For a custom client font, place a small JSON configuration beside the source pack. The following example measures `assets/example/font/menu.json`, leaves Uniform at its vanilla setting and overrides the regular advance and bold increment of one symbol.

```json
{
  "native": "example:menu",
  "overrides": [{"★": [8.5, 0.5]}, {}]
}
```

Run `cargo xtask native-fonts import example.zip fonts.json menu.fonts`. A directory containing `assets/` also works. Repeat with `--check` to detect stale measurements. Set `uniform` for a second font ID. Omit either ID to apply measurements directly to its built-in providers. The optional `japanese` and `force_uniform` flags select provider filters at import time. The Japanese option also accounts for the five code points that differ in the vanilla fallback font. Keep the source pack and client settings consistent with the measured inputs. Overrides correct measurements only and cannot change how the client draws a glyph.

The importer follows reference order and reads space, bitmap, unihex and TTF providers. References without a namespace use `minecraft`. The first provider for each character wins. Shared references are resolved once per face and cycles fail the import. For TTF, install a C compiler, pkg-config and FreeType development files. The importer builds a small FreeType reader in a temporary directory once per import. The default pack, other provider types and the game server have no such dependency. A missing resource or unsupported provider fails the import.

```rust,ignore
let fonts = forma_tools::NativeFonts::decode(include_bytes!("menu.fonts"))?;
let workbench = forma_tools::Workbench::program("Menu", program)?.native_fonts(fonts);
```

Lower-level integrations can use `Catalog::with_native_fonts` or `Atlas::with_native_fonts`. A frame takes its metrics from the atlas during compilation and the glyph index at runtime. Install the original client pack separately. Forma ships references and numeric measurements only. Positioning commands take priority, followed by the external font, the vanilla space provider, and the built-in fallback fonts. Reserve U+E000 through U+E0FF for positioning. Ordinary native text and interpolated user input replace those code points with U+FFFD. Other private-use glyphs remain available.

### Packaged images

Index v1 gives standard rectangles their own range beginning at U+F0000 in the UI font. Each character selects a placement, two dimensions from 1, 4, 16, 64 and 256, and one of four coverage levels. The pack exports the requested combinations. `Atlas::glyphs()` reports custom artwork and `GlyphIndex::tiles()` lists standard rectangles. Both consume frame bytes when drawn. Rebuild the ZIP, preview and all participating plugins together after upgrading.

A dialog can move, resize and reorder retained images over prepared content without collecting every intersection as a separate sample. Native objects remain on their client rows. Draws that need to cover a previous row are converted to horizontal strips. A new font, material or precompiled-only crop still needs to be collected.

Runtime images merge adjacent equal colors before encoding. The budget applies to the whole drawing, including static content and dynamic overlays. If it overflows, runtime images can retry at steps of 2, 4 and 8 logical pixels. Text, layout, hit regions and the live dialog exit stay precise. `GlyphStream.downsample` records the largest step used in the output. A step of 1 means full resolution. A frame that still exceeds its limits returns a budget error.


Create an `Image` from PNG data or RGBA pixels and register it with `Atlas::register_image` using `PixelRegistration::new(image).dense()` for 3× artwork. Reference it with `ImageRef` in `Paint::Image` for a static image, nine-slice, or precompiled animation. The exporter stores grayscale masks and full-color images in separate PNG strips. It slices images to fit Minecraft's 256-texel glyph limit and promotes image alpha values of 1 to 2. Alpha 1 is reserved for vector carrier texels.

Use `PixelRegistration::new(source).strategy(mode)` at registration to select `Precompile`, `PrecompileAndRetain` or `Runtime` per bitmap or mask. The second mode keeps recipes and samples retained pixels on a miss. The third mode skips image recipes entirely. Runtime sampling averages dense samples with alpha weighting and quantizes coverage to 0, 64, 128, 192 or 255. Layout projects one frame. The compiler collects other cells lazily within the transaction budget.

`Atlas::export` writes the archive and unpacked files under `pack/`. On the next export, the publisher compares obsolete Forma files with the previous archive and removes only unchanged copies. It preserves edited and unrelated files. The CLI uses archive-only publication and leaves any unpacked files alone.

### Runtime vectors

The compiler discovers vector support from the projected drawing operations. Rounded fills can use coverage tiles when a new size is absent from the sealed atlas. Register a program sample for a branch that only appears after input. For custom drawing outside the registered frames, request `VectorSupport` explicitly.

Use `Path` and `PathBuilder` with the painter's `fill_path`, `stroke_path`, or `clip_path` methods. The [SVG parser](../crates/engine/vector/src/svg/mod.rs) accepts supported path and basic shape elements. Vector drawing supports transforms, clipped fills, strokes with joins and dashes, and banded linear and radial gradients.

A [painter scope](../crates/engine/model/src/painter/group.rs) preserves draw order across paths, masks, text and images. Transforms and path clips use local coordinates inside their bounds. Group opacity applies after blending the child draws. A dynamic node owns the entire list, so a redraw may add, remove or nest groups without changing layout or hit targets.

The rasterizer classifies cells from 8 down to 1 logical pixel. It emits solid or coverage tiles and uses half-plane glyphs for edges. The resource pack includes 8,192 half-plane templates across 128 angles and 64 offsets. Each template has four opacity levels.

The [fragment shader](../crates/engine/assets/src/pack/hud/text.fsh) reads the template and opacity from the carrier texel, checks its nine-bit checksum, and uses `fwidth` to anti-alias the edge. Flat carrier fonts keep ascent at or below the glyph height.

Opaque dynamic vector layers can re-encode their rotated or scaled paths into carrier glyphs when they have no rotated clipping ancestors. Use `Shape::Path` for hit regions that follow the drawn path. HUD materials can multiply alpha with `Material.opacity`. Adjust glyph and component JSON limits with `RenderBudget` on the surface or profile.

### Vector calibration

In Minecraft, run `/forma demo vectors` to open the screen, then choose **Shapes** for S1–S4 or **Color** for S5. The [preview tests](../crates/preview/tests/preview.rs) also exercise vectors and gradients on dialog and world surfaces. The world rasterizer uses an alpha cutoff of `26/255` when previewing text displays.

| Sample | Expected result |
| --- | --- |
| S1 Solid | Axis-aligned fills have crisp, stable boundaries. |
| S2 45° wedge | The diagonal follows the intended slope with a smooth edge. |
| S3 Circle | The curve stays smooth where carrier cell sizes change. |
| S4 Opacity | The four alpha levels, 64, 128, 192, and 255, are visibly distinct. |
| S5 Gradients and RGBA | Both gradients show their color bands. The bitmap retains its colors and transparency. |

## Additional client resources

Register namespaced client files with `PackAssets::insert` and attach them with `Project::pack_assets`. File names are relative to `assets/<namespace>/`. The client archive and its hash include these bytes. The runtime glyph index stays independent. Lower-level pack builders can use `PreparedPack::with_assets`.

A screen can apply [ordered post effects](post-effects.md) to the scene behind the HUD. Declare effects directly on `ScreenSpec`. The workbench collects them for packaging and preview. Standalone Pumpkin pages select resource IDs on `ScreenPage`. The [Liquid Glass example](../examples/design/README.md#liquid-glass) shares its pane geometry between the view and shader.
