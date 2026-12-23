use super::*;
use crate::{PreviewDownload, PreviewMeta, PreviewTiming, Workbench};
use forma_assets::GlyphIndex;
use forma_model::{DragPhase, EngineError, Input, Node};
use forma_render::{CanvasFrame, Damage, Engine};
use std::{cell::Cell, rc::Rc};

// Time changes the exported color on every sample. At 50 ms the same button
// acquires a different binding, well before the next scheduled redraw.
#[derive(Default)]
struct Probe {
    draws: Cell<usize>,
    clones: Cell<usize>,
    cancels: Cell<usize>,
    ends: Cell<usize>,
    reject_cancel: Cell<bool>,
    fail_render: Cell<bool>,
    mixed_scroll: Cell<bool>,
    reduced_motion: Cell<bool>,
    scrolls: Cell<usize>,
}

struct Local {
    probe: Rc<Probe>,
    millis: u8,
}

impl Clone for Local {
    fn clone(&self) -> Self {
        self.probe.clones.set(self.probe.clones.get() + 1);
        Self {
            probe: Rc::clone(&self.probe),
            millis: self.millis,
        }
    }
}

impl PreviewApp for Rc<Probe> {
    type Action = ();
    type Shared = ();
    type Local = Local;

    fn player_count(&self) -> usize {
        2
    }
    fn create_shared(&self) {}
    fn connect(&self, _: Viewer) -> Local {
        Local {
            probe: Rc::clone(self),
            millis: 0,
        }
    }
    fn title(&self) -> &str {
        "Clock"
    }
    fn entries(&self) -> Vec<PreviewEntry> {
        Vec::new()
    }
}

fn button() -> Node<()> {
    Node::new("button").size(24, 24).on_click(())
}

impl PreviewState<Rc<Probe>> for Local {
    fn active_entry(&self) -> usize {
        0
    }
    fn interaction_revision(&self) -> u64 {
        u64::from(self.millis >= 50)
    }
    fn set_environment(&mut self, environment: crate::PreviewEnvironment) {
        self.probe.reduced_motion.set(environment.reduced_motion);
    }
    fn timing(&self, _: PreviewContext<'_, ()>) -> PreviewTiming {
        PreviewTiming {
            reduced_motion: self.probe.reduced_motion.get(),
            local_deadline: Some(Duration::from_secs(1)),
            ..Default::default()
        }
    }
    fn advance_local(&mut self, ctx: &mut PreviewUpdate<'_, ()>, _: Duration) {
        self.millis = u8::try_from(ctx.now.as_millis()).unwrap_or(u8::MAX);
    }
    fn open(&mut self, _: &mut PreviewUpdate<'_, ()>, _: usize) -> Result<(), String> {
        Ok(())
    }
    fn input(&mut self, _: &mut PreviewUpdate<'_, ()>, (): (), input: Input) -> Result<(), String> {
        if matches!(input, Input::Scroll(_)) {
            self.probe.scrolls.set(self.probe.scrolls.get() + 1);
        }
        if let Input::Drag(event) = input {
            match event.phase {
                DragPhase::Cancel if self.probe.reject_cancel.get() => {
                    return Err("cancel rejected".into());
                }
                DragPhase::Cancel => self.probe.cancels.set(self.probe.cancels.get() + 1),
                DragPhase::End => self.probe.ends.set(self.probe.ends.get() + 1),
                _ => {}
            }
        }
        Ok(())
    }
    fn render(
        &self,
        _: PreviewContext<'_, ()>,
        _: Option<&PreviewSurface<()>>,
        index: &GlyphIndex,
    ) -> Result<(PreviewSurface<()>, Damage), EngineError> {
        self.probe.draws.set(self.probe.draws.get() + 1);
        if self.probe.fail_render.get() {
            return Err(EngineError::InvalidState("test failure"));
        }
        let tree = if self.probe.mixed_scroll.get() {
            use forma_model::{Motion, ScrollAxis, ScrollBehavior};
            let mut inner = Node::column("inner")
                .size(100, 40)
                .scrollable(ScrollAxis::Vertical)
                .child(Node::new("content").size(100, 60));
            inner.scroll_mut().action = Some(());
            let outer = Node::column("outer")
                .size(100, 60)
                .scrollable(ScrollAxis::Vertical)
                .scroll_behavior(ScrollBehavior::Smooth(Motion::new().duration_ms(100)))
                .child(inner)
                .child(Node::new("tail").size(100, 100));
            Node::stack("root").child(outer)
        } else {
            button().on_drag(())
        };
        let frame = CanvasFrame::render(&Engine::new(index.text()), index, tree)?;
        Ok((PreviewSurface::Screen(frame), Damage::Full))
    }
    fn meta(&self, _: PreviewContext<'_, ()>) -> PreviewMeta {
        let mut meta = PreviewMeta::default();
        if self.millis < 50 {
            meta.downloads.push(PreviewDownload {
                id: "color".into(),
                label: "Color".into(),
                filename: "color.png".into(),
            });
        }
        meta
    }
    fn export_rgba(&self, _: &str) -> Result<Option<(u16, u16, Vec<u8>)>, String> {
        Ok(Some((1, 1, vec![self.millis, 0, 0, 255])))
    }
}

