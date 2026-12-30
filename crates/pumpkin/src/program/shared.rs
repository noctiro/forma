//! A host may share pure declarations, never a ProgramMount or its event handler.
use crate::{
    declaration::{BoundView, Declaration},
    lock,
};
use forma_model::EngineError;
use forma_render::HudPlacement;
use forma_runtime::{Session, Store, SurfaceId};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock, Weak},
};

type Build<A> = OnceLock<Result<BoundView<A>, EngineError>>;
struct Entry<S, A> {
    dependencies: forma_runtime::Dependencies,
    snapshot: Weak<Store<S>>,
    session: Weak<Session>,
    id: SurfaceId,
    locale: Option<forma_i18n::Localizer>,
    preferences: Option<forma_model::ThemePreferences>,
    placement: Option<HudPlacement>,
    pending: Weak<Build<A>>,
    view: Weak<Declaration>,
    values: Option<Weak<Vec<A>>>,
}

impl<S, A> Entry<S, A> {
    fn reuse(&mut self, session: &Arc<Session>) -> Option<BoundView<A>> {
        let view = self.view.upgrade()?;
        // A passive drawing needs no action table. An expired table on an
        // interactive drawing requires a fresh build, even if its pixels live on.
        let values = match &self.values {
            Some(weak) => Some(weak.upgrade()?),
            None => None,
        };
        if self.session.as_ptr() != Arc::as_ptr(session) {
            self.session = Arc::downgrade(session);
        }
        Some(BoundView {
            dependencies: self.dependencies.clone(),
            view,
            values,
            post_effects: Default::default(),
            publication: None,
        })
    }
}

