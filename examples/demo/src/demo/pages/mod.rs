use super::{
    Action, BAR_HEIGHT, CATEGORIES, Demo, DemoPage, Overlay, PAGES, PageState, Parameter,
    Presentation, RADIUS, palette,
};
#[cfg(any(feature = "build", target_arch = "wasm32"))]
use super::{HEIGHT, WIDTH};
use crate::art;
use crate::msg;
#[cfg(any(feature = "build", target_arch = "wasm32"))]
use forma::assets::GlyphIndex;
use forma::model::{
    Accessibility, Align, Availability, Background, Color, Control, Corners, EngineError, Font,
    Gap, ImageFit, ImageSpec, Insets, Layout, Metrics, Node, Paint, Position, Rect, Rgba, Role,
    Size, Style, TextAlign, TextSpan, Theme, ThemeLayer, Typography,
};
#[cfg(feature = "build")]
use forma::render::CanvasFrame;
use forma::render::{CANVAS_HEIGHT, CANVAS_WIDTH};
#[cfg(any(feature = "build", target_arch = "wasm32"))]
use forma::render::{FramePatch, NativeDialogFrame, NativeDialogSpec};

mod activity;
#[cfg(all(feature = "plugin", not(target_arch = "wasm32")))]
pub(crate) use activity::Bars;
mod canvas;
mod controls;
mod data;
mod directory;
mod experiments;
mod home;
mod inputs;
mod live;
mod market;
mod menu;
mod showcase;
mod tempo;
mod utilities;
mod world;

type Widget = Node<Action>;

struct Ui {
    components: forma::design::Ui,
    locale: forma::i18n::Localizer,
    error: std::cell::OnceCell<EngineError>,
    capabilities: forma::model::Capabilities,
    theme: Theme,
}

const MARGIN: i16 = 32;
const BODY_TOP: i16 = 118;
const BODY_HEIGHT: u16 = 352;
const STAGE_WIDTH: u16 = 568;
const SIDEBAR_WIDTH: u16 = 312;
const SIDEBAR_LEFT: i16 = 616;

fn reveal(content: Widget, order: usize) -> Widget {
    content.enter(
        forma::model::Animation::slide_from_y(5)
            .duration_ms(240)
            .delay(std::time::Duration::from_millis(24 * order as u64)),
    )
}

fn size(view: Widget, width: u16, height: u16) -> Widget {
    view.size(width, height)
}

fn at(view: Widget, left: i16, top: i16, width: u16, height: u16) -> Widget {
    placed(size(view, width, height), left, top)
}

fn stack(key: impl Into<String>, children: impl IntoIterator<Item = Widget>) -> Widget {
    group(key, Layout::Stack, children)
}

fn group(
    key: impl Into<String>,
    layout: Layout,
    children: impl IntoIterator<Item = Widget>,
) -> Widget {
    Widget::new(key).layout(layout).children(children)
}

fn grid(
    key: impl Into<String>,
    columns: usize,
    gap: u16,
    height: u16,
    children: impl IntoIterator<Item = Widget>,
) -> Widget {
    group(
        key,
        Layout::Grid(vec![Size::Fr(1); columns]),
        children.into_iter().map(|child| child.height(height)),
    )
    .gap(gap)
}

fn line(key: &str, color: u32) -> Widget {
    Widget::new(key).bg_rgb(color)
}

fn placed(child: Widget, left: i16, top: i16) -> Widget {
    child.position(Position::Fixed(left, top))
}

fn selected(active: bool) -> Control {
    Control {
        selected: active,
        ..Control::default()
    }
}
fn radio_state(active: bool) -> Control {
    Control {
        checked: active,
        ..selected(active)
    }
}
fn enabled(active: bool) -> Control {
    Control {
        availability: Availability::from_enabled(active),
        ..Control::default()
    }
}
fn typeface(size: u16, weight: u16) -> Typography {
    Typography {
        font: Font::baked(),
        size,
        line_height: size + 4,
        weight,
        align: TextAlign::Center,
        ..Typography::default()
    }
}

