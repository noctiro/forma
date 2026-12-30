//! One score model shared by a screen, a HUD and two world surfaces.
use crate::art::{self, hud};
use forma::model::{
    Align, Background, Corners, Font, Node, Paint, Painter, Rect, Role, Shape, StaticLayerRef,
    Style, TextAlign, TextSpan, Typography,
};
use forma::render::{Anchor, HudPlacement};
use std::convert::Infallible;

use crate::msg;
use forma::i18n::Localizer;
mod controls;
pub(crate) use controls::{Scope, detail};

pub(crate) const SCORE: HudPlacement = HudPlacement {
    anchor: Anchor::TopRight,
    margin: 10,
    offset: [0, 0],
};
pub(crate) const BOARD: (u16, u16) = (480, 240);

/// Team scores shared by the match controls, board and HUD.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Score([u8; 2]);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Change {
    North,
    South,
    Reset,
    RemoveNorth,
    RemoveSouth,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Update(Change),
    Close,
}

impl Score {
    #[cfg(feature = "build")]
    pub(crate) const SAMPLE: Self = Self([99, 37]);

    pub(crate) fn points(self) -> [u8; 2] {
        self.0
    }

    pub(crate) fn apply(&mut self, change: Change) {
        let (index, delta) = match change {
            Change::North => (0, 1),
            Change::South => (1, 1),
            Change::RemoveNorth => (0, -1),
            Change::RemoveSouth => (1, -1),
            Change::Reset => {
                *self = Self::default();
                return;
            }
        };
        self.0[index] = self.0[index].saturating_add_signed(delta).min(99);
    }
}

#[cfg(all(feature = "plugin", not(target_arch = "wasm32")))]
#[derive(Clone, Copy)]
pub(crate) enum Message {
    Open,
    Control(Action),
}

pub(crate) fn panel(score: &Score, width: f64) -> forma::WorldView<'_, ()> {
    use forma::{prelude::View, world};
    world::panel_with(
        View::compose(move |ctx| ctx.child(0, View::from_node(board(score, ctx.i18n)))),
        world::PanelOptions::new()
            .width(width)
            .resolution([BOARD.0.into(), BOARD.1.into()]),
    )
}

pub(crate) fn showroom(score: &Score) -> forma::WorldView<'_, ()> {
    use forma::prelude::{Motion, world};
    world::group([
        panel(score, 1.8)
            .key("north")
            .position([-1.3, 0., 0.])
            .rotation([-12., 0., 0.]),
        panel(score, 1.8)
            .key("south")
            .position([1.3, 0., 0.])
            .rotation([12., 0., 0.]),
        world::block("minecraft:stone")
            .key("plinth")
            .scale(0.5)
            .position([0., -0.55, 0.]),
        world::item("minecraft:diamond")
            .identity("prize")
            .motion_hit(world::MotionHit::Follow)
            .scale(0.48)
            .animation(world::rotate_by([720., 0., 0.]).motion(Motion::ease_out_ms(8000)))
            .on_press(()),
    ])
}

/// The world panel, detail screen and overlay observe the same live score.
#[cfg(all(feature = "plugin", not(target_arch = "wasm32")))]
pub(crate) fn program() -> forma::runtime::Program<Score, Message> {
    use forma::prelude::{Command, Effects, Program, ProgramDesign, SurfaceSpec, Visual, design};
    Program::new(Score::default, |score, msg, _| match msg {
        Message::Open => Effects::from(Command::OpenPage("match".into())),
        Message::Control(Action::Close) => Command::ClosePage.into(),
        Message::Control(Action::Update(change)) => {
            let mut next = *score.read();
            next.apply(change);
            score.set(next);
            Effects::none()
        }
    })
    .localization(&msg::CATALOG)
    .world("board", |score| {
        panel(score.model(), 1.).map(|()| Message::Open)
    })
    .world("showroom", |score| {
        showroom(score.model()).map(|()| Message::Open)
    })
    .design(design::standard(controls::shared_theme()), |app, ui| {
        app.screen("match", move |score| {
            controls::view(ui, *score, Scope::Shared).map(Message::Control)
        })
    })
    .hud(SurfaceSpec::memoized("score"), SCORE, |score| {
        Visual::compose(move |ctx| {
            ctx.child(0, Visual::from_node(score_hud(score.model(), ctx.i18n)))
        })
    })
}

#[cfg(all(test, feature = "plugin", not(target_arch = "wasm32")))]
#[test]
fn two_viewers_removing_the_last_point_publish_only_one_change() {
    use forma::runtime::{
        ConnectionId, MountId, PlayerId, SessionId, UpdateContext, UpdateSource, Viewer,
    };
    let app = program();
    let mut score = app.store();
    let change = |action| Message::Control(Action::Update(action));
    let _ = score.update(&app, change(Change::North)).unwrap();
    let event = |id: u64| UpdateContext::Mounted {
        viewer: Viewer {
            player: PlayerId(id.into()),
            connection: ConnectionId(id),
        },
        surface: "match".into(),
        mount: MountId(id),
        session: SessionId(id),
        source: UpdateSource::Input,
    };
    // Both players saw 1–0 when they pressed the button.
    let remove = change(Change::RemoveNorth);
    let first = score.stage(&app, remove, event(1)).unwrap().store.unwrap();
    assert_eq!(first.model().points(), [0, 0]);
    let second = first.stage(&app, remove, event(2)).unwrap();
    assert!(second.store.is_none());
}

