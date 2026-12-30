# Screen post effects

An effect processes scene color before Forma draws the HUD. Minecraft supplies the world. Live and offline previews use the workbench’s **Backdrop** control. The HUD stays transparent in the atlas, Component JSON and exported images.

## Declare once

```rust
use forma::prelude::*;
use forma::post::{Blur, ColorMatrix, Mask};

const FROST: PostEffect = PostEffect::new("menu:frost", |fx| {
    fx.source()
        .blur(Blur::new(4.).resolution(480, 270))
        .color(ColorMatrix::identity().saturation(0.7).brightness(1.1))
        .mask(Mask::rounded_rect(Rect::new(20, 20, 320, 240), 24.))
        .mix(0.85)
});

#[derive(Clone, Observable)]
struct State {
    glass: bool,
    reverse: bool,
    trail: bool,
}

let screen = ScreenSpec::<State>::new("menu")
    .post_effect_if(FROST, |state, _| *state.glass())
    .order_post_effects(|state, _, active| {
        if *state.reverse() { active.reverse() }
    });
let program = Program::new(initial, update).screen(screen, view);
```

Use `screen.post_effects([FROST, GLOW])` for always-active effects. Conditional and constant layers append in declaration order. Predicates see the viewer, original player choices (`ctx.preferences`) and effective constraints (`ctx.accessibility`) even on a memoized view. The latter includes the selected theme and host settings. Use `.post_effect_if(TRAIL, |s, ctx| *s.trail() && !ctx.accessibility.reduced_motion)` to opt out of decorative motion. A clock or history read alone never disables a layer. The preview freezes its animated background under reduced motion while selected programs can still advance. The first active occurrence of each ID wins. The ordering callback can rearrange these entries and inspect their IDs. An empty list releases the screen’s effects.

`Workbench::program` collects every declaration, including initially disabled layers. The native workbench and `Project::workbench` build those resources automatically. Identical declarations share a resource. Conflicting recipes for one ID fail the build. For a standalone project register the declaration with `Project::post_effect`. A standalone Pumpkin page takes IDs via `ScreenPage::post_effects([FROST.id().clone()])`.

Use `PostEffect::external("other:mist")` when a separate pack owns the game effect. Preview skips that layer and displays a warning. Other missing resources are errors. Pumpkin preserves other plugins’ order and removes only entries it added. Use distinct IDs for independent effects.

## Compose images

The callback returns the result image. Each operation consumes the result of the previous operation. Save an image handle to branch or reuse it. Blur radii are in target pixels. A zero radius returns the input. Equivalent blur branches share two draws. Adjacent compatible color, mask and mix operations share one composition pass. A mask limits the visible result while the pass still renders its full target. Use `Mask::union` for multiple panes.

`.mask(mask)` and `.mix(fraction)` use the scene at entry to this effect as the base. Use `.mask_over(base, mask)` or `.mix_with(base, fraction)` for a different base. A fraction of one keeps the processed image. Fixed-size results are resolved to the viewport between effects.

## Write a pass

```rust
use forma::post::{Pass, PostEffect};

const ECHO: PostEffect = PostEffect::new("menu:echo", |fx| {
    let previous = fx.history();
    let echo = fx.pass(Pass::new("echo", include_str!("echo.fsh"))
        .clock()
        .input("World", fx.source())
        .linear("Previous", previous));
    fx.remember(previous, echo);
    echo
});
```

A label is diagnostic and may repeat. Bind any earlier image with nearest sampling using `.input` or bilinear sampling using `.linear`. Use `fx.depth()` for raw reversed world depth in the red channel and `fx.texture(width, height, rgba)` for static RGBA8 pixels. Each history handle needs exactly one writer. Reads see the previous frame, initially transparent black. History follows the active effect ID on each connection. Reordering and switching screens preserve history while the effect remains active. A rendered frame without the effect releases it. A change to the history target’s dimensions, context loss or a different connection also resets it. Pause freezes history and Step commits one frame. An active writer continues updating even when a later effect covers its output. The [preview planner](../crates/preview/src/web/post_plan.rs) tracks each writer and its inputs even when the pass reading its history is hidden. It skips covered passes without live consumers and releases temporary textures after their last use. A moving backdrop only schedules frames when visible or sampled by a live pass.

Every fragment must return a color. To preserve the scene outside a region, sample the input there. The compiler rejects `discard` because intermediate targets are reused without clearing.

Source line endings are normalized to LF before comparison, validation and emission. Shared GLSL defines `vec4 shade(vec2 uv)` with bottom-left UV origin. Forma supplies `OutSize`, `canvasScale()` and top-left `logicalPosition(uv)` on the centered 960 × 540 canvas. A binding named World provides `WorldSampler` and `WorldSize`. Use `.regions(mask)` for signed `regionDistance(logicalPoint)`. The optional `.clock()` exposes `Time` in seconds.

Write the algorithm once. The compiler generates GLSL 330 and GLSL ES 300 wrappers with the same inputs, sampling and operations. Forma owns the shader entry points, versions, preprocessor directives, uniforms, precision and layout. Use ordinary GLSL functions or Rust composition for reusable code. Native builds parse and link both programs using glslang, including unused custom steps. Device precision and the supplied scene can still differ.

A bound `Pass<'fx>` borrows its recipe. Construct a fresh pass in a helper when sharing code between effects. Use `Workbench::build_bundle()` for an offline session with the atlas and all declared effects. Custom native builders call `forma_post::compile(&effects)` once, then `write_pack(&mut assets)` for game files and/or `into_preview()` for the browser library. Both shader profiles are validated regardless of the requested output.

## Inspect the cost

Build output lists Minecraft draws, output pixels at 1920 × 1080 and temporary and persistent color storage. Estimates exclude driver overhead, depth attachments and texture reads. Smaller intermediate sizes reduce filter cost. Unused history writers are pruned. A mask over the same image is removed after validation. An identity result produces an empty chain with zero effect draws and zero temporary targets.

The workbench sends resources once and includes only active IDs in snapshots. Static scenes redraw on changes. Dynamic scenes stop when hidden or paused. **Step** advances the local scene by 50 ms. WebGL errors leave the HUD and CSS backdrop available with a diagnostic.

See [Post effects](../examples/post-effects/README.md) for an editable stack and [Liquid Glass](../examples/design/README.md#liquid-glass) for a scoped background effect in a Pumpkin plugin.
