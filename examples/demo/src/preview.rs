type ScoreStore = forma::runtime::Store<matchday::Score>;
use crate::{
    demo::{Action, CATEGORIES, Demo, DemoPage, GuildProfile, PAGES, Presentation, engine},
    matchday,
};
use forma::assets::GlyphIndex;
use forma::model::{EngineError, FormValues, Input, Profile};
use forma::motion::{MotionLayout, MotionPlan, MotionPolicy, Tracks};
use forma::preview::{
    PreviewApp, PreviewContext, PreviewDownload, PreviewEntry, PreviewMeta, PreviewState,
    PreviewSurface, PreviewUpdate,
};
use forma::render::{CanvasFrame, Damage, WorldPanelFrame};
use std::{cell::RefCell, sync::Arc, time::Duration};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Showcase {
    #[default]
    DemoPage,
    WorldBoard,
    Showroom,
    ScoreHud,
    SharedMatch {
        from_board: bool,
    },
}

/// Demo application shared by the live workbench and the offline player.
#[derive(Default)]
pub struct DemoPreview;

/// Interactive state belonging to one simulated connection.
#[derive(Clone, Default)]
pub struct DemoPlayer {
    demo: Arc<Demo>,
    guild: GuildProfile,
    revision: u64,
    note_id: u64,
    showcase: Showcase,
    clock: Duration,
    motion: RefCell<Playback>,
    viewer: Option<forma::runtime::Viewer>,
    world: Arc<std::sync::Mutex<forma::world::WorldMount<()>>>,
    scene: RefCell<Option<Scene>>,
    selected: usize,
    return_to_showroom: bool,
}

#[derive(Clone)]
struct Scene {
    geometry: forma::preview::WorldScene,
    ticket: forma::world::WorldInput,
    pages: Vec<([i32; 4], WorldPanelFrame<Action>)>,
    active: bool,
}

// Publication is transactional. A failed preview frame must not advance the
// track origins of the next attempt. Cloned sessions share immutable tracks.
#[derive(Clone, Default)]
struct Playback {
    published: Option<Arc<Sample>>,
    pending: Option<Arc<Sample>>,
}

struct Sample {
    demo: Arc<Demo>,
    clock: Duration,
    tracks: Tracks,
    effects: bool,
}

impl DemoPlayer {
    fn reset_playback(&mut self) {
        self.motion = RefCell::default();
        self.clock = Duration::ZERO;
    }

    fn remount(&mut self, ctx: &mut PreviewUpdate<'_, ScoreStore>) {
        ctx.remount();
        self.reset_playback();
    }

    fn frame_delay(&self) -> Option<Duration> {
        if self.demo.page().presentation() != Presentation::Screen {
            return None;
        }
        let motion = self.motion.borrow();
        let sample = motion.pending.as_ref().or(motion.published.as_ref())?;
        let transition = sample.tracks.next_change(self.clock);
        if self.demo.reduced_motion() {
            return transition;
        }
        let policy = if transition.is_some() {
            MotionPolicy::Tick
        } else {
            MotionPolicy::Economy
        };
        policy.next(sample.effects, transition)
    }

    fn render_screen(
        &self,
        previous: Option<&CanvasFrame<Action>>,
        index: &GlyphIndex,
    ) -> Result<(PreviewSurface<Action>, Damage), EngineError> {
        let mut motion = self.motion.borrow_mut();
        let prior = previous.and(motion.published.as_deref());
        // Shaders run on the client in Minecraft. In the offline player, only
        // repaint their bounds while the declaration and geometry are at rest.
        if let Some(frame) = previous
            && let Some(prior) = prior
            && prior.effects
            && !prior.tracks.playing(prior.clock)
            && Arc::ptr_eq(&self.demo, &prior.demo)
        {
            return Ok((
                PreviewSurface::Screen(frame.clone()),
                frame.damage_since(frame),
            ));
        }
        let engine = engine(index.text());
        let (mut view, theme) = self.demo.screen_view()?;
        // Responsive samples can use the demo's custom layouts. Measure them
        // with the same fonts, layers and layout registry as the final frame.
        let layout = if MotionLayout::required(&view) {
            let root = forma::model::Resolved::from(view.clone());
            MotionLayout::measure(
                &engine.with_resources(index.layers(), index.native_fonts()),
                root.tree(),
                Profile::new(forma::render::CANVAS_WIDTH, forma::render::CANVAS_HEIGHT),
            )?
        } else {
            MotionLayout::default()
        };
        let effects = MotionPlan::new(&view, &layout).client_motion();
        let empty = Tracks::default();
        let mut tracks = prior.map_or(&empty, |sample| &sample.tracks).retarget_in(
            &view,
            self.clock,
            theme.motion.reduced,
            &layout,
        )?;
        if tracks.playing(self.clock) || tracks.retains_sample() {
            tracks.sample(&mut view, self.clock)?;
        }
        let mut frame = if let Some(old) = previous {
            old.reconcile(&engine, index, view)?
        } else {
            CanvasFrame::render(&engine, index, view)?
        };
        frame.motion = theme.motion.into();
        frame.cursor_style = theme.cursor;
        frame.bind_layout(index, &mut tracks, self.clock)?;
        let damage = previous.map_or(Damage::Full, |old| frame.damage_since(old));
        tracks.settle(self.clock);
        motion.pending = Some(Arc::new(Sample {
            demo: Arc::clone(&self.demo),
            clock: self.clock,
            tracks,
            effects,
        }));
        Ok((PreviewSurface::Screen(frame), damage))
    }

