//! Per-player values for the component gallery.
use forma::prelude::*;
use std::collections::BTreeMap;

pub type Players = BTreeMap<PlayerId, State>;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum System {
    #[default]
    Forma,
    Daylight,
    Material,
    Glass,
}

impl System {
    pub fn name(self) -> &'static str {
        match self {
            Self::Forma => "Forma",
            Self::Daylight => "Daylight",
            Self::Material => "Material",
            Self::Glass => "Liquid Glass",
        }
    }
}

impl std::fmt::Display for System {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

pub const GLASS: &str = "glass";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Controls,
    Collections,
    Feedback,
}

impl std::fmt::Display for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Controls => "Controls",
            Self::Collections => "Collections",
            Self::Feedback => "Feedback",
        })
    }
}

#[derive(Clone, Copy)]
pub struct State {
    pub system: System,
    pub page: Page,
    pub switch: bool,
    pub checked: bool,
    pub toggle: bool,
    pub level: u32,
    pub count: u32,
    pub choice: u8,
    pub radio: u8,
    pub item: u8,
    pub expanded: bool,
    pub notice: bool,
    pub dialog: bool,
    pub dark: bool,
    pub opaque: bool,
    pub reduced: bool,
    pub contrast: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            system: System::Forma,
            page: Page::Controls,
            switch: true,
            checked: true,
            toggle: false,
            level: 65,
            count: 3,
            choice: 1,
            radio: 0,
            item: 0,
            expanded: true,
            notice: false,
            dialog: false,
            dark: false,
            opaque: false,
            reduced: false,
            contrast: false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    System(System),
    Page(Page),
    Switch(bool),
    Checked(bool),
    Toggle(bool),
    Level(u32),
    Count(u32),
    Choice(u8),
    Radio(u8),
    Item(u8),
    Expand(bool),
    Notice(bool),
    Dialog(bool),
    Dark(bool),
    Opaque(bool),
    Reduced(bool),
    Contrast(bool),
    Reset,
}

impl State {
    pub fn preferences(self) -> ThemePreferences {
        let preset = match self.system {
            System::Forma => None,
            System::Daylight => Some("day"),
            System::Material if self.dark => Some("material-dark"),
            System::Material => Some("material"),
            System::Glass if self.opaque || self.contrast => Some("opaque"),
            System::Glass => Some(GLASS),
        };
        ThemePreferences {
            preset: preset.map(Into::into),
            accessibility: Accessibility {
                reduced_motion: self.reduced,
                high_contrast: self.contrast,
            },
            ..Default::default()
        }
    }

    fn update(&mut self, msg: Msg) {
        match msg {
            Msg::System(system) => self.system = system,
            Msg::Page(page) => self.page = page,
            Msg::Switch(value) => self.switch = value,
            Msg::Checked(value) => self.checked = value,
            Msg::Toggle(value) => self.toggle = value,
            Msg::Level(value) => self.level = value,
            Msg::Count(value) => self.count = value,
            Msg::Choice(value) => self.choice = value,
            Msg::Radio(value) => self.radio = value,
            Msg::Item(value) => self.item = value,
            Msg::Expand(value) => self.expanded = value,
            Msg::Notice(value) => self.notice = value,
            Msg::Dialog(value) => self.dialog = value,
            Msg::Dark(value) => self.dark = value,
            Msg::Opaque(value) => self.opaque = value,
            Msg::Reduced(value) => self.reduced = value,
            Msg::Contrast(value) => self.contrast = value,
            Msg::Reset => {
                *self = Self {
                    system: self.system,
                    page: self.page,
                    ..Self::default()
                }
            }
        }
    }
}

pub fn app() -> Program<Players, Msg> {
    let mut app = Program::with_context(Players::new, |players, msg, ctx| {
        if let Some(viewer) = ctx.viewer() {
            players.entry(viewer.player).or_default().update(msg);
        }
        Effects::none()
    });
    for state in [
        State {
            dialog: true,
            ..State::default()
        },
        State {
            page: Page::Collections,
            system: System::Material,
            ..State::default()
        },
        State {
            page: Page::Feedback,
            system: System::Glass,
            notice: true,
            ..State::default()
        },
    ] {
        app = app.sample(Players::from([(PlayerId(1), state)]));
    }
    app
}
