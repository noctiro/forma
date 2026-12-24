//! Shared navigation and session controls for the three main screens.
use super::super::PLAYER_CHARS;
use super::*;
use forma::{
    model::{Animation, SoundCue},
    render::motion::{Interpolate, Rgb},
    theme::{ButtonStyle, PaintPatch, PartStyle},
};

pub(super) fn dynamic_label(
    key: &str,
    value: &str,
    alphabet: &str,
    size: u16,
    color: u32,
) -> Widget {
    Widget::new(key)
        .role(Role::Label)
        .named(value)
        .styled(Style {
            typography: Typography {
                align: TextAlign::Start,
                font: Font::baked_charset(alphabet),
                ..typeface(size, 640)
            },
            justify: Align::Center,
            ..Default::default()
        })
        .paint(Paint::Text(TextSpan::new(value).color(color).into()))
}

#[derive(Clone, Copy)]
pub(super) enum MenuStyle {
    Plain,
    Tile,
}

impl Ui {
    pub(super) fn surface_tint(&self, color: Color, amount: f64) -> u32 {
        Rgb(self.theme.color(Color::Surface))
            .mix(Rgb(self.theme.color(color)), amount)
            .0
    }

    pub(super) fn menu_button(
        &self,
        key: &str,
        title: &str,
        action: Action,
        kind: MenuStyle,
    ) -> Widget {
        let (mask, fill) = match kind {
            MenuStyle::Plain => (art::FROST, Background::Solid(Rgba::TRANSPARENT)),
            MenuStyle::Tile => (
                art::GLASS,
                art::GLASS.background(self.theme.color(Color::Surface)),
            ),
        };
        let tint = |amount| {
            PaintPatch::default()
                .background(mask.background(self.surface_tint(Color::Accent, amount)))
        };
        let style = PartStyle::default()
            .base(PaintPatch::default().background(fill))
            .hovered(tint(0.17))
            .focused(tint(0.10))
            .pressed(tint(0.26));
        let button = self
            .components
            .button(
                forma::model::View::compose(|ctx| Ok(ctx.node().size(0, 0))),
                action,
            )
            .key(key)
            .customize::<ButtonStyle>(move |s| {
                s.radius = Some(mask.radius.into());
                s.padding = Some(Insets::ZERO);
                s.body = style.clone();
            });
        self.component(button)
            .map_actions(|_| action)
            .named(title)
            .sound(SoundCue::UI_BUTTON_CLICK)
            .layout(Layout::Stack)
    }

    pub(super) fn icon_button(&self, key: &str, title: &str, action: Action) -> Widget {
        let tip = Node::text(
            "caption",
            TextSpan::new(title).color(self.theme.color(Color::Surface)),
        )
        .typography(typeface(14, 600))
        .padding(8)
        .background(art::FROST.background(self.theme.color(Color::Text)));
        self.menu_button(key, title, action, MenuStyle::Plain)
            .tooltip(tip)
    }

    fn tab(&self, demo: &Demo, page: DemoPage, width: u16) -> Widget {
        let entry = page.metadata();
        let active = demo.page() == page;
        let key = entry.key;
        let label = self
            .text(
                format!("nav-{key}"),
                self.locale.text(entry.title),
                self.theme
                    .color(if active { Color::OnAccent } else { Color::Text }),
            )
            .typography(typeface(15, if active { 690 } else { 550 }));
        let tab = if active {
            stack(key, [])
                .named(self.locale.text(entry.title))
                .state(selected(true))
                .bg_rgb(self.theme.color(Color::Accent))
                .rounded(11)
        } else {
            let action = if page == DemoPage::Home {
                Action::Back
            } else {
                Action::Open(page)
            };
            self.menu_button(key, self.locale.text(entry.title), action, MenuStyle::Plain)
        };
        tab.role(Role::Tab)
            .child(at(label.role(Role::Generic), 0, 0, width, 36))
    }

