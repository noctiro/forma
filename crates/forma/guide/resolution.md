# From a view to an action

A `View<'a, M>` can borrow labels for `'a` and emit messages of type `M`. Resolution consumes the view and produces an owned tree and action table.

## Follow a row through a reorder

Use the player ID as the key and message payload. After sorting, player 7 moves from slot 0 to slot 1 but keeps the path `roster/7`.

```rust
use forma::prelude::*;
use forma::model::Response;

#[derive(Clone, Debug, PartialEq)]
enum Msg { Inspect(u32) }

fn roster(players: &[(u32, String)]) -> View<'_, Msg> {
    column(players.iter().map(|(id, name)| {
        button(name.as_str()).key(id).on_press(Msg::Inspect(*id))
    })).key("roster")
}

let theme = Theme::dark();
let mut players = [(7, String::from("Alex")), (8, String::from("Sam"))];
let first = roster(&players).resolve(&theme)?;
players.reverse();
let second = roster(&players).resolve(&theme)?;
let moved = &second.tree().children[1];
assert_eq!(first.tree().children[0].key, moved.key);
assert_eq!(moved.key, "roster/7");

let id = moved.action.expect("button has a primary action");
let binding = second.bindings().get(id).expect("matching action table");
assert_eq!(binding.fixed(), Some(&Msg::Inspect(7)));
assert_eq!(binding.dispatch(&Input::Confirm), Response::Message(Msg::Inspect(7)));
# Ok::<(), EngineError>(())
```

The first tree still works after `players.reverse()` because it owns its labels. `on_press` clones a stored message. `on_input` builds one on activation. Capture an owned ID in the callback so it can outlive the borrowed view.

| Identifier | What it identifies | When to use it |
| --- | --- | --- |
| `NodeId` | A path through the view | Set focus, anchor a popup, scroll a list or locate a control across redraws. |
| `TargetId` | A projected input target in a frame | Pick a visible region or follow focus. A target can have more than one kind of action. |
| `ActionId` | One entry in a resolved declaration’s binding table | Look up the matching handler for a primary, secondary, drag or shortcut action. |

Look up each `ActionId` in the table from the same tree. The host checks the current mount, visibility and input scope before dispatching. Direct `binding.dispatch` tests only the handler.

### Construct paths one segment at a time

`NodeId::new` and `child` take raw keys. A slash in a key is data. `from_path` accepts an already encoded path from the inspector. Passing that full path to `new` would escape it again.

```rust
use forma::prelude::*;

let squad = NodeId::new("roster").child("red/blue");
let invite = squad.child("invite");
assert_eq!(invite.as_str(), "roster/red%2Fblue/invite");
assert_eq!(NodeId::from_path(invite.as_str()), invite);
assert!(squad.contains_path(invite.as_str()));
assert!(!squad.contains_path("roster/red%2Fblue2/invite"));
let other = NodeId::new("reserves");
assert_eq!(squad.rebase(invite.as_str(), &other), Some(other.child("invite")));
```

`rebase` computes a corresponding path under another parent. It leaves the tree and the session unchanged. For an ordinary reordered list, keeping the parent and item keys stable is sufficient.

## Choose how to build a component

Use `View::compose` to read inherited settings or build a node. `ctx.child` resolves each child within the parent’s scope.

```rust
use forma::prelude::*;
use forma::drawing::Layout;

fn player_line(name: &str, id: u32) -> View<'_, u32> {
    View::compose(move |ctx| {
        let label = ctx.child(0, text(name).key("name").grow(1))?;
        let invite = ctx.child(1, button("Invite").key("invite").on_press(id))?;
        Ok(ctx.node().layout(Layout::Row).gap(ctx.theme.metrics.gap)
            .children([label, invite]))
    }).key(id)
}

let rows = list([player_line("Sam", 8)]).key("team");
let resolved = rows.resolve(&Theme::light())?;
assert_eq!(resolved.tree().children[0].children[1].key, "team/8/invite");
# Ok::<(), EngineError>(())
```

`ctx.node()` starts a node with the current identity, control state and typography. Give each child its own slot. `ctx.label_node(...)` resolves a single label in the current language. `ctx.text_node(...)` applies inherited text colors to an existing `RichText`. For a small change to an existing component use `.modify(...)` on its root and keep its children and bindings intact.

### Embed an owned drawing

`View::from_node` scopes a drawing’s local keys under its new parent and converts stored actions into constant bindings.

```rust
use forma::prelude::*;
use forma::drawing::Node;

fn swatch(color: u32) -> View<'static, u32> {
    let drawing = Node::new("swatch").size(24, 24).bg_rgb(color).on_click(color);
    View::from_node(drawing).role(Role::Button).label(format!("Choose #{color:06X}"))
}

let palette = row([swatch(0xff0000).key("red"), swatch(0x0000ff).key("blue")])
    .key("palette").gap(4);
let (tree, bindings) = palette.resolve(&Theme::dark())?.into_parts();
let red = &tree.children[0];
assert_eq!(red.key, "palette/red");
let action = red.action.and_then(|id| bindings.get(id));
assert_eq!(action.and_then(|b| b.fixed()), Some(&0xff0000));
# Ok::<(), EngineError>(())
```

## Pick a resolution entry point

Use these methods in tests and custom hosts.

| Goal | Entry point | Result |
| --- | --- | --- |
| Check a standalone screen | `view.resolve(&theme)` | A tree with action IDs and a binding table, using fresh viewport state. |
| Reuse scroll positions | `view.resolve_in(&theme, session.viewports())` | A screen using the supplied positions. |
| Enforce a different surface’s capabilities | `view.resolve_for(&theme, session.viewports(), caps)` | An error if any branch asks for unavailable behavior. |
| Check a registered surface | `surface.resolve(model, &theme, &session)` | The declared surface’s own capabilities and session. A personal view needs `surface.compose_for` with a viewer. A form uses `fields` or `fields_for`. |
| Wrap content in host layers first | `view.compose_for(...)` | A `Node<Binding<M>>` that still contains callbacks. Use `Resolved::bind` after assembling the tree. |
| Prepare a build-time viewport sample | `view.compose_sample(...)` | Sampling can visit positions in controlled documents. Use `Program::sample_viewport` from application code. |

`Resolved::into_parts` returns an owned tree and handlers. `into_shared_parts` retains an `Arc` to the tree. `into_indexed` separates reusable numeric slots from the actual callbacks. `tree_mut` uses copy-on-write and must preserve the correspondence between action IDs and the table. `Bindings::into_vec` consumes the table in ID order.

For viewport-dependent input, use `binding.dispatch_in(&input, session.viewports(), session.id())` after accepting the event. Plain `dispatch` supplies empty viewport state and a default session ID. Use `session.apply(response)` and send the returned message, if any, to the update function. A scroll or typed draft change can be local to the session. Custom hosts should use the selected program theme for both builder selection and resolution, including `surface.world_view_for(model, &theme)` for a spatial hierarchy. Selecting a menu item both closes the popup and returns an application message. An ignored event requires no model change.