fn session() -> Result<PreviewSession<Rc<Probe>>, String> {
    let bundle = Workbench::new("Clock")
        .screen("clock", "Clock", |_| button(), |_, ()| Ok(()))
        .build_bundle()
        .map_err(|error| error.to_string())?;
    let mut session = PreviewSession::with_app(Rc::<Probe>::default(), bundle);
    session.render()?;
    Ok(session)
}

#[test]
fn publication_retry_preserves_the_wheel_destination_without_replaying_bindings() {
    let mut s = session().unwrap();
    s.app.mixed_scroll.set(true);
    s.render().unwrap();
    let generation = s.generation().try_into().unwrap();
    s.app.fail_render.set(true);
    assert!(s.scroll(generation, [5, 5], [0, 32]).is_err());
    assert!(s.render().is_err());
    assert_eq!(s.app.scrolls.get(), 1);
    s.app.fail_render.set(false);
    s.render().unwrap();
    let outer = |s: &PreviewSession<Rc<Probe>>| {
        let Some(PreviewSurface::Screen(frame)) = s.active.surface() else {
            unreachable!()
        };
        let region = &frame.declared_scroll_regions()[0];
        (region.offset[1], region.destination()[1])
    };
    assert_eq!(outer(&s), (0, 12));
    s.reduce_motion(true);
    s.render().unwrap();
    assert_eq!(outer(&s), (12, 12));
    assert_eq!(s.app.scrolls.get(), 1);
}

#[test]
fn unpublished_time_cannot_change_a_download_or_force_a_redraw() {
    let mut s = session().unwrap();
    let initial = s.revision;
    let generation = u32::try_from(initial.interaction).unwrap();
    let window = s.window();
    for _ in 0..3 {
        assert!(s.sample_input_time(10).unwrap().is_none());
        assert!(s.hover(generation, None).unwrap().is_none());
    }
    assert_eq!(s.local().millis, 30);
    assert_eq!(s.wake_in(), Some(Duration::from_millis(970)));
    assert_eq!(
        s.export_rgba("color", window, initial.visual)
            .unwrap()
            .unwrap()
            .2[0],
        0
    );
    assert_eq!(s.app().clones.get(), 1);

    s.set_pressed(generation, Some(0)).unwrap().unwrap();
    assert_eq!(s.generation(), initial.interaction);
    assert!(s.export_rgba("color", window, initial.visual).is_err());
    assert_eq!(
        s.export_rgba("color", window, s.revision.visual)
            .unwrap()
            .unwrap()
            .2[0],
        30
    );
    assert_eq!(s.app().draws.get(), 1);
}

#[test]
fn new_binding_invalidates_input_and_drops_the_previous_download() {
    let mut s = session().unwrap();
    let generation = u32::try_from(s.generation()).unwrap();
    assert!(s.sample_input_time(50).unwrap().is_some());
    assert!(s.dispatch(generation, 0).is_err());
    let current = u32::try_from(s.generation()).unwrap();
    assert_ne!(current, generation);
    s.set_pressed(current, Some(0)).unwrap().unwrap();
    assert_eq!(
        s.export_rgba("color", s.window(), s.revision.visual)
            .unwrap(),
        None
    );
    assert_eq!(
        s.app().clones.get(),
        1,
        "frames without downloads need no clone"
    );
    assert_eq!(s.app().draws.get(), 2);
}

