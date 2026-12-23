use super::{
    backend::{self, Backend, Display, Error, Painter},
    canvas::{Drag, PressSource},
    data::{Info, Snapshot},
    element, parse, preference, system_motion,
};
use crate::{
    PreviewDownload,
    protocol::{InputRequest, Request},
};
use forma_runtime::WindowId;
use futures_channel::mpsc::{Receiver, Sender};
use futures_util::StreamExt;
use leptos::prelude::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::HtmlElement;

pub(super) enum Command {
    Repaint,
    Input(Request),
    Pointer,
    Download(PreviewDownload, u64),
    Sync,
    Tick(u64),
    Retry { recover: bool },
}

// Only a fully painted snapshot accepts input. A failed same-connection
// publication can keep its last frame on screen, but a handoff cannot.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Delivery {
    Ready,
    Pending { isolated: bool },
    Failed { isolated: bool },
}

impl Delivery {
    fn accepts(self, command: &Command) -> bool {
        match command {
            Command::Retry { .. } => self.failed(),
            _ => self.ready(),
        }
    }

    pub fn ready(self) -> bool {
        self == Self::Ready
    }

    pub fn isolated(self) -> bool {
        matches!(
            self,
            Self::Pending { isolated: true } | Self::Failed { isolated: true }
        )
    }

    pub fn failed(self) -> bool {
        matches!(self, Self::Failed { .. })
    }
}

// An input can consume time without publishing a frame. Its next tick is still
// due relative to the last publication, including across visibility changes.
#[derive(Clone, Copy)]
struct FrameClock {
    published: f64,
    sampled: f64,
}

#[derive(Clone, Copy)]
pub(super) struct Ui {
    pub viewport: RwSignal<crate::PreviewViewport>,
    pub requested_viewport: StoredValue<crate::PreviewViewport>,
    pub carriers: RwSignal<bool>,
    pub cameras: StoredValue<HashMap<(usize, usize), (u64, super::world::Camera)>>,
    pub drafts: StoredValue<HashMap<WindowId, (usize, forma_model::FormValues)>>,
    pub delivery: RwSignal<Delivery>,
    tick_pending: RwSignal<bool>,
    clock: StoredValue<Option<FrameClock>>,
    pub info: StoredValue<Info>,
    pub snapshot: RwSignal<Arc<Snapshot>>,
    pub entry: Memo<usize>,
    sender: StoredValue<Sender<(WindowId, Command)>>,
    pointer: StoredValue<Option<Request>>,
    pub paused: RwSignal<bool>,
    pub steps: RwSignal<u64>,
    revision: RwSignal<u64>,
    sync_pending: StoredValue<bool>,
    remote_failure: StoredValue<bool>,
    deferred_motion: StoredValue<Option<bool>>,
    audio: StoredValue<super::audio::Synth, LocalStorage>,
    pub palette_revision: RwSignal<u32>,
    pub visible: RwSignal<bool>,
    pub picking: RwSignal<bool>,
    pub drag: RwSignal<Option<Drag>>,
    pub selected: RwSignal<String>,
    pub collapsed: RwSignal<HashSet<String>>,
    pub point: RwSignal<Option<[f32; 2]>>,
    pub cursor_mode: RwSignal<super::cursor::Mode>,
    pub cursor_rtt_ms: RwSignal<u16>,
    pub cursor_offset: RwSignal<f32>,
    pub pressed: RwSignal<Option<PressSource>>,
    pub damage: RwSignal<bool>,
    pub focus_ring: RwSignal<bool>,
    pub regions: RwSignal<bool>,
    pub motion: RwSignal<bool>,
    pub cutoff: RwSignal<bool>,
    pub submitting: RwSignal<bool>,
    pub history: RwSignal<VecDeque<String>>,
    pub timing: RwSignal<f64>,
    pub error: RwSignal<Option<String>>,
}