    fn render_world(
        &self,
        store: &ScoreStore,
        now: Duration,
        index: &GlyphIndex,
    ) -> Result<(PreviewSurface<Action>, Damage), EngineError> {
        let viewer = self
            .viewer
            .ok_or(EngineError::InvalidState("missing demo viewer"))?;
        let mut mount = self
            .world
            .lock()
            .map_err(|_| EngineError::InvalidState("demo scene busy"))?;
        mount.grant(viewer);
        let theme = self.demo.theme();
        let base = engine(index.text());
        let engine = base.with_resources(index.layers(), index.native_fonts());
        let session = forma::runtime::Session::default();
        let observer = forma::world::Observer {
            viewer,
            locale: Some(self.demo.locale),
            session: &session,
            accessibility: Default::default(),
        };
        let previous = self.scene.borrow();
        let score = store.model();
        // All observers see the scene from the same simulation epoch.
        mount.present_views_in(
            store.revision(),
            &[(observer, &theme)],
            Duration::ZERO,
            |_| {
                Ok(if self.showcase == Showcase::Showroom {
                    matchday::showroom(score)
                } else {
                    matchday::panel(score, 1.)
                })
            },
            &engine,
        )?;
        mount.sample_groups(now, |_, _| {})?;
        let (ticket, instance) = mount
            .presentation(viewer)
            .ok_or(EngineError::InvalidState("missing board"))?;
        let geometry = forma::preview::WorldScene::project(instance)?;
        let old = previous.as_ref().filter(|scene| scene.ticket == ticket);
        let pages = if let Some(scene) = old {
            scene.pages.clone()
        } else {
            let mut pages = Vec::new();
            for ((_, _, panel), rect) in instance
                .nodes()
                .filter(|(_, _, n)| n.panel_size().is_some())
                .zip(geometry.panels())
            {
                let Some(forma::world::Visual::Panel(content, _)) = &panel.visual else {
                    continue;
                };
                let view = content
                    .tree()
                    .clone()
                    .map_actions(|_| Action::Open(DemoPage::Match));
                let mut frame = WorldPanelFrame::render(
                    &engine,
                    index,
                    Profile::new(rect[2] as u16, rect[3] as u16),
                    self.demo.prepare_view(view),
                )?;
                frame.cursor_palette = theme.cursor.palette;
                pages.push((rect, frame));
            }
            pages
        };
        let damage = if old.is_some() {
            Damage::None
        } else {
            Damage::Full
        };
        drop(previous);
        let frame = forma::preview::WorldFrame::new(
            &geometry,
            pages.iter().map(|(_, frame)| frame.clone()).collect(),
            self.selected,
        )?;
        self.scene.replace(Some(Scene {
            geometry,
            ticket,
            pages,
            active: instance.is_active(),
        }));
        Ok((PreviewSurface::World(frame), damage))
    }

    const SHOWROOM: usize = PAGES.len() + 2;
    const WORLD_BOARD: usize = PAGES.len();
    const SCORE_HUD: usize = PAGES.len() + 1;
}

impl PreviewApp for DemoPreview {
    type Action = Action;
    type Local = DemoPlayer;
    type Shared = ScoreStore;

