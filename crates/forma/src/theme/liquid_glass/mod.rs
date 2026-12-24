//! Liquid Glass controls with automatic pack-time artwork registration.
//! Background effects and pane geometry remain under application control.
use crate::design::{Button, ChoiceKey, Picker, Switch};
use crate::foundation::{picker, switch};
use crate::prelude::*;
use crate::theme::{
    AlertStyle, BadgeStyle, CardStyle, MenuStyle, Metrics, PanelStyle, ToastStyle, TooltipStyle,
};

/// Translucent switches and anchored selection menus.
#[derive(Clone, Copy, Debug)]
pub struct LiquidGlass;
impl Design for LiquidGlass {
    type Base = Standard;
    fn icon_button<'a, M: 'static>(
        ui: Ui<impl Design>,
        button: Button<'a, M>,
        name: forma_model::Label<'a>,
    ) -> View<'a, M> {
        Self::Base::icon_button(ui, button, name)
            .size(36, 36)
            .padding(8)
    }

    fn dialog<'a, M: 'static>(
        ui: Ui<impl Design>,
        title: impl Into<View<'a, M>>,
        message: impl Into<View<'a, M>>,
        actions: impl IntoIterator<Item = View<'a, M>> + 'a,
    ) -> View<'a, M> {
        let heading = column([
            title.into().text_style(TextStyle::Heading),
            message.into().foreground(Color::Muted),
        ])
        .align(Align::Center)
        .gap(6);
        let buttons = flow(actions.into_iter().map(|action| action.grow(1)))
            .gap(8)
            .justify(Align::Center);
        ui.modal(
            ui.panel(column([heading, buttons]).gap(20))
                .padding(Insets::new(24, 14, 14, 14))
                .width(300),
        )
    }

    fn loading<'a, M: 'static>(
        _: Ui<impl Design>,
        label: impl Into<forma_model::Label<'a>> + 'a,
    ) -> View<'a, M> {
        super::activity::GLASS.view(label)
    }
    fn switch<'a, M: 'static>(_: Ui<impl Design>, control: Switch<'a, M>) -> View<'a, M> {
        switch::drag(control, switch::indicator)
    }
    fn picker<'a, K: ChoiceKey, M: 'static>(
        ui: Ui<impl Design>,
        control: Picker<'a, K, M>,
    ) -> View<'a, M> {
        picker::menu(ui, control)
    }
}

/// Install the full system with translucent handles.
/// # Errors
/// Returns an error if a built-in sheet has invalid dimensions.
pub fn system() -> Result<DesignSystem<LiquidGlass>, EngineError> {
    Ok(DesignSystem::new(theme()?).resources(register))
}
/// Install the same controls with opaque handles and surfaces.
/// # Errors
/// Returns an error if a built-in sheet has invalid dimensions.
pub fn solid() -> Result<DesignSystem<LiquidGlass>, EngineError> {
    Ok(DesignSystem::new(opaque()?).resources(register))
}

mod art;
pub use art::register;

const FRAMES: u16 = 8;
const TAB_HEIGHT: u16 = 48;
fn tab() -> SpriteRef {
    SpriteRef::new("forma:liquid_glass/tab", 122, TAB_HEIGHT * FRAMES)
}
fn tab_focus() -> SpriteRef {
    SpriteRef::new("forma:liquid_glass/tab_focus", 122, TAB_HEIGHT)
}
const PANE: ImageRef = ImageRef::new("forma:liquid_glass/pane", 61, 61);
const FLOATING: ImageRef = ImageRef::new("forma:liquid_glass/floating", 49, 49);

fn pane(asset: ImageRef) -> Background {
    let radius = asset.width / 2;
    artwork(PixelImage::new(asset).nine_slice(Insets::all(radius)))
}

/// The translucent frame for an application-provided backdrop. Use an opaque
/// surface when the viewer requests high contrast or reduced transparency.
pub fn backdrop() -> Background {
    pane(PANE)
}