impl Ui {
    pub fn new(info: Info, snapshot: Snapshot, sender: Sender<(WindowId, Command)>) -> Self {
        let motion = RwSignal::new(snapshot.host_reduced_motion);
        let paused = RwSignal::new(snapshot.paused);
        let cutoff = RwSignal::new(preference("cutoff").as_deref() != Some("0"));
        let viewport = preference("viewport")
            .as_deref()
            .and_then(crate::PreviewViewport::parse)
            .unwrap_or_default();
        let snapshot = RwSignal::new(Arc::new(snapshot));
        Self {
            cameras: StoredValue::new(HashMap::new()),
            drafts: StoredValue::new(HashMap::new()),
            delivery: RwSignal::new(Delivery::Pending { isolated: false }),
            tick_pending: RwSignal::new(false),
            clock: StoredValue::new(None),
            info: StoredValue::new(info),
            motion,
            cutoff,
            snapshot,
            entry: Memo::new(move |_| snapshot.with(|s| s.entry)),
            sender: StoredValue::new(sender),
            pointer: StoredValue::new(None),
            viewport: RwSignal::new(viewport),
            requested_viewport: StoredValue::new(viewport),
            carriers: RwSignal::new(false),
            revision: RwSignal::new(0),
            sync_pending: StoredValue::new(false),
            remote_failure: StoredValue::new(false),
            deferred_motion: StoredValue::new(None),
            audio: StoredValue::new_local(super::audio::Synth::default()),
            paused,
            steps: RwSignal::new(0),
            palette_revision: RwSignal::new(0),
            visible: RwSignal::new(!document().hidden()),
            picking: RwSignal::new(false),
            drag: RwSignal::new(None),
            selected: RwSignal::new(String::new()),
            collapsed: RwSignal::new(HashSet::new()),
            point: RwSignal::new(None),
            cursor_mode: RwSignal::new(super::cursor::Mode::Game),
            cursor_rtt_ms: RwSignal::new(0),
            cursor_offset: RwSignal::new(0.),
            pressed: RwSignal::new(None),
            damage: RwSignal::new(false),
            focus_ring: RwSignal::new(false),
            regions: RwSignal::new(preference("regions").as_deref() == Some("1")),
            submitting: RwSignal::new(false),
            history: RwSignal::new(VecDeque::new()),
            timing: RwSignal::new(0.),
            error: RwSignal::new(None),
        }
    }

    fn sample_time(self) -> u32 {
        let mut clock = self.clock.write_value();
        let Some(clock) = clock.as_mut() else {
            return 0;
        };
        let elapsed = (now() - clock.sampled) as u32;
        clock.sampled += f64::from(elapsed);
        elapsed
    }

    fn display(self) -> Display {
        Display {
            viewport: self.requested_viewport.get_value(),
            options: crate::PreviewRasterOptions {
                carrier_grid: self.carriers.get_untracked(),
                world_alpha_cutoff: self.cutoff.get_untracked(),
            },
        }
    }

    fn commit_display(self, display: Display) {
        if self.viewport.get_untracked() != display.viewport {
            self.cancel_gesture();
            self.viewport.set(display.viewport);
            super::save("viewport", display.viewport.label());
        }
    }

    pub fn title(self) -> String {
        let entry = self.entry.get();
        self.info.with_value(|info| {
            info.entries
                .get(entry)
                .map_or(&info.title, |e| &e.title)
                .clone()
        })
    }

    /// Copy a field only when it changes, without keeping an entire old frame alive.
    pub fn field<T>(self, select: fn(&Snapshot) -> &T) -> Memo<T>
    where
        T: Clone + PartialEq + Send + Sync + 'static,
    {
        Memo::new_owning(move |previous: Option<T>| {
            self.snapshot.with(|s| {
                let current = select(s);
                if let Some(old) = previous
                    && old == *current
                {
                    (old, false)
                } else {
                    (current.clone(), true)
                }
            })
        })
    }