    fn create_shared(&self) -> Self::Shared {
        ScoreStore::new(matchday::Score::default())
    }
    fn connect(&self, viewer: forma::runtime::Viewer) -> Self::Local {
        DemoPlayer {
            viewer: Some(viewer),
            ..Default::default()
        }
    }
    fn player_count(&self) -> usize {
        2
    }
    fn title(&self) -> &str {
        "Forma Demo"
    }

    fn entries(&self) -> Vec<PreviewEntry> {
        let mut list: Vec<_> = PAGES
            .iter()
            .map(|entry| PreviewEntry {
                id: entry.key.into(),
                title: crate::msg::CATALOG
                    .default_locale()
                    .text(entry.title)
                    .into(),
                group: Some(
                    entry
                        .category
                        .map_or("Overview", |index| {
                            crate::msg::CATALOG
                                .default_locale()
                                .text(CATEGORIES[usize::from(index)])
                        })
                        .into(),
                ),
                route: Some(if entry.key == "home" {
                    "/forma".into()
                } else {
                    format!("/forma demo {}", entry.key)
                }),
            })
            .collect();
        list.push(PreviewEntry {
            id: "world-board".into(),
            title: "Matchday panel".into(),
            group: Some("World panels and HUDs".into()),
            route: Some("/forma demo panel-settings".into()),
        });
        list.push(PreviewEntry {
            id: "score-hud".into(),
            title: "Score HUD".into(),
            group: Some("World panels and HUDs".into()),
            route: Some("/forma demo panel-settings".into()),
        });
        list.push(PreviewEntry {
            id: "showroom".into(),
            title: "Matchday showroom".into(),
            group: Some("World panels and HUDs".into()),
            route: None,
        });
        list
    }
}

impl PreviewState<DemoPreview> for DemoPlayer {
    fn end_frame(&self, published: bool) {
        let mut motion = self.motion.borrow_mut();
        if let Some(next) = motion.pending.take()
            && published
        {
            motion.published = Some(next);
        }
    }

