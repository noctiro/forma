//! Value-producing controls.
use super::progress::slider_track;
use super::row;
use crate::design::{Design, Standard, Ui};
use crate::styles::{ButtonStyle, CheckboxStyle, StepperStyle, SwitchStyle, interactive_part};
use forma_model::{
    Affine2, Align, Binding, Color, Direction, EngineError, Input, Layout, Node, Response, Role,
    View,
};
use std::{ops::RangeInclusive, sync::Arc};

/// Wrap a label or a composed view in a single button.
///
/// Bind [`View::on_press`] for a fixed message or [`View::on_input`] when the
/// message depends on pointer coordinates. Set [`View::label`] explicitly
/// when the content has no readable text.
///
/// # Examples
///
/// ```
/// use forma_model::{Input, Response, Theme};
/// use forma_widgets::button;
///
/// let save = button("Save").on_press("save").resolve(&Theme::dark())?;
/// let action = save.tree().action.ok_or("missing action")?;
/// let binding = save.bindings().get(action).ok_or("missing binding")?;
/// assert_eq!(binding.dispatch(&Input::Confirm), Response::Message("save"));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub fn button<'a, M: 'static>(label: impl Into<View<'a, M>>) -> View<'a, M> {
    build_button(ButtonContent::Label(label.into()))
}

pub(super) enum ButtonContent<'a, M> {
    Label(View<'a, M>),
    Icon(View<'a, M>),
}

fn build_button<'a, M: 'static>(content: ButtonContent<'a, M>) -> View<'a, M> {
    View::compose(move |ctx| button_node(ctx, content))
}
pub(super) fn button_node<M: 'static>(
    ctx: &forma_model::Context<'_>,
    content: ButtonContent<'_, M>,
) -> Result<Node<Binding<M>>, EngineError> {
    let config = ctx.style::<ButtonStyle>();
    let (mut style, foreground) = config.defaults(ctx.theme, ctx.control, ctx.primary);
    if ctx.height != forma_model::Size::Auto {
        style.constraints.min_height = 0;
    }
    let fallback_fill = style
        .appearance
        .background
        .is_none()
        .then_some(Color::Surface);
    let part = interactive_part(ctx, &config.body, fallback_fill);
    let label_ctx = part.label_context(ctx, foreground);

    let content = match content {
        ButtonContent::Label(label) => label_ctx.child(0, label)?,
        ButtonContent::Icon(asset) => {
            // Text insets can exceed the width of a compact icon button.
            style.padding = forma_model::Insets::all(4);
            config.icon.apply(
                ctx,
                label_ctx.child(
                    0,
                    asset.size(
                        forma_model::Size::Percent(100),
                        forma_model::Size::Percent(100),
                    ),
                )?,
            )
        }
    };
    let mut button = part.apply(ctx, ctx.node().role(Role::Button).styled(style));
    if let Some(label) = content.semantic_label() {
        button = button.named(label)
    }
    // The skin already retains the feedback parts. A second moving layer
    // would bake a separate clip for every button position.
    Ok(button.child(content))
}

/// A compact icon button with an explicit accessible name.
pub fn icon_button<'a, M: 'static>(
    asset: View<'a, M>,
    name: impl Into<forma_model::Label<'a>>,
) -> View<'a, M> {
    build_button(ButtonContent::Icon(asset))
        .label(name)
        .size(20, 20)
}

/// The semantic role of a boolean control, independent of its artwork.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleRole {
    /// A button with a persistent pressed state.
    Toggle,
    /// A setting that takes effect immediately.
    Switch,
    /// An option that can be marked or cleared.
    Checkbox,
}

impl From<ToggleRole> for Role {
    fn from(role: ToggleRole) -> Self {
        match role {
            ToggleRole::Toggle => Self::Toggle,
            ToggleRole::Switch => Self::Switch,
            ToggleRole::Checkbox => Self::Checkbox,
        }
    }
}

