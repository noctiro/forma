//! Layout, themed panels, modal scopes and scrolling.
use crate::design::{Design, Standard, Ui};
use forma_model::{Align, Axis, Color, Gap, Layout, Role, ScrollAxis, Size, View, ZLayer};

fn container<'a, M: 'static>(
    layout: Layout,
    children: impl IntoIterator<Item = View<'a, M>> + 'a,
) -> View<'a, M> {
    View::compose(move |ctx| {
        let mut node = ctx.node().layout(layout);
        let children = children.into_iter();
        node.children.reserve_exact(children.size_hint().0);
        for (slot, child) in children.enumerate() {
            node.children.push(ctx.child(slot, child)?);
        }
        Ok(node)
    })
}

/// Lay out a horizontal sequence.
pub fn row<'a, M: 'static>(children: impl IntoIterator<Item = View<'a, M>> + 'a) -> View<'a, M> {
    container(Layout::Row, children)
}

/// Lay out a vertical sequence.
pub fn column<'a, M: 'static>(children: impl IntoIterator<Item = View<'a, M>> + 'a) -> View<'a, M> {
    container(Layout::Column, children)
}

/// Wrap children onto new lines.
pub fn flow<'a, M: 'static>(children: impl IntoIterator<Item = View<'a, M>> + 'a) -> View<'a, M> {
    container(Layout::Flow, children)
}

/// Overlay children in a shared rectangle.
pub fn stack<'a, M: 'static>(children: impl IntoIterator<Item = View<'a, M>> + 'a) -> View<'a, M> {
    container(Layout::Stack, children)
}

/// Arrange children in explicit tracks.
pub fn grid<'a, M: 'static>(
    tracks: impl IntoIterator<Item = Size>,
    children: impl IntoIterator<Item = View<'a, M>> + 'a,
) -> View<'a, M> {
    container(Layout::Grid(tracks.into_iter().collect()), children)
}

/// Flexible empty space on the main axis.
pub fn spacer<'a, M: 'static>() -> View<'a, M> {
    View::compose(|ctx| Ok(ctx.node().size(0, 0).grow(1)))
}

