//! Collections and disclosure patterns are compositions of ordinary views.
use super::{column, grid};
use crate::design::{Design, Standard, Ui};
use forma_model::{Boundary, Direction, Layout, Position, Role, Side, Size, View, ZLayer};

/// A group of semantic list items.
pub fn list<'a, M: 'static>(items: impl IntoIterator<Item = View<'a, M>> + 'a) -> View<'a, M> {
    column(items).role(Role::List).optional_focus_group()
}

/// A table of cells in row-major order using shared column tracks.
pub fn table<'a, M: 'static>(
    tracks: impl IntoIterator<Item = Size>,
    cells: impl IntoIterator<Item = View<'a, M>> + 'a,
) -> View<'a, M> {
    grid(tracks, cells).role(Role::Table).optional_focus_group()
}

/// Divide space between two independent panes.
pub fn split_pane<'a, M: 'static>(
    first: View<'a, M>,
    second: View<'a, M>,
    left_percent: u8,
) -> View<'a, M> {
    grid(
        [Size::Percent(left_percent.min(100)), Size::Fr(1)],
        [first.optional_focus_group(), second.optional_focus_group()],
    )
    .role(Role::SplitPane)
}

/// A controlled disclosure with arbitrary header and body content.
pub fn accordion<'a, M: 'static>(
    header: impl Into<View<'a, M>>,
    expanded: bool,
    content: View<'a, M>,
    change: impl Fn(bool) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    design_accordion(
        Ui::<Standard>::default(),
        header.into(),
        expanded,
        content,
        change,
    )
}
pub(crate) fn design_accordion<'a, M: 'static>(
    ui: Ui<impl Design>,
    header: View<'a, M>,
    expanded: bool,
    content: View<'a, M>,
    change: impl Fn(bool) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    View::compose(move |ctx| {
        let expanded = ctx.control.expanded;
        let style = ctx.style::<crate::styles::AccordionStyle>();
        let rtl = ctx.i18n.direction().is_rtl();
        let header = if style.chevron {
            let arrow = View::compose(move |ctx| {
                let ink = ctx.foreground.resolve(ctx.theme);
                let [a, b, c] = if expanded {
                    [[2, 5], [7, 10], [12, 5]]
                } else if rtl {
                    [[9, 2], [4, 7], [9, 12]]
                } else {
                    [[5, 2], [10, 7], [5, 12]]
                };
                ctx.node().size(14, 14).try_draw(|p| {
                    p.line(a, b, 2, ink)?;
                    p.line(b, c, 2, ink)
                })
            });
            crate::row([header, arrow])
                .width(Size::Percent(100))
                .justify(forma_model::Align::SpaceBetween)
                .align(forma_model::Align::Center)
                .modify(|mut row| {
                    row.label = row.children[0].semantic_label();
                    row
                })
        } else {
            header
        };
        let header = ui.button_with(
            header,
            forma_model::Binding::new(move |_| forma_model::Response::Message(change(!expanded))),
        );
        let mut trigger = ctx.child(0, header.expanded(expanded))?;
        if let Some(radius) = style.radius {
            trigger = trigger.rounded(radius);
        }
        if ctx.capabilities.keyboard
            && let Some(activate) = trigger.action.clone()
        {
            let direction = if expanded != rtl {
                Direction::Left
            } else {
                Direction::Right
            };
            trigger = trigger.on_shortcut(direction, activate);
        }
        let mut group = ctx
            .node()
            .layout(Layout::Column)
            .gap(style.gap)
            .child(trigger);
        if expanded {
            group.children.push(ctx.child(1, content)?);
        }
        Ok(group)
    })
    .expanded(expanded)
}

/// Nested keyed disclosures with a shared indentation step.
pub fn tree<'a, M: 'static>(branches: impl IntoIterator<Item = View<'a, M>> + 'a) -> View<'a, M> {
    design_tree(Ui::<Standard>::default(), branches)
}
pub(crate) fn design_tree<'a, M: 'static>(
    ui: Ui<impl Design>,
    branches: impl IntoIterator<Item = View<'a, M>> + 'a,
) -> View<'a, M> {
    ui.list(branches)
        .role(Role::Tree)
        .style_with(|t, s| s.padding = forma_model::Insets::new(0, 0, 0, t.metrics.indent()))
}

/// A focused group of selectable actions.
pub fn menu<'a, M: 'static>(items: impl IntoIterator<Item = View<'a, M>> + 'a) -> View<'a, M> {
    column(items)
        .try_modify_with(|ctx, node| {
            let style = ctx.style::<crate::styles::MenuStyle>();
            let mut node = node
                .role(Role::Menu)
                .padding(
                    style
                        .padding
                        .unwrap_or_else(|| forma_model::Insets::all(ctx.theme.metrics.item_gap())),
                )
                .rounded(
                    style
                        .radius
                        .unwrap_or_else(|| ctx.theme.decoration.menu_radius()),
                )
                .gap(style.gap.unwrap_or_else(|| ctx.theme.metrics.item_gap()))
                .bg_rgb(ctx.theme.color(forma_model::Color::Surface));
            node.style.z_layer = Some(ZLayer::Floating);
            Ok(style.body.apply(ctx, node))
        })
        .optional_focus_group()
}

/// Anchor floating content to a resolved node identity.
pub fn popover<'a, M: 'static>(
    anchor: &forma_model::NodeId,
    side: Side,
    content: View<'a, M>,
) -> View<'a, M> {
    content
        .position(anchored(anchor.to_string(), side))
        .style(|s| s.z_layer = Some(ZLayer::Floating))
}

fn anchored(target: String, side: Side) -> Position {
    Position::Anchor {
        target,
        side,
        gap: 4,
        boundary: Boundary::Canvas,
    }
}

/// Place context actions at an application-selected point.
pub fn context_menu<'a, M: 'static>(
    point: [i16; 2],
    items: impl IntoIterator<Item = View<'a, M>> + 'a,
) -> View<'a, M> {
    menu(items).position(Position::Fixed(point[0], point[1]))
}

/// A controlled dropdown. The model provides the optional open menu.
pub fn select<'a, M: 'static>(trigger: View<'a, M>, popup: Option<View<'a, M>>) -> View<'a, M> {
    View::compose(move |ctx| {
        let expanded = popup.is_some();
        let trigger = ctx.child(0, trigger.expanded(expanded))?;
        let mut root = ctx
            .node()
            .layout(Layout::Stack)
            .role(Role::Select)
            .with_state(|s| s.expanded = expanded)
            .overflow(forma_model::Overflow::Visible);
        if let Some(popup) = popup {
            let mut popup = ctx.child(1, popup)?;
            if popup.style.position == Position::Flow {
                popup.style.position = anchored(trigger.key.clone(), Side::Bottom);
            }
            popup.style.z_layer.get_or_insert(ZLayer::Floating);
            root.children.extend([trigger, popup]);
        } else {
            root.children.push(trigger);
        }
        Ok(root)
    })
    .optional_focus_group()
}