/// Give an arbitrary root boolean activation, preserving its identity and children.
///
/// The content can read the effective value in [`forma_model::Context::control`].
/// The same value determines the proposed next state, including after a
/// [`View::checked`] override. The adapter owns the root's primary action.
///
/// # Examples
///
/// ```
/// use forma_model::{Role, Theme, View};
/// use forma_widgets::{ToggleRole, toggleable};
///
/// let lamp = View::compose(|ctx| {
///     let ink = if ctx.control.checked { 0x40bc70 } else { 0x505050 };
///     Ok(ctx.node().size(28, 16).rounded(8).bg_rgb(ink))
/// });
/// let view = toggleable(ToggleRole::Switch, lamp, true, |next| next)
///     .label("Lamp").resolve(&Theme::dark())?;
/// assert_eq!(view.tree().role, Role::Switch);
/// # Ok::<(), forma_model::EngineError>(())
/// ```
pub fn toggleable<'a, M: 'static>(
    role: ToggleRole,
    content: View<'a, M>,
    checked: bool,
    change: impl Fn(bool) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    content
        .checked(checked)
        .try_modify_with(move |ctx, mut node| {
            let checked = ctx.control.checked;
            node.state.checked = checked;
            Ok(node
                .role(role.into())
                .on_click(Binding::new(move |_| Response::Message(change(!checked)))))
        })
}

/// Emit the requested check state from a button.
pub fn toggle_button<'a, M: 'static>(
    label: impl Into<View<'a, M>>,
    checked: bool,
    change: impl Fn(bool) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    design_toggle(Ui::<Standard>::default(), label.into(), checked, change)
}

pub(crate) fn design_toggle<'a, M: 'static>(
    ui: Ui<impl Design>,
    label: View<'a, M>,
    checked: bool,
    change: impl Fn(bool) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    View::compose(move |ctx| {
        let checked = ctx.control.checked;
        let action = Binding::new(move |_| Response::Message(change(!checked)));
        ctx.compose(
            ui.button_with(label, action)
                .checked(checked)
                .role(Role::Toggle),
        )
    })
    .checked(checked)
}

/// Show a boolean setting and emit the proposed next value on activation.
///
/// Store the new value in the model and pass it back on the next render.
/// Use [`checkbox`] for a check mark or [`toggle_button`] for a selected button.
#[doc(alias = "toggle")]
pub fn switch<'a, M: 'static>(
    label: impl Into<View<'a, M>>,
    checked: bool,
    change: impl Fn(bool) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    toggleable(
        ToggleRole::Switch,
        switch_content(label.into()),
        checked,
        change,
    )
}

/// Emit the requested check state.
pub fn checkbox<'a, M: 'static>(
    label: impl Into<View<'a, M>>,
    checked: bool,
    change: impl Fn(bool) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    toggleable(
        ToggleRole::Checkbox,
        toggle_content(label.into(), ToggleKind::Checkbox),
        checked,
        change,
    )
}
enum ToggleKind {
    Switch,
    Checkbox,
}

pub(super) fn checkmark(ink: u32) -> forma_model::ImageSpec {
    use forma_model::{ImageSpec, LineCap, LineJoin, Path, Stroke, VectorGraphic};
    use std::sync::LazyLock;

    static CHECK: LazyLock<Arc<VectorGraphic>> = LazyLock::new(|| {
        let mut path = Path::builder();
        path.move_to(3., 8.).line_to(6.5, 11.5).line_to(13., 5.);
        let mut graphic = VectorGraphic::new(16., 16.);
        graphic.stroke(
            Arc::new(path.build()),
            Stroke::new(2.25, 0xffffff)
                .cap(LineCap::Round)
                .join(LineJoin::Round),
        );
        Arc::new(graphic)
    });
    ImageSpec::new(Arc::clone(&CHECK)).tint(ink)
}