pub(super) struct Views<S, A> {
    entries: Mutex<VecDeque<Entry<S, A>>>,
}
impl<S, A> Default for Views<S, A> {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
        }
    }
}
impl<S, A> Views<S, A> {
    pub fn resolve(
        &self,
        id: &SurfaceId,
        (preferences, locale): (
            Option<&forma_model::ThemePreferences>,
            Option<forma_i18n::Localizer>,
        ),
        snapshot: &Arc<Store<S>>,
        session: &Arc<Session>,
        placement: Option<HudPlacement>,
        build: impl FnOnce() -> Result<BoundView<A>, EngineError>,
    ) -> Result<BoundView<A>, EngineError> {
        let pending = {
            let mut slots = lock(&self.entries);
            if slots
                .front()
                .is_some_and(|e| e.snapshot.as_ptr() != Arc::as_ptr(snapshot))
            {
                slots.retain(|e| e.snapshot.strong_count() > 0);
            }
            let found = slots.iter_mut().find(|e| {
                e.snapshot.as_ptr() == Arc::as_ptr(snapshot)
                    && e.id == *id
                    && e.locale == locale
                    && e.preferences.as_ref() == preferences
                    && e.placement == placement
                    && (e.session.as_ptr() == Arc::as_ptr(session)
                        || e.session.upgrade().is_some_and(|s| s.same_view(session)))
            });
            if let Some(entry) = found {
                if let Some(bound) = entry.reuse(session) {
                    return Ok(bound);
                }
                if let Some(active) = entry.pending.upgrade() {
                    active
                } else {
                    let next = Arc::new(OnceLock::new());
                    entry.pending = Arc::downgrade(&next);
                    next
                }
            } else {
                if slots.len() >= 64 {
                    slots.retain(|e| {
                        e.snapshot.strong_count() > 0
                            && (e.view.strong_count() > 0 || e.pending.strong_count() > 0)
                    });
                    if slots.len() >= 64 {
                        slots.pop_back();
                    }
                }
                let pending = Arc::new(OnceLock::new());
                slots.push_front(Entry {
                    dependencies: Default::default(),
                    snapshot: Arc::downgrade(snapshot),
                    session: Arc::downgrade(session),
                    id: id.clone(),
                    locale,
                    preferences: preferences.cloned(),
                    placement,
                    pending: Arc::downgrade(&pending),
                    view: Weak::new(),
                    values: None,
                });
                pending
            }
        };
        // Concurrent readers join just this build. No registry lock spans user code.
        let bound = pending
            .get_or_init(|| {
                let mut bound = build()?;
                if let Some(view) = Arc::get_mut(&mut bound.view) {
                    view.shared = true;
                }
                Ok(bound)
            })
            .as_ref()
            .map_err(Clone::clone)?;
        if let Some(entry) = lock(&self.entries)
            .iter_mut()
            .find(|e| e.pending.as_ptr() == Arc::as_ptr(&pending))
        {
            entry.dependencies = bound.dependencies.clone();
            entry.view = Arc::downgrade(&bound.view);
            entry.values = bound.values.as_ref().map(Arc::downgrade);
        }
        Ok(bound.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProgramHost;
    use forma_model::{Node, NodeId, Visual};
    use forma_runtime::{Program, SurfaceSpec};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn memoized_deferred_reads_follow_dynamic_branches_and_release_mounts() {
        use crate::{
            Key, PageId,
            schedule::{Inbox, Task},
        };
        use forma_runtime::{
            ConnectionId, MountId, PlayerId, SessionId, UpdateContext, UpdateSource, Viewer,
        };
        use std::time::Instant;

        #[derive(Default, Clone, forma_runtime::Observable)]
        struct Game {
            score: u32,
            clock: u32,
            show_time: bool,
        }
        #[derive(Clone)]
        enum Msg {
            Score,
            Clock,
            Toggle,
        }
        let calls = Arc::new(AtomicUsize::default());
        let builds = Arc::clone(&calls);
        let program = Program::new(Game::default, |tx, msg, _| {
            match msg {
                Msg::Score => tx.set_score(tx.score() + 1),
                Msg::Clock => tx.set_clock(tx.clock() + 1),
                Msg::Toggle => tx.set_show_time(!*tx.show_time()),
            };
        })
        .screen(SurfaceSpec::memoized("board"), move |s| {
            let calls = Arc::clone(&builds);
            forma_model::View::compose(move |ctx| {
                calls.fetch_add(1, Ordering::Relaxed);
                let value = if *s.show_time() { s.clock() } else { s.score() };
                ctx.child(
                    0,
                    forma_model::View::from_node(Node::text("value", value.to_string())),
                )
            })
        })
        .screen(SurfaceSpec::memoized("time"), |s| {
            forma_model::View::from_node(Node::text("time", s.clock().to_string()))
        });
        let host = ProgramHost::new(program, |_, never| match never {}).unwrap();
        let inbox = Arc::new(Inbox::default());
        let mut live: Vec<_> = (1..=1000)
            .map(|id| {
                let name = if id <= 500 { "board" } else { "time" };
                let mount = host.mount(name.into(), Default::default(), Arc::clone(&host.initial));
                let binding = mount.content();
                let (initial, observed) = binding.observe(None);
                let sub = observed.subscribe(Key::Page(PageId(id)), &inbox);
                (binding, sub, initial.unwrap())
            })
            .collect();
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let send = |msg| {
            let event = UpdateContext::Mounted {
                viewer: Viewer {
                    player: PlayerId(1),
                    connection: ConnectionId(1),
                },
                surface: "board".into(),
                mount: MountId(1),
                session: SessionId(1),
                source: UpdateSource::Input,
            };
            let _ = host.reduce(msg, event, |_| Ok(())).unwrap();
        };
        for _ in 0..100 {
            send(Msg::Score);
        }
        let tasks = inbox.due(Instant::now());
        assert_eq!(tasks.len(), 500);
        assert!(tasks.iter().all(
            |(key, task)| matches!(key, Key::Page(PageId(n)) if *n <= 500) && *task == Task::Render
        ));
        send(Msg::Clock);
        let tasks = inbox.due(Instant::now());
        assert_eq!(tasks.len(), 500);
        assert!(
            tasks
                .iter()
                .all(|(key, _)| matches!(key, Key::Page(PageId(n)) if *n > 500))
        );
        send(Msg::Toggle);
        assert_eq!(inbox.due(Instant::now()).len(), 500);
        for (index, (binding, sub, view)) in live[..500].iter_mut().enumerate() {
            let (next, observed) = binding.observe(None);
            observed.install(Key::Page(PageId(index as u64 + 1)), &inbox, sub);
            *view = next.unwrap();
        }
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        send(Msg::Score);
        assert!(inbox.due(Instant::now()).is_empty());
        send(Msg::Clock);
        assert_eq!(inbox.due(Instant::now()).len(), 1000);
        send(Msg::Clock);
        drop(live);
        assert!(inbox.due(Instant::now()).is_empty());
    }

    #[test]
    fn local_commands_and_rejected_writes_leave_other_mounts_idle() {
        use crate::{Key, PageId, schedule::Inbox};
        use forma_runtime::{
            Command, ConnectionId, Effects, MountId, PlayerId, UpdateContext, UpdateSource, Viewer,
        };
        use std::time::Instant;

        #[derive(Clone)]
        enum Msg {
            Focus,
            Add,
            Invalid,
        }
        let program = Program::<u32, Msg>::new(
            || 0,
            |model, message, _| match message {
                Msg::Focus => Effects::from(Command::Focus(NodeId::new("label"))),
                Msg::Add => {
                    model.set(*model.read() + 1);
                    Effects::none()
                }
                Msg::Invalid => {
                    model.set(*model.read() + 1);
                    Effects::from(Command::Back).then(Command::ClosePage)
                }
            },
        )
        .screen(SurfaceSpec::memoized("common"), |n| {
            forma_model::View::from_node(Node::text("label", n.to_string()))
        });
        let host = ProgramHost::new(program, |_, never| match never {}).unwrap();
        let inbox = Arc::new(Inbox::default());
        let mounts: Vec<_> = (1..=512)
            .map(|id| {
                let mount = host.mount(
                    "common".into(),
                    Default::default(),
                    Arc::clone(&host.initial),
                );
                mount
                    .viewer
                    .set(Viewer {
                        player: PlayerId(id.into()),
                        connection: ConnectionId(id),
                    })
                    .unwrap();
                let binding = mount.content();
                let (initial, observed) = binding.observe(None);
                initial.unwrap();
                let subscription = observed.subscribe(Key::Page(PageId(id)), &inbox).unwrap();
                (mount, subscription)
            })
            .collect();
        let first = &mounts[0].0;
        let other = &mounts[1].0;
        let event = || UpdateContext::Mounted {
            viewer: *first.viewer.get().unwrap(),
            surface: first.id.clone(),
            mount: MountId(1),
            session: lock(&first.session).id(),
            source: UpdateSource::Input,
        };
        let before = (first.content().read)(None).unwrap();
        let effects = host.reduce(Msg::Focus, event(), |_| Ok(())).unwrap();
        assert!(matches!(
            effects.into_iter().next(),
            Some(Command::Focus(_))
        ));
        assert!(host.reduce(Msg::Invalid, event(), |_| Ok(())).is_err());
        assert!(matches!(
            host.reduce(Msg::Add, event(), |_| Err(crate::Error::Expired)),
            Err(crate::Error::Expired)
        ));
        assert_eq!(host.read(|n| *n), 0);
        assert!(inbox.due(Instant::now()).is_empty());
        let unchanged = (other.content().read)(None).unwrap();
        assert!(Arc::ptr_eq(&before.view, &unchanged.view));
        let first_pass = before.publication.as_ref().unwrap();
        let other_pass = unchanged.publication.as_ref().unwrap();
        assert!(Arc::ptr_eq(&first_pass.session, &first.session));
        assert!(Arc::ptr_eq(&other_pass.session, &other.session));
        assert_ne!(first_pass.sample, other_pass.sample);

        for _ in 0..2 {
            let _ = host.reduce(Msg::Add, event(), |_| Ok(())).unwrap();
        }
        assert_eq!(host.read(|n| *n), 2);
        assert_eq!(inbox.due(Instant::now()).len(), mounts.len());
        let after = (first.content().read)(None).unwrap();
        assert!(!Arc::ptr_eq(&before.view, &after.view));
        assert!(Arc::ptr_eq(
            &after.view,
            &(other.content().read)(None).unwrap().view
        ));
    }

    #[test]
    fn shared_inputs_build_once_across_concurrent_mounts_and_expire() {
        let views = Views::<(), u32>::default();
        let model = Arc::new(Store::new(()));
        let session = Arc::new(Session::default());
        let id = SurfaceId::from("page");
        let count = AtomicUsize::new(0);
        let read = |snapshot: &Arc<Store<()>>, session: &Arc<Session>| {
            views
                .resolve(&id, (None, None), snapshot, session, None, || {
                    count.fetch_add(1, Ordering::Relaxed);
                    BoundView::new(Node::new("ok").on_click(7), None)
                })
                .unwrap()
        };
        let mounts = std::thread::scope(|scope| {
            let work: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| read(&model, &session)))
                .collect();
            work.into_iter()
                .map(|t| t.join().unwrap())
                .collect::<Vec<_>>()
        });
        for mount in &mounts {
            assert!(Arc::ptr_eq(&mount.view, &mounts[0].view));
            assert!(Arc::ptr_eq(
                mount.values.as_ref().unwrap(),
                mounts[0].values.as_ref().unwrap()
            ));
        }
        assert_eq!(count.load(Ordering::Relaxed), 1);
        let mut focused = Session::default();
        focused.request_focus(NodeId::new("ok"));
        let local = read(&model, &Arc::new(focused));
        assert!(!Arc::ptr_eq(&local.view, &mounts[0].view));
        let another = read(&Arc::new(Store::new(())), &session);
        assert!(!Arc::ptr_eq(&another.view, &mounts[0].view));
        let drawing = Arc::clone(&mounts[0].view);
        let weak = Arc::downgrade(&drawing);
        let actions = Arc::downgrade(mounts[0].values.as_ref().unwrap());
        drop(mounts);
        assert!(actions.upgrade().is_none());
        // A prepared frame can outlive its handler. The cache still needs
        // fresh bindings before this drawing can accept input again.
        let again = read(&model, &session);
        assert_eq!(again.values.unwrap().as_slice(), &[7]);
        assert!(!Arc::ptr_eq(&again.view, &drawing));
        drop(drawing);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn post_effect_only_reads_stay_with_the_viewer_who_made_them() {
        use crate::{
            Key, PageId,
            schedule::{Inbox, Task},
        };
        use forma::post::PostEffect;
        use forma_runtime::{
            ConnectionId, MountId, PlayerId, ScreenSpec, SessionId, UpdateContext, UpdateSource,
            Viewer,
        };
        use std::time::Instant;

        #[derive(Default, Clone, forma_runtime::Observable)]
        struct Game {
            overlay: bool,
            clock: u32,
        }
        let spec = ScreenSpec::<Game>::new(SurfaceSpec::memoized("menu"))
            .post_effect_if(PostEffect::external("test:frost"), |state, ctx| {
                ctx.viewer.player == PlayerId(1) && *state.overlay()
            });
        let program = Program::new(Game::default, |tx, overlay: bool, _| {
            if overlay {
                tx.set_overlay(true);
            } else {
                tx.set_clock(tx.clock() + 1);
            }
        })
        .screen(spec, |_| forma_model::View::from("Menu"));
        let host = ProgramHost::new(program, |_, never| match never {}).unwrap();
        let inbox = Arc::new(Inbox::default());
        let viewer = |id: u64| Viewer {
            player: PlayerId(id.into()),
            connection: ConnectionId(id),
        };
        let attach = |id| {
            let mount = host.mount("menu".into(), Default::default(), Arc::clone(&host.initial));
            mount.viewer.set(viewer(id)).unwrap();
            let binding = mount.content();
            let (doc, observed) = binding.observe(None);
            let sub = observed.subscribe(Key::Page(PageId(id)), &inbox);
            (binding, doc.unwrap(), sub)
        };
        let (a, first, _a) = attach(1);
        let (b, second, _b) = attach(2);
        assert!(Arc::ptr_eq(&first.view, &second.view));
        let send = |overlay| {
            let context = UpdateContext::Mounted {
                viewer: viewer(1),
                surface: "menu".into(),
                session: SessionId(1),
                mount: MountId(1),
                source: UpdateSource::Input,
            };
            let _ = host.reduce(overlay, context, |_| Ok(())).unwrap();
            inbox.due(Instant::now())
        };
        assert!(send(false).is_empty());
        assert_eq!(send(true), [(Key::Page(PageId(1)), Task::Render)]);
        let first = a.observe(None).0.unwrap();
        let second = b.observe(None).0.unwrap();
        assert!(Arc::ptr_eq(&first.view, &second.view));
        assert_eq!(first.post_effects.unwrap().as_slice().len(), 1);
        assert!(second.post_effects.unwrap().as_slice().is_empty());
    }

    #[test]
    fn memoized_declarations_share_only_equivalent_player_themes() {
        use forma_model::{CursorPalette, CursorStyle, Theme, ThemePreferences, View};
        use forma_runtime::{ConnectionId, PlayerId, Viewer};
        let day = Theme::light().with_cursor(CursorStyle {
            palette: CursorPalette::Dark,
            ..Default::default()
        });
        let program = Program::<bool, ()>::new(|| false, |_, (), _| {})
            .theme_preset("day", day.clone())
            .theme_for_viewer(|all_day, viewer| {
                if *all_day || viewer.player == PlayerId(1) {
                    ThemePreferences::preset("day")
                } else {
                    ThemePreferences::default()
                }
            })
            .screen(SurfaceSpec::memoized("page"), |_| {
                View::compose(|ctx| {
                    Ok(ctx
                        .node()
                        .bg_rgb(ctx.theme.color(forma_model::Color::Surface)))
                })
            });
        let host = ProgramHost::new(program, |_, never| match never {}).unwrap();
        let mount = |player| {
            let mount = host.mount("page".into(), Default::default(), Arc::clone(&host.initial));
            mount
                .viewer
                .set(Viewer {
                    player: PlayerId(player),
                    connection: ConnectionId(player as u64),
                })
                .unwrap();
            mount.content()
        };
        let (a, b, c) = (mount(1), mount(2), mount(3));
        let first = (a.read)(None).unwrap();
        let second = (b.read)(None).unwrap();
        let third = (c.read)(None).unwrap();
        assert!(!Arc::ptr_eq(&first.view, &second.view));
        assert!(Arc::ptr_eq(&second.view, &third.view));
        assert_ne!(first.view.style.appearance, second.view.style.appearance);
        assert_eq!(first.view.presentation.unwrap().cursor, day.cursor);
        host.state.replace(Store::new(true));
        let next = (b.read)(None).unwrap();
        assert_eq!(first.view.style.appearance, next.view.style.appearance);
        assert_eq!(next.view.presentation, first.view.presentation);
    }

    #[test]
    fn host_binds_pure_views_once_and_regular_views_per_read() {
        let builds = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&builds);
        let program = Program::new(
            || 0_u32,
            |n, (), _| {
                n.set(*n.read() + 1);
            },
        )
        .screen(SurfaceSpec::memoized("common"), move |n| {
            count.fetch_add(1, Ordering::Relaxed);
            forma_model::View::from_node(Node::text("label", n.to_string()).on_click(()))
        })
        .hud("regular", HudPlacement::default(), |_| {
            Visual::from_node(Node::new("item"))
        });
        let host = ProgramHost::new(program, |_, never| match never {}).unwrap();
        let open = || {
            host.mount(
                "common".into(),
                Default::default(),
                Arc::clone(&host.initial),
            )
        };
        let a = open();
        let b = open();
        let read = |mount: &Arc<super::super::ProgramMount<u32, (), _>>| {
            (mount.content().read)(None).unwrap()
        };
        let first = read(&a);
        let second = read(&b);
        assert!(Arc::ptr_eq(&first.view, &second.view));
        lock(&a.session).clone_from(&Arc::new({
            let mut s = Session::default();
            s.request_focus(NodeId::new("label"));
            s
        }));
        let focused = read(&a);
        assert!(!Arc::ptr_eq(&focused.view, &second.view));
        assert!(Arc::ptr_eq(&second.view, &read(&b).view));
        host.state.replace(Store::new(1));
        let next = read(&b);
        assert!(!Arc::ptr_eq(&first.view, &next.view));
        assert_eq!(builds.load(Ordering::Relaxed), 3);
    }
}