fn sprite(key: impl Into<String>, name: String, width: u16, height: u16, color: u32) -> Widget {
    Widget::new(key)
        .styled(Style {
            width: Size::Px(width),
            height: Size::Px(height),
            ..Style::default()
        })
        .paint(
            ImageSpec::new(forma::model::SpriteRef::new(name, width, height))
                .tint(color)
                .fit(ImageFit::Fill)
                .paint(),
        )
}

impl Ui {
    fn new(demo: &Demo) -> Self {
        let layer = ThemeLayer {
            base_typography: Some(typeface(15, 620)),
            metrics: Some(Metrics {
                control_padding: Insets::xy(12, 0),
                ..Metrics::default()
            }),
            decoration: Some(forma::theme::Decoration {
                corners: Corners::uniform(u16::from(RADIUS)),
                ..Default::default()
            }),
            ..ThemeLayer::default()
        };
        let player = Accessibility {
            high_contrast: demo.high_contrast,
            reduced_motion: demo.reduced_motion(),
        };
        let canvas = demo.page().presentation() == Presentation::Screen;
        let theme = palette::theme(demo.theme, layer).with_motion_for(
            forma::model::MotionRole::Interaction,
            forma::model::Motion::ease_out_ms(100),
        );
        let theme = theme.accessible(&player);
        Self {
            components: Default::default(),
            locale: demo.locale,
            error: Default::default(),
            theme,
            capabilities: if canvas {
                forma::model::Capabilities::SCREEN
            } else {
                forma::model::Capabilities::NATIVE_DIALOG
            },
        }
    }

    fn icon(&self, key: impl Into<String>, name: &str, color: u32) -> Widget {
        sprite(key, name.into(), art::ICON, art::ICON, color)
    }

    fn glass(&self, key: &str, fill: Color) -> Widget {
        Node::new(key)
            .role(Role::Panel)
            .styled(self.theme.surface(fill))
            .background(art::GLASS.background(self.theme.color(fill)))
            .padding(Insets::ZERO)
            .layout(Layout::Stack)
            .hit_shape(forma::model::Shape::rounded(art::GLASS.radius.into()))
    }

    fn heading(&self, key: impl Into<String>, value: &str, size: u16) -> Widget {
        self.copy(key, value, self.theme.color(Color::Text), size, 690)
    }

    fn copy(
        &self,
        key: impl Into<String>,
        value: &str,
        color: u32,
        size: u16,
        weight: u16,
    ) -> Widget {
        let mut text = self.text(key, value, color);
        text.style.typography = typeface(size, weight);
        text.style.typography.align = TextAlign::Start;
        text
    }

    fn text(&self, key: impl Into<String>, text: impl Into<String>, color: u32) -> Widget {
        let text = text.into();
        Widget::new(key)
            .role(Role::Label)
            .paint(Paint::Text(TextSpan::new(text).color(color).into()))
            .styled(Style {
                typography: typeface(16, 550),
                align: Align::Center,
                justify: Align::Center,
                ..Style::default()
            })
    }

    fn label(&self, key: impl Into<String>, text: impl Into<String>) -> Widget {
        self.text(key, text, self.theme.color(Color::Text))
    }

    fn note(&self, key: impl Into<String>, text: impl Into<String>) -> Widget {
        let mut note = self.text(key, text, self.theme.color(Color::Muted));
        note.style.typography = typeface(14, 480);
        note
    }

    fn accent(&self, key: impl Into<String>, text: impl Into<String>) -> Widget {
        self.text(key, text, self.theme.color(Color::Accent))
    }

    fn panel(&self, mut view: Widget) -> Widget {
        view.role = Role::Panel;
        view.style.appearance.background =
            Some(Background::solid(self.theme.color(Color::SurfaceRaised)));
        view.rounded(u16::from(RADIUS) + 2)
    }

    fn control(
        &self,
        key: impl Into<String>,
        text: impl Into<String>,
        action: Action,
        state: Control,
    ) -> Widget {
        self.caption(key, text.into(), action, state, false)
    }