const SURFACE: u32 = 0x191e24;
const TEAMS: [forma::i18n::Key; 2] = [msg::north(), msg::south()];

fn font(size: u16) -> Typography {
    Typography {
        font: Font::baked(),
        size,
        line_height: size + 4,
        weight: 650,
        align: TextAlign::Center,
        ..Typography::default()
    }
}

fn points(p: &mut Painter<'_>, rect: Rect, value: u8, size: u16, ink: u32) {
    p.text(
        rect,
        value.to_string(),
        ink,
        Typography {
            font: Font::baked_charset("0123456789"),
            ..font(size)
        },
    );
}

fn button<A>(key: &str, label: &str, action: A, width: u16) -> Node<A> {
    let mut view = Node::new(key)
        .role(Role::Button)
        .on_click(action)
        .styled(Style {
            appearance: forma::model::Appearance {
                background: Some(Background::solid(0x66e3bf)),
                corners: Corners::uniform(12),
                ..Default::default()
            },
            typography: font(16),
            justify: Align::Center,
            ..Style::default()
        })
        .size(width, 44)
        .paint(Paint::Text(TextSpan::new(label).color(SURFACE).into()));
    view.hit_shape = Some(Shape::rounded(12));
    view
}

const PANEL: StaticLayerRef = StaticLayerRef::new("matchday:teams", 240, 76);

#[cfg(feature = "build")]
fn panel_art() -> Node<Infallible> {
    Node::stack("panel")
        .size(PANEL.width, PANEL.height)
        .paint(art::hud_shade())
        .draw(|p| {
            hud::label(p, Rect::new(110, 28, 20, 20), "–", hud::MUTED, font(16));
        })
}

pub(crate) fn score_hud(score: &Score, locale: Localizer) -> Node<Infallible> {
    let mut node = Node::static_layer("scores", PANEL).draw(|p| {
        for (x, name) in [16, 166].into_iter().zip(TEAMS) {
            hud::label(
                p,
                Rect::new(x, 29, 58, 19),
                locale.text(name),
                hud::MUTED,
                font(15),
            );
        }
        for (x, value) in [78, 126].into_iter().zip(score.0) {
            let area = Rect::new(x, 24, 36, 28);
            points(p, hud::shadow(area), value, 23, hud::SHADOW);
            points(p, area, value, 23, hud::INK);
        }
    });
    node.inherit_direction(locale.direction());
    node
}

fn scores<A>(score: &Score, locale: Localizer) -> Node<A> {
    Node::stack("teams").size(432, 106).draw(|p| {
        for (i, name) in TEAMS.into_iter().enumerate() {
            let x = i as i32 * 224;
            p.text(
                Rect::new(x, 6, 208, 23),
                locale.text(name),
                hud::MUTED,
                font(17),
            );
            points(p, Rect::new(x + 56, 34, 96, 60), score.0[i], 52, hud::INK);
        }
    })
}

pub(crate) fn board(score: &Score, locale: Localizer) -> Node<()> {
    let mut node = Node::stack("board")
        .size(BOARD.0, BOARD.1)
        .paint(art::PANEL.tint(SURFACE))
        .draw(|p| {
            p.text(
                Rect::new(0, 16, 480, 26),
                locale.text(msg::live_score()),
                hud::INK,
                font(20),
            );
        })
        .child(
            scores(score, locale)
                .paint(art::INSET.tint(0x10151a))
                .at(24, 50)
                .draw(|p| p.text(Rect::new(194, 46, 44, 34), "–", hud::MUTED, font(28))),
        )
        // Keep all static artwork before the retained scrolling layer.
        .child(
            button("details", locale.text(msg::view_match()), (), 200)
                .on_secondary(())
                .at(256, 174),
        )
        .child(
            Node::column("score-list")
                .at(28, 170)
                .size(192, 48)
                .scrollable(forma::model::ScrollAxis::Vertical)
                .children(
                    [
                        (
                            msg::total_points(),
                            u16::from(score.0[0]) + u16::from(score.0[1]),
                        ),
                        (
                            msg::difference(),
                            u16::from(score.0[0].abs_diff(score.0[1])),
                        ),
                        (msg::point_limit(), 99),
                    ]
                    .map(|(name, value)| {
                        let label = locale.text(name);
                        Node::text(name.id(), format!("{label}   {}", locale.number(value)))
                            .typography(Typography {
                                font: Font::baked_charset(format!("{label} 0123456789")),
                                ..font(16)
                            })
                            .size(192, 24)
                            .justify(Align::Center)
                    }),
                ),
        )
        .child(
            Node::new("score-thumb")
                .size(4, 48)
                .at(224, 170)
                .rounded(2)
                .bg_rgb(hud::MUTED)
                .scroll_thumb(
                    "score-list",
                    [
                        forma::model::ThumbAxis::Fixed,
                        forma::model::ThumbAxis::proportional(18),
                    ],
                ),
        );
    node.inherit_direction(locale.direction());
    node
}