fn switch_indicator<M>(
    ctx: &forma_model::Context<'_>,
    style: &SwitchStyle,
    fill: u32,
    ink: u32,
) -> Node<Binding<M>> {
    let checked = ctx.control.checked;
    let motion = ctx.theme.motion_for(forma_model::MotionRole::State);
    let [w, h] = style.track_size.unwrap_or([30, 16]);
    let h = h.max(5);
    let w = w.max(h);
    let inset = style.inset.unwrap_or(2).min((h - 1) / 2);
    let inner = h - 2 * inset;
    let [tw, th] = style.thumb_size.unwrap_or([inner, inner]);
    let tw = tw.clamp(1, w - 2 * inset);
    let th = th.clamp(1, inner);
    let outset = style.thumb_outset.min((u16::MAX - w) / 2);
    let travel = i32::from(w - 2 * inset - tw) * if ctx.i18n.direction().is_rtl() { -1 } else { 1 };
    let thumb = Node::new(ctx.id.part("thumb").to_string())
        .size(tw + 2 * outset, th + 2 * outset)
        .rounded(style.thumb_radius.unwrap_or_else(|| tw.min(th) / 2))
        .bg_rgb(ink);
    let thumb = style.thumb.apply(ctx, thumb);
    let offset = crate::switch::drag_offset(ctx);
    let thumb = if motion.is_some() || offset.is_some() {
        let x = (if checked { travel } else { 0i32 })
            .saturating_add(offset.unwrap_or(0))
            .clamp(travel.min(0), travel.max(0));
        thumb
            .with_layer(|l| {
                l.snap_translation = true;
                l.transform = Affine2::translation(x, 0)
            })
            .transition(if offset.is_some() {
                forma_model::Motion::immediate()
            } else {
                motion.unwrap_or_else(forma_model::Motion::immediate)
            })
    } else {
        thumb
    };
    let track = Node::row(ctx.id.part("track").to_string())
        .size(w, h)
        .rounded(style.track_radius.unwrap_or(h / 2))
        .bg_rgb(fill);
    let track = interactive_part(ctx, &style.track, None).apply(ctx, track);
    let track = if let Some(motion) = motion {
        track.transition(motion)
    } else {
        track
    };
    // A thumb with a halo needs a larger box. Keep a plain switch at two nodes.
    let indicator = if outset == 0 {
        track
    } else {
        let offset = outset as i16 - inset as i16;
        Node::row(ctx.id.part("indicator").to_string())
            .size(w + 2 * outset, h + 2 * outset)
            .child(track.at(offset, offset))
    };
    indicator
        .padding(inset)
        .align(Align::Center)
        .justify(if checked && motion.is_none() && offset.is_none() {
            Align::End
        } else {
            Align::Start
        })
        .child(thumb)
}

