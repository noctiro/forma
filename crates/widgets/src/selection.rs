//! Keyed choices. Each item owns its input and the group owns the indicator.
use crate::design::{ChoiceKey, Design, Picker, Ui};
use crate::styles::{
    ChoiceItemStyle, ChoiceListStyle, MenuItemStyle, RadioGroupStyle, RadioMark,
    SegmentedControlStyle, StripShape, TabsStyle,
};
use forma_model::{
    Align, Background, Binding, Color, Context, Corners, Direction, EngineError, HitBehavior,
    Label, Layout, Node, PaintPatch, PartStyle, Position, Response, Rgba, Role, Side, Size, Tone,
    View, ZLayer,
};
use std::sync::Arc;

/// Semantics and default orientation for a group of keyed choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceRole {
    /// Horizontal page choices in a tab list.
    Tab,
    /// Horizontal radio choices in a segmented control.
    Segment,
    /// Vertical radio choices.
    Radio,
    /// Vertical choices in a menu.
    MenuItem,
}

impl ChoiceRole {
    fn role(self) -> Role {
        match self {
            Self::Tab => Role::Tab,
            Self::Segment | Self::Radio => Role::Radio,
            Self::MenuItem => Role::MenuItem,
        }
    }

    fn group_role(self) -> Role {
        match self {
            Self::Tab => Role::TabList,
            Self::Segment | Self::Radio => Role::RadioGroup,
            Self::MenuItem => Role::Menu,
        }
    }

    fn horizontal(self) -> bool {
        matches!(self, Self::Tab | Self::Segment)
    }
}

fn item_node<M: 'static>(
    ctx: &Context<'_>,
    label: View<'_, M>,
    style: &ChoiceItemStyle,
    kind: ChoiceRole,
    mark: Option<RadioMark>,
) -> Result<Node<Binding<M>>, EngineError> {
    let mut part = style.body.clone();
    if ctx.control.selected {
        part.merge(&style.selected);
    }
    let theme = ctx.theme;
    let mut item = ctx
        .node()
        .role(kind.role())
        .layout(Layout::Stack)
        .padding(style.padding.unwrap_or(theme.metrics.control_padding))
        .rounded(
            style
                .radius
                .unwrap_or_else(|| theme.decoration.control_radius()),
        )
        .justify(Align::Center)
        .align(if kind == ChoiceRole::MenuItem {
            Align::Start
        } else {
            Align::Center
        });
    if ctx.height == forma_model::Size::Auto {
        item.style.constraints.min_height = theme.metrics.height(style.size.unwrap_or_default());
    }
    if kind.horizontal() {
        item.style.layer = 1;
    } else if let Some(mark) = mark {
        let (size, solid) = match mark {
            RadioMark::Ring(size) => (size.max(6), false),
            RadioMark::Filled(size) => (size.max(6), true),
        };
        let ink = if !ctx.control.interactive() {
            Color::OnDisabled
        } else if ctx.control.selected {
            Color::Accent
        } else {
            Color::Muted
        };
        let mut ring = Node::stack(ctx.id.part("ring").to_string())
            .size(size, size)
            .rounded(size / 2)
            .border(2, theme.rgba(ink, 255))
            .align(Align::Center)
            .justify(Align::Center);
        if ctx.control.selected {
            let dot = if solid {
                ring = ring.bg_rgb(theme.color(ink));
                if ctx.control.interactive() {
                    Color::OnAccent
                } else {
                    Color::Disabled
                }
            } else {
                ink
            };
            ring = ring.child(
                Node::new(ctx.id.part("dot").to_string())
                    .size(size / 2, size / 2)
                    .rounded(size / 2)
                    .bg_rgb(theme.color(dot)),
            );
        }
        item = item
            .layout(Layout::Row)
            .justify(Align::Start)
            .gap(theme.metrics.gap)
            .child(ring);
    } else if !ctx.control.interactive() {
        item = item.bg_rgb(theme.color(Color::Disabled));
        if ctx.control.selected {
            item = item.border(1, theme.rgba(Color::OnDisabled, 255));
        }
    } else if ctx.control.selected {
        item = item.bg_rgb(theme.color(Color::Accent));
    } else if kind == ChoiceRole::Radio {
        item = item.bg_rgb(theme.color(Color::Control));
    }
    let foreground = match ctx.control.tone {
        _ if !ctx.control.interactive() => Color::OnDisabled,
        _ if !kind.horizontal() && mark.is_none() && ctx.control.selected => Color::OnAccent,
        Tone::Neutral => Color::Text,
        Tone::Danger => Color::Error,
        Tone::Warning => Color::Warning,
        Tone::Success => Color::Success,
    };
    if item.style.appearance.background.is_some()
        || ctx.background_override.is_some()
        || part
            .base
            .as_ref()
            .is_some_and(|p| p.background.is_some() || p.image.is_some())
    {
        part = crate::styles::interactive_part(ctx, &part, None);
    } else {
        // Feedback overlays the passive track. Keep label geometry independent
        // from the indicator's position throughout an interrupted transition.
        let wash = |alpha| PaintPatch::default().background(theme.rgba(Color::Text, alpha));
        if part.hovered.is_none() {
            part = part.hovered(wash(24));
        }
        if part.pressed.is_none() {
            part = part.pressed(wash(44));
        }
        if part.focused.is_none() {
            part = part.focused(PaintPatch::default().border(1, theme.rgba(Color::Focus, 255)));
        }
    }
    let label = part.label_context(ctx, foreground).child(0, label)?;
    item.label = label.semantic_label();
    Ok(part.apply(ctx, item).child(label))
}