    pub fn send(self, command: Command) {
        let delivery = self.delivery.get_untracked();
        if !delivery.accepts(&command) {
            return;
        }
        let window = self.snapshot.with_untracked(|s| s.window_id());
        if let Err(error) = self.sender.write_value().try_send((window, command)) {
            let message = if error.is_full() {
                "Preview is busy. Try again."
            } else {
                "Preview stopped."
            };
            match error.into_inner().1 {
                Command::Tick(_) => self.tick_pending.set(false),
                Command::Pointer => self.pointer.set_value(None),
                Command::Sync => self.sync_pending.set_value(false),
                Command::Input(Request::Submit { .. } | Request::Cancel { .. }) => {
                    self.submitting.set(false)
                }
                _ => {}
            }
            self.fail(message.into());
        }
    }

    pub fn input(self, request: Request) {
        if matches!(
            request,
            Request::Drag {
                phase: forma_model::DragPhase::End | forma_model::DragPhase::Cancel,
                ..
            }
        ) {
            self.pointer.set_value(None);
        }
        self.send(Command::Input(request));
    }

    // Only the latest hover matters. Keep one pending sample even if an HTTP
    // paint spans several animation frames. Clicks and scrolls stay ordered.
    pub fn hover(self, request: Request) {
        if self.delivery.get_untracked().ready()
            && self.pointer.write_value().replace(request).is_none()
        {
            request_animation_frame(move || self.send(Command::Pointer));
        }
    }

    pub fn log(self, value: String) {
        self.history.update(|items| {
            if items.front() != Some(&value) {
                items.push_front(value);
                items.truncate(30);
            }
        });
    }

    // A replaced window or invalidated target has already lost its host capture.
    pub(super) fn clear_pointer(self) -> Option<Drag> {
        self.point.set(None);
        self.pointer.set_value(None);
        super::canvas::release_capture(self)
    }

    fn reject_gesture(self) {
        // Press feedback can already be live when a drag start goes stale.
        super::canvas::release_feedback(self);
        self.clear_pointer();
    }

    fn isolate(self) {
        if !self.delivery.get_untracked().isolated() {
            self.snapshot
                .with_untracked(|s| super::form::save_draft(self, s));
        }
        self.delivery.set(Delivery::Pending { isolated: true });
        self.clear_pointer();
        self.selected.update(String::clear);
        self.collapsed.update(HashSet::clear);
        self.picking.set(false);
        self.history.update(VecDeque::clear);
        self.error.set(None);
        clear_image();
        self.audio.write_value().stop();
    }

    fn freeze(self, message: String) {
        let isolated = self.delivery.get_untracked().isolated();
        self.delivery.set(Delivery::Failed { isolated });
        if isolated {
            clear_image();
        }
        self.clear_pointer();
        self.audio.write_value().stop();
        self.clock.set_value(None);
        self.submitting.set(false);
        // Native controls update their own DOM state before firing change.
        // Restore the committed selection while retaining the requested resize.
        if let Some(select) = element::<web_sys::HtmlSelectElement>("viewport") {
            select.set_value(self.viewport.get_untracked().label());
        }
        self.motion
            .set(self.snapshot.with_untracked(|s| s.host_reduced_motion));
        self.fail(message);
    }

    fn fail(self, message: String) {
        self.log(format!("Error · {message}"));
        self.error.set(Some(message));
    }
}

fn clear_image() {
    if let Some(image) = element::<web_sys::HtmlCanvasElement>("image") {
        image.set_width(0);
    }
}

fn now() -> f64 {
    window().performance().map_or(0., |clock| clock.now())
}

