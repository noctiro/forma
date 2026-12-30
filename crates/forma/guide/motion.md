# Animate state changes

Use a transition for a change between two model values, a progress clock for a timer and an animation clip for a sequence such as an entrance or exit.

Switches, checkboxes, tabs and segmented controls share a 200 ms cubic Bézier transition. A switch moves its thumb and changes the track color together. Tab and segment indicators slide between choices while the hit regions stay in place. Changing the selection during motion continues from the current position and size.

Tabs and segments paint one passive indicator behind the selected item. Its target is the item's measured box, including padding. A long label can change both the width and position of the destination. When local effects are unavailable or motion is reduced, the same indicator moves directly to its destination. Style it with `TabsStyle` or `SegmentedControlStyle`.

Use `PixelSheet::travel()` as the background of a layer with a translation transition or `animate_layout`. Arrange the cells from the resting appearance to the fully raised appearance. The transition selects them in order while lifting and in reverse while settling. Rapid reversals keep the current lift. All cells share one layout box, so leave transparent space around the resting artwork for expansion. No image timer runs when the layer is stationary. See the [Liquid Glass design](../src/theme/liquid_glass/mod.rs).

A world panel can sample switch movement and checkbox opacity on the host even when client drawing effects are unavailable. Reduced motion settles both controls immediately.

Tooltips appear immediately. Fading a whole tooltip can turn text into a much larger drawing during intermediate frames. For a moving hint, use `tooltip("Details").enter(Animation::slide_from_y(3).duration_ms(120))` and check the drawing budget while hovering.

Hover, focus and press transitions keep their own clocks through a color change, including a release that is still fading after the pointer leaves. Removing a key or disabling the control ends its feedback.

Interaction feedback takes 100 ms, with press feedback capped at 50 ms. Value changes take 180 ms and navigation takes 150 ms. Sliders follow pointer input directly.

Use `theme.with_motion_for(MotionRole::State, timing)` to change discrete transitions. Any view can read `theme.motion_for(role)`. The other roles are `Value` for numerical targets, `Interaction` for input feedback and `Presentation` for navigation, entrances and exits. Disabled timings return `None`. Loading loops respect reduced motion independently. Scope it with `.theme_with(...)` on one control or a subtree. `Motion::immediate()` skips the transition. `PartStyle::transition` controls hover, focus and press paint separately. Use `theme.with_motion(MotionSettings::immediate())` to suppress decorative motion throughout the theme. Playback and countdown clocks still report application time.