/// A command with arbitrary content, styled independently from buttons.
pub fn menu_item<'a, M: 'static>(content: impl Into<View<'a, M>>) -> View<'a, M> {
    let content = content.into();
    View::compose(move |ctx| {
        item_node(
            ctx,
            content,
            &ctx.style::<MenuItemStyle>().item,
            ChoiceRole::MenuItem,
            None,
        )
    })
}

fn choices<'a, K, M: 'static>(
    ctx: &Context<'_>,
    kind: ChoiceRole,
    style: Option<&ChoiceItemStyle>,
    mark: Option<RadioMark>,
    items: impl IntoIterator<Item = (K, View<'a, M>)>,
    active: &K,
    change: impl Fn(K) -> M + Send + Sync + 'static,
) -> Result<Node<Binding<M>>, EngineError>
where
    K: std::fmt::Display + PartialEq + Clone + Send + Sync + 'static,
{
    let change = Arc::new(change);
    let items = items.into_iter();
    let role = kind.group_role();
    let layout = if kind.horizontal() {
        Layout::Row
    } else {
        Layout::Column
    };
    let mut group = ctx.node().role(role).layout(layout);
    group
        .children
        .reserve_exact(items.size_hint().0 + usize::from(style.is_some() && kind.horizontal()));
    for (slot, (key, content)) in items.enumerate() {
        let selected = &key == active;
        let change = Arc::clone(&change);
        let content = match style {
            Some(style) => View::compose(move |ctx| item_node(ctx, content, style, kind, mark)),
            None => content,
        };
        let item = choice(kind, key, content, selected, move |key| {
            Response::Message(change(key))
        });
        group.children.push(ctx.child(slot, item)?);
    }
    Ok(group)
}

/// Bind stable identity, selection state and a typed local or application response.
pub fn choice<'a, K, M: 'static>(
    kind: ChoiceRole,
    key: K,
    content: View<'a, M>,
    selected: bool,
    activate: impl Fn(K) -> Response<M> + Send + Sync + 'static,
) -> View<'a, M>
where
    K: std::fmt::Display + Clone + Send + Sync + 'static,
{
    let checked = kind.role() == Role::Radio && selected;
    content
        .key(&key)
        .checked(checked)
        .selected(selected)
        .modify(move |mut node| {
            node.state.selected = selected;
            node.state.checked = checked;
            node.role(kind.role())
                .on_click(Binding::new(move |_| activate(key.clone())))
        })
}

/// Group custom views as mutually exclusive choices without adding artwork.
///
/// Each key owns the identity and primary action of its item. The item's root
/// receives the effective selection in [`Context::control`] before composition.
/// Radio and segment items also expose the selection as `checked`. The group
/// provides keyboard focus navigation where supported. Use [`tabs`],
/// [`segmented_control`] or [`radio_group`] for the built-in visuals.
///
/// # Examples
///
/// ```
/// use forma_model::{Role, Theme, View};
/// use forma_widgets::{ChoiceRole, choice_group};
///
/// let swatch = |color| View::compose(move |ctx| {
///     let radius = if ctx.control.selected { 10 } else { 3 };
///     Ok(ctx.node().size(20, 20).rounded(radius).bg_rgb(color))
/// });
/// let palette = choice_group(ChoiceRole::Segment, [
///     (0, swatch(0xbb5500).label("Amber")),
///     (1, swatch(0x1155bb).label("Blue")),
/// ], 1, |index| index).gap(4).resolve(&Theme::dark())?;
/// assert_eq!(palette.tree().role, Role::RadioGroup);
/// assert!(palette.tree().children[1].state.checked);
/// # Ok::<(), forma_model::EngineError>(())
/// ```
pub fn choice_group<'a, K, M: 'static>(
    role: ChoiceRole,
    items: impl IntoIterator<Item = (K, View<'a, M>)> + 'a,
    active: K,
    change: impl Fn(K) -> M + Send + Sync + 'static,
) -> View<'a, M>
where
    K: std::fmt::Display + PartialEq + Clone + Send + Sync + 'static,
{
    View::compose(move |ctx| choices(ctx, role, None, None, items, &active, change))
        .optional_focus_group()
}

/// A single selection presented as a list. Uses the same keys, radio semantics
/// and keyboard navigation as [`radio_group`], with independent row styling.
pub fn choice_list<'a, K: ChoiceKey, M: 'static>(
    items: impl IntoIterator<Item = (K, View<'a, M>)> + 'a,
    active: K,
    change: impl Fn(K) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    View::compose(move |ctx| {
        let style = ctx.style::<ChoiceListStyle>();
        let mut group = choices(
            ctx,
            ChoiceRole::Radio,
            Some(&style.item),
            None,
            items,
            &active,
            change,
        )?;
        let count = group.children.len();
        for (index, item) in group.children.iter_mut().enumerate() {
            item.style.align = Align::Start;
            if let Some(inner) = style.inner_radius
                && (!item.state.selected || style.checkmark)
            {
                let corners = &mut item.style.appearance.corners;
                if index != 0 {
                    corners.top_left = inner;
                    corners.top_right = inner;
                }
                if index + 1 != count {
                    corners.bottom_left = inner;
                    corners.bottom_right = inner;
                }
            }
            if style.checkmark && item.state.selected {
                let key = forma_model::NodeId::from_path(&item.key).part("check");
                let color = if item.state.interactive() {
                    Color::Focus
                } else {
                    Color::OnDisabled
                };
                item.style.layout = Layout::Row;
                item.style.align = Align::Center;
                item.style.justify = Align::SpaceBetween;
                item.children.push(
                    Node::new(key.to_string())
                        .size(20, 20)
                        .paint(crate::controls::checkmark(ctx.theme.color(color)).paint()),
                );
            }
        }
        Ok(group.gap(style.gap.unwrap_or_else(|| ctx.theme.metrics.item_gap())))
    })
    .optional_focus_group()
}

/// A vertical group of mutually exclusive options.
pub fn radio_group<'a, K, M: 'static>(
    items: impl IntoIterator<Item = (K, View<'a, M>)> + 'a,
    active: K,
    change: impl Fn(K) -> M + Send + Sync + 'static,
) -> View<'a, M>
where
    K: std::fmt::Display + PartialEq + Clone + Send + Sync + 'static,
{
    View::compose(move |ctx| inline(ctx, items, &active, change)).optional_focus_group()
}

fn inline<'a, K, M: 'static>(
    ctx: &Context<'_>,
    items: impl IntoIterator<Item = (K, View<'a, M>)>,
    active: &K,
    change: impl Fn(K) -> M + Send + Sync + 'static,
) -> Result<Node<Binding<M>>, EngineError>
where
    K: std::fmt::Display + PartialEq + Clone + Send + Sync + 'static,
{
    let style = ctx.style::<RadioGroupStyle>();
    let group = choices(
        ctx,
        ChoiceRole::Radio,
        Some(&style.item),
        style.mark,
        items,
        active,
        change,
    )?;
    Ok(group.gap(style.gap.unwrap_or_else(|| ctx.theme.metrics.item_gap())))
}

fn connect<A>(group: &mut Node<A>, inner: u16, rtl: bool) {
    let count = group.children.len();
    for (index, item) in group.children.iter_mut().enumerate() {
        if item.state.selected {
            continue;
        }
        let corners = &mut item.style.appearance.corners;
        let (first, last) = (index == 0, index + 1 == count);
        let (left, right) = if rtl { (last, first) } else { (first, last) };
        if !left {
            corners.top_left = inner;
            corners.bottom_left = inner;
        }
        if !right {
            corners.top_right = inner;
            corners.bottom_right = inner;
        }
    }
}

fn with_indicator<A>(
    ctx: &Context<'_>,
    mut group: Node<A>,
    shape: StripShape,
    indicator: &PaintPatch,
    radius: Option<u16>,
) -> Node<A> {
    if let StripShape::Connected(inner) = shape {
        connect(&mut group, inner, ctx.i18n.direction().is_rtl());
        return group;
    }
    let Some(active) = group.children.iter().find(|child| child.state.selected) else {
        return group;
    };
    let target = active.key.clone();
    let theme = ctx.theme;
    let base = match ctx
        .background_override
        .or(group.style.appearance.background.as_ref())
    {
        Some(Background::Solid(color)) => *color,
        _ => theme.rgba(Color::Control, 255),
    };
    let accent = outline(
        base,
        theme.color(if ctx.control.interactive() {
            Color::Accent
        } else {
            Color::Border
        }),
    );
    let marker = Node::stack(ctx.id.part("indicator").to_string())
        .position(Position::Cover { target })
        .hit(HitBehavior::PassThrough);
    let part = PartStyle::default().base(indicator.clone());
    let mut marker = if let StripShape::Underline(h) = shape {
        let line = Node::new(ctx.id.part("underline").to_string())
            .size(Size::Percent(100), h)
            .corners(Corners::new(h, h, 0, 0))
            .bg_rgb(accent);
        marker.justify(Align::End).child(part.apply(ctx, line))
    } else {
        part.apply(
            ctx,
            marker
                .rounded(radius.unwrap_or_else(|| theme.decoration.control_radius()))
                .bg_rgb(base.mix_rgb(accent, 20).rgb_bits())
                .border(1, Rgba::rgba(accent, 255)),
        )
    };
    if ctx.capabilities.local_effects
        && let Some(timing) = theme.motion_for(forma_model::MotionRole::State)
    {
        group = group.dynamic();
        marker = marker
            .with_layer(|layer| {
                layer.draw_only = true;
                layer.snap_translation = true;
            })
            .animate_layout(timing);
    }
    group.child(marker)
}

// A near-identical accent and track need a contrasting outline. Explicit
// indicator paint is applied afterwards and always wins.
fn outline(base: Rgba, accent: u32) -> u32 {
    fn luminance(rgb: u32) -> f64 {
        let [_, r, g, b] = rgb.to_be_bytes();
        let linear = |v| {
            let c = f64::from(v) / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }
    let a = luminance(base.rgb_bits()) + 0.05;
    let b = luminance(accent) + 0.05;
    if a.max(b) >= 3. * a.min(b) {
        accent
    } else if a * a >= 0.05 * 1.05 {
        0
    } else {
        0xffffff
    }
}

macro_rules! strip_widget {
    ($name:ident, $build:ident, $style:ty, $kind:ident, $doc:literal) => {
        #[doc = $doc]
        pub fn $name<'a, K, M: 'static>(
            items: impl IntoIterator<Item = (K, View<'a, M>)> + 'a,
            active: K,
            change: impl Fn(K) -> M + Send + Sync + 'static,
        ) -> View<'a, M>
        where
            K: std::fmt::Display + PartialEq + Clone + Send + Sync + 'static,
        {
            View::compose(move |ctx| $build(ctx, items, &active, change)).optional_focus_group()
        }

        fn $build<'a, K, M: 'static>(
            ctx: &Context<'_>,
            items: impl IntoIterator<Item = (K, View<'a, M>)>,
            active: &K,
            change: impl Fn(K) -> M + Send + Sync + 'static,
        ) -> Result<Node<Binding<M>>, EngineError>
        where
            K: std::fmt::Display + PartialEq + Clone + Send + Sync + 'static,
        {
            let style = ctx.style::<$style>();
            let kind = ChoiceRole::$kind;
            let gap = style.gap.unwrap_or(if kind == ChoiceRole::Segment {
                1
            } else {
                ctx.theme.metrics.item_gap()
            });
            let group = choices(ctx, kind, Some(&style.item), None, items, active, change)?;
            let inset = style.inset.unwrap_or(2);
            let group =
                group
                    .gap(gap)
                    .padding(inset)
                    .rounded(style.radius.unwrap_or_else(|| {
                        ctx.theme.decoration.control_radius().saturating_add(inset)
                    }))
                    .bg_rgb(ctx.theme.color(Color::Control));
            let group = PartStyle::default()
                .base(style.track.clone())
                .apply(ctx, group);
            Ok(with_indicator(
                ctx,
                group,
                style.shape,
                &style.indicator,
                style.item.radius,
            ))
        }
    };
}
strip_widget!(
    tabs,
    tab_strip,
    TabsStyle,
    Tab,
    "Keyed horizontal page choices."
);
strip_widget!(
    segmented_control,
    segmented,
    SegmentedControlStyle,
    Segment,
    "A compact horizontal radio group."
);

/// Standalone inline choice, equivalent to the standard design's picker.
pub fn picker<'a, K: ChoiceKey, L: Into<Label<'a>> + 'a, M: 'static>(
    items: impl IntoIterator<Item = (K, L)> + 'a,
    active: K,
    change: impl Fn(K) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    radio_group(
        items.into_iter().map(|(k, l)| (k, crate::text(l))),
        active,
        change,
    )
}

/// Present the choices using the active design's radio group.
pub fn inline_picker<'a, K: ChoiceKey, M: 'static>(
    ui: Ui<impl Design>,
    picker: Picker<'a, K, M>,
) -> View<'a, M> {
    ui.radio_group(
        picker.items.map(|(k, l)| (k, crate::text(l))),
        picker.active,
        picker.change,
    )
}

/// Let each label share spare space on a segmented strip.
pub fn segmented_picker<'a, K: ChoiceKey, M: 'static>(
    ui: Ui<impl Design>,
    picker: Picker<'a, K, M>,
) -> View<'a, M> {
    ui.segmented_control(
        picker.items.map(|(k, l)| (k, crate::text(l))),
        picker.active,
        picker.change,
    )
    .modify(|mut group| {
        for item in &mut group.children {
            if item.role == Role::Radio {
                item.style.constraints.grow = 1;
            }
        }
        group
    })
}

struct Open;

/// Compose a button with an anchored choice menu. Hosts without keyboard
/// navigation get the same options as an inline radio group.
pub fn menu_picker<'a, K: ChoiceKey, M: 'static>(
    ui: Ui<impl Design>,
    picker: Picker<'a, K, M>,
) -> View<'a, M> {
    View::compose(move |ctx| {
        if !ctx.capabilities.keyboard {
            return ctx.compose(inline_picker(ui, picker));
        }
        picker_menu(ui, ctx, picker.items, &picker.active, picker.change)
    })
    .optional_focus_group()
}

// Keep the accessible name independent of the indicator.
fn caption<'a, M: 'static>(label: View<'a, M>, mark: View<'a, M>, leading: bool) -> View<'a, M> {
    crate::row(if leading {
        [mark, label]
    } else {
        [label, mark]
    })
    .align(Align::Center)
    .gap(8)
    .modify(move |mut node| {
        node.label = node.children[usize::from(leading)].semantic_label();
        node
    })
}

fn picker_menu<'a, K, L, M: 'static>(
    ui: Ui<impl Design>,
    ctx: &Context<'_>,
    items: impl Iterator<Item = (K, L)>,
    active: &K,
    change: impl Fn(K) -> M + Send + Sync + 'static,
) -> Result<Node<Binding<M>>, EngineError>
where
    K: std::fmt::Display + PartialEq + Clone + Send + Sync + 'static,
    L: Into<Label<'a>> + 'a,
{
    let mut items = items.peekable();
    let empty = items.peek().is_none();
    let owner = (!empty && ctx.control.interactive()).then(|| ctx.local::<Open>());
    let expanded = owner.as_ref().is_some_and(|(_, state)| state.is_some());
    if let Some((owner, None)) = &owner {
        ctx.sample_local(owner, || Open);
    }
    let mut current = None;
    let popup = if let Some((owner, Some(_))) = &owner {
        let change = Arc::new(change);
        let options = items.map(|(key, label)| {
            let label = label.into();
            let selected = &key == active;
            if selected {
                current = Some(label.clone());
            }
            let change = Arc::clone(&change);
            let tick = View::compose(move |ctx| {
                let mut mark = ctx.node().size(14, 14);
                if selected {
                    mark = mark.paint(
                        crate::controls::checkmark(ctx.foreground.resolve(ctx.theme)).paint(),
                    );
                }
                Ok(mark)
            });
            let item = ui.menu_item(caption(crate::text(label), tick, true));
            let owner = owner.clone();
            let item = if selected { item.autofocus() } else { item };
            choice(ChoiceRole::MenuItem, key, item, selected, move |key| {
                owner.commit(change(key))
            })
        });
        let menu = ui
            .popover(&ctx.id, Side::Bottom, ui.menu(options))
            .style(|s| s.z_layer = Some(ZLayer::Modal))
            .modify(|node| node.hit(HitBehavior::Block));
        // A canvas-sized anchor covers the viewport even inside a clipped row.
        // The existing modal scope isolates input and restores focus on close.
        let back = if ctx.i18n.direction().is_rtl() {
            Direction::Right
        } else {
            Direction::Left
        };
        let close_owner = owner.clone();
        let overlay = crate::stack([menu])
            .size(Size::Percent(100), Size::Percent(100))
            .role(Role::Modal)
            .focusable(false)
            .modify(move |node| {
                let close = Binding::new(move |_| close_owner.clear());
                node.on_page_shortcut(forma_model::Shortcut::Escape, close.clone())
                    .on_shortcut(back, close.clone())
                    .on_click(close)
            });
        Some(
            ctx.child(
                1,
                ui.popover(&ctx.id, Side::Bottom, overlay)
                    .style(|s| s.z_layer = Some(ZLayer::Modal)),
            )?,
        )
    } else {
        // No menu nodes or item bindings until the trigger is activated.
        current = items
            .find(|(key, _)| key == active)
            .map(|(_, label)| label.into());
        None
    };
    let label = current.map_or_else(|| crate::text("—"), crate::text);
    let arrow = View::compose(|ctx| {
        let color = ctx.foreground.resolve(ctx.theme);
        ctx.node().size(12, 16).try_draw(|p| {
            p.line([2, 6], [6, 2], 2, color)?;
            p.line([6, 2], [10, 6], 2, color)?;
            p.line([2, 10], [6, 14], 2, color)?;
            p.line([6, 14], [10, 10], 2, color)
        })
    });
    let action = match owner {
        Some((owner, _)) => Binding::new(move |_| owner.set(Open)),
        None => Binding::new(|_| Response::Ignored),
    };
    let mut trigger = ctx.compose(
        ui.button_with(caption(label, arrow, false), action)
            .expanded(expanded)
            .enabled(!empty)
            .role(Role::Select),
    )?;
    if empty {
        trigger.action = None;
    }
    if let Some(mut popup) = popup {
        popup.label.clone_from(&trigger.label);
        trigger.children.push(popup);
    }
    Ok(trigger)
}