pub(super) fn observe(ui: Ui, client: u64) {
    if let Ok(Some(query)) = window().match_media("(prefers-reduced-motion: reduce)") {
        let handler = Closure::<dyn Fn()>::new(move || {
            if preference("motion").is_none() {
                let reduced = system_motion();
                if ui.delivery.get_untracked().ready() {
                    ui.input(Request::Motion { reduced });
                } else {
                    ui.deferred_motion.set_value(Some(reduced));
                }
            }
        });
        query.set_onchange(Some(handler.into_js_value().unchecked_ref()));
    }
    Effect::new(move |_| {
        if ui.delivery.get().ready()
            && let Some(reduced) = ui.deferred_motion.write_value().take()
            && reduced != ui.motion.get_untracked()
        {
            ui.input(Request::Motion { reduced });
        }
    });
    let visible = ui.visible;
    let mut hidden_at = None;
    let handler = Closure::<dyn FnMut()>::new(move || {
        if document().hidden() {
            hidden_at = Some(now());
            ui.cancel_gesture();
        } else if let Some(since) = hidden_at.take()
            && let Some(clock) = ui.clock.write_value().as_mut()
        {
            let hidden = now() - since;
            clock.published += hidden;
            clock.sampled += hidden;
        }
        visible.set(!document().hidden());
    });
    document().set_onvisibilitychange(Some(handler.into_js_value().unchecked_ref()));
    if client != 0 {
        watch_server(ui, client);
        return;
    }
    Effect::new(move |_| {
        let (revision, next) = ui.snapshot.with(|s| (s.visual_revision, s.wake_ms()));
        let Some(delay) = next.filter(|_| !ui.paused.get() && ui.delivery.get().ready()) else {
            ui.clock.set_value(None);
            return;
        };
        if !visible.get() || ui.tick_pending.get() {
            return;
        }
        let start = ui
            .clock
            .write_value()
            .get_or_insert_with(|| {
                let start = now();
                FrameClock {
                    published: start,
                    sampled: start,
                }
            })
            .published;
        // Waking before the deadline can publish an unchanged frame and then
        // immediately schedule the remaining few milliseconds again.
        let wait = (start + f64::from(delay) - now()).ceil() as u64;
        if let Ok(timer) = set_timeout_with_handle(
            move || {
                if ui.delivery.get_untracked().ready() && !ui.tick_pending.get_untracked() {
                    ui.tick_pending.set(true);
                    ui.send(Command::Tick(revision));
                }
            },
            Duration::from_millis(wait),
        ) {
            on_cleanup(move || timer.clear());
        }
    });
}

// An SSE subscription counts as an active viewer. Drop it when the document
// goes into the background, retaining the boot ID across reconnections.
struct Subscription(web_sys::EventSource);

impl Drop for Subscription {
    fn drop(&mut self) {
        self.0.close();
    }
}

fn watch_server(ui: Ui, client: u64) {
    let boot = StoredValue::new(None::<String>);
    Effect::new(move |_: Option<Option<Subscription>>| {
        if !ui.visible.get() {
            return None;
        }
        let source = web_sys::EventSource::new(&format!("/api/events?client={client}")).ok()?;
        let handler =
            Closure::<dyn Fn(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
                if document().hidden() {
                    return;
                }
                let Some(data) = event.data().as_string() else {
                    return;
                };
                match event.type_().as_str() {
                    "boot" => {
                        if boot.with_value(|old| old.as_ref().is_some_and(|id| id != &data)) {
                            let _ = window().location().reload();
                        }
                        boot.set_value(Some(data));
                    }
                    "revision" => {
                        if let Ok(revision) = data.parse() {
                            ui.revision.set(revision);
                            if ui.remote_failure.get_value() && ui.delivery.get_untracked().failed()
                            {
                                ui.send(Command::Retry { recover: false });
                            }
                        }
                    }
                    "failed" => {
                        if let Ok(connection) = data.parse::<u64>() {
                            if ui.snapshot.with_untracked(|s| s.connection != connection) {
                                ui.isolate();
                            }
                            ui.remote_failure.set_value(true);
                            ui.freeze("The server could not publish this frame.".into());
                        }
                    }
                    _ => {}
                }
            });
        let callback = handler.into_js_value();
        let subscription = Subscription(source);
        for event in ["boot", "revision", "failed"] {
            subscription
                .0
                .add_event_listener_with_callback(event, callback.unchecked_ref())
                .ok()?;
        }
        Some(subscription)
    });
    // A slow reader needs one wake-up for the newest revision. An input's own
    // event often arrives before the HTTP response and needs no second fetch.
    Effect::new(move |_| {
        if ui.visible.get()
            && ui.delivery.get().ready()
            && ui.revision.get() > ui.snapshot.with(|s| s.visual_revision)
            && !ui.sync_pending.get_value()
        {
            ui.sync_pending.set_value(true);
            ui.send(Command::Sync);
        }
    });
}