fn floating(opaque: bool, theme: &Theme) -> PartStyle {
    let fill = if opaque || theme.accessibility().high_contrast {
        PaintPatch::default().background(Color::SurfaceRaised)
    } else {
        PaintPatch::default().background(pane(FLOATING))
    };
    PartStyle::default().base(fill)
}

const HANDLE: ImageRef = ImageRef::new("forma:liquid_glass/handle", 40, 30);
const KNOB: ImageRef = ImageRef::new("forma:liquid_glass/knob", 52, 42 * FRAMES);
const LENS: ImageRef = ImageRef::new("forma:liquid_glass/lens", 40, 30);

fn artwork(asset: impl Into<ImageSpec>) -> Background {
    Background::Image(asset.into().fit(ImageFit::Fill))
}

fn wash(alpha: u8) -> PaintPatch {
    PaintPatch::default().background(Rgba::rgba(0xffffff, alpha))
}

/// Translucent artwork for the controls. Install [`system`] for gesture handling and assets.
///
/// # Errors
/// Returns an error if a built-in sheet has invalid dimensions.
pub fn theme() -> Result<Theme, EngineError> {
    build(false)
}

/// Solid handles for users who prefer less transparency.
///
/// # Errors
/// Returns an error if a built-in sheet has invalid dimensions.
pub fn opaque() -> Result<Theme, EngineError> {
    build(true)
}

fn handle(opaque: bool) -> PartStyle {
    let part = PartStyle::default().base(PaintPatch::default().background(artwork(HANDLE)));
    if opaque {
        part
    } else {
        part.pressed(PaintPatch::default().background(artwork(LENS)))
    }
}