/// An original faceted gem for the offline and live showroom.
#[cfg(feature = "build")]
fn prize_model() -> forma::assets::models::StaticModel {
    use forma::assets::models::{Alpha, Mesh, StaticModel};
    let mut gem = Mesh {
        vertices: Vec::new(),
        indices: Vec::new(),
        color: [0.14, 0.96, 0.9, 1.],
        texture: None,
        double_sided: true,
        alpha: Alpha::Opaque,
    };
    let ring = |i: u16| {
        let (s, c) = (f32::from(i) * std::f32::consts::FRAC_PI_4).sin_cos();
        [0.51 * c, 0.1, 0.51 * s]
    };
    for i in 0..8 {
        let a = ring(i);
        let b = ring(i + 1);
        for (tip, y) in [(0.45, 0.8), (-0.55, -0.65)] {
            let normal = [a[0] + b[0], y, a[2] + b[2]];
            for [x, y, z] in [a, b, [0., tip, 0.]] {
                gem.indices.push(gem.vertices.len() as u32);
                gem.vertices
                    .push([x, y, z, normal[0], normal[1], normal[2], 0., 0.]);
            }
        }
    }
    StaticModel {
        meshes: vec![gem],
        textures: vec![],
    }
}

#[cfg(feature = "build")]
pub(crate) fn register(
    engine: &forma::render::Engine<'_>,
    atlas: &mut forma::render::Atlas,
) -> Result<(), forma::model::EngineError> {
    use forma::assets::models::{Mesh, StaticModel};
    use std::sync::Arc;
    let mut stone = Mesh::cuboid([0.; 3], [1.; 3], [[0., 0., 1., 1.]; 6]);
    stone.color = [0.48, 0.54, 0.62, 1.];
    atlas.preview_model(
        "minecraft:stone",
        Arc::new(StaticModel {
            meshes: vec![stone],
            textures: vec![],
        }),
    )?;
    atlas.preview_model("minecraft:diamond", Arc::new(prize_model()))?;
    atlas.register_layer(
        &PANEL,
        engine.compile_layer(&PANEL, panel_art(), atlas.index())?,
    )
}

#[cfg(feature = "build")]
pub(crate) fn compile(
    engine: &forma::render::Engine<'_>,
    atlas: &mut forma::render::Atlas,
) -> Result<(), forma::model::EngineError> {
    use forma::render::{CanvasFrame, WorldPanelFrame};
    let score = Score::default();
    for locale in msg::CATALOG.locales() {
        CanvasFrame::compile(
            engine,
            atlas,
            detail(score, Scope::Shared, &controls::shared_theme(), locale)?,
        )?;
        CanvasFrame::compile(engine, atlas, SCORE.place(score_hud(&score, locale))?)?;
        WorldPanelFrame::compile(
            engine,
            atlas,
            forma::model::Profile::new(BOARD.0, BOARD.1),
            board(&score, locale),
        )?;
    }
    Ok(())
}

#[cfg(feature = "build")]
pub(crate) fn validate(
    index: &forma::render::GlyphIndex,
) -> Result<(usize, u8), forma::model::EngineError> {
    use forma::render::{CanvasFrame, WorldPanelFrame};
    let engine = crate::demo::engine(index.text());
    let score = Score::SAMPLE;
    let mut largest = 0;
    let mut step = 1;
    for locale in msg::CATALOG.locales() {
        let menu = CanvasFrame::render(
            &engine,
            index,
            detail(score, Scope::Shared, &controls::shared_theme(), locale)?,
        )?;
        let panel = WorldPanelFrame::render(
            &engine,
            index,
            forma::model::Profile::new(BOARD.0, BOARD.1),
            board(&score, locale),
        )?;
        step = step.max(menu.stream().downsample.unwrap_or(1));
        for plane in panel.planes() {
            step = step.max(plane.stream.downsample.unwrap_or(1));
        }
        let mut focus_bytes = 0;
        for target in panel.targets() {
            let bounds = target.visible_bounds();
            let (_, focus) = forma::render::world_focus(
                index,
                forma::render::WorldMarker {
                    bounds,
                    icon: target.cursor,
                    palette: Default::default(),
                },
            )?;
            focus_bytes = focus_bytes.max(focus.bytes);
        }
        let panel_bytes = panel
            .planes()
            .iter()
            .map(|plane| plane.stream.bytes)
            .sum::<usize>();
        largest = largest.max(menu.stream().bytes.max(panel_bytes + focus_bytes));
    }
    Ok((largest, step))
}
