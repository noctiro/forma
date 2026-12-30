//! Program snapshots are immutable between frames. Only an accepted event copies state.
//! Publication can retry a failed drawing without replaying an accepted message.
use super::drawing::{Panels, world_drawing};
use super::{ActionContext, EntryKind, Snapshot, Workbench, WorkbenchAction, drawing};
use forma_model::{Binding, EngineError, Node};
use forma_render::NativeDialogSpec;
use forma_runtime::world::WorldMount;
use forma_runtime::{
    Program, Store, SurfaceKind,
    driver::{AppDriver, Host, Requirement},
};
use std::sync::{Arc, Mutex};

// Snapshot clones reference one input authority. Move it out while invoking
// user code so reentrant calls fail closed instead of waiting on our lock.
type Advance<M> = dyn Fn(&mut WorldMount<M>, &mut super::WorkbenchShared) -> Result<(), EngineError>
    + Send
    + Sync;
struct WorldOwner<M>(Mutex<Option<WorldMount<M>>>, Option<Arc<Advance<M>>>);
impl<M: Send + 'static> super::WorldControl for WorldOwner<M> {
    fn deadline(&self) -> Option<std::time::Duration> {
        self.1.as_ref()?;
        self.0.lock().ok()?.as_ref()?.next_animation_deadline()
    }
    fn advance(&self, shared: &mut super::WorkbenchShared) -> Result<(), EngineError> {
        if let Some(advance) = &self.1 {
            advance(&mut self.take()?.1, shared)?;
        }
        Ok(())
    }
    fn revoke(&self, viewer: forma_runtime::Viewer) {
        if let Ok(mut owner) = self.take() {
            owner.1.revoke(viewer);
        }
    }
}
impl<M> WorldOwner<M> {
    fn take(&self) -> Result<Lease<'_, M>, EngineError> {
        let mount = self
            .0
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
            .ok_or(EngineError::InvalidState("world is busy"))?;
        Ok(Lease(self, mount))
    }
}
struct Lease<'a, M>(&'a WorldOwner<M>, WorldMount<M>);
impl<M> Drop for Lease<'_, M> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.0.lock() {
            *slot = Some(std::mem::take(&mut self.1));
        }
    }
}

fn read<S: 'static>(snapshot: &Snapshot) -> Result<&Store<S>, EngineError> {
    snapshot
        .store
        .downcast_ref()
        .ok_or(EngineError::InvalidState("unexpected program snapshot"))
}

impl Snapshot {
    fn audience(&self) -> &[Self] {
        self.batch
            .as_ref()
            .map_or_else(|| std::slice::from_ref(self), |b| &b.observers)
    }
    fn observer(
        &self,
        locale: Option<forma_i18n::Localizer>,
    ) -> forma_runtime::world::Observer<'_> {
        forma_runtime::world::Observer {
            viewer: self.viewer,
            session: &self.session,
            locale,
            accessibility: forma_model::Accessibility {
                reduced_motion: self.environment.reduced_motion,
                ..Default::default()
            },
        }
    }
    fn theme<S: 'static, M: 'static, E: 'static>(
        &self,
        program: &Program<S, M, E>,
        index: usize,
        model: &S,
    ) -> forma_model::Theme {
        let resolve = || {
            let surface = &program.surfaces()[index];
            let fallback = forma_model::ThemePreferences::default();
            let prefs = if let Some(sample) = &self.sample_preferences {
                sample
            } else if program.uses_viewer_theme(surface) {
                self.preferences
                    .get_or_init(|| program.preferences(surface, model, Some(self.viewer)))
            } else {
                &fallback
            };
            program.surface_theme(
                surface,
                prefs,
                forma_model::Accessibility {
                    reduced_motion: self.environment.reduced_motion,
                    ..Default::default()
                },
            )
        };
        let (cached, theme) = self.resolved.get_or_init(|| (index, resolve()));
        if *cached == index {
            theme.clone()
        } else {
            resolve()
        }
    }
}

