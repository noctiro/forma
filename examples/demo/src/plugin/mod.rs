mod commands;
mod session;
mod surfaces;

use crate::{
    demo::{Bars, DemoPage},
    matchday::{self, Score},
};
pub use entry::FormaDemo;
/// Tokio runtime used by Pumpkin to dispatch plugin hooks.
pub use entry::GLOBAL_RUNTIME;
use forma_pumpkin::{Connection, prelude::*};
use pumpkin::{entity::player::Player, plugin::Context};
use session::Session;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy)]
enum Request {
    Open(DemoPage),
    Showroom,
    Clear,
}

struct PlayerUi {
    session: State<Session>,
    host: ProgramHost<Score, matchday::Message>,
    score: Option<HudHandle>,
    music: Option<surfaces::Playback>,
    board: Option<WorldHandle>,
}
impl PlayerUi {
    fn clear(&mut self) -> Result<(), Error> {
        // Attempt every close even if another surface failed to detach.
        let score = self.score.as_ref().map_or(Ok(()), HudHandle::close);
        let music = self.music.as_ref().map_or(Ok(()), |m| m.handle.close());
        let board = self.board.as_ref().map_or(Ok(()), WorldHandle::close);
        let mut next = self.session.read(Clone::clone);
        self.refresh(&mut next.demo);
        if self.music.is_none() {
            next.demo.music.apply(crate::music::Command::Stop);
        }
        self.session.replace(next);
        score.and(music).and(board)
    }
}

type PlayerSlot = Arc<Mutex<PlayerUi>>;

struct Showcase {
    ui: Forma,
    score: ProgramHost<Score, matchday::Message>,
    players: Mutex<HashMap<Connection, PlayerSlot>>,
}

impl Showcase {
    fn request(&self, player: &Player, request: Request) -> Result<(), Error> {
        let user = Connection::of(player)?;
        if matches!(request, Request::Clear) {
            let slot = self
                .players
                .lock()
                .map_err(|_| Error::Poisoned("players"))?
                .get(&user)
                .cloned();
            if let Some(slot) = slot {
                slot.lock()
                    .map_err(|_| Error::Poisoned("player UI"))?
                    .clear()?;
            }
            return Ok(());
        };
        if matches!(request, Request::Open(DemoPage::Match)) {
            self.ui.open_page(player, self.score.page("match")?)?;
            return Ok(());
        }
        let slot = Arc::clone(
            self.players
                .lock()
                .map_err(|_| Error::Poisoned("players"))?
                .entry(user)
                .or_insert_with(|| {
                    Arc::new(Mutex::new(PlayerUi {
                        session: self.ui.state(Session::default()),
                        host: self.score.clone(),
                        score: None,
                        music: None,
                        board: None,
                    }))
                }),
        );
        let mut views = slot.lock().map_err(|_| Error::Poisoned("player UI"))?;
        match request {
            Request::Open(page) => session::open(&self.ui, player, &slot, &mut views, page),
            Request::Showroom => {
                if !self.ui.prepare(player)? {
                    return Err(Error::Unavailable("resource pack"));
                }
                let yaw = player.rotation().0;
                let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
                let center = player.eye_position();
                let placement = self
                    .score
                    .world("showroom", &player.world())?
                    .position([center.x - 2.5 * sin, center.y, center.z + 2.5 * cos])
                    .rotation(yaw + 180., 0.);
                let next = self.ui.place_world(placement)?;
                if let Some(old) = views.board.replace(next) {
                    old.close()?;
                }
                Ok(())
            }
            Request::Clear => Ok(()),
        }
    }

    fn leave(&self, user: Connection) {
        let entry = self
            .players
            .lock()
            .ok()
            .and_then(|mut players| players.remove(&user));
        if let Some(entry) = entry
            && let Ok(mut views) = entry.lock()
            && let Some(board) = views.board.take()
        {
            let _ = board.close();
        }
    }
}