Custom controls can share the same timing. Read the resolved value from `ctx.control` inside the [behavior adapter’s content](components.md#compose-custom-controls). Keep a stable key for each moving part. When `ctx.theme.motion_for(MotionRole::State)` returns `Some(timing)`, declare a transition on that part. When it returns `None`, draw the target directly. This keeps local theme overrides and reduced motion effective without a separate animation clock.

For a custom drawing, pass elapsed time to `Motion::sample`. It returns the eased progress and a completion flag. Use the flag to decide when to stop requesting frames. A spring can cross the target while it is still moving.

```rust
use forma::prelude::{Easing, Motion};
use std::{num::NonZeroU32, time::Duration};

let steps = NonZeroU32::new(4).unwrap();
let timing = Motion::new().duration_ms(1000).easing(Easing::Steps(steps));
assert_eq!(timing.sample(Duration::from_millis(250)), (0.25, false));
assert_eq!(timing.sample(Duration::from_secs(1)), (1.0, true));
```

## Show a measurement or countdown

Use `progress_bar(Progress::ratio(value, max))` for measurements and `progress_ring(Progress::countdown(remaining, total))` for a timer. Zero capacity is empty. Changing a value or layout transition in flight continues from the displayed sample, even when the destination stays the same. `Motion::immediate()` settles the transition at once. A stable key keeps the clock running across unrelated redraws. Pass a new position to seek, use `Progress::fixed(position, total)` to pause, and supply a fresh `.at(now)` to restart the same clock. The anchor uses the host animation clock.

```rust
use forma::prelude::*;
use forma::motion::{Timeline, Tween};
use std::time::Duration;

let second = Duration::from_secs(1);
let countdown = Progress::countdown(45 * second, 60 * second);
let ring = progress_ring::<()>(countdown)
    .customize::<ProgressRingStyle>(|s| s.stroke = Some(4));
let bar = progress_bar::<()>(Progress::ratio(7, 10)).width(160);
let elapsed = Duration::from_millis(250);
assert_eq!(countdown.next_unit(elapsed, second), Some(Duration::from_millis(750)));
let score = Tween::new(0, 100, Timeline { duration: second, ..Default::default() });
let displayed = score.sample(elapsed);
assert!((0..=100).contains(&displayed));
```

A progress bar fills its allocated content width after padding and parent constraints. A ring stays centered in the largest square inside its content area. A custom gauge can use `.value_target(ValueTarget::Content { color, shape }, progress)` to follow layout. To keep fixed coordinates, dedicate a drawing layer to `.value_paint(paint, progress)`. A `ValuePaint` specifies the local rectangle, RGB color and `ValueShape`. Use `Painter::value` for manual sampling. For numeric labels, use `next_unit` to schedule text changes independently.

Custom hosts pass monotonic time to `with_interaction` and schedule the next sample using `next_interaction_change()`. Image replacements switch immediately. Tooltip clips and animated state images start on activation, with a separate clock for each viewer.

## Animate a view entering or leaving

A size transition is explicit. Use `.transition_for(MotionProperty::Size, timing)` for changing pixel or percentage dimensions, including a bar moving to zero.

Use a stable key for an animated element. An `exit` clip plays when the element becomes hidden or leaves the tree. Input stops immediately. Removal retains a drawing snapshot at the last measured bounds for the exit. A new batch of removals replaces the previous batch.

```rust
use forma::prelude::*;

fn status(open: bool, busy: bool) -> View<'static, ()> {
    text("Sync")
        .key("status")
        .visible(open)
        .opacity(if busy { 160 } else { 255 })
        .transition_for(MotionProperty::Opacity, Motion::ease_out_ms(120))
        .enter(Animation::parallel([
            Animation::fade_in(),
            Animation::slide_from_y(8),
        ]).duration_ms(200))
        .exit(Animation::fade_out().duration_ms(100))
}

let view = status(true, false).resolve(&Theme::dark())?;
assert!(view.tree().layer.is_some());
# Ok::<(), EngineError>(())
```

Use `animate` for a relative clip that runs while mounted. A repeated declaration with the same clip keeps its clock. Compose separate channels with `Animation::parallel`, play one clip after another with `Animation::sequence`, or offset start times with `Animation::stagger`. Parallel clips may write the same channel in separate time intervals. Overlapping writes are rejected. A finite clip returns to the declared state when it finishes. For a persistent change, update the model and use `transition`.

## Move or replace content

Keep the same key when an existing row changes position. Use `animate_layout` to animate changes to measured bounds. Use `crossfade` when one piece of content replaces another. Give the two destinations different keys under a stable parent.

When artwork moves between two different paths, assign the old and new declarations the same `shared_element` name. Keep that name unique within each view. Replacing the mount starts a fresh clock.

```rust
use forma::prelude::*;

fn details(expanded: bool) -> View<'static, ()> {
    let title = text(if expanded { "All results" } else { "Summary" })
        .key(if expanded { "all" } else { "summary" }).crossfade();
    let emblem = text("A").key(if expanded { "large" } else { "small" })
        .shared_element("team-emblem").animate_layout(Motion::ease_out_ms(180));
    if expanded { column([title, emblem]) } else { row([title, emblem]) }
        .key("results")
}

for expanded in [false, true] {
    let page = details(expanded).resolve(&Theme::light())?;
    let key = if expanded { "results/large" } else { "results/small" };
    assert_eq!(page.tree().children[1].key, key);
}
# Ok::<(), EngineError>(())
```

## Control playback and handle completion

Send `Command::Animation` to control a mounted clip by its scoped `AnimationId`. The available commands are `Pause`, `Resume`, `Seek`, `Replay`, `Cancel` and `Finish`. Pair `.on_animation(...)` with `.animate(...)` to map a terminal outcome to a message after publication. A finite clip still reports completion under reduced motion. A hidden ancestor suppresses events from its descendants.

A replay request uses the key path of the animated view. In this example the model stores the latest terminal outcome.

```rust
use forma::prelude::*;

#[derive(Clone, Debug, PartialEq)]
enum Msg { Replay, Ended(AnimationOutcome) }

fn update(last: &mut Transaction<'_, Option<AnimationOutcome>>, msg: Msg, _: UpdateContext) -> Effects<Msg> {
    match msg {
        Msg::Replay => {
            last.set(None);
            let id = AnimationId(NodeId::new("page").child("mark"));
            Command::Animation(id, AnimationCommand::Replay).into()
        }
        Msg::Ended(outcome) => { last.set(Some(outcome)); Effects::none() }
    }
}

let app = Program::new(|| None, update)
    .sample(Some(AnimationOutcome::Finished))
    .screen("status", |last| {
        let label = if last.is_some() { "Done" } else { "Playing" };
        column([
            text("Saved").key("mark").animate(Animation::fade_in().duration_ms(180))
                .on_animation(Msg::Ended),
            text(label),
            button("Replay").on_press(Msg::Replay),
        ]).key("page")
    });
let mut store = app.store();
let replay = store.update(&app, Msg::Replay).expect("model update");
replay.validate(&app, app.surface("status")?.id())?;
let _ = store.update(&app, Msg::Ended(AnimationOutcome::Finished)).expect("model update");
assert_eq!(*store.model(), Some(AnimationOutcome::Finished));
# Ok::<(), EngineError>(())
```

In the workbench, pause the clock, press **Replay** and click **Step 50 ms** five times. The fourth step publishes the final frame of the 180 ms clip. The fifth delivers `Finished` and changes **Playing** to **Done**. With reduced motion, one step after **Replay** delivers the event.

On an interactive Pumpkin world panel, each eligible viewer receives the event for the frame they see. A viewer with a private frame receives only its events. The host checks the same interaction range, permissions and binding generation as for other panel input. Use an application timer for a shared state change that must happen exactly once across all viewers. HUD layers, read-only panels and tooltips reject animation callbacks.