fn build(opaque: bool) -> Result<Theme, EngineError> {
    let sheet = PixelSheet::new(KNOB, 1, FRAMES);
    let rest =
        PartStyle::default().base(PaintPatch::default().background(artwork(sheet.frame(0)?)));
    let moving = PartStyle::default()
        .base(PaintPatch::default().background(artwork(sheet.travel()?)))
        .pressed(PaintPatch::default().background(artwork(sheet.frame(usize::from(FRAMES - 1))?)));
    let track = |color| {
        PartStyle::default()
            .base(PaintPatch::default().background(color))
            .focused(PaintPatch::default().border(1, Rgba::rgb(0xffffff)))
    };
    let off = track(0x5a5a5f);
    let on = track(0x30d158);
    let contrast = PartStyle::default()
        .base(
            PaintPatch::default()
                .background(Color::Control)
                .border(1, Rgba::rgb(0xffffff)),
        )
        .focused(PaintPatch::default().border(2, Rgba::rgb(0x00ffff)));
    let solid_handle = handle(true);
    let slider = SliderStyle {
        track: PartStyle::default().base(wash(66)),
        fill: PartStyle::default().base(PaintPatch::default().background(0x0a84ff)),
        thumb: Some(handle(opaque)),
        thumb_size: Some([40, 30]),
        height: Some(7),
        hit_height: Some(40),
        ..Default::default()
    };
    let tabs = TabsStyle {
        shape: StripShape::Cover,
        track: if opaque {
            PaintPatch::default().background(Color::Control)
        } else {
            PaintPatch::default()
                .background(Rgba::rgba(0x1c1c1e, 185))
                .border(1, Rgba::rgba(0xffffff, 50))
        },
        indicator: PaintPatch::default()
            .background(if opaque {
                Background::solid(0x505054)
            } else {
                artwork(PixelSheet::new(tab(), 1, FRAMES).travel()?)
            })
            .border(0, Rgba::rgb(0)),
        item: ChoiceItemStyle {
            body: PartStyle::default()
                .hovered(wash(14))
                .pressed(wash(33))
                .focused(PaintPatch::default().background(artwork(tab_focus()))),
            radius: Some(24),
            padding: Some(Insets::xy(10, 10)),
            ..Default::default()
        },
        gap: Some(2),
        inset: Some(3),
        radius: Some(24),
    };
    // The segmented picker and tabs share one travelling lens. Keep the
    // track quiet at rest and use a solid indicator in accessibility modes.
    let segments = SegmentedControlStyle {
        track: if opaque {
            PaintPatch::default().background(Color::Control)
        } else {
            PaintPatch::default().background(Rgba::rgba(0x1c1c1e, 180))
        },
        indicator: tabs.indicator.clone(),
        item: ChoiceItemStyle {
            padding: Some(Insets::xy(14, 5)),
            size: Some(ControlSize::Small),
            ..tabs.item.clone()
        },
        gap: Some(0),
        inset: Some(3),
        radius: Some(22),
        ..Default::default()
    };
    let theme = Theme::dark()
        .with_metrics(Metrics {
            heights: [32, 36, 44],
            ..Default::default()
        })
        .with_style(StepperStyle::Joined)
        .with_style(RadioGroupStyle {
            mark: Some(RadioMark::Filled(18)),
            item: ChoiceItemStyle {
                padding: Some(Insets::xy(2, 6)),
                ..Default::default()
            },
            gap: Some(2),
        })
        .with_style_fn(|ctx| CheckboxStyle {
            size: Some(20),
            radius: Some(6),
            indicator: if ctx.control.checked || !ctx.control.interactive() {
                PartStyle::default()
            } else {
                PartStyle::default()
                    .base(
                        PaintPatch::default()
                            .background(Color::Control)
                            .border(1, ctx.theme.rgba(Color::Border, 255)),
                    )
                    .focused(PaintPatch::default().border(2, ctx.theme.rgba(Color::Focus, 255)))
                    .pressed(PaintPatch::default().mix_background(Color::Text, 18))
            },
            ..Default::default()
        })
        .with_style(CardStyle {
            radius: Some(22),
            ..Default::default()
        })
        .with_style_fn(move |ctx| PanelStyle {
            radius: Some(24),
            body: floating(opaque, ctx.theme),
            ..Default::default()
        })
        .with_style_fn(move |ctx| ToastStyle {
            radius: Some(24),
            padding: Some(Insets::xy(16, 13)),
            body: floating(opaque, ctx.theme),
        })
        .with_style(TooltipStyle {
            radius: Some(12),
            padding: Some(Insets::xy(12, 6)),
            ..Default::default()
        })
        .with_style_fn(|ctx| {
            let ink: crate::theme::ColorValue = if ctx.theme.accessibility().high_contrast {
                Color::Text.into()
            } else {
                match ctx.control.tone {
                    Tone::Neutral => Color::Text.into(),
                    Tone::Warning => Color::Warning.into(),
                    Tone::Danger => 0xff8078.into(),
                    Tone::Success => 0x47db70.into(),
                }
            };
            AlertStyle {
                radius: Some(14),
                body: PartStyle::default().base(
                    PaintPatch::default()
                        .background(Color::SurfaceRaised)
                        .foreground(ink),
                ),
                padding: Some(Insets::xy(16, 12)),
            }
        })
        .with_style(BadgeStyle {
            body: PartStyle::default().base(
                PaintPatch::default()
                    .background(Color::Error)
                    .foreground(Color::OnError),
            ),
            radius: Some(14),
            ..Default::default()
        })
        .with_style_fn(move |ctx| MenuStyle {
            body: floating(opaque, ctx.theme),
            radius: Some(24),
            gap: Some(0),
            padding: Some(Insets::all(6)),
        })
        .with_style(AccordionStyle {
            chevron: true,
            gap: 12,
            radius: Some(14),
        })
        .with_style_fn(|ctx| {
            let mut item = ChoiceItemStyle {
                radius: Some(14),
                size: Some(ControlSize::Large),
                padding: Some(Insets::xy(14, 8)),
                ..Default::default()
            };
            if ctx.control.interactive() {
                item.body = PartStyle::default()
                    .base(
                        PaintPatch::default()
                            .background(Color::SurfaceRaised)
                            .foreground(Color::Text),
                    )
                    .hovered(PaintPatch::default().mix_background(Color::Text, 8))
                    .pressed(PaintPatch::default().mix_background(Color::Text, 16))
                    .focused(PaintPatch::default().border(2, ctx.theme.rgba(Color::Focus, 255)));
            }
            ChoiceListStyle {
                item,
                gap: Some(1),
                inner_radius: Some(0),
                checkmark: true,
            }
        })
        .with_style(ScrollBarStyle {
            thickness: Some(4),
            track: PartStyle::default().base(wash(0)),
            thumb: PartStyle::default().base(PaintPatch::default().background(Color::Border)),
            ..Default::default()
        })
        .with_style(ProgressBarStyle {
            height: Some(5),
            ..Default::default()
        })
        .with_style_fn(move |ctx| {
            let solid =
                opaque || ctx.theme.accessibility().high_contrast || !ctx.control.interactive();
            SwitchStyle {
                label_first: true,
                track_size: Some([62, 30]),
                thumb_size: Some([40, 30]),
                thumb_radius: Some(0),
                thumb_outset: 6,
                inset: Some(0),
                track: if !ctx.control.interactive() {
                    PartStyle::default()
                } else if ctx.theme.accessibility().high_contrast {
                    contrast.clone()
                } else if ctx.control.checked {
                    on.clone()
                } else {
                    off.clone()
                },
                thumb: if solid { rest.clone() } else { moving.clone() },
                ..Default::default()
            }
        })
        .with_font(Font::baked())
        .with_motion_for(
            MotionRole::State,
            Motion::spring(Spring::gentle()).duration_ms(360),
        )
        .with_color(Color::Background, 0x000000)
        .with_color(Color::Surface, 0x1c1c1e)
        .with_color(Color::SurfaceRaised, 0x303033)
        .with_color(Color::Control, 0x3a3a3c)
        .with_color(Color::Accent, 0x0066d6)
        .with_color(Color::OnAccent, 0xffffff)
        .with_color(Color::Error, 0xcf2924)
        .with_color(Color::OnError, 0xffffff)
        .with_color(Color::Border, 0x8e8e93)
        .with_color(Color::Focus, 0x64b5ff)
        .with_color(Color::Disabled, 0x2c2c2e)
        .with_color(Color::OnDisabled, 0xababaf)
        .with_color(Color::Text, 0xffffff)
        .with_color(Color::Muted, 0xc7c7cc)
        // Reuse the button's semantic colors and interaction feedback.
        .with_style(ButtonStyle::default().radius(24).padding(Insets::xy(16, 6)))
        .with_style_fn(move |ctx| {
            let mut style = slider.clone();
            if ctx.theme.accessibility().high_contrast || !ctx.control.interactive() {
                style.thumb = Some(solid_handle.clone());
                style.track = PartStyle::default();
                style.fill = PartStyle::default();
            }
            style
        })
        .with_style_fn(move |ctx| {
            let mut style = tabs.clone();
            if ctx.theme.accessibility().high_contrast {
                style.indicator = contrast_indicator();
                style.track = PaintPatch::default().background(Color::Control);
                style.item.body = PartStyle::default();
            }
            style
        })
        .with_style_fn(move |ctx| {
            let mut style = segments.clone();
            if ctx.theme.accessibility().high_contrast {
                style.indicator = contrast_indicator();
                style.track = PaintPatch::default().background(Color::Control);
                style.item.body = PartStyle::default();
            }
            style
        })
        .with_style(MenuItemStyle {
            item: ChoiceItemStyle {
                radius: Some(16),
                padding: Some(Insets::xy(12, 4)),
                selected: PartStyle::default()
                    .base(
                        PaintPatch::default()
                            .background(Rgba::rgba(0xffffff, 36))
                            .foreground(Color::Text),
                    )
                    .focused(PaintPatch::default().border(1, Rgba::rgb(0xffffff))),
                ..Default::default()
            },
        });
    Ok(theme)
}

fn contrast_indicator() -> PaintPatch {
    PaintPatch::default()
        .background(Color::Control)
        .border(2, Rgba::rgb(0xffffff))
}
