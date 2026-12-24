use super::*;

impl Ui {
    pub(super) fn shortcuts(&self, demo: &Demo) -> Widget {
        let movement = match demo.page() {
            DemoPage::Snake => self.locale.text(msg::steer()),
            DemoPage::Map => self.locale.text(msg::pan()),
            DemoPage::Skills | DemoPage::Chart => self.locale.text(msg::browse()),
            _ => self.locale.text(msg::label_move()),
        };
        let items = [
            (14, 50, "WASD", movement),
            (128, 50, "Space", self.locale.text(msg::select())),
            (242, 44, "Shift", self.locale.text(msg::exit())),
        ];
        let ink = self.theme.color(Color::Text);
        self.glass("keys", Color::Surface).draw(|p| {
            for (x, width, key, label) in items {
                p.paint(
                    Rect::new(x, 10, width, 24),
                    art::KEYCAP.tint(self.theme.color(Color::Control)),
                );
                p.text(Rect::new(x, 13, width, 18), key, ink, typeface(13, 650));
                p.text(
                    Rect::new(x + width + 7, 13, 54, 18),
                    label,
                    ink,
                    Typography {
                        align: TextAlign::Start,
                        ..typeface(13, 550)
                    },
                );
            }
        })
    }

    pub(super) fn command(&self, key: &str, icon: &str, title: &str, action: Action) -> Widget {
        self.surface(key, Control::default(), false, action)
            .named(title)
            .draw(|p| {
                p.image(
                    Rect::new(13, 12, 18, 18),
                    forma::model::ImageSpec::new(forma::model::SpriteRef::new(icon, 18, 18))
                        .tint(self.theme.color(Color::Text)),
                );
                p.text(
                    Rect::new(32, 11, 64, 22),
                    title,
                    self.theme.color(Color::Text),
                    typeface(15, 600),
                );
            })
    }

    pub(super) fn toolbar(&self, demo: &Demo, width: u16) -> Widget {
        let page = demo.page().metadata();
        let back = if demo.navigation.can_back() {
            self.locale.text(msg::back())
        } else {
            self.locale.text(msg::home())
        };
        let message = if demo.status().is_empty() || demo.page() == DemoPage::Buttons {
            self.locale.text(page.detail)
        } else {
            demo.status()
        };
        let tint = if message == self.locale.text(page.detail) {
            self.theme.color(Color::Muted)
        } else {
            self.theme.color(Color::Accent)
        };
        self.glass("toolbar", Color::Surface)
            .child(at(
                self.command("back", "back", back, Action::Back),
                16,
                17,
                104,
                42,
            ))
            .child(at(
                self.heading("title", self.locale.text(page.title), 24),
                146,
                10,
                width - 288,
                32,
            ))
            .child(at(
                self.copy("detail", message, tint, 14, 470),
                146,
                42,
                width - 288,
                23,
            ))
            .child(at(
                self.command(
                    "reset",
                    "refresh",
                    self.locale.text(msg::reset()),
                    Action::Reset,
                ),
                width as i16 - 120,
                17,
                104,
                42,
            ))
    }

    pub(super) fn segments(&self, slot: u8, field: &Parameter, width: u16) -> Widget {
        let count = field.choices.len();
        let current = field.selected;
        let key = format!("options-{slot}");
        if count <= 4 {
            let edge = |i: usize| (width - 8) * i as u16 / count as u16;
            let items = field.choices.iter().enumerate().map(|(i, &label)| {
                let text = forma::widgets::text(label)
                    .typography(typeface(if count < 3 { 14 } else { 13 }, 580))
                    .width(edge(i + 1) - edge(i));
                (i as u8, text)
            });
            let strip = self
                .components
                .segmented_control(items, current, move |index| Action::Set(slot, index))
                .key(key)
                .size(width, 44)
                .customize::<forma::theme::SegmentedControlStyle>(|style| {
                    style.inset = Some(4);
                    style.radius = Some(12);
                    style.gap = Some(0);
                    style.item.padding = Some(Insets::ZERO);
                    style.item.radius = Some(8);
                });
            // The drawing surface stores messages. A choice depends only on its key.
            return self.component(strip).map_actions(|binding| {
                match binding.dispatch(&forma::model::Input::Confirm) {
                    forma::model::Response::Message(action) => action,
                    _ => unreachable!("a segmented choice always emits its keyed message"),
                }
            });
        }

        let mut controls = Vec::with_capacity(3);
        let last = usize::from(current) + 1 < count;
        for (name, sign, index, active, x) in [
            ("minus", "−", current.saturating_sub(1), current > 0, 4),
            ("plus", "+", current + 1, last, width as i16 - 44),
        ] {
            let mut item = self.button_node(
                format!("{name}-{slot}"),
                forma::widgets::text(sign).typography(typeface(20, 560)),
                enabled(active),
                false,
                Action::Set(slot, index),
            );
            item.style.appearance.background =
                Some(Background::solid(self.theme.color(Color::Surface)));
            controls.push(at(item, x, 4, 40, 36));
        }
        controls.push(at(
            self.accent(format!("value-{slot}"), field.value()),
            44,
            0,
            width - 88,
            44,
        ));
        stack(key, controls)
            .bg_rgb(self.theme.color(Color::Control))
            .rounded(12)
    }