/// A themed container with no implicit content padding.
pub fn panel<'a, M: 'static>(content: View<'a, M>) -> View<'a, M> {
    surface(content, Surface::Panel)
}
/// A themed surface with standard inner spacing.
pub fn card<'a, M: 'static>(content: View<'a, M>) -> View<'a, M> {
    surface(content, Surface::Card)
}

pub(crate) enum Surface {
    Card,
    Panel,
    Alert,
    Tooltip,
    Toast,
    Badge,
}
pub(crate) fn surface<'a, M: 'static>(content: View<'a, M>, kind: Surface) -> View<'a, M> {
    use crate::styles::*;
    use forma_model::Insets;
    View::compose(move |ctx| {
        let theme = ctx.theme;
        let mut style = theme.surface(Color::Surface);
        let mut fg = ctx.foreground;
        let mut role = Role::Panel;
        style.padding = theme.metrics.padding;
        style.gap = Gap::all(theme.metrics.gap);
        style.typography = theme.base_typography.clone();
        macro_rules! settings {
            ($ty:ty) => {{
                let cfg = ctx.style::<$ty>();
                if let Some(p) = cfg.padding {
                    style.padding = p
                }
                if let Some(r) = cfg.radius {
                    style.appearance.corners = forma_model::Corners::uniform(r)
                }
                cfg.body.clone()
            }};
        }
        let body = match kind {
            Surface::Card => settings!(CardStyle),
            Surface::Panel => {
                style.padding = Insets::ZERO;
                settings!(PanelStyle)
            }
            Surface::Tooltip => {
                style.padding = Insets::xy(6, 5);
                style.appearance.corners =
                    forma_model::Corners::uniform(theme.decoration.control_radius());
                style.appearance.background = Some(forma_model::Background::solid(
                    theme.color(Color::SurfaceRaised),
                ));
                settings!(TooltipStyle)
            }
            Surface::Alert | Surface::Toast => {
                role = Role::Alert;
                style.z_layer = Some(ZLayer::Notification);
                if matches!(kind, Surface::Toast) {
                    style.padding = Insets::xy(10, 6);
                    settings!(ToastStyle)
                } else {
                    let (bg, ink) = match ctx.control.tone {
                        forma_model::Tone::Neutral => (Color::Control, Color::Text),
                        forma_model::Tone::Danger => (Color::Error, Color::OnError),
                        forma_model::Tone::Warning => (Color::Warning, Color::OnWarning),
                        forma_model::Tone::Success => (Color::Success, Color::OnSuccess),
                    };
                    style.appearance.background =
                        Some(forma_model::Background::solid(theme.color(bg)));
                    fg = ink.into();
                    settings!(AlertStyle)
                }
            }
            Surface::Badge => {
                role = Role::Generic;
                style = theme.surface(Color::Accent);
                fg = Color::OnAccent.into();
                style.padding = Insets::xy(6, 2);
                style.appearance.corners =
                    forma_model::Corners::uniform(theme.decoration.pill_radius());
                style.align = Align::Center;
                style.justify = Align::Center;
                settings!(BadgeStyle)
            }
        };
        let child = if !matches!(kind, Surface::Badge | Surface::Alert) && !body.has_foreground() {
            ctx.child(0, content)?
        } else {
            let mut context = body.label_context(ctx, fg);
            if !matches!(kind, Surface::Badge) {
                context.text_role = ctx.text_role;
            }
            context.child(0, content)?
        };
        let node = body
            .apply(ctx, ctx.node().styled(style).role(role))
            .child(child);
        if matches!(kind, Surface::Toast)
            && let Some(motion) = theme.motion_for(forma_model::MotionRole::Presentation)
            && ctx.capabilities.local_effects
        {
            return Ok(node.crossfade(motion));
        }
        Ok(node)
    })
}

/// A viewport whose content may overflow on the selected axes.
pub fn scroll_view<'a, M: 'static>(axis: ScrollAxis, body: View<'a, M>) -> View<'a, M> {
    let layout = match axis {
        ScrollAxis::Horizontal => Layout::Row,
        ScrollAxis::Vertical | ScrollAxis::Both => Layout::Column,
    };
    container(layout, [body]).scrollable(axis)
}

/// An interactive track. Set its length with `width` or `height`, or let it fill the parent.
pub fn scroll_bar<'a, M: 'static>(viewport: &forma_model::NodeId, axis: Axis) -> View<'a, M> {
    track(viewport, axis, TrackKind::Interactive)
}

/// A passive position indicator with the same sizing rules as [`scroll_bar`].
pub fn scroll_indicator<'a, M: 'static>(viewport: &forma_model::NodeId, axis: Axis) -> View<'a, M> {
    track(viewport, axis, TrackKind::Indicator)
}

enum TrackKind {
    Interactive,
    Indicator,
}

fn track<'a, M: 'static>(
    viewport: &forma_model::NodeId,
    axis: Axis,
    kind: TrackKind,
) -> View<'a, M> {
    use forma_model::{Node, Position, ThumbAxis};
    let viewport = viewport.clone();
    View::compose(move |ctx| {
        let style = ctx.style::<crate::styles::ScrollBarStyle>();
        let mut size = [Size::Px(style.thickness.unwrap_or(4).max(1)); 2];
        let mut axes = [ThumbAxis::Fixed; 2];
        size[axis.index()] = Size::Percent(100);
        let sizing = ThumbAxis::Proportional {
            min: style.min_thumb_length.unwrap_or(8),
            max: style.max_thumb_length,
        };
        axes[axis.index()] = sizing;
        let thumb = Node::new(ctx.id.part("thumb").to_string())
            .size(Size::Percent(100), Size::Percent(100))
            .bg(ctx.theme.rgba(Color::Accent, 220))
            .rounded(2)
            .position(Position::Fixed(0, 0))
            .scroll_thumb(viewport.to_string(), axes);
        let track = ctx
            .node()
            .layout(Layout::Stack)
            .size(size[0], size[1])
            .bg(ctx.theme.rgba(Color::Control, 140))
            .rounded(2)
            .child(style.thumb.apply(ctx, thumb));
        let track = style.track.apply(ctx, track);
        Ok(match kind {
            TrackKind::Interactive => ctx.scroll_track(
                track.role(Role::ScrollBar).named("Scroll"),
                &viewport,
                axis,
                sizing,
            ),
            TrackKind::Indicator => track,
        })
    })
}

/// A titled modal with supporting content and application-supplied actions.
/// Mark the preferred action with [`View::primary`] and bind cancellation with
/// [`View::on_page_shortcut`]. Use [`modal`] for completely custom content.
pub fn dialog<'a, M: 'static>(
    title: impl Into<View<'a, M>>,
    message: impl Into<View<'a, M>>,
    actions: impl IntoIterator<Item = View<'a, M>> + 'a,
) -> View<'a, M> {
    design_dialog(
        Ui::<Standard>::default(),
        title.into(),
        message.into(),
        actions,
    )
}

