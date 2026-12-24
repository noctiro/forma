//! Progress geometry uses ordinary layout and vector drawing.
use forma_model::{
    Align, Binding, Color, Context, Corners, Insets, Layout, Node, Progress, Role, Size,
    ValueShape, ValueTarget, View,
};

fn value_transition<M>(ctx: &Context<'_>, node: Node<Binding<M>>) -> Node<Binding<M>> {
    let node = node.interpolation(ctx.theme.motion.interpolation);
    if let Some(timing) = ctx.theme.motion_for(forma_model::MotionRole::Value) {
        node.transition_for(forma_model::MotionProperty::Value, timing)
    } else {
        node
    }
}

fn track_node<M>(ctx: &Context<'_>, role: Role, width: u16, height: u16) -> Node<Binding<M>> {
    ctx.node()
        .layout(Layout::Stack)
        .size(width, height)
        .role(role)
        .rounded(height / 2)
        .bg_rgb(ctx.theme.color(Color::Control))
}

fn height(ctx: &Context<'_>, default: u16) -> u16 {
    match ctx.height {
        Size::Px(h) => h,
        _ => default,
    }
}

// Reserve the gap inside the flexible section. The handle still travels the
// full input range, even when the remaining section shrinks below the gap.
fn section<A>(
    ctx: &Context<'_>,
    node: Node<A>,
    width: Size,
    h: u16,
    gap: u16,
    leading: bool,
) -> Node<A> {
    let padding = if leading == ctx.i18n.direction().is_rtl() {
        Insets::new(0, 0, 0, gap)
    } else {
        Insets::new(0, gap, 0, 0)
    };
    let name = if leading { "before" } else { "after" };
    Node::stack(ctx.id.part(name).to_string())
        .size(width, h)
        .padding(padding)
        .child(node.size(Size::Percent(100), Size::Percent(100)))
}

fn with_stop<A>(ctx: &Context<'_>, track: Node<A>, h: u16, size: u16, color: Color) -> Node<A> {
    if size == 0 {
        return track;
    }
    let size = size.min(h);
    track
        .layout(Layout::Stack)
        .align(Align::End)
        .justify(Align::Center)
        .padding_xy((h - size) / 2, 0)
        .child(
            Node::new(ctx.id.part("stop").to_string())
                .size(size, size)
                .rounded(size / 2)
                .bg_rgb(ctx.theme.color(color)),
        )
}

pub(super) fn slider_track<M>(ctx: &Context<'_>, progress: Progress) -> Node<Binding<M>> {
    let style = ctx.style::<crate::styles::SliderStyle>();
    // A background on the whole target is independent of its child surfaces.
    let mut parts = ctx.clone();
    parts.background_override = None;
    let track = crate::styles::interactive_part(&parts, &style.track, None);
    let fill = crate::styles::interactive_part(&parts, &style.fill, None);
    let enabled = ctx.control.interactive();
    let track_color = if enabled {
        Color::Control
    } else {
        Color::Disabled
    };
    let fill_color = if enabled {
        Color::Accent
    } else {
        Color::OnDisabled
    };
    let h = style.height.unwrap_or(12).max(1);
    let [tw, th] = style.thumb_size.unwrap_or([h, h]).map(|v| v.max(1));
    let target = height(
        ctx,
        style
            .hit_height
            .unwrap_or(h)
            .max(h)
            .max(if style.thumb.is_some() { th } else { 0 }),
    );
    let h = h.min(target);
    let radius = style.track_radius.unwrap_or(h / 2);
    let amount = (progress.sample(std::time::Duration::ZERO) * 10000.).round() as u16;
    let fill = fill.apply(
        ctx,
        Node::new(ctx.id.part("fill").to_string())
            .size(Size::BasisPoints(amount), Size::Percent(100))
            .rounded(radius)
            .bg_rgb(ctx.theme.color(fill_color)),
    );
    let surface = Node::stack(ctx.id.part("track").to_string())
        .size(Size::Percent(100), h)
        .rounded(radius)
        .bg_rgb(ctx.theme.color(track_color));
    let mut base = ctx
        .node()
        .layout(Layout::Stack)
        .justify(forma_model::Align::Center)
        .size(128, target);
    let surface = track.apply(ctx, surface);
    let split = style.thumb.is_some() && (style.thumb_gap > 0 || style.stop_size > 0);
    let (before, after) = if split {
        let inner = radius.min(style.thumb_gap / 2);
        let left = Corners::new(radius, inner, inner, radius);
        let right = Corners::new(inner, radius, radius, inner);
        let (start, end) = if ctx.i18n.direction().is_rtl() {
            (right, left)
        } else {
            (left, right)
        };
        let stop = if enabled {
            Color::Text
        } else {
            Color::OnDisabled
        };
        let surface = with_stop(ctx, surface.corners(end), h, style.stop_size, stop);
        (
            section(
                ctx,
                fill.corners(start),
                Size::Fr(amount),
                h,
                style.thumb_gap,
                true,
            ),
            section(
                ctx,
                surface,
                Size::Fr(10000 - amount),
                h,
                style.thumb_gap,
                false,
            ),
        )
    } else {
        base = base.child(surface.child(fill));
        if style.thumb.is_none() {
            return base;
        }
        let spacer =
            |name, weight| Node::new(ctx.id.part(name).to_string()).size(Size::Fr(weight), 0);
        (spacer("before", amount), spacer("after", 10000 - amount))
    };
    if let Some(part) = &style.thumb {
        let mut thumb = Node::new(ctx.id.part("thumb").to_string())
            .size(tw, th.min(target))
            .shrink(1)
            .rounded(style.thumb_radius.unwrap_or_else(|| tw.min(th) / 2));
        thumb = if enabled {
            thumb.bg_rgb(ctx.theme.color(Color::Text))
        } else {
            thumb
                .bg_rgb(ctx.theme.color(Color::OnDisabled))
                .border(1, ctx.theme.rgba(Color::Disabled, 255))
        };
        let thumb = part.apply(ctx, thumb);
        base.range_track = Some(Box::new(forma_model::RangeTrack::Thumb {
            key: thumb.key.clone(),
            width: tw,
        }));
        base = base.child(
            Node::row(ctx.id.part("handle").to_string())
                .align(forma_model::Align::Center)
                .size(Size::Percent(100), Size::Percent(100))
                .children([before, thumb, after]),
        );
    }
    base
}

