//! Material 3 Expressive controls for Forma’s logical pixel grid.
use crate::design::{Button, ChoiceKey, Picker, Switch};
use crate::foundation::{picker, switch};
use crate::prelude::*;
use crate::theme::{
    AlertStyle, BadgeStyle, CardStyle, MenuStyle, Metrics, PanelStyle, StyleContext, ToastStyle,
    TooltipStyle,
};
use forma_model::{Fill, Path, VectorGraphic};
use std::sync::{Arc, LazyLock};

/// Material controls, shared by both palettes.
#[derive(Clone, Copy, Debug)]
pub struct Material;
impl Design for Material {
    type Base = Standard;
    fn icon_button<'a, M: 'static>(
        ui: Ui<impl Design>,
        button: Button<'a, M>,
        name: forma_model::Label<'a>,
    ) -> View<'a, M> {
        Self::Base::icon_button(ui, button, name)
            .size(40, 40)
            .padding(10)
    }

    fn dialog<'a, M: 'static>(
        ui: Ui<impl Design>,
        title: impl Into<View<'a, M>>,
        message: impl Into<View<'a, M>>,
        actions: impl IntoIterator<Item = View<'a, M>> + 'a,
    ) -> View<'a, M> {
        let actions = actions.into_iter().map(|action| {
            action.theme_with(|theme| {
                theme.edit_style::<ButtonStyle>(|style| {
                    style.variant = Some(ButtonVariant::Text);
                    style.padding = Some(Insets::xy(12, 6));
                    style.body = PartStyle::default()
                        .hovered(PaintPatch::default().background(Rgba::rgba(0x8372a1, 26)))
                        .pressed(PaintPatch::default().background(Rgba::rgba(0x8372a1, 46)));
                })
            })
        });
        Self::Base::dialog(ui, title, message, actions)
    }

    fn loading<'a, M: 'static>(
        _: Ui<impl Design>,
        label: impl Into<forma_model::Label<'a>> + 'a,
    ) -> View<'a, M> {
        super::activity::MATERIAL.view(label)
    }
    fn switch<'a, M: 'static>(_: Ui<impl Design>, control: Switch<'a, M>) -> View<'a, M> {
        switch::drag(control, switch::indicator)
    }
    fn picker<'a, K: ChoiceKey, M: 'static>(
        ui: Ui<impl Design>,
        control: Picker<'a, K, M>,
    ) -> View<'a, M> {
        picker::segmented(ui, control)
    }
}

/// Light violet surfaces with a deep purple accent.
pub fn light() -> DesignSystem<Material> {
    DesignSystem::new(theme(false)).resources(register)
}

/// Dark violet surfaces with a lavender accent.
pub fn dark() -> DesignSystem<Material> {
    DesignSystem::new(theme(true)).resources(register)
}

fn register(atlas: &mut forma_assets::Atlas) -> Result<(), EngineError> {
    super::activity::MATERIAL.register(atlas)
}

fn surface(bg: Color, fg: Color) -> PaintPatch {
    PaintPatch::default().background(bg).foreground(fg)
}

fn button(ctx: StyleContext<'_>) -> ButtonStyle {
    let selected = ctx.control.checked || ctx.control.selected;
    ButtonStyle::default()
        .radius(if selected { 12 } else { 20 })
        .padding(Insets::xy(16, 6))
        .pressed(
            PaintPatch::default()
                .mix_background(Color::Text, 12)
                .corners(Corners::uniform(8)),
        )
}

// Fit the artwork into a stable layout box. Pressing the switch expands
// its handle, while pressing the slider narrows it, without moving either hit target.
fn mask(width: f32, height: f32, path: Path) -> Arc<VectorGraphic> {
    let mut graphic = VectorGraphic::new(width, height);
    graphic.fill(Arc::new(path), Fill::solid(0xffffff));
    Arc::new(graphic)
}

fn tinted(graphic: &Arc<VectorGraphic>, color: u32) -> PaintPatch {
    let image = ImageSpec::new(Arc::clone(graphic))
        .fit(ImageFit::Fill)
        .tint(color);
    PaintPatch::default().background(Background::Image(image))
}

fn toggle(ctx: StyleContext<'_>) -> SwitchStyle {
    static OFF: LazyLock<Arc<VectorGraphic>> =
        LazyLock::new(|| mask(28., 28., Path::circle(14., 14., 8.)));
    static ON: LazyLock<Arc<VectorGraphic>> =
        LazyLock::new(|| mask(28., 28., Path::circle(14., 14., 12.)));
    let mut style = SwitchStyle {
        track_size: Some([52, 32]),
        inset: Some(2),
        ..Default::default()
    };
    let (image, color) = if ctx.control.checked {
        (&*ON, Color::OnAccent)
    } else {
        (&*OFF, Color::Border)
    };
    let ink = if ctx.control.interactive() {
        color
    } else {
        Color::OnDisabled
    };
    style.thumb = PartStyle::default()
        .base(tinted(image, ctx.theme.color(ink)))
        .pressed(PaintPatch::default().background(if ctx.control.checked {
            Color::OnAccent
        } else {
            Color::Muted
        }));
    if !ctx.control.checked && ctx.control.interactive() {
        style.track = PartStyle::default()
            .base(
                PaintPatch::default()
                    .background(Color::SurfaceRaised)
                    .border(2, ctx.theme.rgba(Color::Border, 255)),
            )
            .hovered(PaintPatch::default().mix_background(Color::Text, 8))
            .pressed(PaintPatch::default().mix_background(Color::Text, 12))
            .focused(PaintPatch::default().border(2, ctx.theme.rgba(Color::Focus, 255)));
    }
    style
}