pub(crate) fn design_dialog<'a, M: 'static>(
    ui: Ui<impl Design>,
    title: View<'a, M>,
    message: View<'a, M>,
    actions: impl IntoIterator<Item = View<'a, M>> + 'a,
) -> View<'a, M> {
    let body = column([
        title.title(),
        message.foreground(Color::Muted),
        flow(actions).justify(Align::End).gap(8),
    ])
    .gap(16);
    ui.modal(ui.panel(body).padding(24).width(320))
}

/// Constrain focus and input to the supplied content.
pub fn modal<'a, M: 'static>(body: View<'a, M>) -> View<'a, M> {
    View::compose(move |ctx| {
        use forma_model::{HitBehavior, Position, ViewportFit};
        let mut root = ctx
            .node()
            .layout(Layout::Stack)
            .size(Size::Percent(100), Size::Percent(100))
            .role(Role::Modal)
            .with_style(|s| {
                s.align = Align::Center;
                s.justify = Align::Center;
                s.z_layer = Some(ZLayer::Modal);
            });
        let mut child = ctx.child(0, body)?;
        if child.action.is_none() && child.secondary_action.is_none() && child.drag_action.is_none()
        {
            child = child.hit(HitBehavior::Block);
        }
        let motion = ctx
            .theme
            .motion_for(forma_model::MotionRole::Presentation)
            .filter(|_| ctx.capabilities.local_effects);
        if let Some(scrim) = ctx.style::<crate::styles::ModalStyle>().scrim {
            let color = scrim.resolve(ctx.theme);
            let mut shade = ctx
                .child(
                    1,
                    View::compose(move |c| Ok(c.node().background(color.into()))),
                )?
                .position(Position::Fixed(0, 0))
                .size(Size::Percent(100), Size::Percent(100))
                .hit(HitBehavior::PassThrough);
            if ctx.capabilities.local_effects {
                shade = shade.background_viewport(ViewportFit::Fill);
            }
            if let Some(timing) = motion {
                shade = shade.crossfade(timing);
            }
            root = root.child(shade);
        }
        if let Some(timing) = motion
            && child
                .transition
                .as_ref()
                .is_none_or(|t| t.enter.is_none() && t.exit.is_none())
        {
            child = child.crossfade(timing);
        }
        Ok(root.child(child))
    })
}

/// A horizontal separator.
pub fn divider<'a, M: 'static>() -> View<'a, M> {
    View::compose(|ctx| {
        Ok(ctx
            .node()
            .size(Size::Percent(100), 1)
            .bg_rgb(ctx.theme.color(Color::Border)))
    })
}