/// Standard track, thumb and caption. Reads the effective value from its owner.
pub fn switch_content<'a, M: 'static>(label: View<'a, M>) -> View<'a, M> {
    toggle_content(label, ToggleKind::Switch)
}

fn toggle_content<'a, M: 'static>(label: View<'a, M>, kind: ToggleKind) -> View<'a, M> {
    View::compose(move |ctx| {
        let mut effective = ctx.clone();
        let checked = ctx.control.checked;
        // The outer row's background is independent of the indicator.
        effective.background_override = None;
        let ctx = &effective;
        let theme = ctx.theme;
        let motion = theme.motion_for(forma_model::MotionRole::State);
        // Keep the mark or thumb distinct from the fill while it changes.
        let (fill, ink) = if !ctx.control.interactive() {
            (theme.color(Color::Disabled), theme.color(Color::OnDisabled))
        } else {
            let fill = match kind {
                _ if checked => theme.color(Color::Accent),
                ToggleKind::Checkbox => theme.color(Color::Control),
                ToggleKind::Switch => theme
                    .rgba(Color::Control, 255)
                    .mix_rgb(theme.color(Color::Text), 45)
                    .rgb_bits(),
            };
            (fill, theme.color(Color::OnAccent))
        };
        let (indicator, caption, label_first) = match kind {
            ToggleKind::Switch => {
                let style = ctx.style::<SwitchStyle>();
                let node = switch_indicator(ctx, &style, fill, ink);
                (node, style.label.clone(), style.label_first)
            }
            ToggleKind::Checkbox => {
                let square = ctx.style::<CheckboxStyle>();
                let size = square.size.unwrap_or(16).max(2);
                let mark_size = square.mark_size.unwrap_or(size).clamp(1, size);
                let mark = Node::new(ctx.id.part("mark").to_string())
                    .size(mark_size, mark_size)
                    .paint(checkmark(ink).paint());
                let mark = square.mark.apply(ctx, mark);
                let mark = if let Some(motion) = motion {
                    mark.with_layer(|layer| {
                        if !checked {
                            layer.opacity = 0;
                        }
                    })
                    .transition(motion)
                } else {
                    mark.visible(checked)
                };
                let indicator = interactive_part(ctx, &square.indicator, None);
                let border = if !ctx.control.interactive() {
                    theme.rgba(Color::Border, 255)
                } else if checked {
                    theme.rgba(Color::Accent, 255)
                } else {
                    theme
                        .rgba(Color::Border, 255)
                        .mix_rgb(theme.color(Color::Text), 25)
                };
                let node = indicator.apply(
                    ctx,
                    Node::stack(ctx.id.part("indicator").to_string())
                        .size(size, size)
                        .align(Align::Center)
                        .justify(Align::Center)
                        .rounded(
                            square
                                .radius
                                .unwrap_or_else(|| theme.decoration.control_radius().min(size / 4)),
                        )
                        .border(1, border)
                        .bg_rgb(fill)
                        .child(mark),
                );
                let node = if let Some(motion) = motion {
                    node.transition(motion)
                } else {
                    node
                };
                (node, square.label.clone(), square.label_first)
            }
        };
        let label_ctx = caption.label_context(
            ctx,
            if ctx.control.interactive() {
                ctx.foreground
            } else {
                Color::OnDisabled.into()
            },
        );

        let label = label_ctx.child(0, label)?;
        let name = label.semantic_label();
        let mut node = ctx
            .node()
            .layout(Layout::Row)
            .align(Align::Center)
            .gap(theme.metrics.gap)
            .children(if label_first {
                [label, indicator]
            } else {
                [indicator, label]
            });
        if label_first {
            node.style.justify = Align::SpaceBetween;
        }
        node.label = name;
        Ok(node)
    })
}

/// A number control with keyboard and pointer steps.
pub fn stepper<'a, M: 'static>(
    range: RangeInclusive<u32>,
    value: u32,
    change: impl Fn(u32) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    design_stepper(Ui::<Standard>::default(), range, value, change)
}

pub(crate) fn design_stepper<'a, M: 'static>(
    ui: Ui<impl Design>,
    range: RangeInclusive<u32>,
    value: u32,
    change: impl Fn(u32) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    let (lo, hi) = range.into_inner();
    if lo > hi {
        return View::compose(|ctx| {
            Err(EngineError::Field(format!(
                "{}: reversed stepper range",
                ctx.id
            )))
        });
    }
    let value = value.clamp(lo, hi);
    let change = Arc::new(change);
    let less = Arc::clone(&change);
    let minus = ui
        .button_with(
            "−",
            Binding::new(move |_| Response::Message(less(value.saturating_sub(1).max(lo)))),
        )
        .enabled(value > lo);
    let number = View::compose(move |ctx| {
        let mut t = ctx.typography();
        t.font = t.font.with_charset(ctx.i18n.number_charset());
        Ok(ctx.text_node(ctx.i18n.number(value).into()).typography(t))
    });
    let plus = ui
        .button_with(
            "+",
            Binding::new(move |_| Response::Message(change(value.saturating_add(1).min(hi)))),
        )
        .enabled(value < hi);
    View::compose(move |ctx| {
        let content = match *ctx.style::<StepperStyle>() {
            StepperStyle::Separate => row([minus, number, plus]),
            StepperStyle::Joined => {
                let rtl = ctx.i18n.direction().is_rtl();
                let half = |button: View<'a, M>, left| {
                    button.style(move |s| {
                        let c = &mut s.appearance.corners;
                        if left {
                            c.top_right = 0;
                            c.bottom_right = 0;
                        } else {
                            c.top_left = 0;
                            c.bottom_left = 0;
                        }
                    })
                };
                let pair = row([half(minus, !rtl), half(plus, rtl)]).gap(1);
                row([number, pair])
            }
        };
        ctx.compose(content)
    })
    .align(Align::Center)
    .style_with(|t, s| s.gap = forma_model::Gap::all(t.metrics.gap))
    .optional_focus_group()
}

/// Choose a value from an inclusive range by pointing, dragging or pressing Left or Right.
///
/// The track defaults to 128 logical pixels. [`View::width`] changes both the
/// drawn track and its input range. Resolution clamps the current value,
/// disables a single-value range and rejects reversed bounds. Use a canvas
/// for dragging. [`stepper`] also works with primary activation.
///
/// # Examples
///
/// ```
/// use forma_model::{Theme, View};
/// use forma_widgets::slider;
///
/// enum Msg { Volume(u32) }
/// let volume: View<'_, Msg> = slider(0..=100, 50, Msg::Volume).width(180);
/// let frame = volume.resolve(&Theme::dark())?;
/// assert!(frame.tree().drag_action.is_some());
/// # Ok::<(), forma_model::EngineError>(())
/// ```
pub fn slider<'a, M: 'static>(
    range: RangeInclusive<u32>,
    value: u32,
    change: impl Fn(u32) -> M + Send + Sync + 'static,
) -> View<'a, M> {
    slider_with(range, value, change, |progress| {
        View::compose(move |ctx| Ok(slider_track(ctx, progress)))
    })
}