type External<E> = dyn Fn(&mut ActionContext, E) -> Result<(), String> + Send + Sync;

struct Mount<S, M, E> {
    program: Arc<Program<S, M, E>>,
    external: Arc<External<E>>,
    index: usize,
}
type WorldUpdate<M> = dyn Fn(&mut ActionContext, M) -> Result<(), String> + Send + Sync;

fn world_entry(draw: super::drawing::WorldBuilder) -> (&'static str, EntryKind) {
    ("World", EntryKind::World(draw))
}

impl Workbench {
    /// Static declarations must be pure functions of the supplied environment.
    /// Use Workbench::program for changing business data and action bindings.
    /// Register a direct spatial declaration using the same renderer and ray
    /// dispatcher as a program. Use `world::panel` for a single canvas.
    pub fn world<M: Send + 'static>(
        self,
        id: impl Into<String>,
        title: impl Into<String>,
        build: impl for<'a> Fn(&'a crate::PreviewEnvironment) -> forma_runtime::WorldView<'a, M>
        + Send
        + Sync
        + 'static,
        on_action: impl Fn(&mut ActionContext, M) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        let index = self.registry.entries.len();
        let update: Arc<WorldUpdate<M>> = Arc::new(on_action);
        let action = Arc::clone(&update);
        let draw = world_drawing(
            move |snapshot, engine| {
                project_world(index, snapshot, None, Arc::clone(&update), |mount| {
                    let audience = snapshot.audience();
                    let themes: Vec<_> = audience.iter().map(Snapshot::direct_theme).collect();
                    let views: Vec<_> = audience
                        .iter()
                        .zip(&themes)
                        .map(|(s, theme)| {
                            let locale = s
                                .observer_catalog
                                .map(|c| c.select(&s.preference, &s.client_locale));
                            (s.observer(locale), theme)
                        })
                        .collect();
                    let base = crate::PreviewEnvironment::default();
                    mount.present_views_in(
                        1,
                        &views,
                        snapshot.world_clock,
                        |viewer| {
                            let source = audience
                                .iter()
                                .find(|s| Some(s.viewer) == viewer)
                                .map_or(&base, |s| &s.environment);
                            Ok(build(source))
                        },
                        engine,
                    )?;
                    Ok(())
                })
            },
            move |binding| {
                let action = Arc::clone(&action);
                WorkbenchAction(Arc::new(move |ctx| {
                    let response = binding.dispatch_in(
                        ctx.input(),
                        ctx.state.session.viewports(),
                        ctx.state.session.id(),
                    );
                    if let Some(message) =
                        forma_runtime::Session::apply_shared(&mut ctx.state.session, response)
                    {
                        action(ctx, message)?;
                    }
                    Ok(())
                }))
            },
        );
        let (group, kind) = world_entry(draw);
        let mut app = self.push_entry(id, title, group, kind);
        app.registry_mut().entries[index].appearance = Some(Arc::new(|s| Some(s.direct_theme())));
        app
    }
}

