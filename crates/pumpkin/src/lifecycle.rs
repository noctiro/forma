use crate::Error;
use pumpkin::{entity::player::Player, net::ClientPlatform};
use std::sync::Weak;
use uuid::Uuid;

/// Identity of one login, distinguishing successive sessions of the same player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Connection {
    /// Persistent UUID of the player.
    pub player: Uuid,
    /// Identifier of the current Java client connection.
    pub id: u64,
}
impl Connection {
    pub(crate) fn viewer(self) -> forma_runtime::Viewer {
        forma_runtime::Viewer {
            player: forma_runtime::PlayerId(self.player.as_u128()),
            connection: forma_runtime::ConnectionId(self.id),
        }
    }

    /// Capture the current player and connection identifiers.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] for a non-Java client.
    pub fn of(player: &Player) -> Result<Self, Error> {
        let ClientPlatform::Java(client) = player.client.as_ref() else {
            return Err(Error::Unavailable("Java client"));
        };
        Ok(Self {
            player: player.gameprofile.id,
            id: client.id,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct PageId(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct HudId(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct WorldId(pub u64);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Key {
    Page(PageId),
    Hud(HudId),
    World(WorldId),
}

pub(crate) struct Interaction {
    pub player: Weak<Player>,
    pub key: Key,
    pub generation: u64,
    pub event: InteractionEvent,
}

pub(crate) enum InteractionEvent {
    Action {
        action: usize,
        input: forma_model::Input,
    },
    Wheel {
        target: usize,
        point: [i32; 2],
        deltas: smallvec::SmallVec<[[i32; 2]; 1]>,
    },
}