pub(super) async fn run(
    mut backend: impl Backend,
    ui: Ui,
    mut queue: Receiver<(WindowId, Command)>,
) {
    let mut painter = Painter::default();
    let initial = ui.snapshot.get_untracked();
    let start = now();
    let display = ui.display();
    match painter
        .paint(&mut backend, &initial, true, display, ui.delivery)
        .await
    {
        Ok(()) if !ui.delivery.get_untracked().failed() => {
            ui.delivery.set(Delivery::Ready);
            if initial.form.is_some() {
                focus_form(ui, initial.window_id());
            }
        }
        Ok(()) => {}
        Err(Error::Conflict) => {
            if let Err(error) = update(&mut backend, &mut painter, ui, &initial, None).await {
                ui.freeze(error);
            }
        }
        Err(Error::Failed(message)) => ui.freeze(message),
    }
    ui.timing.set(now() - start);
    drop(initial);

    while let Some((window, command)) = queue.next().await {
        let current = ui.snapshot.get_untracked();
        let delivery = ui.delivery.get_untracked();
        let tick = matches!(command, Command::Tick(_));
        let sync = matches!(command, Command::Sync);
        if sync {
            ui.sync_pending.set_value(false);
        }
        if (!sync && window != current.window_id()) || !delivery.accepts(&command) {
            if tick {
                ui.tick_pending.set(false);
            }
            continue;
        }
        let request = match command {
            Command::Retry { recover } => {
                ui.delivery.set(Delivery::Pending {
                    isolated: delivery.isolated(),
                });
                // A peer may have recovered the session already. Only an
                // explicit retry should release this document's gesture.
                (recover && !delivery.isolated()).then_some(Request::Recover {})
            }
            Command::Sync => {
                if document().hidden() || ui.revision.get_untracked() <= current.visual_revision {
                    continue;
                }
                None
            }
            Command::Repaint => {
                let display = ui.display();
                match painter
                    .paint(&mut backend, &current, true, display, ui.delivery)
                    .await
                {
                    Ok(()) => {
                        if ui.delivery.get_untracked().ready() {
                            ui.commit_display(display);
                        }
                        continue;
                    }
                    Err(Error::Failed(message)) => {
                        ui.freeze(message);
                        continue;
                    }
                    Err(Error::Conflict) => None,
                }
            }
            Command::Download(item, revision) => {
                if revision != current.visual_revision {
                    ui.fail("The preview changed. Select the download again.".into());
                    continue;
                }
                match backend::download(&backend, &item, &current).await {
                    Ok(()) => continue,
                    Err(Error::Failed(message)) => {
                        ui.fail(message);
                        continue;
                    }
                    Err(Error::Conflict) => None,
                }
            }
            Command::Tick(revision) => {
                if ui.paused.get_untracked()
                    || revision != current.visual_revision
                    || current.wake_ms().is_none()
                    || document().hidden()
                {
                    ui.tick_pending.set(false);
                    continue;
                }
                // Sample on consumption. A stale or rejected timer never consumes
                // time, and no second advance can queue while this one paints.
                let millis = ui.sample_time();
                Some(Request::Advance { millis })
            }
            Command::Pointer => {
                let Some(request) = ui.pointer.write_value().take() else {
                    continue;
                };
                if ui.picking.get_untracked()
                    || (ui.drag.with_untracked(Option::is_some)
                        && !matches!(request, Request::Drag { .. }))
                {
                    continue;
                }
                Some(request)
            }
            Command::Input(request) => Some(request),
        };
        let wheel = matches!(request, Some(Request::Hover { scroll, .. }) if scroll != [0, 0]);
        let form = matches!(
            request,
            Some(Request::Submit { .. } | Request::Cancel { .. })
        );
        // The session validates queued wheels against its authoritative hit map.
        if !wheel
            && request
                .as_ref()
                .and_then(Request::generation)
                .is_some_and(|g| g != current.generation)
        {
            if form {
                ui.submitting.set(false);
            }
            if matches!(request, Some(Request::Drag { .. })) {
                ui.reject_gesture();
            }
            continue;
        }
        let start = now();
        let result = update(&mut backend, &mut painter, ui, &current, request).await;
        if tick {
            ui.tick_pending.set(false);
        }
        if form {
            ui.submitting.set(false);
        }
        match result {
            Ok(UpdateOutcome::Unchanged) => {}
            Ok(UpdateOutcome::Published) => {
                let next = ui.snapshot.get_untracked();
                if let Err(error) = ui
                    .audio
                    .write_value()
                    .update(next.connection, next.notes.as_ref())
                {
                    ui.fail(format!("Audio unavailable ({})", backend::js_error(&error)));
                } else {
                    ui.error.set(None);
                }
                ui.timing.set(now() - start);
            }
            Err(error) => {
                ui.freeze(error);
            }
        }
    }
}