fn project_world<M: Send + 'static>(
    index: usize,
    snapshot: &Snapshot,
    advance: Option<Arc<Advance<M>>>,
    update: Arc<WorldUpdate<M>>,
    prepare: impl FnOnce(&mut WorldMount<M>) -> Result<(), EngineError>,
) -> Result<Panels<Node<Binding<M>>>, EngineError> {
    use crate::world::{Retained, WorldScene, WorldTarget};
    use forma_runtime::world::Visual;
    let viewer = snapshot.viewer;
    let now = snapshot.world_clock;
    let cache = || {
        snapshot
            .worlds
            .0
            .lock()
            .map_err(|_| EngineError::InvalidState("world cache unavailable"))
    };
    let create = || {
        Arc::new(WorldOwner(
            Mutex::new(Some(WorldMount::<M>::default())),
            advance,
        ))
    };
    let authority = if snapshot.sample_preferences.is_some() {
        create()
    } else {
        let mut owners = snapshot
            .mounts
            .lock()
            .map_err(|_| EngineError::InvalidState("world owners unavailable"))?;
        let owner = Arc::clone(owners.entry(index).or_insert_with(|| create()));
        let owner: Arc<dyn std::any::Any + Send + Sync> = owner;
        owner
            .downcast::<WorldOwner<M>>()
            .map_err(|_| EngineError::InvalidState("world type changed"))?
    };
    let mut lease = authority.take()?;
    let mount = &mut lease.1;
    if snapshot
        .batch
        .as_ref()
        .is_none_or(|b| b.prepared.get().is_none())
    {
        for observer in snapshot.audience() {
            mount.grant(observer.viewer);
        }
        prepare(mount)?;
        mount.sample_groups(now, |_, _| {})?;
        if let Some(batch) = &snapshot.batch {
            let _ = batch.prepared.set(());
        }
    }

    let (ticket, instance) = mount
        .presentation(viewer)
        .ok_or(EngineError::InvalidState("missing world presentation"))?;
    let pointer = cache()?
        .get(&index)
        .filter(|old| instance.captured().is_some() && old.ticket == ticket)
        .map(|old| Arc::clone(&old.pointer))
        .unwrap_or_default();
    let drop_preview = pointer.lock().ok().and_then(|p| *p).map(|ray| {
        let hit = instance.pick(viewer, ticket, ray);
        (
            forma_runtime::world::preview_position(ray, hit.map(|(_, h, _)| h.distance)),
            hit.is_some_and(|(_, _, n)| instance.accepts_drop(n)),
        )
    });
    let sample = instance.sample_revision();
    let held = instance.captured();
    let reused = cache()?
        .get_mut(&index)
        .filter(|old| snapshot.sample_preferences.is_none() && old.ticket == ticket)
        .and_then(|old| {
            if old.sample == sample && old.held == held && old.scene.drop_preview == drop_preview {
                return Some((Arc::clone(&old.scene), Arc::clone(&old.slots)));
            }
            Arc::get_mut(old)?.refresh(instance, drop_preview)
        });
    let (scene, slots) = if let Some(pair) = reused {
        pair
    } else {
        let mut slots = crate::world::ObjectSlots::default();
        let mut scene = WorldScene::indexed(instance, |id, i| {
            slots.objects.insert(id, i);
        })?;
        let mut names = Vec::with_capacity(instance.panels().len());
        for (id, _) in instance.panels() {
            let object = &scene.objects[slots.objects[&id]];
            slots.panels.insert(id, names.len());
            names.push(object.name.clone());
            slots.rects.push(
                object
                    .panel
                    .ok_or(EngineError::InvalidState("missing panel bounds"))?,
            );
        }
        slots.names = names.into();
        scene.drop_preview = drop_preview;
        (Arc::new(scene), Arc::new(slots))
    };
    let offsets = Arc::clone(&slots);
    // A ticket fixes panel order, bindings and appearance for this observer.
    let mut drawing = Default::default();
    let mut previous_pages = std::collections::HashMap::new();
    if snapshot.sample_preferences.is_none()
        && let Some(old) = cache()?.get(&index).filter(|old| old.ticket == ticket)
        && let (Some(stable), Some(pages)) = (old.reusable.get(), old.drawing.get())
    {
        if stable.iter().all(|s| *s) {
            drawing = Arc::clone(&old.drawing);
        } else {
            previous_pages.extend(
                stable
                    .iter()
                    .zip(pages)
                    .enumerate()
                    .filter(|(_, (s, _))| **s)
                    .map(|(i, (_, page))| (i, page.clone())),
            );
        }
    }
    let mut panels = Vec::new();
    if drawing.get().is_none() {
        for (page_index, (_, node)) in instance.panels().enumerate() {
            if let Some(Visual::Panel(panel, _)) = &node.visual {
                let [_, _, width, height] = slots.rects[page_index];
                if previous_pages.contains_key(&page_index) {
                    continue;
                }
                let content = panel.tree().clone().try_map_actions(|id| {
                    panel
                        .bindings()
                        .get(id)
                        .cloned()
                        .ok_or(EngineError::InvalidState("missing panel action"))
                })?;
                panels.push((
                    forma_model::Profile::new(width as u16, height as u16),
                    content,
                ));
            }
        }
    }
    let active = instance.is_active();

    drop(lease);
    let weak = Arc::downgrade(&authority);
    let cursor = Arc::clone(&pointer);
    let pick = Arc::new(move |ray| {
        let authority = weak.upgrade()?;
        let lease = authority.take().ok()?;
        let (current, instance) = lease.1.presentation(viewer)?;
        if current != ticket {
            return None;
        }
        let action = |cancel: bool, secondary: bool| {
            let update = Arc::clone(&update);
            WorkbenchAction(Arc::new(move |ctx| {
                use forma_runtime::world::Activation;
                let entry = ctx
                    .state
                    .worlds
                    .0
                    .lock()
                    .map_err(|_| "world cache unavailable")?
                    .get(&index)
                    .cloned()
                    .ok_or("world no longer active")?;
                let authority = entry
                    .mount
                    .downcast_ref::<WorldOwner<M>>()
                    .ok_or("world type changed")?;
                let mut lease = authority.take().map_err(|e| e.to_string())?;
                let next = &mut lease.1;
                if next.presentation(viewer).is_none_or(|(v, _)| v != ticket) {
                    return Err("stale world target".into());
                }
                if secondary {
                    let message = next
                        .presentation(viewer)
                        .and_then(|(_, i)| i.secondary(viewer, ticket, ray))
                        .ok_or("stale secondary target")?;
                    update(ctx, message)?;
                } else if cancel {
                    next.cancel_capture(viewer);
                } else if !next.try_activate(viewer, ticket, ray, |event| match event {
                    Activation::Press(m) | Activation::Drop(_, _, m) => update(ctx, m),
                    Activation::Pickup(_) => Ok(()),
                })? {
                    return Err("stale world target".into());
                }
                Ok(())
            }))
        };
        let target = instance.pick(viewer, ticket, ray);
        if instance.captured().is_some() {
            *cursor.lock().ok()? = Some(ray);
            return Some(WorldTarget::Captured {
                place: target
                    .filter(|(_, _, node)| instance.accepts_drop(node))
                    .map(|_| action(false, false)),
                cancel: action(true, false),
            });
        }
        let (id, hit, node) = target?;
        let primary = node.accepts_press().then(|| action(false, false));
        let secondary = node.accepts_secondary().then(|| action(false, true));
        if let (Some([x, y]), Some(offset)) = (hit.pixel, offsets.panels.get(&id)) {
            return Some(WorldTarget::Panel(
                *offset,
                [x as i32, y as i32],
                primary,
                secondary,
            ));
        }
        (primary.is_some() || secondary.is_some())
            .then_some(WorldTarget::Action(primary, secondary))
    });
    let owner = Arc::downgrade(&authority);
    let inspect = Arc::new(move |ray| {
        let active = owner.upgrade()?;
        let lease = active.take().ok()?;
        crate::world::inspect(&lease.1, viewer, ticket, ray)
    });
    let owner = Arc::downgrade(&authority);
    let cancel_capture = Arc::new(move || {
        if let Some(active) = owner.upgrade()
            && let Ok(mut lease) = active.take()
        {
            lease.1.cancel_capture(viewer);
        }
    });
    let mut retained = cache()?;
    let selected = retained
        .get(&index)
        .and_then(|prev| {
            let n = prev.selected.load(std::sync::atomic::Ordering::Relaxed);
            if prev.ticket == ticket {
                return Some(n);
            }
            let prior = prev.slots.names.get(n)?;
            slots.names.iter().position(|name| name == prior)
        })
        .unwrap_or_default();
    let previous_tracks = retained
        .get(&index)
        .and_then(|w| w.tracks.get().cloned())
        .unwrap_or_default();
    retained.insert(
        index,
        Arc::new(Retained {
            previous_tracks,
            tracks: Default::default(),
            reusable: Default::default(),
            previous_pages,
            scene,
            slots,
            sample,
            held,
            ticket,
            drawing,
            pointer,
            selected: selected.into(),
            active,
            cancel_capture,
            inspect,
            mount: authority,
            pick,
        }),
    );
    Ok(panels)
}
impl<S: Clone + Send + Sync + 'static, M: Send + 'static, E: 'static> Mount<S, M, E> {
    fn world(
        self: &Arc<Self>,
        snapshot: &Snapshot,
        state: &Store<S>,
        theme: &forma_model::Theme,
        engine: &forma_render::Engine<'_>,
    ) -> Result<Panels<Node<Binding<M>>>, EngineError> {
        let now = snapshot.world_clock;
        let surface = &self.program.surfaces()[self.index];
        let owner = Arc::clone(self);
        let advance = self.program.handles_world_animation().then(|| {
            let program = Arc::clone(&self.program);
            let id = surface.id().clone();
            let mount_id = forma_runtime::MountId(self.index as u64 + 1);
            Arc::new(
                move |mount: &mut WorldMount<M>, shared: &mut super::WorkbenchShared| {
                    mount.advance_program(&program, &id, mount_id, shared.tick_clock, |msg, ctx| {
                        let store = shared
                            .store
                            .downcast_ref::<Store<S>>()
                            .ok_or(EngineError::InvalidState("unexpected world store"))?;
                        let staged = store.stage(&program, msg, ctx)?;
                        if let Some(next) = staged.store {
                            shared.store = Arc::new(next);
                        }
                        Ok(staged.effects)
                    })
                },
            ) as Arc<Advance<M>>
        });
        project_world(
            self.index,
            snapshot,
            advance,
            Arc::new(move |ctx, message| owner.update(ctx, message)),
            |mount| {
                let observers: Vec<_> = snapshot
                    .audience()
                    .iter()
                    .map(|s| {
                        s.observer(
                            self.program
                                .localizer(surface, &s.preference, &s.client_locale),
                        )
                    })
                    .collect();
                if snapshot.sample_preferences.is_some() {
                    mount.present_views(
                        1,
                        &[(
                            observers
                                .into_iter()
                                .next()
                                .ok_or(EngineError::InvalidState("missing sample observer"))?,
                            theme,
                        )],
                        now,
                        |_| surface.world_view_for(state.model(), theme),
                    )?;
                } else {
                    mount.present_in(
                        &self.program,
                        surface.id().as_str(),
                        state,
                        &observers,
                        now,
                        engine,
                    )?;
                }
                Ok(())
            },
        )
    }
    fn resolve(
        self: &Arc<Self>,
        snapshot: &Snapshot,
        tracker: &forma_runtime::Tracker,
    ) -> Result<Node<Binding<M>>, EngineError> {
        let state = read::<S>(snapshot)?;
        let surface = &self.program.surfaces()[self.index];
        let theme = snapshot.theme(&self.program, self.index, state.model());
        let node = surface.compose_localized(
            tracker.read(state.model()),
            &theme,
            &snapshot.session,
            Some(snapshot.viewer),
            self.program
                .localizer(surface, &snapshot.preference, &snapshot.client_locale),
        )?;
        if let SurfaceKind::Hud(layout) = surface.kind() {
            layout.place(node)
        } else {
            Ok(node)
        }
    }

    fn update(self: &Arc<Self>, ctx: &mut ActionContext, message: M) -> Result<(), String> {
        let surface = &self.program.surfaces()[self.index];
        let context = AppDriver::context(
            surface,
            ctx.state.viewer,
            ctx.state.mount,
            ctx.state.session.id(),
            ctx.input(),
        );
        let forma_runtime::StagedUpdate { store, effects } = AppDriver::stage(
            read::<S>(&ctx.state).map_err(|e| e.to_string())?,
            &self.program,
            message,
            context,
            |error| error.to_string(),
            |requirement| match requirement {
                Requirement::Active => Ok(()),
                Requirement::Push => ctx
                    .push_check
                    .as_ref()
                    .map(|_| ())
                    .map_err(ToString::to_string),
                Requirement::Delay(delay) => ctx
                    .elapsed
                    .checked_add(delay)
                    .map(|_| ())
                    .ok_or_else(|| "deadline exceeds clock range".to_owned()),
            },
        )?;
        if let Some(state) = store {
            ctx.state.set_store(Arc::new(state));
        }
        if let Some(batch) = &mut ctx.batch {
            ctx.navigating = effects.navigates();
            let mount = Arc::clone(self);
            let input = ctx.input.clone();
            batch.push(Box::new(move |ctx| {
                ctx.input = input;
                mount.execute(ctx, effects)
            }));
        } else if let Err(error) = self.execute(ctx, effects) {
            // Validation has succeeded. The accepted store and delivered prefix
            // survive a host failure, and publication never replays this batch.
            ctx.status(error);
        }
        Ok(())
    }

    fn execute(
        self: &Arc<Self>,
        ctx: &mut ActionContext,
        effects: forma_runtime::Effects<M, E>,
    ) -> Result<(), String> {
        AppDriver::deliver(effects, &mut PreviewHost { mount: self, ctx })
    }

    fn bind(self: &Arc<Self>, binding: Binding<M>) -> WorkbenchAction {
        let mount = Arc::clone(self);
        WorkbenchAction(Arc::new(move |ctx| {
            let response = binding.dispatch_in(
                ctx.input(),
                ctx.state.session.viewports(),
                ctx.state.session.id(),
            );
            if let Some(message) =
                forma_runtime::Session::apply_shared(&mut ctx.state.session, response)
            {
                mount.update(ctx, message)?;
            }
            Ok(())
        }))
    }

    fn entry(self: &Arc<Self>, kind: SurfaceKind) -> (&'static str, EntryKind) {
        let view = || {
            let build = Arc::clone(self);
            let bind = Arc::clone(self);
            drawing(
                move |state, _, tracker| build.resolve(state, tracker),
                move |action| bind.bind(action),
            )
        };
        match kind {
            SurfaceKind::World => {
                let build = Arc::clone(self);
                let bind = Arc::clone(self);
                world_entry(world_drawing(
                    move |snapshot, engine| {
                        let state = read::<S>(snapshot)?;
                        let theme = snapshot.theme(&build.program, build.index, state.model());
                        build.world(snapshot, state, &theme, engine)
                    },
                    move |action| bind.bind(action),
                ))
            }
            SurfaceKind::Screen => ("Screens", EntryKind::Screen(view())),
            SurfaceKind::Hud(_) => ("HUD", EntryKind::Hud(view())),
            SurfaceKind::NativeDialog(mode) => {
                let mount = Arc::clone(self);
                (
                    "Native dialogs",
                    EntryKind::NativeDialog(Arc::new(move |snapshot| {
                        let spec = NativeDialogSpec::new(
                            mode.clone(),
                            mount
                                .resolve(snapshot, &forma_runtime::Tracker::default())?
                                .map_actions(|binding| mount.bind(binding)),
                        );
                        Ok(spec)
                    })),
                )
            }
            SurfaceKind::NativeForm => {
                let fields = Arc::clone(self);
                let submit = Arc::clone(self);
                (
                    "Native forms",
                    EntryKind::NativeForm(
                        Arc::new(move |snapshot| {
                            let state = read::<S>(snapshot)?;
                            fields.program.surfaces()[fields.index]
                                .fields_localized(
                                    state.model(),
                                    Some(snapshot.viewer),
                                    fields
                                        .program
                                        .localizer(
                                            &fields.program.surfaces()[fields.index],
                                            &snapshot.preference,
                                            &snapshot.client_locale,
                                        )
                                        .unwrap_or_default(),
                                )
                                .ok_or(EngineError::InvalidState("missing form"))
                        }),
                        Arc::new(move |ctx, values| {
                            if let Some(message) =
                                submit.program.surfaces()[submit.index].submit(values)
                            {
                                submit.update(ctx, message)?;
                            }
                            Ok(())
                        }),
                    ),
                )
            }
        }
    }
}

