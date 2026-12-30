//! A single setting shared by a switch and a reset button.
use forma::prelude::*;

/// Actions sent by the two controls.
#[derive(Clone, Copy)]
pub enum Msg {
    /// Set the switch to the requested value.
    SetMuted(bool),
    /// Restore the initial setting.
    Reset,
}

fn update(muted: &mut Transaction<'_, bool>, msg: Msg, _: UpdateContext) {
    muted.set(match msg {
        Msg::SetMuted(value) => value,
        Msg::Reset => false,
    });
}

fn view(ui: Ui<impl Design>, muted: Read<'_, bool>) -> View<'_, Msg> {
    let controls = column([
        text("Audio").title(),
        ui.switch("Mute music", *muted, Msg::SetMuted).height(32),
        ui.button("Reset", Msg::Reset).height(38).enabled(*muted),
    ])
    .gap(16);

    stack([ui.card(controls).padding(20).width(320)])
        .align(Align::Center)
        .justify(Align::Center)
}

/// Start with music unmuted and show one settings panel.
pub fn program() -> Program<bool, Msg> {
    Program::new(|| false, update).design(design::standard(Theme::dark()), |app, ui| {
        app.screen("audio", move |muted| view(ui, muted))
    })
}
