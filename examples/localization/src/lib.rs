//! One shared party with independently localized clients.
use forma::{model::EngineError, prelude::*, preview::Workbench};

catalog! {
    pub mod strings {
        strict;
        default "en-US" => "locales/en-US.ftl",
        "ar-EG" => "locales/ar-EG.ftl",
    }
}

#[derive(Clone, Copy)]
enum Action {
    Add,
    Remove,
    Language(Option<&'static str>),
    Public(bool),
    Save,
}

#[derive(Clone, Observable)]
struct Party {
    count: u32,
    public: bool,
    name: String,
}

fn update(party: &mut Transaction<'_, Party>, action: Action, _: UpdateContext) -> Effects<Action> {
    match action {
        Action::Add => {
            party.set_count(party.count().saturating_add(1));
        }
        Action::Remove => {
            party.set_count(party.count().saturating_sub(1));
        }
        Action::Language(tag) => {
            return Command::SetLocale(tag.map_or(LocalePreference::Auto, |tag| {
                LocalePreference::Fixed(tag.into())
            }))
            .into();
        }
        Action::Public(public) => {
            party.set_public(public);
        }
        Action::Save => {}
    }
    Effects::none()
}

fn panel_view(ui: Ui<impl Design>, party: Read<'_, Party>) -> View<'_, Action> {
    let controls = column([
        text(strings::party()).title(),
        text(strings::welcome(party.name())),
        text(strings::members(*party.count())).height(32),
        row([
            ui.button(strings::remove(), Action::Remove)
                .width(158)
                .enabled(*party.count() > 0),
            ui.button(strings::add(), Action::Add).width(158).primary(),
        ])
        .gap(12),
        ui.switch(strings::public(), *party.public(), Action::Public)
            .height(36),
        row([
            ui.button(strings::english(), Action::Language(Some("en-US")))
                .width(100),
            ui.button(strings::arabic(), Action::Language(Some("ar-EG")))
                .width(100),
            ui.button(strings::follow(), Action::Language(None))
                .width(112),
        ])
        .gap(8),
    ])
    .gap(14);
    stack([ui.card(controls).padding(24).width(376)])
        .align(Align::Center)
        .justify(Align::Center)
}

/// Create the live preview and resource discovery scenarios.
///
/// # Errors
/// Reports invalid registrations.
pub fn workbench() -> Result<Workbench, EngineError> {
    let party = |count| Party {
        count,
        public: true,
        name: "Alex".into(),
    };
    let mut app = Program::new(move || party(3), update)
        .localization(&strings::CATALOG)
        .design(design::standard(Theme::dark()), |app, ui| {
            app.screen("party", move |s| panel_view(ui, s))
                .world("board", move |model| {
                    world::panel_with(
                        column([
                            text(strings::party()).title(),
                            text(strings::members(*model.count())).height(32),
                            ui.button(strings::add(), Action::Add).size(128, 36),
                        ])
                        .align(Align::Center)
                        .gap(8)
                        .padding(12),
                        world::PanelOptions::new().resolution([320, 144]),
                    )
                })
        })
        .native_form_localized(
            "settings",
            |party, locale| {
                forma::model::NativeForm::new(locale.text(strings::party()))
                    .toggle("public", locale.text(strings::public()), *party.public())
                    .submit_label(locale.text(strings::save()))
                    .cancel_label(locale.text(strings::cancel()))
            },
            |values| {
                values
                    .and_then(|v| v.bool("public").ok())
                    .map_or(Action::Save, Action::Public)
            },
        );
    // Flat displays encode the baseline in the glyph. Sample the digit metrics
    // and plural branches as well as the initial three-member layout.
    for count in (0..=11).chain([100, 1_000, u32::MAX]) {
        if count != 3 {
            app = app.sample(party(count));
        }
    }
    Ok(Workbench::program("Localization", app)?
        .font(include_bytes!("../fonts/Arabic.ttf").to_vec()))
}

#[cfg(target_arch = "wasm32")]
forma::preview::export_wasm!(Workbench, workbench);
