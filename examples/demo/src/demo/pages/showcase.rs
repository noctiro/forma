use super::*;

impl Ui {
    fn sample_card(&self, key: &str, title: &str, page: Option<DemoPage>) -> Widget {
        let mut header = stack(format!("{key}-header"), []).child(at(
            self.heading(format!("{key}-title"), title, 19),
            0,
            0,
            202,
            36,
        ));
        if let Some(page) = page {
            header = header
                .role(Role::Button)
                .named(self.locale.plain(msg::explore_page(title)))
                .on_click(Action::Open(page))
                .draw(|p| {
                    p.rounded(
                        Rect::new(240, 2, 32, 32),
                        16,
                        self.theme.color(Color::Control),
                    );
                    p.image(
                        Rect::new(247, 9, 18, 18),
                        forma::model::ImageSpec::new(forma::model::SpriteRef::new("arrow", 18, 18))
                            .tint(self.theme.color(Color::Accent)),
                    );
                });
        }
        self.glass(key, Color::Surface)
            .child(at(header, 20, 9, 272, 36))
    }

    pub(super) fn switch(&self, key: &str, label: &str, action: Action, on: bool) -> Widget {
        self.switch_control(key, label, action, on, true)
    }
    fn switch_control(
        &self,
        key: &str,
        label: &str,
        action: Action,
        on: bool,
        enabled: bool,
    ) -> Widget {
        self.component(
            self.components
                .switch(label.to_owned(), on, move |_| action)
                .key(key)
                .enabled(enabled)
                .customize::<forma::theme::SwitchStyle>(|s| s.track_size = Some([44, 24])),
        )
        .map_actions(|_| action)
    }

    pub(super) fn motion_switch(&self, demo: &Demo) -> Widget {
        let label = if demo.host_reduced_motion {
            msg::motion_locked()
        } else {
            msg::reduce_motion()
        };
        self.switch_control(
            "motion",
            self.locale.text(label),
            Action::Motion,
            demo.reduced_motion(),
            !demo.host_reduced_motion,
        )
    }

    pub(super) fn showcase(&self, demo: &Demo) -> Widget {
        let fields = demo.parameters();
        let bits = demo.selection;
        let buttons = self
            .sample_card(
                "buttons",
                self.locale.text(msg::buttons()),
                Some(DemoPage::Buttons),
            )
            .child(at(
                self.primary("apply", self.locale.text(msg::apply()), Action::Press),
                20,
                52,
                130,
                42,
            ))
            .child(at(
                self.button("clear", self.locale.text(msg::reset()), Action::Reset)
                    .named(self.locale.text(msg::reset_examples())),
                162,
                52,
                130,
                42,
            ))
            .child(at(
                self.control(
                    "disabled",
                    self.locale.text(msg::disabled()),
                    Action::Press,
                    enabled(false),
                ),
                20,
                100,
                130,
                40,
            ))
            .child(at(
                self.control(
                    "loading",
                    self.locale.text(msg::loading_alt()),
                    Action::Press,
                    Control {
                        availability: Availability::Loading,
                        ..Default::default()
                    },
                ),
                162,
                100,
                130,
                40,
            ))
            .child(at(
                self.copy(
                    "feedback",
                    if demo.status().is_empty() {
                        self.locale.text(msg::try_apply_or_reset())
                    } else {
                        demo.status()
                    },
                    if demo.status().is_empty() {
                        self.theme.color(Color::Muted)
                    } else {
                        self.theme.color(Color::Accent)
                    },
                    14,
                    500,
                ),
                20,
                146,
                270,
                26,
            ));

        let chips = [
            self.locale.text(msg::lake()),
            self.locale.text(msg::ridge()),
            self.locale.text(msg::pines()),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, label)| {
            let checked = bits & (1 << i) != 0;
            self.button_node(
                format!("chip-{i}"),
                forma::widgets::text(label).typography(typeface(14, 580)),
                Control {
                    checked,
                    ..Default::default()
                },
                false,
                Action::Toggle(i as u8),
            )
            .role(Role::Toggle)
        });
        let choices = self
            .sample_card(
                "selection",
                self.locale.text(msg::selection()),
                Some(DemoPage::Selection),
            )
            .child(at(self.segments(0, &fields[0], 272), 20, 52, 272, 44))
            .child(at(
                self.copy(
                    "multi",
                    self.locale.text(msg::multiple_choice()),
                    self.theme.color(Color::Muted),
                    13,
                    550,
                ),
                20,
                105,
                272,
                20,
            ))
            .child(at(grid("chips", 3, 8, 38, chips), 20, 132, 272, 38));

        let switches = self
            .sample_card("preferences", self.locale.text(msg::preferences()), None)
            .child(at(
                self.switch(
                    "contrast",
                    self.locale.text(msg::high_contrast()),
                    Action::Contrast,
                    demo.high_contrast,
                ),
                20,
                52,
                272,
                40,
            ))
            .child(at(self.motion_switch(demo), 20, 88, 272, 40))
            .child(at(
                self.button(
                    "guild-form",
                    self.locale.text(msg::guild_form_alt()),
                    Action::Open(DemoPage::GuildForm),
                )
                .draw(|p| {
                    p.image(
                        Rect::new(14, 13, 18, 18),
                        forma::model::ImageSpec::new(forma::model::SpriteRef::new("pen", 18, 18))
                            .tint(self.theme.color(Color::Accent)),
                    );
                    p.image(
                        Rect::new(240, 13, 18, 18),
                        forma::model::ImageSpec::new(forma::model::SpriteRef::new("next", 18, 18))
                            .tint(self.theme.color(Color::Text)),
                    );
                }),
                20,
                130,
                272,
                44,
            ));

        let mut progress = self
            .sample_card(
                "progress",
                self.locale.text(msg::progress()),
                Some(DemoPage::Progress),
            )
            .child(at(self.segments(1, &fields[1], 272), 20, 51, 272, 44))
            .child(at(
                self.control(
                    "popover",
                    self.locale.text(msg::popover()),
                    Action::TogglePopover,
                    Control {
                        expanded: demo.overlay == Overlay::Popover,
                        ..Default::default()
                    },
                ),
                20,
                130,
                130,
                44,
            ))
            .child(at(
                self.button("modal", self.locale.text(msg::modal()), Action::ShowModal),
                162,
                130,
                130,
                44,
            ));
        if demo.overlay == Overlay::Popover {
            let presets = [0, 5, 10].into_iter().map(|value| {
                self.radio_option(
                    format!("preset-{value}"),
                    format!("{}%", value * 10),
                    Action::Set(1, value),
                    value == fields[1].selected,
                )
            });
            let mut popup = size(grid("presets", 3, 4, 36, presets), 272, 36);
            popup.style.position = Position::Anchor {
                target: "popover".into(),
                side: forma::model::Side::Top,
                gap: 6,
                boundary: forma::model::Boundary::Parent,
            };
            progress = progress.child(popup);
        } else {
            progress = progress.child(at(
                self.progress("meter", u16::from(fields[1].selected), 10, 272),
                20,
                108,
                272,
                6,
            ));
        }
        stack(
            "showcase",
            [
                at(buttons, 0, 0, 312, 191),
                at(choices, 328, 0, 312, 191),
                at(switches, 0, 207, 312, 191),
                at(progress, 328, 207, 312, 191),
            ],
        )
    }
}