    fn catalog(&self) -> Option<&'static forma::i18n::Catalog> {
        Some(&crate::msg::CATALOG)
    }
    fn content_locale(&self) -> forma::i18n::Localizer {
        self.demo.locale
    }
    fn set_client_locale(&mut self, tag: &str) {
        let before = self.demo.locale;
        Arc::make_mut(&mut self.demo).set_client_locale(tag);
        if before != self.demo.locale {
            self.revision = self.revision.saturating_add(1);
        }
    }
    fn client_locale(&self) -> forma::i18n::Localizer {
        self.demo.client_locale
    }
    fn interaction_revision(&self) -> u64 {
        self.revision
    }

    fn world_input(&self) -> Option<forma::world::WorldInput> {
        if !matches!(self.showcase, Showcase::WorldBoard | Showcase::Showroom) {
            return None;
        }
        Some(self.scene.borrow().as_ref()?.ticket)
    }
    fn world_scene(&self) -> Option<forma::preview::WorldScene> {
        self.world_input()?;
        Some(self.scene.borrow().as_ref()?.geometry.clone())
    }
    fn select_panel(&mut self, n: usize) {
        self.selected = n
    }
    fn world_target(&self, ray: forma::world::Ray) -> Option<forma::preview::WorldTarget<Action>> {
        use forma::preview::WorldTarget;
        let user = self.viewer?;
        let mount = self.world.lock().ok()?;
        let (ticket, instance) = mount.presentation(user)?;
        if self.world_input()? != ticket {
            return None;
        }
        let (id, hit, node) = instance.pick(user, ticket, ray)?;
        if let Some([x, y]) = hit.pixel {
            let n = instance
                .nodes()
                .filter(|(_, _, n)| n.panel_size().is_some())
                .position(|(key, _, _)| key == id)?;
            return Some(WorldTarget::Panel(n, [x as i32, y as i32], None, None));
        }
        node.accepts_press().then_some(WorldTarget::Action(
            Some(Action::Open(DemoPage::Match)),
            None,
        ))
    }
    fn world_inspection(&self, ray: forma::world::Ray) -> Option<String> {
        forma::preview::inspect_world(
            &*self.world.lock().ok()?,
            self.viewer?,
            self.world_input()?,
            ray,
        )
    }

    fn active_entry(&self) -> usize {
        match self.showcase {
            Showcase::DemoPage => self.demo.page() as usize,
            Showcase::Showroom => Self::SHOWROOM,
            Showcase::WorldBoard => Self::WORLD_BOARD,
            Showcase::ScoreHud => Self::SCORE_HUD,
            Showcase::SharedMatch { .. } => DemoPage::Match as usize,
        }
    }

    fn open(
        &mut self,
        _ctx: &mut PreviewUpdate<'_, ScoreStore>,
        index: usize,
    ) -> Result<(), String> {
        self.world = Default::default();
        self.scene.take();
        self.selected = 0;
        self.showcase = match index {
            Self::SHOWROOM => Showcase::Showroom,
            Self::WORLD_BOARD => Showcase::WorldBoard,
            Self::SCORE_HUD => Showcase::ScoreHud,
            i if i == DemoPage::Match as usize => {
                Arc::make_mut(&mut self.demo).open(DemoPage::Home);
                Showcase::SharedMatch { from_board: false }
            }
            i if i < PAGES.len() => {
                Arc::make_mut(&mut self.demo)
                    .open(DemoPage::try_from(i as u8).map_err(|error| error.to_string())?);
                Showcase::DemoPage
            }
            _ => return Err(format!("unknown entry {index}")),
        };
        self.reset_playback();
        Ok(())
    }

    fn render(
        &self,
        ctx: PreviewContext<'_, ScoreStore>,
        previous: Option<&PreviewSurface<Action>>,
        index: &GlyphIndex,
    ) -> Result<(PreviewSurface<Action>, Damage), EngineError> {
        let engine = engine(index.text());
        match self.showcase {
            Showcase::WorldBoard | Showcase::Showroom => {
                self.render_world(ctx.shared(), ctx.now, index)
            }
            Showcase::ScoreHud => {
                let view = matchday::SCORE
                    .place(matchday::score_hud(ctx.shared().model(), self.demo.locale))?
                    .into_node();
                let theme = self.demo.theme();
                let view = self.demo.prepare_view(view);
                let mut frame = CanvasFrame::render(&engine, index, view)?;
                frame.motion = theme.motion.into();
                Ok((PreviewSurface::Hud(frame), Damage::Full))
            }
            Showcase::SharedMatch { .. } => {
                let theme = self.demo.theme();
                let view = matchday::detail(
                    *ctx.shared().model(),
                    matchday::Scope::Shared,
                    &theme,
                    self.demo.locale,
                )?
                .map_actions(Action::from);
                let view = self.demo.prepare_view(view);
                let mut frame = CanvasFrame::render(&engine, index, view)?;
                frame.motion = theme.motion.into();
                frame.cursor_style = theme.cursor;
                Ok((PreviewSurface::Screen(frame), Damage::Full))
            }
            Showcase::DemoPage => {
                let page = self.demo.page();
                match page.presentation() {
                    Presentation::Screen => self.render_screen(
                        previous.and_then(|surface| match surface {
                            PreviewSurface::Screen(frame) => Some(frame),
                            _ => None,
                        }),
                        index,
                    ),
                    Presentation::LiveNativeDialog { .. } | Presentation::NativeDialog => {
                        let mut motion = self.motion.borrow_mut();
                        let frame = if let Some(PreviewSurface::NativeDialog(prev_frame)) = previous
                            && prev_frame.exit().is_some()
                            && let Some(prior) = &motion.published
                            && let Some(patch) = self.demo.patch_from(&prior.demo)
                        {
                            prev_frame.patched(index, patch)?
                        } else {
                            self.demo.dialog(index)?
                        };
                        if frame.exit().is_some() {
                            motion.pending = Some(Arc::new(Sample {
                                demo: Arc::clone(&self.demo),
                                clock: self.clock,
                                tracks: Tracks::default(),
                                effects: false,
                            }));
                        }
                        Ok((PreviewSurface::NativeDialog(frame), Damage::Full))
                    }
                    Presentation::NativeForm => Ok((
                        PreviewSurface::NativeForm(self.guild.form(self.demo.locale)),
                        Damage::Full,
                    )),
                }
            }
        }
    }

    fn input(
        &mut self,
        ctx: &mut PreviewUpdate<'_, ScoreStore>,
        action: Action,
        input: Input,
    ) -> Result<(), String> {
        self.revision = self.revision.saturating_add(1);
        match (self.showcase, action) {
            (Showcase::WorldBoard | Showcase::Showroom, Action::Open(DemoPage::Match)) => {
                self.return_to_showroom = self.showcase == Showcase::Showroom;
                self.remount(ctx);
                self.showcase = Showcase::SharedMatch { from_board: true };
                return Ok(());
            }
            (Showcase::DemoPage, Action::SharedMatch)
                if self.demo.page() == DemoPage::PanelSettings =>
            {
                self.remount(ctx);
                self.showcase = Showcase::SharedMatch { from_board: false };
                return Ok(());
            }
            (Showcase::SharedMatch { from_board }, Action::Back) => {
                self.remount(ctx);
                self.showcase = if from_board {
                    if self.return_to_showroom {
                        Showcase::Showroom
                    } else {
                        Showcase::WorldBoard
                    }
                } else {
                    Showcase::DemoPage
                };
                return Ok(());
            }
            (Showcase::SharedMatch { .. }, Action::Score(change)) => {
                let program: forma::runtime::Program<_, _> =
                    forma::runtime::Program::new(matchday::Score::default, |score, change, _| {
                        let mut next = *score.read();
                        next.apply(change);
                        score.set(next);
                        forma::runtime::Effects::none()
                    });
                let _ = ctx
                    .shared_mut()
                    .update(&program, change)
                    .map_err(|error| error.to_string())?;
                return Ok(());
            }
            _ => {}
        }
        if self.showcase != Showcase::DemoPage {
            return Err("invalid action for surface".into());
        }
        let page = self.demo.page();
        Arc::make_mut(&mut self.demo)
            .handle_input(action, &input)
            .map_err(|error| error.to_string())?;
        if self.demo.page() != page || matches!(action, Action::Open(_)) {
            self.remount(ctx);
        }
        if action.changes_transport() {
            self.note_id = self.note_id.wrapping_add(1);
        }
        Ok(())
    }

    fn exit_native_dialog(
        &mut self,
        ctx: &mut PreviewUpdate<'_, ScoreStore>,
    ) -> Result<(), String> {
        // The workbench stays open after Minecraft would dismiss the whole page.
        self.open(ctx, DemoPage::Home as usize)
    }

    fn submit_form(
        &mut self,
        ctx: &mut PreviewUpdate<'_, ScoreStore>,
        values: Option<FormValues>,
    ) -> Result<(), String> {
        if self.showcase != Showcase::DemoPage || self.demo.page() != DemoPage::GuildForm {
            return Err("stale form".into());
        }
        Arc::make_mut(&mut self.demo)
            .apply(Action::Back)
            .map_err(|error| error.to_string())?;
        self.remount(ctx);
        if let Some(values) = values {
            self.guild = GuildProfile::from_values(&values).map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn advance_local(&mut self, _ctx: &mut PreviewUpdate<'_, ScoreStore>, delta: Duration) {
        if self.demo.music.playing() {
            let music = &mut Arc::make_mut(&mut self.demo).music;
            let beat = music.beat();
            music.advance(delta);
            if music.beat() != beat {
                self.note_id = self.note_id.wrapping_add(1);
            }
        }
        if self.showcase == Showcase::Showroom {
            self.clock = self.clock.saturating_add(delta);
        }
        if self.showcase == Showcase::DemoPage {
            self.clock = self.clock.saturating_add(delta);
            if self.demo.next_update().is_some() {
                Arc::make_mut(&mut self.demo).advance(delta);
            }
        }
    }

    fn set_environment(&mut self, environment: forma::preview::PreviewEnvironment) {
        if self.demo.host_reduced_motion != environment.reduced_motion {
            Arc::make_mut(&mut self.demo).host_reduced_motion = environment.reduced_motion;
            self.revision = self.revision.saturating_add(1);
        }
    }

    fn elapsed(&self) -> Duration {
        self.clock
    }

    fn notes(&self) -> Option<forma::preview::PreviewNotes> {
        let (lead, bass) = self.demo.music.notes()?;
        Some(forma::preview::PreviewNotes {
            id: self.note_id,
            volume: self.demo.music.volume.percent(),
            pitches: std::iter::once(lead).chain(bass).collect(),
        })
    }

    fn timing(&self, ctx: PreviewContext<'_, ScoreStore>) -> forma::preview::PreviewTiming {
        let mut timing = forma::preview::PreviewTiming {
            local_deadline: self
                .demo
                .music
                .next_beat()
                .map(|d| ctx.advanced_at.saturating_add(d)),
            reduced_motion: self.demo.reduced_motion(),
            ..Default::default()
        };
        if self.showcase == Showcase::Showroom
            && !ctx.background()
            && self.scene.borrow().as_ref().is_some_and(|s| s.active)
        {
            timing.frame_update = Some(Duration::from_millis(16));
        }
        if self.showcase == Showcase::DemoPage {
            if !ctx.background() {
                timing.frame_update = self.frame_delay();
            }
            if matches!(
                self.demo.page(),
                DemoPage::Motion | DemoPage::Tempo | DemoPage::Chart
            ) {
                if ctx.background() {
                    return timing;
                }
                timing.frame_update = timing
                    .frame_update
                    .into_iter()
                    .chain(self.demo.next_update())
                    .min();
            } else {
                timing.local_deadline = timing
                    .local_deadline
                    .into_iter()
                    .chain(
                        self.demo
                            .next_update()
                            .map(|d| ctx.advanced_at.saturating_add(d)),
                    )
                    .min();
            }
        }
        timing
    }

    fn meta(&self, _ctx: PreviewContext<'_, ScoreStore>) -> PreviewMeta {
        let mut properties = Vec::new();
        let panel_settings =
            self.showcase == Showcase::DemoPage && self.demo.page() == DemoPage::PanelSettings;
        if panel_settings || self.showcase == Showcase::WorldBoard {
            let settings = self.demo.displays;
            properties.extend([
                (
                    "Operators".into(),
                    if settings.interactive {
                        "Everyone"
                    } else {
                        "Only me"
                    }
                    .into(),
                ),
                (
                    "Distance".into(),
                    format!("{} blocks", settings.distance.blocks()),
                ),
                ("Angle".into(), format!("{}°", settings.angle.degrees())),
                (
                    "Board".into(),
                    if settings.board { "Placed" } else { "Off" }.into(),
                ),
                (
                    "Width".into(),
                    format!("{} blocks", settings.width.blocks()),
                ),
                (
                    "Audience".into(),
                    if settings.public {
                        "Everyone"
                    } else {
                        "Only me"
                    }
                    .into(),
                ),
            ]);
        }
        if panel_settings || self.showcase == Showcase::ScoreHud {
            let pinned = self.demo.displays.score;
            properties.push((
                "Score HUD".into(),
                if pinned { "Pinned" } else { "Off" }.into(),
            ));
        }
        if self.showcase != Showcase::DemoPage {
            return PreviewMeta {
                properties,
                ..PreviewMeta::default()
            };
        }
        properties.extend([
            ("Theme".into(), self.demo.theme_name().into()),
            (
                "High contrast".into(),
                if self.demo.high_contrast { "On" } else { "Off" }.into(),
            ),
        ]);
        if !self.guild.name.is_empty() {
            properties.push(("Input".into(), self.guild.name.clone()));
            properties.push((
                "Region".into(),
                self.guild.region_name(self.demo.locale).into(),
            ));
        }
        for param in self.demo.parameters() {
            properties.push((param.label.into(), param.value().into()));
        }
        let downloads = if self.demo.page() == DemoPage::IconEditor && self.demo.editor.is_some() {
            vec![PreviewDownload {
                id: "icon".into(),
                label: "Download icon as PNG".into(),
                filename: "forma-icon.png".into(),
            }]
        } else {
            Vec::new()
        };
        PreviewMeta {
            status: (!self.demo.status().is_empty()).then(|| self.demo.status().into()),
            properties,
            downloads,
        }
    }

    fn export_rgba(&self, download_id: &str) -> Result<Option<(u16, u16, Vec<u8>)>, String> {
        if download_id != "icon" {
            return Ok(None);
        }
        match (self.demo.page(), &self.demo.editor) {
            (DemoPage::IconEditor, Some(editor)) if self.showcase == Showcase::DemoPage => {
                Ok(Some((16, 16, editor.rgba())))
            }
            _ => Err("Open the icon editor first".into()),
        }
    }

    fn debug_action(&self, action: &Action) -> Option<serde_json::Value> {
        serde_json::to_value(action).ok()
    }
}

#[cfg(target_arch = "wasm32")]
forma::preview::export_wasm!(DemoPreview);