    fn surface(
        &self,
        key: impl Into<String>,
        state: Control,
        primary: bool,
        action: Action,
    ) -> Widget {
        self.button_node(
            key.into(),
            forma::model::View::compose(|ctx| Ok(ctx.node().size(0, 0))),
            state,
            primary,
            action,
        )
    }

    fn component(
        &self,
        view: forma::model::View<'_, Action>,
    ) -> Node<forma::model::Binding<Action>> {
        view.localized(self.locale)
            .compose_for(
                &self.theme,
                &forma::model::Viewports::new(),
                self.capabilities,
            )
            .unwrap_or_else(|error| {
                // Abort the whole page at the composition boundary, before layout or publication.
                let _ = self.error.set(error);
                Node::new("invalid")
            })
    }

    fn button_node(
        &self,
        key: String,
        label: forma::model::View<'_, Action>,
        state: Control,
        primary: bool,
        action: Action,
    ) -> Widget {
        let view = self
            .components
            .button(label, action)
            .key(key)
            .selected(state.selected)
            .checked(state.checked)
            .expanded(state.expanded)
            .tone(state.tone)
            .enabled(state.availability != Availability::Disabled)
            .loading(state.availability == Availability::Loading)
            .customize::<forma::theme::ButtonStyle>(|style| style.padding = Some(Insets::ZERO));
        let view = if primary { view.primary() } else { view };
        self.component(view).map_actions(|_| action)
    }

    fn caption(
        &self,
        key: impl Into<String>,
        text: String,
        action: Action,
        state: Control,
        primary: bool,
    ) -> Widget {
        self.button_node(
            key.into(),
            forma::widgets::text(text),
            state,
            primary,
            action,
        )
    }

    fn button(&self, key: impl Into<String>, text: impl Into<String>, action: Action) -> Widget {
        self.control(key, text, action, Control::default())
    }

    fn primary(&self, key: &str, text: impl Into<String>, action: Action) -> Widget {
        self.caption(key, text.into(), action, Control::default(), true)
    }

    fn radio_option(
        &self,
        key: impl Into<String>,
        text: impl Into<String>,
        action: Action,
        active: bool,
    ) -> Widget {
        self.control(key, text, action, radio_state(active))
            .role(Role::Radio)
    }

    fn progress(&self, key: &str, value: u16, max: u16, width: u16) -> Widget {
        self.component(
            self.components
                .progress_bar(forma::model::Progress::ratio(value.into(), max.into()))
                .key(key)
                .size(width, BAR_HEIGHT),
        )
        .map_actions(|_| unreachable!("progress bars have no input bindings"))
    }
}

#[cfg(any(feature = "build", target_arch = "wasm32"))]
pub(crate) fn engine(fonts: &dyn forma::layout::TextProvider) -> forma::layout::Engine<'_> {
    let mut engine = forma::layout::Engine::new(fonts);
    engine.custom.insert("bars".into(), &activity::Bars);
    engine
}

impl Demo {
    #[cfg(feature = "build")]
    pub(crate) fn screen_frame(
        &self,
        index: &GlyphIndex,
    ) -> Result<CanvasFrame<Action>, EngineError> {
        let (view, theme) = self.screen_view()?;
        let mut frame = CanvasFrame::render(&engine(index.text()), index, view)?;
        frame.motion = theme.motion.into();
        frame.cursor_style = theme.cursor;
        Ok(frame)
    }
    pub(crate) fn prepare_view(&self, mut view: Widget) -> Widget {
        if self.reduced_motion() {
            view.reduce_motion();
        }
        view
    }

