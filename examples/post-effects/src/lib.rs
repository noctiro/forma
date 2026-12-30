//! Independent effects, composed in screen order.
use forma::{prelude::*, preview::Workbench};

mod resources;
#[cfg(not(target_arch = "wasm32"))]
pub use resources::project;
use resources::{FOCUS, FROST, TRAIL};

const PANEL: Rect = Rect::new(36, 68, 310, 404);

#[derive(Clone, Copy, Observable)]
struct State {
    frost: bool,
    focus: bool,
    trail: bool,
    reverse: bool,
}

#[derive(Clone, Copy)]
enum Msg {
    Frost(bool),
    Focus(bool),
    Trail(bool),
    Reverse,
}

fn update(s: &mut Transaction<'_, State>, msg: Msg, _: UpdateContext) {
    match msg {
        Msg::Frost(on) => {
            s.set_frost(on);
        }
        Msg::Focus(on) => {
            s.set_focus(on);
        }
        Msg::Trail(on) => {
            s.set_trail(on);
        }
        Msg::Reverse => {
            s.set_reverse(!*s.reverse());
        }
    }
}

fn view(ui: Ui<impl Design>, s: Read<'_, State>) -> View<'_, Msg> {
    let label = |title: &'static str| text(title).foreground(0x9de8d4);
    let panel = column([
        label("COMPOSITION"),
        text("Scene effects").title(),
        text("Try the Depth test backdrop.").foreground(Color::Muted),
        ui.switch("Frosted panel", *s.frost(), Msg::Frost)
            .height(36),
        ui.switch("Depth of field", *s.focus(), Msg::Focus)
            .height(36),
        ui.switch("Motion trails", *s.trail(), Msg::Trail)
            .height(36),
        label(if *s.reverse() {
            "Trails   /   Focus   /   Frost"
        } else {
            "Frost   /   Focus   /   Trails"
        }),
        ui.button("Reverse order", Msg::Reverse).height(40),
    ])
    .gap(14)
    .padding(24)
    .justify(Align::Center)
    .size(PANEL.width as u16, PANEL.height as u16)
    .at(PANEL.left as i16, PANEL.top as i16)
    .background(Rgba::rgba(0x111922, 202))
    .radius(26);
    stack([panel]).size(960, 540)
}

/// Build a scene with editable effect order and no embedded background.
///
/// # Errors
/// Returns an error for an invalid program declaration.
pub fn workbench() -> Result<Workbench, EngineError> {
    let initial = State {
        frost: true,
        focus: true,
        trail: false,
        reverse: false,
    };
    let app = Program::new(move || initial, update)
        .design(design::standard(Theme::dark()), |app, ui| {
            app.screen(
                ScreenSpec::<State>::new("studio")
                    .post_effect_if(FROST, |s, _| *s.frost())
                    .post_effect_if(FOCUS, |s, _| *s.focus())
                    .post_effect_if(TRAIL, |s, ctx| {
                        *s.trail() && !ctx.accessibility.reduced_motion
                    })
                    .order_post_effects(|s, _, items| {
                        if *s.reverse() {
                            items.reverse()
                        }
                    }),
                move |s| view(ui, s),
            )
        })
        .sample(State {
            reverse: true,
            trail: true,
            ..initial
        });
    Workbench::program("Post effects", app)
}

#[cfg(target_arch = "wasm32")]
forma::preview::export_wasm!(Workbench, workbench);