impl Workbench {
    /// Mount the same program used by a game host. All entries share its model.
    ///
    /// # Errors
    ///
    /// Rejects duplicate or empty surface identifiers.
    pub fn program<S: Clone + Send + Sync + 'static, M: Send + 'static>(
        title: impl Into<String>,
        program: Program<S, M>,
    ) -> Result<Self, EngineError> {
        Self::program_with(title, program, |_, never| match never {})
    }

    /// Supply a deterministic preview implementation for application-specific effects.
    ///
    /// # Errors
    ///
    /// Rejects duplicate or empty surface identifiers.
    pub fn program_with<S: Clone + Send + Sync + 'static, M: Send + 'static, E: 'static>(
        title: impl Into<String>,
        program: Program<S, M, E>,
        external: impl Fn(&mut ActionContext, E) -> Result<(), String> + Send + Sync + 'static,
    ) -> Result<Self, EngineError> {
        program.validate()?;
        let external: Arc<External<E>> = Arc::new(external);
        let program = Arc::new(program);
        let mut workbench = Self::new(title).players(2);
        for &hook in program.resource_hooks() {
            workbench = workbench.configure_atlas(hook);
        }
        workbench.registry_mut().catalog = program.catalog();
        let appearance = Arc::clone(&program);
        workbench.registry_mut().observer_theme = Some(Arc::new(move |s| {
            let state = read::<S>(s).ok()?;
            let prefs = s
                .sample_preferences
                .clone()
                .unwrap_or_else(|| appearance.viewer_preferences(state.model(), s.viewer));
            Some(appearance.resolve_theme(&prefs))
        }));
        workbench.registry_mut().post_resources = program
            .surfaces()
            .iter()
            .flat_map(|s| s.post_resources())
            .cloned()
            .collect();
        let viewer_themes = program
            .surfaces()
            .iter()
            .any(|s| program.uses_viewer_theme(s));
        for (preset, theme) in std::iter::once((None, program.appearance())).chain(
            program
                .theme_presets()
                .iter()
                .map(|(id, t)| (Some(id.clone()), t)),
        ) {
            if !viewer_themes && preset.is_none() {
                continue;
            }
            let id = preset.as_ref().map_or("default", |id| id.0.as_ref());
            let base = theme.accessibility();
            for (suffix, high_contrast, reduced_motion) in [
                ("", false, false),
                ("/contrast", true, false),
                ("/reduced", false, true),
                ("/contrast/reduced", true, true),
            ] {
                if (high_contrast && (!viewer_themes || base.high_contrast))
                    || (reduced_motion && base.reduced_motion)
                {
                    continue;
                }
                workbench.registry_mut().theme_samples.push((
                    format!("{id}{suffix}"),
                    forma_model::ThemePreferences {
                        preset: preset.clone(),
                        accessibility: forma_model::Accessibility {
                            high_contrast,
                            reduced_motion,
                        },
                        ..Default::default()
                    },
                ));
            }
        }
        workbench.initial = Snapshot::new(program.store());
        workbench.registry_mut().samples = program
            .samples()
            .iter()
            .map(|s| Snapshot::new(Store::new(s.clone())))
            .collect();
        for sample in program.viewport_samples() {
            let mut session = forma_runtime::Session::sample();
            session.scroll_to(sample.viewport.clone(), sample.position.clone());
            let mut state = Snapshot::new(Store::new(sample.model.clone()));
            state.session = Arc::new(session);
            workbench
                .registry_mut()
                .viewport_samples
                .push((sample.surface.to_string(), state));
        }
        if !program.static_layers().is_empty() {
            let theme = Arc::new(program.appearance().clone());
            workbench.registry_mut().layers.extend(
                program
                    .static_layers()
                    .iter()
                    .map(|(target, draw)| (target.clone(), *draw, Arc::clone(&theme))),
            );
        }
        for (index, surface) in program.surfaces().iter().enumerate() {
            let mount = Arc::new(Mount {
                program: Arc::clone(&program),
                external: Arc::clone(&external),
                index,
            });
            let (group, kind) = mount.entry(surface.kind());
            let id = surface.id().as_str();
            workbench = workbench.push_entry(id, id, group, kind);
            let entry = &mut workbench.registry_mut().entries[index];
            entry.personal = matches!(surface.kind(), SurfaceKind::World)
                || surface.is_personal()
                || program.uses_viewer_theme(surface);
            if matches!(entry.kind, EntryKind::Screen(_) | EntryKind::Hud(_))
                && !entry.personal
                && !surface.has_post_effects()
            {
                entry.delta = Some(|snapshot| {
                    let store = read::<S>(snapshot).ok()?;
                    Some((store.revision(), store.changes()))
                });
            }
            if surface.has_post_effects() {
                let effects = Arc::clone(&program);
                entry.post_effects = Some(Arc::new(move |snapshot| {
                    let surface = &effects.surfaces()[index];
                    let Ok(store) = read::<S>(snapshot) else {
                        return Default::default();
                    };
                    let theme = snapshot.theme(&effects, index, store.model());
                    let fallback = forma_model::ThemePreferences::default();
                    surface.post_effects(
                        store.model(),
                        forma_runtime::ScreenContext {
                            viewer: snapshot.viewer,
                            preferences: snapshot.preferences.get().unwrap_or(&fallback),
                            accessibility: theme.accessibility(),
                        },
                    )
                }));
            }
            let appearance = Arc::clone(&program);
            entry.appearance = Some(Arc::new(move |snapshot| {
                let state = read::<S>(snapshot).ok()?;

                Some(snapshot.theme(&appearance, index, state.model()))
            }));
        }
        Ok(workbench)
    }
}