enum UpdateOutcome {
    Unchanged,
    Published,
}

// A stale input or pixel read falls back to a fresh publication. The command
// that produced it is consumed once, even if it had external side effects.
async fn update<B: Backend>(
    backend: &mut B,
    painter: &mut Painter,
    ui: Ui,
    current: &Snapshot,
    request: Option<Request>,
) -> Result<UpdateOutcome, String> {
    let mut activated = match request {
        Some(Request::Dispatch { index, .. } | Request::Press { index, .. }) => current.node(index),
        _ => None,
    };
    let retry = !ui.delivery.get_untracked().ready();
    let mut force = retry;
    let mut received = None;
    if let Some(request) = request {
        match request {
            Request::Player { slot, reconnect } if reconnect || slot != current.player => {
                ui.isolate()
            }
            Request::Disconnect {} | Request::Reset {} => ui.isolate(),
            _ => {}
        }
        let gesture = matches!(request, Request::Pressed { .. } | Request::Drag { .. });
        let input = InputRequest {
            client: backend.client(),
            connection: current.connection,
            mount: current.mount,
            request,
        };
        let elapsed = if !B::LIVE
            && !document().hidden()
            && !matches!(
                input.request,
                Request::Advance { .. } | Request::Reset {} | Request::Recover {}
            ) {
            ui.sample_time()
        } else {
            0
        };
        match backend.input(input, elapsed).await {
            Ok(Some(json)) => received = Some(json),
            Ok(None) if !retry => return Ok(UpdateOutcome::Unchanged),
            Ok(None) => {}
            Err(Error::Conflict) => {
                activated = None;
                force = true;
                if gesture {
                    ui.reject_gesture();
                }
            }
            Err(Error::Failed(error)) => return Err(error),
        }
    }
    let (next, display) = loop {
        let json = match received.take() {
            Some(json) => json,
            None => backend.render(None).await?,
        };
        if ui.delivery.get_untracked().failed() {
            return Ok(UpdateOutcome::Unchanged);
        }
        let next: Snapshot = parse(&json)?;
        if current.connection != next.connection && !ui.delivery.get_untracked().isolated() {
            ui.isolate();
        }
        let display = ui.display();
        let full = force
            || current.window_id() != next.window_id()
            || ui.delivery.get_untracked().isolated();
        match painter
            .paint(backend, &next, full, display, ui.delivery)
            .await
        {
            Ok(()) => {
                if ui.delivery.get_untracked().failed() {
                    return Ok(UpdateOutcome::Unchanged);
                }
                break (next, display);
            }
            Err(Error::Failed(error)) => return Err(error),
            Err(Error::Conflict) => force = true,
        }
    };
    let window = next.window_id();
    let changed = current.window_id() != window;
    if changed {
        ui.selected.update(String::clear);
        ui.collapsed.update(HashSet::clear);
        ui.submitting.set(false);
        // Keep other players' drafts only while the original login and mount survive.
        ui.drafts
            .write_value()
            .retain(|id, (slot, _)| *slot != next.player || *id == window);
    }
    if next.generation != current.generation {
        ui.log(format!(
            "Frame · #{} · {}",
            next.generation,
            next.damage_name()
        ));
    }
    let removed = ui.drag.with_untracked(|drag| {
        drag.as_ref().is_some_and(|d| {
            next.frame
                .as_ref()
                .and_then(|frame| d.target(frame))
                .is_none()
        })
    });
    if changed || removed || retry {
        ui.clear_pointer();
    }
    ui.commit_display(display);
    if let Some(node) = activated
        && current.connection == next.connection
    {
        ui.log(format!("Activate · {}", node.label));
    }
    let form = next.form.is_some();
    let focus = if changed || form {
        None
    } else {
        activated.map(|n| n.key.clone()).or_else(|| {
            document()
                .active_element()
                .filter(|e| e.has_attribute("data-index"))
                .and_then(|e| e.get_attribute("data-key"))
        })
    };
    if form {
        ui.picking.set(false);
    }
    if current.paused
        && next.paused
        && current.connection == next.connection
        && next.elapsed_ms > current.elapsed_ms
    {
        ui.steps
            .update(|ms| *ms = ms.wrapping_add(next.elapsed_ms - current.elapsed_ms));
    }
    if next.paused != ui.paused.get_untracked() {
        ui.paused.set(next.paused);
    }
    if next.host_reduced_motion != ui.motion.get_untracked() {
        ui.motion.set(next.host_reduced_motion);
    }
    ui.remote_failure.set_value(false);
    if let Some(clock) = ui.clock.write_value().as_mut() {
        clock.published = clock.sampled;
    }
    ui.snapshot.set(Arc::new(next));
    if !ui.delivery.get_untracked().ready() {
        ui.delivery.set(Delivery::Ready);
    }
    if form && (changed || retry) {
        focus_form(ui, window);
    } else if !form && (changed || retry || focus.is_some()) {
        restore_focus(ui, window, focus);
    }
    Ok(UpdateOutcome::Published)
}

