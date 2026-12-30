# Scrolling and virtual lists

Use `list` when you can build all the rows at once. Choose `virtual_list` for a large collection. In both cases, give the list a stable key and a bounded viewport.

## Make a roster scroll

`list(items)` lays out every child and leaves scrolling off by default. For a small list on a screen or a fixed world panel, choose an axis and bound its height.

```rust
use forma::prelude::*;

fn roster(_: Read<'_, ()>) -> View<'_, ()> {
    list((1..=40).map(|n| text(format!("Player {n}")).height(20)))
        .key("roster")
        .size(160, 80)
        .scrollable(ScrollAxis::Vertical)
}

let panel = world::PanelOptions::new().resolution([180, 100]);
let program = Program::new(|| (), |_, (), _| {})
    .screen("roster", roster)
    .world("board", move |model| world::panel_with(roster(model), panel));
program.validate()?;
# Ok::<(), EngineError>(())
```

Scroll positions are independent. To coordinate a list across players, store its controlled position in the model. In Minecraft, aim at a fixed panel and turn the wheel. Sneaking selects the horizontal axis.

Use a bounded container with `.scrollable(ScrollAxis::Vertical)`, `Horizontal` or `Both` for content that fits in memory. Layout measures the children and clamps the offset. A nested viewport passes remaining scroll distance to its parent. Use stable keys for every viewport that should retain its position.

Use `.scroll_behavior(ScrollBehavior::Smooth(Motion::new().duration_ms(160)))` on a retained viewport for an animated transition. Additional input extends the destination while the current offset determines what the user sees and can click. A virtual list can rebuild its rows while the surrounding viewport continues moving. Reduced motion applies the destination immediately.

## Link a scrollbar to its viewport

The scrollbar and the viewport are siblings. Pass the viewport’s full path to the track. A `scroll_indicator` displays the position. A `scroll_bar` also accepts input. Put the controls outside the scrolled body so they stay in view.

```rust
use forma::prelude::*;

let log = NodeId::new("page").child("log");
let messages = column((1..=12).map(|i| text::<()>(format!("Event {i}")).height(20)));
let body = scroll_view(ScrollAxis::Vertical, messages)
    .key("log").size(180, 80).scroll_follow(ScrollFollow::End);
let page = row([
    scroll_indicator(&log, Axis::Vertical).height(80),
    body,
    scroll_bar(&log, Axis::Vertical).height(80),
]).key("page").gap(4);
let resolved = page.resolve(&Theme::dark())?;
assert_eq!(resolved.tree().children[1].key, log.to_string());
# Ok::<(), EngineError>(())
```

The log uses `ScrollFollow::End` to stay at the bottom while new messages arrive. Scrolling away suspends following until the user returns to the end. Set a vertical track’s length with `.height(...)` or a horizontal track’s length with `.width(...)`. Omit the length to fill the available space.

## Build only visible rows

For a large collection, keep a `VirtualList` in the model and call `virtual_list(&rows, |key| ...).width(180).height(120)`. Give each row a positive height and a stable key with a unique, nonempty `Display` value. The key stays typed throughout lookup. The list builds visible rows plus one neighbor on each side. Set the viewport height in pixels on the view. Build the index once with `VirtualList::new(items)?` from `(key, height)` pairs.

Cloning a list shares its indexes. For manual layout, `rows.window(height)?` creates an independent cursor. Use `window.visible_keys()` or `window.buffered_rows(1)` to inspect it. Keys do not need to implement `Clone`. For manual restoration, pass the result of `source.anchor_ref()` to `destination.restore(&anchor)` when it is `Some(anchor)`. Use `source.anchor()` to own a copy of the key if the anchor must outlive the source. Only that operation requires `Clone`.

The session keeps the top key and the offset into that row across reordering. If that key disappears, it clamps the previous pixel offset to the new extent. Arrow navigation can reveal a row outside the viewport and focus the matching control in that row. Give repeated row controls the same local keys.

## Select rows across a large list

Build the index once, outside the view. With 20-pixel rows, an 80-pixel viewport holds four full rows. A separate selection tracks IDs even when their views disappear. The example moves a window to row 80 and extends the selection from 2 to 80, including the rows in between.

```rust
use forma::prelude::*;

let rows = VirtualList::new((1_u32..=100).map(|id| (id, 20)))?;
let mut window = rows.window(80)?;
assert_eq!(window.visible_keys(), &[1, 2, 3, 4]);
assert!(window.seek(&ScrollTarget::row(80, ScrollAlign::Start)));
assert_eq!(window.visible_keys(), &[80, 81, 82, 83]);

let mut selected = Selection::new(SelectionMode::Multiple);
selected.activate(2, false, rows.keys());
selected.activate(80, true, rows.keys());
assert_eq!(selected.iter().len(), 79);
assert!(selected.contains(&50));

let roster = virtual_list(&rows, |&id| {
    button(id.to_string()).selected(selected.contains(&id)).on_input(move |event| {
        let shift = matches!(event, Input::Press { modifiers, .. } if modifiers.shift);
        (id, shift)
    })
}).key("rows").size(180, 80);
let frame = roster.resolve(&Theme::dark())?;
assert!(frame.tree().children.len() < rows.keys().len());
# Ok::<(), EngineError>(())
```