#[test]
fn world_rejects_index_press_and_accepts_ray_scroll() {
    use crate::protocol::{InputRequest, Request};
    use forma_model::ScrollAxis;

    let mut s = Workbench::new("World")
        .world(
            "rows",
            "Rows",
            |_| {
                forma_runtime::world::panel_with(
                    forma_model::View::from_node(
                        Node::stack("page").child(
                            Node::column("rows")
                                .size(80, 40)
                                .scrollable(ScrollAxis::Vertical)
                                .child(button())
                                .child(Node::new("tall").size(80, 200)),
                        ),
                    ),
                    forma_runtime::world::PanelOptions::new().resolution([100, 60]),
                )
            },
            |_, ()| Ok(()),
        )
        .into_session()
        .unwrap();
    s.render().unwrap();
    let window = s.window();
    let generation = u32::try_from(s.generation()).unwrap();
    assert!(
        s.apply_request(InputRequest {
            client: 7,
            connection: window.connection.0,
            mount: window.mount.0,
            request: Request::Pressed {
                generation,
                index: Some(0)
            }
        })
        .is_err()
    );
    assert!(s.scroll(generation, [10, 10], [0, 40]).is_err());
    s.world_gesture(
        generation,
        [-0.4, 0.2, 2.],
        [0., 0., -1.],
        crate::RayGesture::Scroll([0, 40]),
    )
    .unwrap()
    .unwrap();
    assert_eq!(s.gesture_owner, None);
}

#[test]
fn losing_a_drag_binding_also_releases_the_still_clickable_button() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let draggable = Arc::new(AtomicBool::new(true));
    let enabled = Arc::clone(&draggable);
    let mut s = Workbench::new("Drag")
        .screen(
            "button",
            "Button",
            move |_| {
                if enabled.load(Ordering::Relaxed) {
                    button().on_drag(())
                } else {
                    button()
                }
            },
            move |_, ()| {
                draggable.store(false, Ordering::Relaxed);
                Ok(())
            },
        )
        .into_session()
        .unwrap();
    s.render().unwrap();
    let generation = u32::try_from(s.generation()).unwrap();
    s.set_pressed(generation, Some(0)).unwrap().unwrap();
    s.drag(generation, 0, [5, 5], [5, 5], forma_model::DragPhase::Start)
        .unwrap();
    s.track_gesture(7);
    s.render().unwrap();
    assert!(s.capture.is_none());
    assert!(s.pressed.is_none());
    assert_eq!(s.gesture_owner, None);
}

fn begin_drag(s: &mut PreviewSession<Rc<Probe>>) -> Result<u32, String> {
    let generation = u32::try_from(s.generation()).map_err(|e| e.to_string())?;
    s.drag(generation, 0, [5, 5], [5, 5], DragPhase::Start)?;
    s.track_gesture(7);
    s.render()?;
    Ok(generation)
}

#[test]
fn only_the_owner_recovers_a_live_drag_and_a_retry_never_replays_cancel() {
    let mut s = session().unwrap();
    begin_drag(&mut s).unwrap();
    s.recover(8).unwrap();
    assert_eq!(s.gesture_owner, Some(7));
    assert_eq!(s.app().cancels.get(), 0);
    s.app().fail_render.set(true);
    assert!(s.recover(7).is_err());
    assert_eq!(s.app().cancels.get(), 1);
    s.app().fail_render.set(false);
    s.recover(7).unwrap();
    assert_eq!(s.app().cancels.get(), 1);
    assert_eq!(s.gesture_owner, None);
    let generation = begin_drag(&mut s).unwrap();
    s.drag(generation, 0, [5, 5], [12, 12], DragPhase::End)
        .unwrap();
    s.render().unwrap();
    s.recover(7).unwrap();
    assert_eq!(s.app().ends.get(), 1);
    assert_eq!(s.app().cancels.get(), 1);
}

