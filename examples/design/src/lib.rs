//! An interactive component gallery shared by four design systems.
mod daylight;
mod gallery;
mod glass;
mod model;

use forma::{
    design::{liquid_glass, material},
    prelude::*,
};
use model::{Msg, Players};

#[cfg(all(feature = "plugin", not(target_arch = "wasm32")))]
mod plugin;
#[cfg(all(feature = "plugin", not(target_arch = "wasm32")))]
pub use plugin::{DesignPlugin, GLOBAL_RUNTIME};
#[cfg(all(feature = "plugin", not(target_arch = "wasm32")))]
const COMMAND: &str = "design";

struct Gallery;

impl Views<Players, Msg> for Gallery {
    fn register<D: Design>(&self, app: Program<Players, Msg>, ui: Ui<D>) -> Program<Players, Msg> {
        let screen = ScreenSpec::new("gallery").post_effect_if(glass::BACKDROP, |_, ctx| {
            ctx.preferences.preset.as_ref() == Some(&model::GLASS.into())
                && !ctx.accessibility.high_contrast
        });
        app.screen_for_viewer(screen, move |players, viewer| {
            gallery::view(ui, players.get(&viewer.player).copied().unwrap_or_default())
        })
    }
}

fn program() -> Result<Program<Players, Msg>, EngineError> {
    Ok(model::app()
        .views(Gallery, design::standard(Theme::dark()))
        .preset("day", daylight::system())
        .preset("material", material::light())
        .preset("material-dark", material::dark())
        .preset(
            model::GLASS,
            liquid_glass::system()?.theme_with(|t| t.with_style(glass::Translucent(true))),
        )
        .preset("opaque", liquid_glass::solid()?)
        .build()?
        .theme_for_viewer(|players, viewer| {
            players
                .get(&viewer.player)
                .copied()
                .unwrap_or_default()
                .preferences()
        }))
}

#[cfg(any(feature = "build", target_arch = "wasm32"))]
use forma::preview::Workbench;

/// Build the two-player preview with a single shared asset catalog.
///
/// # Errors
/// Reports invalid view declarations or artwork.
#[cfg(any(feature = "build", target_arch = "wasm32"))]
pub fn workbench() -> Result<Workbench, EngineError> {
    let app = Workbench::program("Design", program()?)?.players(2);
    #[cfg(not(target_arch = "wasm32"))]
    let app = daylight::register(app.font(include_bytes!("../fonts/NotoSansSC.otf").to_vec()))?;
    Ok(app)
}

#[cfg(target_arch = "wasm32")]
forma::preview::export_wasm!(Workbench, workbench);

#[test]
fn switch_artwork_follows_the_effective_value_and_state_timing() {
    use forma::model::Response;
    for animated in [true, false] {
        let mut theme = liquid_glass::theme().unwrap();
        if !animated {
            theme = theme.with_motion_for(MotionRole::State, Motion::immediate());
        }
        let view = Ui::<design::LiquidGlass>::default()
            .switch("Audio", false, Msg::Reduced)
            .checked(true)
            .resolve(&theme)
            .unwrap();
        let root = view.tree();
        assert_eq!(root.role, Role::Switch);
        assert!(root.state.checked);
        let parts = &root.children[1].children;
        assert_eq!(
            parts[0].style.appearance.background,
            Some(Background::solid(0x30d158))
        );
        if animated {
            assert_eq!(
                parts[1].layer.as_ref().unwrap().transform,
                Affine2::translation(22, 0)
            );
        } else {
            assert_eq!(root.children[1].style.justify, Align::End);
        }
        for part in parts {
            assert_eq!(
                part.transition.as_ref().and_then(|spec| spec.default),
                theme.motion_for(MotionRole::State)
            );
        }
        let action = view.bindings().get(root.action.unwrap()).unwrap();
        assert!(matches!(
            action.dispatch(&Input::Confirm),
            Response::Message(Msg::Reduced(false))
        ));
    }
}

#[test]
fn glass_effect_only_runs_for_the_active_players_translucent_gallery() {
    use model::System;
    let app = program().unwrap();
    let screen = app.surface("gallery").unwrap();
    let viewer = Viewer {
        player: PlayerId(1),
        connection: ConnectionId(1),
    };
    for (system, host_contrast, opaque, contrast, active) in [
        (System::Material, false, false, false, false),
        (System::Glass, true, false, false, false),
        (System::Glass, false, true, false, false),
        (System::Glass, false, false, true, false),
        (System::Glass, false, false, false, true),
    ] {
        let state = model::State {
            system,
            opaque,
            contrast,
            ..Default::default()
        };
        let players = Players::from([(viewer.player, state)]);
        for player in [PlayerId(1), PlayerId(2)] {
            let viewer = Viewer { player, ..viewer };
            let preferences = app.viewer_preferences(&players, viewer);
            let theme = app.surface_theme(
                screen,
                &preferences,
                Accessibility {
                    high_contrast: host_contrast,
                    ..Default::default()
                },
            );
            let effects = screen.post_effects(
                &players,
                ScreenContext {
                    viewer,
                    preferences: &preferences,
                    accessibility: theme.accessibility(),
                },
            );
            assert_eq!(
                effects.as_slice().first().map(PostEffectId::as_str),
                (active && player == PlayerId(1)).then_some("design:glass")
            );
        }
    }
}
