//! One worker owns the simulation, its monotonic clock and its latest publication.
//! Readers retain drawing streams, never a mutable application or a framebuffer.
use super::{
    MAX_CONNECTIONS,
    http::Response,
    routes::{Operation, Reply},
};
use crate::{
    PreviewApp, PreviewSession, RequestError,
    protocol::{InputRequest, Request},
    session::PixelSource,
};
use std::{
    collections::{BTreeMap, VecDeque},
    io,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::{self, JoinHandle},
};

struct Job {
    request: Operation,
    reply: oneshot::Sender<Reply>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Notification {
    Initial,
    Revision(u64),
    Failed(u64),
}

type Viewers = BTreeMap<u64, usize>;

pub(super) struct Renderer {
    queue: mpsc::Sender<Job>,
    changes: watch::Receiver<Notification>,
    viewers: watch::Sender<Viewers>,
}

/// Dropping an HTTP stream also removes its clock subscription on cancellation.
pub(super) struct Subscription<'a> {
    client: u64,
    viewers: &'a watch::Sender<Viewers>,
    pub changes: watch::Receiver<Notification>,
}
impl Drop for Subscription<'_> {
    fn drop(&mut self) {
        self.viewers.send_modify(|active| {
            if let Some(count) = active.get_mut(&self.client) {
                *count -= 1;
                if *count == 0 {
                    active.remove(&self.client);
                }
            }
        });
    }
}

struct Live<A: PreviewApp> {
    session: PreviewSession<A>,
    latest: Option<Arc<String>>,
    // Each serial client may still be fetching patches for its most recent
    // snapshot. Bound retention even for callers that never subscribe to SSE.
    reads: VecDeque<(u64, u64, bool, PixelSource)>,
    notify: watch::Sender<Notification>,
    initialized: bool,
}

impl<A: PreviewApp> Live<A> {
    fn publish(&mut self, result: Result<String, String>) -> Result<(), RequestError> {
        match result {
            Ok(frame) => {
                self.latest = Some(Arc::new(frame));
                if let Some(revision) = self.session.published_revision() {
                    self.notify.send_replace(Notification::Revision(revision));
                }
                Ok(())
            }
            Err(message) => {
                self.failed();
                Err(RequestError::Publication(message))
            }
        }
    }

    fn failed(&mut self) {
        self.latest = None;
        self.notify
            .send_replace(Notification::Failed(self.session.window().connection.0));
    }

    fn snapshot(&mut self, client: u64) -> Result<Reply, RequestError> {
        let json = self.latest.as_ref().ok_or(RequestError::Conflict)?;
        if client != 0 {
            self.reads.retain(|r| r.0 != client);
            if let Some(revision) = self.session.published_revision() {
                let sources = [
                    self.session.published_pixels()?,
                    self.session.pane_source(true).ok(),
                ];
                for (i, source) in sources.into_iter().enumerate() {
                    if let Some(source) = source {
                        if self.reads.len() == MAX_CONNECTIONS * 2 {
                            self.reads.pop_front();
                        }
                        self.reads.push_back((client, revision, i == 1, source));
                    }
                }
            }
        }
        Ok(Reply::Snapshot(Arc::clone(json)))
    }

    fn handle(&mut self, operation: Operation) -> Result<Reply, RequestError> {
        match operation {
            Operation::Info => Ok(Reply::Ready(Response::json("200 OK", self.session.info()?))),
            Operation::Render {
                client,
                entry,
                motion,
            } => {
                if !self.initialized {
                    if !self.session.ready() {
                        if let Some(entry) = entry {
                            self.session.open(entry)?;
                        }
                        if let Some(motion) = motion {
                            self.session.reduce_motion(motion);
                        }
                    }
                    self.initialized = true;
                }
                if self.latest.is_none() {
                    let result = self.session.render();
                    self.publish(result)?;
                }
                self.snapshot(client)
            }
            Operation::Input(input) => {
                if matches!(input.request, Request::Advance { .. }) && !self.session.paused {
                    return Err(RequestError::Conflict);
                }
                let client = input.client;
                let window = self.session.window();
                let result = self.session.apply_request(input);
                if self.session.window() != window {
                    self.reads.clear();
                }
                match result {
                    Ok(Some(json)) => {
                        self.publish(Ok(json))?;
                        self.snapshot(client)
                    }
                    Ok(None) => Ok(Reply::Ready(Response::json("204 No Content", Vec::new()))),
                    Err(error) => {
                        if matches!(error, RequestError::Publication(_)) {
                            self.failed();
                        }
                        Err(error)
                    }
                }
            }
            Operation::Pixels {
                panel,
                peer,
                client,
                visual_revision,
                region,
                viewport,
                options,
            } => {
                let source = if self.session.published_revision() == Some(visual_revision) {
                    self.session.pane_source(peer)?
                } else {
                    self.reads
                        .iter()
                        .find(|r| r.0 == client && r.1 == visual_revision && r.2 == peer)
                        .map(|r| r.3.clone())
                        .ok_or(RequestError::Conflict)?
                };
                let source = match panel {
                    Some(i) => source.panel(i)?,
                    None => source,
                };
                Ok(Reply::Pixels(source.request(region, viewport, options)?))
            }
            Operation::Export {
                id,
                window,
                revision,
            } => {
                if !self.session.is_current(window, revision) {
                    return Err(RequestError::Conflict);
                }
                Ok(Reply::Ready(
                    match self.session.export_rgba(&id, window, revision)? {
                        Some((w, h, data)) => Response::image(w, h, data),
                        None => Response::err("404 Not Found", "export unavailable"),
                    },
                ))
            }
        }
    }