    pub(super) fn navigation(&self, demo: &Demo, width: u16) -> Widget {
        let language = if self.locale.tag() == "en-US" {
            "English"
        } else {
            "中文"
        };
        let ink = self.theme.color(Color::Text);
        let tabs = width as i16 / 2 - 218;
        let utility = |page: DemoPage, tint| {
            let entry = page.metadata();
            self.icon_button(entry.key, self.locale.text(entry.title), Action::Open(page))
                .child(placed(
                    self.icon(format!("{}-icon", entry.key), entry.icon, tint),
                    9,
                    9,
                ))
        };
        let music = utility(
            DemoPage::Music,
            if demo.music.playing() {
                self.theme.color(Color::Accent)
            } else {
                ink
            },
        );
        let switch = self
            .menu_button("language", language, Action::Language, MenuStyle::Plain)
            .child(placed(self.icon("globe", "globe", ink), 10, 9))
            .child(at(
                self.text("locale", language, ink)
                    .typography(typeface(14, 600))
                    .role(Role::Generic),
                28,
                0,
                66,
                36,
            ));
        let settings = self
            .icon_button(
                "open-preferences",
                self.locale.text(msg::preferences()),
                Action::Preferences,
            )
            .child(placed(self.icon("gear", "settings", ink), 9, 9));
        self.glass("navigation", Color::Surface)
            .child(placed(
                sprite(
                    "sign",
                    "mark".into(),
                    32,
                    32,
                    self.theme.color(Color::Accent),
                ),
                18,
                11,
            ))
            .child(at(
                self.copy("brand", "Forma", ink, 23, 730),
                60,
                0,
                100,
                54,
            ))
            .child(at(self.tab(demo, DemoPage::Home, 84), tabs, 9, 84, 36))
            .child(at(
                self.tab(demo, DemoPage::Lab, 132),
                tabs + 90,
                9,
                132,
                36,
            ))
            .child(at(
                self.tab(demo, DemoPage::Experiences, 132),
                tabs + 228,
                9,
                132,
                36,
            ))
            .child(at(
                utility(DemoPage::PanelSettings, ink),
                width as i16 - 240,
                9,
                36,
                36,
            ))
            .child(at(music, width as i16 - 200, 9, 36, 36))
            .child(at(switch, width as i16 - 158, 9, 96, 36))
            .child(at(
                line("divider", self.theme.color(Color::Control)),
                width as i16 - 56,
                17,
                1,
                20,
            ))
            .child(at(settings, width as i16 - 46, 9, 36, 36))
    }

    pub(super) fn account(&self, demo: &Demo) -> Widget {
        let count = demo.online.to_string();
        let ink = self.theme.color(Color::Text);
        let muted = self.theme.color(Color::Muted);
        let (symbol, tint) = if demo.status().is_empty() {
            ("refresh", muted)
        } else {
            ("check", self.theme.color(Color::Accent))
        };
        let size = if demo.player.len() > 12 { 12 } else { 15 };
        // Keep the baked hover mask independent of the online count, player
        // name and language. Only the icon is interactive.
        let refresh = self
            .icon_button("refresh", self.locale.text(msg::refresh()), Action::Refresh)
            .child(placed(self.icon("refresh-icon", symbol, tint), 9, 9))
            .size(36, 36);
        Widget::row("profile")
            .align(Align::Center)
            .background(art::GLASS.background(self.theme.color(Color::Surface)))
            .padding(Insets {
                left: 18,
                right: 8,
                ..Insets::ZERO
            })
            .gap(6)
            .child(self.icon("player-icon", "users", muted))
            .child(
                dynamic_label("player", &demo.player, PLAYER_CHARS, size, ink)
                    .width(Size::MaxContent)
                    .grow(1),
            )
            .child(sprite(
                "connection",
                "dot".into(),
                8,
                8,
                self.theme.color(Color::Accent),
            ))
            .child(dynamic_label("online", &count, "0123456789", 14, ink).width(Size::MaxContent))
            .child(
                self.copy("summary", self.locale.text(msg::online()), muted, 14, 510)
                    .width(Size::MaxContent),
            )
            .child(refresh)
    }