    pub(crate) fn screen_view(&self) -> Result<(Widget, Theme), EngineError> {
        if self.page().presentation() != Presentation::Screen {
            return Err(EngineError::Unavailable("expected a screen"));
        }
        let ui = Ui::new(self);
        let page = match self.page() {
            DemoPage::Match => crate::matchday::detail(
                self.score,
                crate::matchday::Scope::Personal,
                &ui.theme,
                self.locale,
            )?
            .map_actions(Action::from),
            DemoPage::PanelSettings => ui.world_settings(self),
            DemoPage::Music => ui.music_player(self)?,
            DemoPage::Home => ui.home(self),
            DemoPage::Lab => ui.directory(self),
            DemoPage::Experiences => ui.experiences(self),
            DemoPage::IconEditor => ui.editor(self)?,
            page if page.is_live_screen() => ui.live(self),
            _ => ui.workbench(self)?,
        };
        // Leave all space between panels open to the player's world.
        let mut screen = stack("screen", []);
        if matches!(self.page(), DemoPage::Lab | DemoPage::Experiences) {
            screen = screen.child(at(ui.navigation(self, 880), 40, 12, 880, 54));
        }
        screen = screen.child(at(page, 0, 0, CANVAS_WIDTH, CANVAS_HEIGHT));
        if self.page() != DemoPage::Home {
            screen = screen.child(at(ui.shortcuts(self), 310, 488, 340, 44));
        }
        if self.overlay == Overlay::Languages {
            screen = screen.child(at(
                ui.language_menu(self),
                0,
                0,
                CANVAS_WIDTH,
                CANVAS_HEIGHT,
            ));
        }
        if self.overlay == Overlay::Preferences {
            screen = screen.child(at(ui.preferences(self), 0, 0, CANVAS_WIDTH, CANVAS_HEIGHT));
        }
        if self.overlay == Overlay::Modal {
            let warning = matches!(self.page_state, PageState::Modal { tone: 1 });
            screen = screen.child(at(
                ui.confirmation(warning),
                0,
                0,
                CANVAS_WIDTH,
                CANVAS_HEIGHT,
            ));
        }
        if let Some(error) = ui.error.into_inner() {
            return Err(error);
        }

        Ok((self.prepare_view(screen), ui.theme))
    }
    #[cfg(any(feature = "build", target_arch = "wasm32"))]
    pub(crate) fn dialog(
        &self,
        index: &GlyphIndex,
    ) -> Result<NativeDialogFrame<Action>, EngineError> {
        NativeDialogFrame::render(&engine(index.text()), index, self.dialog_spec()?)
    }
    #[cfg(any(feature = "build", target_arch = "wasm32"))]
    pub(crate) fn dialog_spec(&self) -> Result<NativeDialogSpec<Action>, EngineError> {
        let mode = match self.page().presentation() {
            Presentation::LiveNativeDialog { exit } => forma::model::NativeDialogMode::Live {
                exit: forma::model::NodeId::from_path(exit),
            },
            _ => forma::model::NativeDialogMode::Snapshot,
        };
        Ok(NativeDialogSpec::new(mode, self.dialog_view()?).size(WIDTH, HEIGHT))
    }
    pub(crate) fn dialog_view(&self) -> Result<Widget, EngineError> {
        let ui = Ui::new(self);
        let dialog = match self.page().presentation() {
            Presentation::NativeDialog => ui.dialog(self, ui.experiment(self)?),
            Presentation::LiveNativeDialog { exit } => ui.tempo_dialog(self, exit)?,
            Presentation::Screen | Presentation::NativeForm => {
                return Err(EngineError::Unavailable("page does not use dialog"));
            }
        };
        if let Some(error) = ui.error.into_inner() {
            return Err(error);
        }

        Ok(self.prepare_view(dialog))
    }
    pub(crate) fn theme(&self) -> Theme {
        Ui::new(self).theme
    }

    #[cfg(any(feature = "build", target_arch = "wasm32"))]
    pub(crate) fn patch_from(&self, previous: &Self) -> Option<FramePatch> {
        if self.page() != previous.page()
            || self.navigation.can_back() != previous.navigation.can_back()
            || self.locale != previous.locale
            || self.theme != previous.theme
            || self.high_contrast != previous.high_contrast
            || self.host_reduced_motion != previous.host_reduced_motion
            || self.reduced_motion() != previous.reduced_motion()
        {
            return None;
        }
        match self.page() {
            DemoPage::Tempo => self.tempo_patch(previous),
            DemoPage::IconEditor => self.editor_patch(previous),
            DemoPage::Map if self.live.pan != previous.live.pan => None,
            page if page.is_live_screen() => Some(self.live_patch(previous)),
            _ => None,
        }
    }
}