/// A fraction of the allocated content width. Custom fill parts participate in layout.
pub fn progress_bar<'a, M: 'static>(value: Progress) -> View<'a, M> {
    View::compose(move |ctx| {
        let style = ctx.style::<crate::styles::ProgressBarStyle>();
        let h = height(ctx, style.height.unwrap_or(8));
        let w = match ctx.width {
            Size::Px(w) => w,
            _ => 80,
        };

        let layer =
            Node::new(ctx.id.part("fill").to_string()).size(Size::Percent(100), Size::Percent(100));
        let color = ctx.theme.color(Color::Accent);
        if style.gap > 0 || style.stop_size > 0 {
            let fill = style.fill.apply(
                ctx,
                layer.rounded(h / 2).bg_rgb(color).relative_width(value),
            );
            let track = style.track.apply(
                ctx,
                Node::stack(ctx.id.part("track").to_string())
                    .rounded(h / 2)
                    .bg_rgb(ctx.theme.color(Color::Control)),
            );
            let track = with_stop(ctx, track, h, style.stop_size, Color::Accent);
            return Ok(ctx
                .node()
                .role(Role::Progress)
                .layout(Layout::Row)
                .size(w, h)
                .child(value_transition(ctx, fill))
                .child(section(ctx, track, Size::Fr(1), h, style.gap, false)));
        }
        let fill = if style.fill == Default::default() {
            layer.value_target(
                ValueTarget::Content {
                    color,
                    shape: ValueShape::Bar {
                        radius: h / 2,
                        reverse: ctx.i18n.direction().is_rtl(),
                    },
                },
                value,
            )
        } else {
            style.fill.apply(
                ctx,
                layer.rounded(h / 2).bg_rgb(color).relative_width(value),
            )
        };
        let base = track_node(ctx, Role::Progress, w, h);
        Ok(style
            .track
            .apply(ctx, base)
            .child(value_transition(ctx, fill)))
    })
}
/// Clockwise circular progress with a configurable stroke.
pub fn progress_ring<'a, M: 'static>(value: Progress) -> View<'a, M> {
    View::compose(move |ctx| {
        let style = ctx.style::<crate::styles::ProgressRingStyle>();
        let size = match (ctx.width, ctx.height) {
            (Size::Px(w), _) => w,
            (_, Size::Px(h)) => h,
            _ => 24,
        };
        let shape = ValueShape::Ring(style.stroke.unwrap_or(3).max(1));
        let track = ValueTarget::Content {
            shape,
            color: style
                .track
                .unwrap_or_else(|| Color::Control.into())
                .resolve(ctx.theme),
        };
        let fill = ValueTarget::Content {
            shape,
            color: style
                .fill
                .unwrap_or_else(|| Color::Accent.into())
                .resolve(ctx.theme),
        };
        Ok(ctx
            .node()
            .layout(Layout::Stack)
            .role(Role::Progress)
            .size(size, size)
            .display_list(track.record(1.))
            .child(value_transition(
                ctx,
                Node::new(ctx.id.part("fill").to_string())
                    .size(Size::Percent(100), Size::Percent(100))
                    .value_target(fill, value),
            )))
    })
}