    fn parameters(&self, demo: &Demo, width: u16, height: u16) -> Widget {
        let fields = demo.parameters();
        let mut panel = self.glass("parameters", Color::Surface);
        let compact = height < 300;
        let (padding, stride) = if compact { (14, 78) } else { (22, 88) };
        let inner = width - 2 * padding;
        let with_heading = !compact || fields.len() < 3;
        if with_heading {
            panel = panel
                .child(placed(
                    self.icon("sliders", "controls", self.theme.color(Color::Accent)),
                    padding as i16,
                    24,
                ))
                .child(at(
                    self.heading("settings", self.locale.text(msg::controls()), 18),
                    padding as i16 + 30,
                    18,
                    inner - 30,
                    30,
                ));
        }
        let start = if with_heading { 58 } else { 10 };
        let step = if fields.len() == 2 && !compact {
            104
        } else {
            stride
        };
        for (slot, field) in fields.iter().enumerate() {
            let y = start + slot as i16 * step;
            let label = self.copy(
                format!("field-{slot}"),
                field.label,
                self.theme.color(Color::Muted),
                14,
                550,
            );
            panel = panel
                .child(at(label, padding as i16, y, inner, 22))
                .child(at(
                    self.segments(slot as u8, field, inner),
                    padding as i16,
                    y + 26,
                    inner,
                    44,
                ));
        }
        if fields.len() == 1 {
            let help = match demo.page() {
                DemoPage::Modal => self.locale.text(msg::open_the_prompt_to_see_how_it()),
                DemoPage::Themes => self
                    .locale
                    .text(msg::the_colors_you_select_here_follow_you()),
                DemoPage::Vectors => match fields[0].selected {
                    1 => self
                        .locale
                        .text(msg::check_the_edges_then_compare_the_four()),
                    2 => self
                        .locale
                        .text(msg::check_both_gradients_for_color_bands_and()),
                    _ => self
                        .locale
                        .text(msg::click_the_diamond_to_test_its_outline()),
                },
                _ => "",
            };
            panel = panel.child(at(
                self.copy("help", help, self.theme.color(Color::Muted), 15, 470),
                padding as i16,
                158,
                inner,
                84,
            ));
        }
        panel
    }

    pub(super) fn workbench(&self, demo: &Demo) -> Result<Widget, EngineError> {
        if let PageState::Market { item, locale } = demo.page_state {
            return self.market(demo, item, locale);
        }
        let stage = self.glass("preview", Color::Surface).child(at(
            self.experiment(demo)?,
            48,
            64,
            472,
            224,
        ));
        Ok(self.workspace(
            demo,
            stage,
            self.parameters(demo, SIDEBAR_WIDTH, BODY_HEIGHT),
        ))
    }

    pub(super) fn workspace(&self, demo: &Demo, stage: Widget, panel: Widget) -> Widget {
        stack(
            "workbench",
            [
                at(self.toolbar(demo, 896), MARGIN, 26, 896, 76),
                at(stage, MARGIN, BODY_TOP, STAGE_WIDTH, BODY_HEIGHT),
                at(panel, SIDEBAR_LEFT, BODY_TOP, SIDEBAR_WIDTH, BODY_HEIGHT),
            ],
        )
    }

    pub(super) fn dialog(&self, demo: &Demo, stage: Widget) -> Widget {
        let board = self
            .glass("preview", Color::Surface)
            .child(at(stage, 8, 18, 472, 224));
        let mut dialog = stack(
            "dialog",
            [
                at(self.toolbar(demo, 784), 8, 6, 784, 76),
                at(board, 8, 92, 488, 260),
            ],
        );
        if demo.page() != DemoPage::Tempo {
            dialog = dialog.child(at(self.parameters(demo, 284, 260), 508, 92, 284, 260));
        }
        dialog
    }
}
