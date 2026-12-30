//! Mount Forma programs on a Pumpkin Java server.
//!
//! # Plugin lifecycle
//!
//! 1. Load [`packaged!`] in the plugin library or read a development pack with
//!    [`Package::from_dir`]. Apply [`Package::with_env_url`] for remote delivery.
//! 2. Call [`Forma::install`] in the load hook. Keep this client in plugin state.
//! 3. Call [`Forma::program`] once per independent model. Reuse the [`ProgramHost`]
//!    to reopen a player's settings or share one host for a public score.
//! 4. Use [`Forma::open_page`], [`Forma::show_hud`] or [`Forma::place_world`] to mount content.
//!    Choose [`LocalPack::OnRequest`] or explicitly call [`Forma::confirm_local`].
//! 5. Release player state with [`Forma::on_leave`] and call [`Forma::shutdown`]
//!    in the plugin unload hook.
//!
//! # Open a registered screen
//!
//! ```no_run
//! use forma_pumpkin::prelude::*;
//! use pumpkin::entity::player::Player;
//!
//! fn open_audio(
//!     ui: &Forma,
//!     player: &Player,
//!     settings: &ProgramHost<bool, bool>,
//! ) -> Result<PageHandle, Error> {
//!     ui.open_page(player, settings.page("audio")?)
//! }
//! ```
//!
//! Mount handles are weak. Dropping a handle leaves its surface active. Call
//! [`PageHandle::close`] to remove a screen or [`PageHandle::replace`] to
//! present another one. [`HudHandle`] and [`WorldHandle`] also support hiding.
//!
//! # Custom hosts
//!
//! Use [`Forma::program_with`] for typed external effects. For direct control,
//! [`Page`] and [`Hud`] also accept owned nodes or content
//! from [`State::bind`]. Their handlers receive [`EventContext`].
mod api;
mod declaration;
mod dialog;
mod directory;
mod error;
mod events;
mod input;
mod lifecycle;
mod package;
mod program;
mod resources;
mod runtime;
mod schedule;
mod screen;
mod state;
mod text;
mod transport;
mod world;

pub use ::forma;
pub use ::forma::PassiveNode;
pub use api::{
    EventContext, FormAction, Forma, Hud, HudHandle, NativeDialogPage, NativeFormPage, Page,
    PageHandle, ScreenPage, WorldHandle, WorldPlacement,
};
pub use error::Error;
use error::report;
use forma_render::{CanvasFrame, GlyphIndex, NativeDialogFrame};
use forma_runtime::Revision;
use input::FormDialog;
pub use lifecycle::Connection;
use lifecycle::{HudId, Interaction, InteractionEvent, Key, PageId, WorldId};
pub use package::{LocalPack, Package};
pub use program::ProgramHost;
use pumpkin::entity::player::Player;
use runtime::Runtime;
pub use screen::compositor::DuringScreen;
pub use state::{Binding, Content, State};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use transport::send_packet;
pub use world::{Audience, Facing};

// The final library supplies the pack hash when it expands packaged!.
#[cfg(forma_bundled)]
#[doc(hidden)]
pub use const_str::concat as __bundle_concat;

/// Application declarations plus Pumpkin clients, mounts and event handlers.
pub mod prelude {
    pub use crate::{
        Audience, DuringScreen, Error, EventContext, Facing, FormAction, Forma, Hud, HudHandle,
        LocalPack, Package, Page, PageHandle, ProgramHost, State, WorldHandle, WorldPlacement,
    };
    pub use ::forma::prelude::*;
}

/// Packet size helpers for testing budgets with Pumpkin's current Java protocol.
pub mod diagnostics;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
fn owner(player: &Player) -> Result<Weak<Player>, Error> {
    let owner = player
        .world()
        .get_player_by_uuid(player.gameprofile.id)
        .filter(|current| std::ptr::eq(current.as_ref(), player))
        .ok_or(Error::Expired)?;
    Ok(Arc::downgrade(&owner))
}

pub(crate) fn visual_time() -> std::time::Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}
