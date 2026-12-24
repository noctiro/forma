//! The same controls edit a private demo score or the shared world board.
//! Passive HUDs have their own mounts and never belong to this canvas.
use super::{Action, Change, Score, TEAMS, font, points};
use crate::art;
use crate::msg;
use forma::design::{Design, Standard, Ui};
use forma::model::{
    Align, Capabilities, Color, EngineError, Insets, Layout, Node, Rect, SoundCue, TextAlign,
    TextSpan, Theme, Typography, View, Viewports,
};
use forma::theme::ButtonStyle;

#[derive(Clone, Copy)]
pub(crate) enum Scope {
    Personal,
    Shared,
}

#[cfg(any(feature = "build", feature = "plugin"))]
pub(super) fn shared_theme() -> Theme {
    crate::demo::palette::theme(0, Default::default()).with_motion_for(
        forma::model::MotionRole::Interaction,
        forma::model::Motion::ease_out_ms(100),
    )
}

fn control(
    ui: Ui<impl Design>,
    key: &str,
    caption: &'static str,
    action: Action,
    size: u16,
) -> View<'static, Action> {
    ui.button(caption, action)
        .key(key)
        .typography(font(size))
        .customize::<ButtonStyle>(|style| {
            style.radius = Some(12);
            style.padding = Some(Insets::ZERO);
        })
        .sound(SoundCue::UI_BUTTON_CLICK)
}

fn edit(
    ui: Ui<impl Design>,
    score: Score,
    key: &str,
    caption: &'static str,
    change: Change,
) -> View<'static, Action> {
    let mut next = score;
    next.apply(change);
    let size = if change == Change::Reset { 16 } else { 24 };
    control(ui, key, caption, Action::Update(change), size).enabled(next != score)
}

pub(super) fn view(ui: Ui<impl Design>, score: Score, scope: Scope) -> View<'static, Action> {
    View::compose(move |ctx| {
        let surface = ctx.theme.color(Color::Surface);
        let text = ctx.theme.color(Color::Text);
        let muted = ctx.theme.color(Color::Muted);
        let panel = |key: &str| {
            Node::stack(key)
                .background(art::GLASS.background(surface))
                .paint(art::CARD_EDGE.tint(text))
        };
        let scope = match scope {
            Scope::Personal => ctx.i18n.text(msg::personal_score()),
            Scope::Shared => ctx.i18n.text(msg::shared_score()),
        };
        let heading = panel("match-heading")
            .size(532, 72)
            .child(art::thumbnail("trophy", 0, 2, 62).at(12, 5))
            .draw(|p| {
                p.text(
                    Rect::new(86, 20, 236, 32),
                    ctx.i18n.text(msg::match_control()),
                    text,
                    Typography {
                        align: TextAlign::Start,
                        ..font(24)
                    },
                );
            })
            .child(
                Node::text("score-scope", TextSpan::new(scope).color(muted))
                    .typography(font(14))
                    .justify(Align::Center)
                    .background(art::FROST.background(ctx.theme.color(Color::Control)))
                    .size(144, 34)
                    .at(366, 19),
            );
        let mut cards = Node::stack("match").size(532, 288).child(heading.at(0, 0));
        for (i, (key, symbol, color, minus, plus)) in [
            (
                "north",
                "mountain",
                Color::Accent,
                Change::RemoveNorth,
                Change::North,
            ),
            (
                "south",
                "waves",
                Color::Warning,
                Change::RemoveSouth,
                Change::South,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let name = ctx.i18n.text(TEAMS[i]);
            let team = panel(key)
                .size(260, 144)
                .draw(|p| {
                    p.image(
                        Rect::new(85, 23, 18, 18),
                        forma::model::ImageSpec::new(forma::model::SpriteRef::new(symbol, 18, 18))
                            .tint(ctx.theme.color(color)),
                    );
                    p.text(
                        Rect::new(113, 19, 96, 26),
                        name,
                        text,
                        Typography {
                            align: TextAlign::Start,
                            ..font(18)
                        },
                    );
                    points(p, Rect::new(78, 54, 104, 66), score.0[i], 54, text);
                })
                .child(
                    ctx.child(
                        2 * i,
                        edit(ui, score, &format!("{key}-minus"), "−", minus)
                            .label(format!("{name} −1"))
                            .size(48, 48)
                            .at(22, 64),
                    )?,
                )
                .child(
                    ctx.child(
                        2 * i + 1,
                        edit(ui, score, &format!("{key}-plus"), "+", plus)
                            .label(format!("{name} +1"))
                            .size(48, 48)
                            .at(190, 64),
                    )?,
                );
            cards = cards.child(team.at(i as i16 * 272, 84));
        }
        let reset = edit(
            ui,
            score,
            "reset",
            ctx.i18n.text(msg::reset_score()),
            Change::Reset,
        )
        .size(260, 48)
        .at(0, 240);
        let done = control(ui, "done", ctx.i18n.text(msg::done()), Action::Close, 16)
            .primary()
            .size(260, 48)
            .at(272, 240);
        Ok(ctx.node().layout(Layout::Stack).child(
            cards
                .child(ctx.child(4, reset)?)
                .child(ctx.child(5, done)?)
                .at(214, 126),
        ))
    })
    .key("arena")
}

/// Compose the same fixed actions for the pack and the personal demo canvas.
pub(crate) fn detail(
    score: Score,
    scope: Scope,
    theme: &Theme,
    locale: forma::i18n::Localizer,
) -> Result<Node<Action>, EngineError> {
    view(Ui::<Standard>::default(), score, scope)
        .localized(locale)
        .compose_for(theme, &Viewports::new(), Capabilities::SCREEN)?
        .try_map_actions(|binding| {
            binding
                .fixed()
                .copied()
                .ok_or(EngineError::Unavailable("expected a fixed match action"))
        })
}