struct PreviewHost<'a, S, M, E> {
    mount: &'a Arc<Mount<S, M, E>>,
    ctx: &'a mut ActionContext,
}
impl<S: Clone + Send + Sync + 'static, M: Send + 'static, E: 'static> Host<M, E>
    for PreviewHost<'_, S, M, E>
{
    type Error = String;
    fn edit(&mut self, change: impl FnOnce(&mut forma_runtime::Session)) {
        change(Arc::make_mut(&mut self.ctx.state.session))
    }
    fn locale(&mut self, pref: forma_i18n::LocalePreference) -> Result<(), String> {
        self.ctx.state.preference = pref;
        Ok(())
    }
    fn open(&mut self, id: forma_runtime::SurfaceId) -> Result<(), String> {
        self.ctx.open_page(id.to_string());
        Ok(())
    }
    fn back(&mut self) -> Result<(), String> {
        self.ctx.back();
        Ok(())
    }
    fn close(&mut self) -> Result<(), String> {
        self.ctx.close_page();
        Ok(())
    }
    fn schedule(
        &mut self,
        timers: impl Iterator<Item = (std::time::Duration, M)>,
    ) -> Result<(), String> {
        for (delay, msg) in timers {
            let mount = Arc::clone(self.mount);
            self.ctx
                .scheduled
                .push((delay, Box::new(move |ctx| mount.update(ctx, msg))));
        }
        Ok(())
    }
    fn external(&mut self, effect: E) -> Result<std::ops::ControlFlow<()>, String> {
        if let Err(error) = (self.mount.external)(self.ctx, effect) {
            self.ctx.navigation = None;
            return Err(error);
        }
        Ok(if self.ctx.navigation.is_some() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        })
    }
}