fn slider_style(ctx: StyleContext<'_>) -> SliderStyle {
    static ACTIVE: LazyLock<Arc<VectorGraphic>> = LazyLock::new(|| {
        mask(
            4.,
            44.,
            Path::rounded_rect(Rect::new(1, 0, 2, 44), Corners::uniform(1)),
        )
    });
    let ink = if ctx.control.interactive() {
        Color::Accent
    } else {
        Color::OnDisabled
    };
    let narrow = tinted(&ACTIVE, ctx.theme.color(ink));
    SliderStyle {
        height: Some(16),
        hit_height: Some(48),
        thumb_size: Some([4, 44]),
        thumb_gap: 6,
        stop_size: 4,
        thumb: Some(
            PartStyle::default()
                .base(PaintPatch::default().background(ink))
                .focused(narrow.clone())
                .pressed(narrow),
        ),
        ..Default::default()
    }
}

fn checkbox(ctx: StyleContext<'_>) -> CheckboxStyle {
    let mut style = CheckboxStyle {
        size: Some(18),
        radius: Some(2),
        ..Default::default()
    };
    if !ctx.control.checked && ctx.control.interactive() {
        style.indicator = PartStyle::default()
            .base(
                PaintPatch::default()
                    .background(Rgba::rgba(0, 0))
                    .border(2, ctx.theme.rgba(Color::Muted, 255)),
            )
            .focused(PaintPatch::default().border(2, ctx.theme.rgba(Color::Focus, 255)))
            .hovered(PaintPatch::default().background(ctx.theme.rgba(Color::Accent, 20)))
            .pressed(PaintPatch::default().background(ctx.theme.rgba(Color::Accent, 31)));
    }
    style
}