fn restore_focus(ui: Ui, window: WindowId, key: Option<String>) {
    request_animation_frame(move || {
        let snapshot = ui.snapshot.get_untracked();
        if !ui.delivery.get_untracked().ready() || snapshot.window_id() != window {
            return;
        }
        let index = if snapshot.presentation.uses_canvas() {
            snapshot.focused
        } else {
            key.and_then(|key| {
                let frame = snapshot.frame.as_ref()?;
                let mut targets = frame.semantics.iter().filter_map(|n| {
                    n.target
                        .as_ref()
                        .filter(|t| t.focusable)
                        .map(|t| (&n.key, t.index))
                });
                targets
                    .clone()
                    .find(|(k, _)| **k == key)
                    .or_else(|| targets.next())
                    .map(|(_, i)| i)
            })
        };
        let target = index
            .and_then(|i| {
                document()
                    .query_selector(&format!("#buttons > [data-index='{i}']"))
                    .ok()
                    .flatten()
            })
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
            .or_else(|| element("title"));
        if let Some(node) = target {
            let _ = node.focus();
        }
    });
}

fn focus_form(ui: Ui, window: WindowId) {
    request_animation_frame(move || {
        if ui.delivery.get_untracked().ready()
            && ui.snapshot.with_untracked(|s| s.window_id() == window)
            && let Ok(Some(field)) =
                document().query_selector("#buttons form :is(input, textarea, select, button)")
        {
            let _ = field.unchecked_into::<HtmlElement>().focus();
        }
    });
}