    pub(super) fn modal_panel(&self, key: &str, dialog: Widget) -> Widget {
        let view = self
            .components
            .modal(forma::model::View::from_node(dialog))
            .key(key);
        self.component(view)
            .try_map_actions(|binding| {
                binding
                    .fixed()
                    .copied()
                    .ok_or(EngineError::InvalidState("modal requires fixed messages"))
            })
            .unwrap_or_else(|e| {
                let _ = self.error.set(e);
                Node::new("invalid")
            })
    }

    pub(super) fn language_menu(&self, demo: &Demo) -> Widget {
        use super::super::LanguageChoice;
        use forma::i18n::LocalePreference;
        let mut panel = stack(
            "language-panel",
            [
                at(
                    self.heading("heading", self.locale.text(msg::language()), 22),
                    24,
                    16,
                    192,
                    36,
                ),
                at(
                    self.icon_button("dismiss", self.locale.text(msg::cancel()), Action::Cancel)
                        .child(placed(
                            self.icon("dismiss-icon", "back", self.theme.color(Color::Text)),
                            9,
                            9,
                        )),
                    240,
                    16,
                    36,
                    36,
                ),
            ],
        );
        for (i, (choice, caption)) in [
            (LanguageChoice::Auto, self.locale.text(msg::automatic())),
            (LanguageChoice::English, "English"),
            (LanguageChoice::Chinese, "中文"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = match (&demo.preference, choice) {
                (LocalePreference::Auto, LanguageChoice::Auto) => true,
                (LocalePreference::Fixed(tag), LanguageChoice::English) => tag == "en-US",
                (LocalePreference::Fixed(tag), LanguageChoice::Chinese) => tag == "zh-CN",
                _ => false,
            };
            let option = self.radio_option(
                format!("language-{i}"),
                caption,
                Action::ChooseLanguage(choice),
                active,
            );
            panel = panel.child(at(option, 24, 64 + i as i16 * 54, 248, 44));
        }
        let panel = self
            .panel(panel)
            .background(art::SHEET.background(self.theme.color(Color::SurfaceRaised)));
        self.modal_panel(
            "language-shade",
            at(rise(panel.scoped("languages"), 8), 624, 76, 296, 238),
        )
    }

    pub(super) fn preferences(&self, demo: &Demo) -> Widget {
        let text = self.theme.color(Color::Text);
        let theme = self
            .button("palette", demo.theme_name(), Action::CycleTheme)
            .draw(|p| {
                p.image(
                    Rect::new(16, 14, 18, 18),
                    forma::model::ImageSpec::new(forma::model::SpriteRef::new("drop", 18, 18))
                        .tint(self.theme.color(Color::Accent)),
                );
                p.image(
                    Rect::new(238, 14, 18, 18),
                    forma::model::ImageSpec::new(forma::model::SpriteRef::new("next", 18, 18))
                        .tint(text),
                );
            });
        let panel = self
            .panel(stack(
                "settings-panel",
                [
                    at(
                        self.heading("settings-title", self.locale.text(msg::preferences()), 24),
                        26,
                        24,
                        220,
                        38,
                    ),
                    at(
                        self.copy(
                            "theme-title",
                            self.locale.text(msg::theme()),
                            self.theme.color(Color::Muted),
                            15,
                            580,
                        ),
                        26,
                        88,
                        266,
                        24,
                    ),
                    at(theme, 26, 122, 272, 46),
                    at(
                        self.switch(
                            "contrast",
                            self.locale.text(msg::high_contrast()),
                            Action::Contrast,
                            demo.high_contrast,
                        ),
                        26,
                        188,
                        272,
                        46,
                    ),
                    at(self.motion_switch(demo), 26, 244, 272, 46),
                    at(
                        self.primary("done", self.locale.text(msg::done()), Action::Cancel),
                        26,
                        322,
                        272,
                        48,
                    ),
                ],
            ))
            .background(art::SHEET.background(self.theme.color(Color::SurfaceRaised)))
            .enter(Animation::slide_from_x(28).duration_ms(240));
        self.modal_panel(
            "settings-shade",
            at(panel.scoped("preferences"), 596, 72, 324, 396),
        )
    }
}

pub(super) fn rise(view: Widget, offset: i32) -> Widget {
    view.enter(Animation::slide_from_y(offset).duration_ms(260))
}