/// Attach slider input to a custom root. The content receives the clamped fraction.
/// The full content width is active unless [`View::range_insets`] narrows it.
/// A singleton range is disabled.
pub fn slider_with<'a, M: 'static>(
    range: RangeInclusive<u32>,
    value: u32,
    change: impl Fn(u32) -> M + Send + Sync + 'static,
    content: impl FnOnce(forma_model::Progress) -> View<'a, M>,
) -> View<'a, M> {
    let (lo, hi) = range.into_inner();
    if lo > hi {
        return View::compose(|ctx| {
            Err(EngineError::Field(format!(
                "{}: reversed slider range",
                ctx.id
            )))
        });
    }
    let value = value.clamp(lo, hi);
    let change = Arc::new(change);
    let mut view = content(forma_model::Progress::ratio(value - lo, hi - lo));
    if lo == hi {
        view = view.enabled(false);
    }
    view.try_modify_with(move |ctx, node| {
        let mut n = node.role(Role::Slider);
        n.range = Some(forma_model::RangeValue {
            min: lo,
            max: hi,
            value,
        });
        // The adapter owns both directions even at a limit. Preserve unrelated
        // shortcuts and the bindings of nested controls.
        n.shortcuts.remove(&Direction::Left.into());
        n.shortcuts.remove(&Direction::Right.into());
        n.drag_action = None;
        n.label.get_or_insert_with(|| ctx.i18n.number(value));
        let rtl = n
            .style
            .direction
            .unwrap_or_else(|| ctx.i18n.direction())
            .is_rtl();
        if lo == hi {
            n.action = None;
            return Ok(n.enabled(false));
        }
        if ctx.capabilities.activation != forma_model::Activation::Pointer {
            return Err(EngineError::Unsupported {
                feature: "slider requires pointer coordinates",
                surface: ctx.capabilities.name,
                node: ctx.id.to_string(),
            });
        }
        for (key, next) in [
            (
                if rtl {
                    Direction::Right
                } else {
                    Direction::Left
                },
                value.saturating_sub(1).max(lo),
            ),
            (
                if rtl {
                    Direction::Left
                } else {
                    Direction::Right
                },
                value.saturating_add(1).min(hi),
            ),
        ] {
            if !ctx.capabilities.keyboard || next == value {
                continue;
            }
            let change = Arc::clone(&change);
            n = n.on_shortcut(key, Binding::new(move |_| Response::Message(change(next))));
        }
        let adjust = Binding::new(move |input: &Input| {
            slider_value(input, lo, hi, rtl)
                .map_or(Response::Ignored, |next| Response::Message(change(next)))
        });
        if ctx.capabilities.drag {
            n = n.on_drag(adjust.clone());
        }
        Ok(n.on_click(adjust))
    })
}

// One pixel may span many values. On a thumb grab round only the displacement
// from the exact initial value. A track press is absolute.
fn slider_value(input: &Input, lo: u32, hi: u32, rtl: bool) -> Option<u32> {
    if matches!(input, Input::Drag(d) if d.phase == forma_model::DragPhase::Cancel) {
        return None;
    }
    let raw = input.local()?[0];
    let width = input.size()?[0];
    if width <= 1 {
        return None;
    }
    let end = width - 1;
    let logical = |x: i32| {
        let x = x.clamp(0, end);
        if rtl { end - x } else { x }
    };
    let scale = |pixels: i32| {
        let travel = u64::from(end as u32);
        ((u64::from(pixels.unsigned_abs()) * u64::from(hi - lo) + travel / 2) / travel) as u32
    };
    let x = logical(raw);
    let value = match input {
        Input::Press {
            thumb_value: Some(value),
            ..
        } => *value,
        Input::Drag(forma_model::DragEvent {
            thumb_value: Some(initial),
            start,
            ..
        }) => {
            let origin = logical(start[0]);
            match x {
                _ if raw == start[0] => *initial,
                0 => lo,
                _ if x == end => hi,
                _ if x < origin => initial.saturating_sub(scale(origin - x)),
                _ => initial.saturating_add(scale(x - origin)),
            }
        }
        _ => lo + scale(x),
    };
    Some(value.clamp(lo, hi))
}