#[test]
fn switching_cancels_before_parking_without_publishing_an_intermediate_frame() {
    let mut s = session().unwrap();
    begin_drag(&mut s).unwrap();
    let draws = s.app().draws.get();
    s.app().reject_cancel.set(true);
    assert!(matches!(
        s.request(r#"{"client":7,"connection":1,"mount":1,"request":{"kind":"recover"}}"#),
        Err(crate::RequestError::Invalid(_))
    ));
    assert!(s.switch_player(1).is_err());
    assert_eq!(s.player(), 0);
    assert!(s.capture.is_some());
    s.app().reject_cancel.set(false);
    s.switch_player(1).unwrap();
    assert_eq!(s.app().cancels.get(), 1);
    assert_eq!(s.app().draws.get(), draws);
    s.render().unwrap();
    s.switch_player(0).unwrap();
    s.render().unwrap();
    begin_drag(&mut s).unwrap();
    s.disconnect(0).unwrap();
    assert_eq!(s.app().cancels.get(), 1);
}

#[test]
fn retry_after_a_failed_drag_frame_cancels_the_accepted_start() {
    let mut s = session().unwrap();
    s.app().fail_render.set(true);
    assert!(begin_drag(&mut s).is_err());
    s.app().fail_render.set(false);
    s.render().unwrap();
    assert_eq!(s.app().cancels.get(), 1);
    assert!(s.capture.is_none());
}

#[test]
fn ray_hover_only_marks_the_target_panel() {
    use crate::protocol::RayGesture;
    use forma_runtime::world;
    let mut s = Workbench::new("Panels")
        .world(
            "panels",
            "Panels",
            |_| {
                world::group([0., 2.].map(|x| {
                    world::panel_with(
                        forma_model::View::from_node(
                            Node::new("root").size(80, 40).child(button()),
                        ),
                        world::PanelOptions::new().resolution([80, 40]),
                    )
                    .position([x, 0., 0.])
                }))
            },
            |_, ()| Ok(()),
        )
        .into_session()
        .unwrap();
    s.render().unwrap();
    let g = u32::try_from(s.generation()).unwrap();
    s.world_gesture(g, [1.6, 0.15, 2.], [0., 0., -1.], RayGesture::Hover)
        .unwrap();
    assert!(matches!(s.active.surface(), Some(crate::PreviewSurface::World(w)) if w.selected == 1));
    assert!(s.world_hover.is_some());
    let cleared = s
        .world_gesture(g, [0.4, 0., 2.], [0., 0., -1.], RayGesture::Hover)
        .unwrap();
    assert!(cleared.is_some());
    assert!(s.world_hover.is_none());
    let Some(crate::PreviewSurface::World(world)) = s.active.surface() else {
        panic!()
    };
    assert_eq!(world.selected, 0);
    assert_eq!(world.panels[0].1.feedback(), world.panels[1].1.feedback());
    s.world_gesture(g, [1.6, 0.15, 2.], [0., 0., -1.], RayGesture::Hover)
        .unwrap();
    assert!(s.world_hover.is_some());
    let g = u32::try_from(s.generation()).unwrap();
    s.world_gesture(g, [0.; 3], [0.; 3], RayGesture::Leave)
        .unwrap();
    assert!(s.world_hover.is_none());
}

#[test]
fn world_panel_history_follows_namespaces_and_damage_stays_local() {
    use forma_runtime::world;
    let mut session = Workbench::new("History")
        .world(
            "w",
            "Panels",
            |_| {
                world::group(
                    ["a", "b"].map(|key| world::panel(forma_model::View::from(key)).key(key)),
                )
            },
            |_, ()| Ok(()),
        )
        .into_session()
        .unwrap();
    session.render().unwrap();
    let Some(crate::PreviewSurface::World(old)) = session.active.surface() else {
        panic!()
    };
    let mut next = old.clone();
    assert!(matches!(next.damage_from(old), Damage::None));
    next.panels[1].1 = old.panels[0].1.clone();
    let [x, y, w, h] = next.panels[1].0;
    assert!(
        matches!(next.damage_from(old),Damage::Regions(r) if r==[forma_model::Rect::new(x,y,w,h)])
    );
    let mut reordered = old.clone();
    std::sync::Arc::make_mut(&mut reordered.namespaces).swap(0, 1);
    reordered.panels.swap(0, 1);
    assert!(matches!(reordered.damage_from(old), Damage::Full));
    let mut matches = 0;
    for (prior, current) in reordered.predecessors(old) {
        assert!(std::sync::Arc::ptr_eq(
            &prior.shared_planes(),
            &current.shared_planes()
        ));
        matches += 1;
    }
    assert_eq!(matches, 2);
}