fn allow_match(ctx: &EventContext<'_>, message: &matchday::Message) -> bool {
    if !matches!(
        message,
        matchday::Message::Control(matchday::Action::Update(_))
    ) {
        return true;
    }
    let world = ctx.player.world();
    let allowed = world.server.upgrade().is_some_and(|server| {
        world
            .get_player_by_uuid(ctx.player.gameprofile.id)
            .is_some_and(|player| {
                std::ptr::eq(player.as_ref(), ctx.player)
                    && player.has_permission(&server, commands::EDIT_SCORE)
            })
    });
    if !allowed && let Ok(locale) = ctx.ui().localizer(ctx.player, &crate::msg::CATALOG) {
        ctx.player
            .send_system_message(&pumpkin_util::text::TextComponent::text(
                locale.text(crate::msg::score_read_only()),
            ));
    }
    allowed
}

async fn load(context: &Arc<Context>) -> Result<Arc<Showcase>, String> {
    let package = forma_pumpkin::packaged!()
        .and_then(Package::with_env_url)
        .map_err(|e| e.to_string())?
        .local_pack(LocalPack::OnRequest)
        .layout("bars", &Bars);
    let ui = Forma::install(context, package)
        .await
        .map_err(|e| e.to_string())?;
    let demo = Arc::new(Showcase {
        score: ui
            .program(matchday::program())
            .map_err(|e| e.to_string())?
            .filter_messages(allow_match),
        ui,
        players: Mutex::default(),
    });
    let weak = Arc::downgrade(&demo);
    demo.ui
        .on_locale_change(move |user, tag| {
            let Some(demo) = weak.upgrade() else { return };
            let slot = demo
                .players
                .lock()
                .ok()
                .and_then(|players| players.get(&user).cloned());
            if let Some(slot) = slot
                && let Ok(views) = slot.lock()
            {
                let mut state = views.session.read(Clone::clone);
                state.demo.set_client_locale(tag);
                views.session.replace(state);
            }
        })
        .map_err(|e| e.to_string())?;
    let weak = Arc::downgrade(&demo);
    demo.ui
        .on_leave(move |user| {
            if let Some(demo) = weak.upgrade() {
                demo.leave(user);
            }
        })
        .map_err(|e| e.to_string())?;
    if let Err(error) = commands::register(context, &demo) {
        let _ = demo.ui.shutdown();
        return Err(error);
    }
    Ok(demo)
}

#[expect(
    clippy::async_yields_async,
    reason = "Pumpkin's plugin_method macro returns a boxed PluginFuture from block_on"
)]
#[expect(
    missing_docs,
    reason = "Pumpkin generates GLOBAL_RUNTIME without docs. Its re-export documents it."
)]
mod entry {
    use pumpkin::plugin::Context;
    use pumpkin_api_macros::{plugin_impl, plugin_method};
    use std::sync::Arc;

    #[plugin_method]
    async fn on_load(&self, context: Arc<Context>) -> Result<(), String> {
        let demo = super::load(&context).await?;
        let mut active = self.demo.lock().map_err(|_| "Forma lock poisoned")?;
        if active.is_some() {
            return Err("Forma already loaded".into());
        }
        *active = Some(demo);
        Ok(())
    }

    #[plugin_method]
    async fn on_unload(&self, _context: Arc<Context>) -> Result<(), String> {
        let demo = self.demo.lock().map_err(|_| "Forma lock poisoned")?.take();
        if let Some(demo) = demo {
            demo.ui.shutdown().map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// Pumpkin entry point for the demo and shared matchday model.
    #[plugin_impl]
    #[derive(Default)]
    pub struct FormaDemo {
        demo: std::sync::Mutex<Option<Arc<super::Showcase>>>,
    }

    impl FormaDemo {
        /// Create an unloaded plugin with no active player sessions.
        pub const fn new() -> Self {
            Self {
                demo: std::sync::Mutex::new(None),
            }
        }
    }
}
