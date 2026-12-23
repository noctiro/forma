//! Keyed choices. Each item owns its input and the group owns the indicator.
use crate::styles::{
    ChoiceItemStyle, MenuItemStyle, RadioGroupStyle, SegmentedControlStyle, TabsStyle,
};
use forma_model::{
    Align, Background, Binding, Color, Context, DragPhase, EngineError, HitBehavior, Input, Layout,
    Node, PaintPatch, PartStyle, Position, Response, Rgba, Role, Tone, View,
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
        .rounded(style.radius.unwrap_or(theme.decoration.radii[1]))
        .justify(Align::Center)
        .align(if kind == ChoiceRole::MenuItem {
            Align::Start
        } else {
            Align::Center
        });
    if ctx.height == forma_model::Size::Auto {
        item.style.constraints.min_height =
            theme.metrics.heights[style.size.unwrap_or_default() as usize];
    }
    if kind.horizontal() {
        item.style.layer = 1;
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
        _ if !kind.horizontal() && ctx.control.selected => Color::OnAccent,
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
        )
    })
}

fn choices<'a, K, M: 'static>(
    ctx: &Context<'_>,
    kind: ChoiceRole,
    style: Option<&ChoiceItemStyle>,
    items: impl IntoIterator<Item = (K, View<'a, M>)>,
    active: &K,
    change: impl Fn(K) -> M + Send + Sync + 'static,
) -> Result<Node<Binding<M>>, EngineError>
where
    K: std::fmt::Display + PartialEq + Clone + Send + Sync + 'static,
{
    let change = Arc::new(change);
    let items: Vec<_> = items.into_iter().collect();
    let keys: Arc<Vec<K>> = Arc::new(items.iter().map(|(key, _)| key.clone()).collect());
    let role = kind.group_role();
    let layout = if kind.horizontal() {
        Layout::Row
    } else {
        Layout::Column
    };
    let mut group = ctx.node().role(role).layout(layout);
    group
        .children
        .reserve_exact(items.len() + usize::from(style.is_some() && kind.horizontal()));
    for (slot, (key, content)) in items.into_iter().enumerate() {
        let selected = &key == active;
        let checked = kind.role() == Role::Radio && selected;
        let change = Arc::clone(&change);
        let keys = Arc::clone(&keys);
        let active = (*active).clone();
        let choice = match style {
            Some(style) => View::compose(move |ctx| item_node(ctx, content, style, kind)),
            None => content,
        };
        let choice = choice
            .key(&key)
            .checked(checked)
            .selected(selected)
            .try_modify_with(move |ctx, mut node| {
                let rtl = ctx.i18n.direction().is_rtl();
                let drag_change = Arc::clone(&change);
                let click_change = Arc::clone(&change);
                node.state.selected = selected;
                node.state.checked = checked;
                node = node.role(kind.role()).on_click(Binding::new(move |_| {
                    Response::Message(click_change(key.clone()))
                }));
                if ctx.capabilities.drag {
                    node = node.on_drag(Binding::new(move |input| {
                        let Input::Drag(event) = input else {
                            return Response::Ignored;
                        };
                        if event.phase == DragPhase::Cancel {
                            return Response::Ignored;
                        }
                        let (forward, backward) = if kind.horizontal() {
                            if rtl {
                                (event.position[0] < 0, event.position[0] >= event.size[0])
                            } else {
                                (event.position[0] >= event.size[0], event.position[0] < 0)
                            }
                        } else {
                            (event.position[1] >= event.size[1], event.position[1] < 0)
                        };
                        let next = if forward {
                            slot.checked_add(1).and_then(|index| keys.get(index))
                        } else if backward {
                            slot.checked_sub(1).and_then(|index| keys.get(index))
                        } else if event.phase == DragPhase::End {
                            keys.get(slot)
                        } else {
                            None
                        };
                        match next {
                            Some(next) if next != &active => {
                                Response::Message(drag_change(next.clone()))
                            }
                            _ => Response::Ignored,
                        }
                    }));
                }
                Ok(node)
            });
        group.children.push(ctx.child(slot, choice)?);
    }
    Ok(group)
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
    View::compose(move |ctx| choices(ctx, role, None, items, &active, change))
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
    View::compose(move |ctx| {
        let style = ctx.style::<RadioGroupStyle>();
        let group = choices(
            ctx,
            ChoiceRole::Radio,
            Some(&style.item),
            items,
            &active,
            change,
        )?;
        Ok(group.gap(style.gap.unwrap_or(ctx.theme.metrics.spaces[1])))
    })
    .optional_focus_group()
}

fn strip<A>(
    ctx: &Context<'_>,
    group: Node<A>,
    track: &PaintPatch,
    indicator: &PaintPatch,
    inset: Option<u16>,
    radius: Option<u16>,
    item_radius: Option<u16>,
) -> Node<A> {
    let inset = inset.unwrap_or(2);
    let group = group
        .padding(inset)
        .rounded(radius.unwrap_or_else(|| ctx.theme.decoration.radii[1].saturating_add(inset)))
        .bg_rgb(ctx.theme.color(Color::Control));
    let group = PartStyle::default().base(track.clone()).apply(ctx, group);
    let Some(active) = group.children.iter().find(|child| child.state.selected) else {
        return group;
    };
    let target = active.key.clone();
    with_indicator(ctx, group, target, indicator, item_radius)
}

fn with_indicator<A>(
    ctx: &Context<'_>,
    mut group: Node<A>,
    target: String,
    indicator: &PaintPatch,
    radius: Option<u16>,
) -> Node<A> {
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
    let mut marker = Node::new(ctx.id.part("indicator").to_string())
        .position(Position::Cover { target })
        .hit(HitBehavior::PassThrough)
        .rounded(radius.unwrap_or(theme.decoration.radii[1]))
        .bg_rgb(base.mix_rgb(accent, 20).rgb_bits())
        .border(1, Rgba::rgba(accent, 255));
    marker = PartStyle::default()
        .base(indicator.clone())
        .apply(ctx, marker);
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
    ($name:ident, $style:ty, $kind:ident, $doc:literal) => {
        #[doc = $doc]
        pub fn $name<'a, K, M: 'static>(
            items: impl IntoIterator<Item = (K, View<'a, M>)> + 'a,
            active: K,
            change: impl Fn(K) -> M + Send + Sync + 'static,
        ) -> View<'a, M>
        where
            K: std::fmt::Display + PartialEq + Clone + Send + Sync + 'static,
        {
            View::compose(move |ctx| {
                let style = ctx.style::<$style>();
                let kind = ChoiceRole::$kind;
                let gap = style.gap.unwrap_or(if kind == ChoiceRole::Segment {
                    1
                } else {
                    ctx.theme.metrics.spaces[1]
                });
                let group = choices(ctx, kind, Some(&style.item), items, &active, change)?;
                Ok(strip(
                    ctx,
                    group.gap(gap),
                    &style.track,
                    &style.indicator,
                    style.inset,
                    style.radius,
                    style.item.radius,
                ))
            })
            .optional_focus_group()
        }
    };
}
strip_widget!(tabs, TabsStyle, Tab, "Keyed horizontal page choices.");
strip_widget!(
    segmented_control,
    SegmentedControlStyle,
    Segment,
    "A compact horizontal radio group."
);