Handle `(id, shift)` by calling `selected.activate(id, shift, rows.keys())` in your update function. Keep the selection in the model and call `selected.retain(...)` when removing items. The test window above has its own cursor. To move the viewport in an actual mounted view, send a command to its `NodeId`.

## Move the viewport from an update

A program can move a managed viewport by its full path. `Command::scroll_to(&id, ScrollTarget::row("Alex", ScrollAlign::Nearest))` reveals a keyed row. Use `ScrollTarget::node(&child, ScrollAlign::Center)` for a descendant in an ordinary viewport. `Command::scroll_to(&id, [x, y])` uses absolute pixels. `Command::scroll_by(&id, [0, 24])` moves from the preceding request or the last published position. Commands run in order against the next layout. Use stable keys on both the list and its ancestors.

To check that the pack includes a distant row with a special label, sample that position using the surface name, a model snapshot, the complete path and the row target. The same target works in a runtime command. The sample has no effect on the opening position.

```rust
use forma::prelude::*;

let rows = VirtualList::new((1_u32..=100).map(|id| (id, 24)))?;
let id = NodeId::new("roster").child("rows");
let target = ScrollTarget::row(80, ScrollAlign::Center);
let sample = rows.clone();
let app: Program<_, ()> = Program::new(move || rows.clone(), |_, (), _| {
    Command::scroll_to(&NodeId::new("roster").child("rows"),
                       ScrollTarget::row(80, ScrollAlign::Center))
})
.screen("team", |rows| column([
    button("Find captain").on_press(()),
    virtual_list(rows.model(), |&n| {
        if n == 80 { text("Captain") } else { text("Player") }
    }).key("rows").size(180, 96),
]).key("roster"))
.sample_viewport("team", sample, id, target);
app.validate()?;
assert_eq!(app.viewport_samples().len(), 1);
# Ok::<(), EngineError>(())
```

## Store the position in the model

To own the position, call `.controlled_scroll(position, Msg::Scroll)` on a scrollable view. The reducer can accept, adjust or ignore the proposal. Controlled positions in a shared model follow that model's ownership. For automatic per-player behavior, use a managed viewport.

```rust
use forma::prelude::*;

#[derive(Clone)]
enum Msg { Scroll(ScrollRequest) }

fn view(position: Read<'_, ScrollPosition>) -> View<'_, Msg> {
    list((0..40).map(|n| text(n.to_string()).height(20)))
        .key("scores")
        .size(120, 80)
        .scrollable(ScrollAxis::Vertical)
        .controlled_scroll(position.model().clone(), Msg::Scroll)
}

let program = Program::new(ScrollPosition::default, |position, Msg::Scroll(request), _| {
    position.set(request.proposed);
}).screen("scores", view);
program.validate()?;
# Ok::<(), EngineError>(())
```

A `ScrollRequest` identifies the local session, viewport, source, current position, signed pixel delta and proposed position. For absolute scrolls across very long documents the delta saturates at the `i32` limits. Use the proposed position for the full offset. A keyboard reveal may include a focus destination. Return `Command::Focus` for that key when accepting the move.

Keep `request.proposed` intact to preserve its row anchor. If your application deliberately wants a relative pixel move, `position.shifted([0, -20])` moves up 20 pixels, stopping at zero and discarding the previous anchor.

## Customize the scroll behavior

Start with `ScrollBarStyle` to change thickness or thumb limits. A custom view built with `View::compose` can read `ctx.scroll_position()` for the current position and `ctx.is_controlled()` to determine whether the application owns it. A binding built with `Binding::with_viewports` also sees moves that arrived between redraws.

For a custom scrollbar, use `scroll_thumb` on the moving part. Use `ctx.scroll_track(track, &id, axis, sizing)` on the parent to accept clicks, drags and keyboard navigation. Both parts must use the same viewport ID and thumb sizing rule. An unknown viewport fails resolution.

For a custom scrollbar on a resolved node, `Node::new("thumb").size(120, 4).scroll_thumb("strip", [ThumbAxis::proportional(8), ThumbAxis::Fixed])` derives the thumb width and position on a 120-pixel track. For a fixed-size thumb, give the node its final width and use `ThumbAxis::Travel(pixels)` on the moving axis.
