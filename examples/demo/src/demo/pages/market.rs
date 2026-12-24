use super::*;
use forma::model::{Axis, Capabilities, NodeId, PlayerProfile, ScrollAxis, View, Viewports};
use forma::model::{NativeAsset, SoundCue};
use forma::theme::{ItemSlotStyle, PaintPatch, PartStyle, ScrollBarStyle};
use forma::widgets::{avatar, column, grid, item_slot, row, text};

/// Market controls emit fixed messages. Embed them in the demo drawing surface.
fn controls(view: View<'_, Action>, theme: &Theme) -> Result<Widget, EngineError> {
    view.compose_for(theme, &Viewports::new(), Capabilities::SCREEN)?
        .try_map_actions(|binding| {
            binding
                .fixed()
                .copied()
                .ok_or(EngineError::InvalidState("market requires fixed messages"))
        })
}

const ITEMS: [(&str, forma::i18n::Key, u16); 4] = [
    ("minecraft:item/diamond", msg::diamond(), 6),
    ("minecraft:item/emerald", msg::emerald(), 12),
    ("minecraft:item/apple", msg::apple(), 18),
    ("minecraft:item/compass_16", msg::compass(), 1),
];

impl Ui {
    pub(super) fn market(
        &self,
        demo: &Demo,
        selected: u8,
        locale: u8,
    ) -> Result<Widget, EngineError> {
        let theme = self
            .theme
            .clone()
            .with_typography(Typography::default())
            .with_decoration(forma::theme::Decoration {
                corners: Corners::ZERO,
                ..self.theme.decoration
            });
        let english = msg::CATALOG.default_locale();
        let chinese = msg::CATALOG.resolve("zh-CN");
        let item_locale = if locale == 0 { chinese } else { english };
        let (_, key, count) = ITEMS[usize::from(selected)];
        let detail = format!("{}   ×{count}", item_locale.text(key));
        let items = ITEMS
            .into_iter()
            .enumerate()
            .map(|(index, (resource, label, count))| {
                let key = format!("inventory-{index}");
                let tip = self.components.tooltip(
                    column([text(chinese.text(label)).title(), text(english.text(label))]).gap(2),
                );
                let active = usize::from(selected) == index;
                item_slot(NativeAsset::item(resource), count)
                    .role(Role::Radio)
                    .label(format!("{} ×{count}", item_locale.text(label)))
                    .checked(active)
                    .key(key)
                    .size(56, 56)
                    .customize::<ItemSlotStyle>(move |style| {
                        if !active {
                            style.body = PartStyle::default()
                                .base(PaintPatch::default().border(0, Rgba::TRANSPARENT));
                        }
                    })
                    .selected(active)
                    .on_press(Action::Set(0, index as u8))
                    .on_secondary(Action::Set(1, 1 - locale))
                    .tooltip(tip)
                    .sound(SoundCue::UI_BUTTON_CLICK)
            });
        let stock = ITEMS
            .into_iter()
            .enumerate()
            .map(|(index, (_, key, count))| {
                let active = usize::from(selected) == index;
                let ink = self
                    .theme
                    .color(if active { Color::OnAccent } else { Color::Text });
                let name = item_locale.text(key);
                let key = format!("stock-{index}");
                let entry = self
                    .surface(
                        &key,
                        radio_state(active),
                        false,
                        Action::Set(0, index as u8),
                    )
                    .role(Role::Radio)
                    .named(name)
                    .draw(|p| {
                        let symbol = ["gem", "star", "drop", "compass"][index];
                        p.image(
                            Rect::new(20, 20, 18, 18),
                            forma::model::ImageSpec::new(forma::model::SpriteRef::new(
                                symbol, 18, 18,
                            ))
                            .tint(ink),
                        );
                        let mut font = typeface(17, 600);
                        font.align = TextAlign::Start;
                        p.text(Rect::new(56, 14, 268, 30), name, ink, font);
                        p.text(
                            Rect::new(364, 14, 76, 30),
                            format!("×{count}"),
                            ink,
                            typeface(16, 600),
                        );
                    })
                    .size(460, 58);
                View::from_node(entry)
            });
        let stock = controls(
            row([
                column(stock)
                    .key("items")
                    .role(Role::RadioGroup)
                    .size(460, 196)
                    .gap(10)
                    .scrollable(ScrollAxis::Vertical),
                self.components
                    .scroll_indicator(&NodeId::new("stock").child("items"), Axis::Vertical)
                    .customize::<ScrollBarStyle>(|s| {
                        s.track = PartStyle::default()
                            .base(PaintPatch::default().background(Color::Control));
                        s.thumb = PartStyle::default()
                            .base(PaintPatch::default().background(Color::Accent));
                    })
                    .height(196),
            ])
            .gap(12)
            .key("stock"),
            &theme,
        )?;
        let list = self
            .glass("market", Color::Surface)
            .child(at(
                self.heading("stock-title", self.locale.text(msg::sunlit_harbor()), 22),
                40,
                30,
                340,
                32,
            ))
            .child(at(stock, 40, 84, 488, 196))
            .child(at(
                self.copy(
                    "shop-hint",
                    self.locale.text(msg::shop_hint()),
                    self.theme.color(Color::Muted),
                    15,
                    520,
                ),
                40,
                295,
                488,
                34,
            ));
        let inventory = controls(
            grid([Size::Fr(1); 4], items)
                .gap(8)
                .key("inventory")
                .role(Role::RadioGroup),
            &theme,
        )?;
        let merchant = controls(
            avatar(&PlayerProfile {
                name: Some(demo.player.clone()),
                uuid: None,
            })
            .key("merchant")
            .size(28, 28),
            &theme,
        )?;
        let panel = self
            .glass("bag", Color::Surface)
            .child(at(
                self.heading("inventory-title", self.locale.text(msg::inventory()), 22),
                32,
                30,
                248,
                32,
            ))
            .child(at(inventory, 32, 84, 248, 56))
            .child(at(merchant, 246, 32, 28, 28))
            .child(at(
                self.copy(
                    "item-summary",
                    &detail,
                    self.theme.color(Color::Accent),
                    20,
                    650,
                ),
                32,
                178,
                248,
                32,
            ))
            .child(at(
                self.button(
                    "locale",
                    if locale == 0 { "English" } else { "中文" },
                    Action::Set(1, 1 - locale),
                ),
                32,
                258,
                248,
                42,
            ));
        Ok(self.workspace(demo, list, panel))
    }
}