    fn dispatch(&mut self, job: Job) {
        if job.reply.is_closed() {
            return;
        }
        let response = self.handle(job.request).unwrap_or_else(|err| {
            let status = match err {
                RequestError::Conflict => "409 Conflict",
                RequestError::Invalid(_) => "400 Bad Request",
                RequestError::Publication(_) => "500 Internal Server Error",
            };
            Reply::Ready(Response::err(status, &err.to_string()))
        });
        let _ = job.reply.send(response);
    }

    fn sample_input(&mut self, origin: &mut Option<Instant>) {
        let Some(start) = *origin else { return };
        let millis = start.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
        if millis == 0 {
            return;
        }
        *origin = Some(start + Duration::from_millis(millis.into()));
        let window = self.session.window();
        let result = self.session.sample_input_time(millis);
        if window != self.session.window() {
            self.reads.clear();
        }
        match result {
            Ok(Some(frame)) => {
                let _ = self.publish(Ok(frame));
            }
            Ok(None) => {}
            Err(_) => self.failed(),
        }
    }

    fn tick(&mut self, elapsed: Duration) {
        let millis = elapsed.as_millis().clamp(1, u128::from(u32::MAX)) as u32;
        let window = self.session.window();
        let result = self
            .session
            .advance(millis)
            .and_then(|()| self.session.render());
        if window != self.session.window() {
            self.reads.clear();
        }
        let _ = self.publish(result);
    }

    async fn run(
        mut self,
        mut requests: mpsc::Receiver<Job>,
        mut viewers: watch::Receiver<Viewers>,
    ) {
        let mut origin = None;
        let mut visible = false;
        loop {
            let delay = self
                .session
                .wake_in()
                .filter(|_| visible && self.latest.is_some());
            let wait = if let Some(delay) = delay {
                let since = origin.get_or_insert_with(Instant::now);
                delay
                    .max(Duration::from_millis(1))
                    .saturating_sub(since.elapsed())
            } else {
                origin = None;
                Duration::ZERO
            };
            tokio::select! {
                job = requests.recv() => {
                    let Some(job) = job else { break; };
                    let reset = matches!(job.request, Operation::Input(InputRequest {
                        request: Request::Reset {}, ..
                    }));
                    if !reset && matches!(job.request, Operation::Input(_)) && !job.reply.is_closed() {
                        self.sample_input(&mut origin);
                    }
                    let window = self.session.window();
                    self.dispatch(job);
                    if reset && self.session.window() != window {
                        origin = None;
                    }
                }
                changed = viewers.changed() => {
                    if changed.is_err() { break; }
                    let active = viewers.borrow_and_update();
                    if visible && active.is_empty() && let Some(start) = origin.take() {
                        let elapsed = start.elapsed();
                        if elapsed.as_millis() != 0 {
                            self.tick(elapsed);
                        }
                    }
                    visible = !active.is_empty();
                    if let Some(client) = self.session.gesture_owner
                        && !active.contains_key(&client) && self.session.ready() {
                        let result = self.session.recover(client);
                        let _ = self.publish(result);
                    }
                }
                // A zero-duration Tokio sleep can still yield. Keep an overdue
                // tick ready even under a steady stream of read requests.
                () = async {
                    if !wait.is_zero() {
                        tokio::time::sleep(wait).await;
                    }
                }, if delay.is_some() => {
                    let now = Instant::now();
                    self.tick(now.saturating_duration_since(origin.replace(now).unwrap_or(now)));
                }
            }
        }
    }
}

impl Renderer {
    pub(super) fn start<A>(session: PreviewSession<A>) -> (Self, JoinHandle<()>)
    where
        A: PreviewApp + Send,
        A::Local: Send,
        A::Shared: Send,
        A::Action: Send + Sync,
    {
        let (queue, requests) = mpsc::channel::<Job>(8);
        let (viewers, active) = watch::channel(Viewers::new());
        let (notify, changes) = watch::channel(Notification::Initial);
        let live = Live {
            session,
            latest: None,
            reads: VecDeque::new(),
            notify,
            initialized: false,
        };
        let worker = task::spawn_blocking(move || {
            tokio::runtime::Handle::current().block_on(live.run(requests, active));
        });
        (
            Self {
                queue,
                changes,
                viewers,
            },
            worker,
        )
    }

    pub(super) fn subscribe(&self, client: u64) -> Subscription<'_> {
        self.viewers
            .send_modify(|active| *active.entry(client).or_default() += 1);
        Subscription {
            client,
            viewers: &self.viewers,
            changes: self.changes.clone(),
        }
    }

    pub(super) async fn render(&self, request: Operation) -> io::Result<Reply> {
        let (reply, response) = oneshot::channel();
        self.queue
            .send(Job { request, reply })
            .await
            .map_err(|_| io::Error::other("preview worker stopped"))?;
        response.await.map_err(io::Error::other)
    }
    pub(super) async fn closed(&self) {
        self.queue.closed().await;
    }
}