fn connected(ctx: StyleContext<'_>) -> SegmentedControlStyle {
    let (base, ink, active, on_active) = if ctx.control.interactive() {
        (Color::Control, Color::Text, Color::Accent, Color::OnAccent)
    } else {
        (
            Color::Disabled,
            Color::OnDisabled,
            Color::OnDisabled,
            Color::Disabled,
        )
    };
    SegmentedControlStyle {
        shape: StripShape::Connected(8),
        track: PaintPatch::default().background(Rgba::rgba(0, 0)),
        gap: Some(2),
        inset: Some(0),
        item: ChoiceItemStyle {
            radius: Some(20),
            padding: Some(Insets::xy(8, 6)),
            body: PartStyle::default()
                .base(surface(base, ink))
                .hovered(PaintPatch::default().mix_background(ink, 8))
                .pressed(
                    PaintPatch::default()
                        .mix_background(ink, 12)
                        .corners(Corners::uniform(12)),
                )
                .focused(PaintPatch::default().border(2, ctx.theme.rgba(Color::Focus, 255))),
            selected: PartStyle::default()
                .base(surface(active, on_active))
                .focused(PaintPatch::default().border(2, ctx.theme.rgba(on_active, 255))),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn theme(dark: bool) -> Theme {
    let (theme, bg, panel, raised, control, accent, ink, muted, outline) = if dark {
        (
            Theme::dark(),
            0x141218,
            0x211f26,
            0x36343b,
            0x4a4458,
            0xd0bcff,
            0xe6e0e9,
            0xcac4d0,
            0x938f99,
        )
    } else {
        (
            Theme::light(),
            0xf3edf7,
            0xfff7ff,
            0xe6e0e9,
            0xe8def8,
            0x6750a4,
            0x1d1b20,
            0x49454f,
            0x79747e,
        )
    };
    let inverse = PartStyle::default().base(surface(Color::Text, Color::Surface));
    theme
        .with_font(Font::baked())
        .with_text_style(
            TextStyle::Title,
            Typography {
                font: Font::baked(),
                size: 24,
                line_height: 32,
                weight: 500,
                ..Default::default()
            },
        )
        .with_text_style(
            TextStyle::Label,
            Typography {
                font: Font::baked(),
                size: 14,
                line_height: 20,
                weight: 600,
                ..Default::default()
            },
        )
        .with_metrics(Metrics {
            heights: [32, 40, 48],
            ..Default::default()
        })
        .with_color(Color::Background, bg)
        .with_color(Color::Surface, panel)
        .with_color(Color::SurfaceRaised, raised)
        .with_color(Color::Control, control)
        .with_color(Color::Accent, accent)
        .with_color(Color::Focus, accent)
        .with_color(Color::Border, outline)
        .with_color(Color::Text, ink)
        .with_color(Color::Muted, muted)
        .with_color(Color::OnAccent, if dark { 0x381e72 } else { 0xffffff })
        .with_color(Color::Disabled, if dark { 0x39363e } else { 0xe4dde6 })
        .with_color(Color::OnDisabled, if dark { 0xb3aeb7 } else { 0x6e6872 })
        .with_color(Color::Error, if dark { 0xf2b8b5 } else { 0xb3261e })
        .with_color(Color::OnError, if dark { 0x601410 } else { 0xffffff })
        .with_motion_for(
            MotionRole::State,
            Motion::spring(Spring::gentle()).duration_ms(320),
        )
        .with_motion_for(MotionRole::Interaction, Motion::ease_out_ms(100))
        .with_style(CardStyle {
            radius: Some(16),
            ..Default::default()
        })
        .with_style(PanelStyle {
            body: PartStyle::default().base(PaintPatch::default().background(Color::SurfaceRaised)),
            radius: Some(28),
            ..Default::default()
        })
        .with_style(ToastStyle {
            radius: Some(4),
            body: inverse.clone(),
            padding: Some(Insets::xy(16, 10)),
        })
        .with_style(TooltipStyle {
            radius: Some(4),
            body: inverse,
            ..Default::default()
        })
        .with_style_fn(|ctx| {
            let tone = match ctx.control.tone {
                Tone::Neutral => Color::Accent,
                Tone::Danger => Color::Error,
                Tone::Warning => Color::Warning,
                Tone::Success => Color::Success,
            };
            let tint = ctx
                .theme
                .rgba(Color::Surface, 255)
                .mix_rgb(ctx.theme.color(tone), 16);
            AlertStyle {
                body: PartStyle::default().base(
                    PaintPatch::default()
                        .background(tint)
                        .foreground(Color::Text),
                ),
                radius: Some(12),
                padding: Some(Insets::xy(16, 12)),
            }
        })
        .with_style(BadgeStyle {
            body: PartStyle::default().base(surface(Color::Error, Color::OnError)),
            radius: Some(12),
            ..Default::default()
        })
        .with_style(ModalStyle {
            scrim: Some(Scrim::default().opacity(82)),
        })
        .with_style(MenuStyle {
            radius: Some(16),
            gap: Some(2),
            ..Default::default()
        })
        .with_style(ScrollBarStyle {
            thickness: Some(4),
            ..Default::default()
        })
        .with_style(AccordionStyle {
            chevron: true,
            gap: 12,
            radius: Some(12),
        })
        .with_style_fn(|ctx| {
            let mut item = ChoiceItemStyle {
                radius: Some(16),
                size: Some(ControlSize::Large),
                padding: Some(Insets::xy(16, 8)),
                ..Default::default()
            };
            if ctx.control.interactive() {
                item.body = PartStyle::default()
                    .base(surface(Color::Background, Color::Text))
                    .hovered(PaintPatch::default().mix_background(Color::Text, 8))
                    .pressed(PaintPatch::default().mix_background(Color::Text, 12))
                    .focused(PaintPatch::default().border(2, ctx.theme.rgba(Color::Focus, 255)));
                item.selected = PartStyle::default().base(surface(Color::Control, Color::Text));
                if ctx.theme.accessibility().high_contrast {
                    item.selected = item.selected.base(surface(Color::Accent, Color::OnAccent));
                }
            }
            ChoiceListStyle {
                item,
                gap: Some(2),
                inner_radius: Some(4),
                checkmark: false,
            }
        })
        .with_style(ProgressBarStyle {
            height: Some(4),
            gap: 4,
            stop_size: 4,
            ..Default::default()
        })
        .with_style(ProgressRingStyle {
            stroke: Some(4),
            ..Default::default()
        })
        .with_style_fn(button)
        .with_style(MenuItemStyle {
            item: ChoiceItemStyle {
                radius: Some(8),
                padding: Some(Insets::xy(16, 6)),
                selected: PartStyle::default()
                    .base(surface(Color::Control, Color::Text).corners(Corners::uniform(20))),
                ..Default::default()
            },
        })
        .with_style(TabsStyle {
            shape: StripShape::Underline(3),
            track: PaintPatch::default().background(Rgba::rgba(0, 0)),
            indicator: PaintPatch::default().background(Color::Accent),
            gap: Some(0),
            inset: Some(0),
            item: ChoiceItemStyle {
                size: Some(ControlSize::Large),
                radius: Some(0),
                body: PartStyle::default().base(PaintPatch::default().foreground(Color::Muted)),
                selected: PartStyle::default()
                    .base(PaintPatch::default().foreground(Color::Accent)),
                ..Default::default()
            },
            ..Default::default()
        })
        .with_style_fn(connected)
        .with_style(RadioGroupStyle {
            mark: Some(RadioMark::Ring(20)),
            item: ChoiceItemStyle {
                padding: Some(Insets::xy(4, 6)),
                ..Default::default()
            },
            gap: Some(0),
        })
        .with_style_fn(toggle)
        .with_style_fn(slider_style)
        .with_style_fn(checkbox)
}
