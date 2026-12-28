use crate::Error;
use bytes::Bytes;
use pumpkin::{
    entity::player::Player,
    net::{ClientPlatform, java::JavaClient},
};
use pumpkin_protocol::{ClientPacket, ser::WritingError};

pub fn send_packet(player: &Player, packet: &impl ClientPacket) -> Result<(), Error> {
    send_with(player, || JavaClient::encode_packet(packet))
}

// The client still owns queue admission, packet events, version conversion
// and connection framing. Never serialize a packet for a closed connection.
pub(crate) fn send_with(
    player: &Player,
    prepare: impl FnOnce() -> Result<Bytes, WritingError>,
) -> Result<(), Error> {
    let ClientPlatform::Java(client) = player.client.as_ref() else {
        return Err(Error::Unavailable("Java client"));
    };
    if player.client.closed() {
        return Err(Error::Disconnected);
    }
    let data = prepare()?;
    if client.try_enqueue_packet_data(data) {
        Ok(())
    } else {
        Err(Error::Disconnected)
    }
}

/// One ID namespace per runtime, shared by cameras, displays and interaction proxies.
pub(crate) struct EntityIds(std::sync::atomic::AtomicI32);
impl Default for EntityIds {
    fn default() -> Self {
        Self(std::sync::atomic::AtomicI32::new(i32::MIN))
    }
}
impl EntityIds {
    pub fn next(&self) -> Result<pumpkin_protocol::VarInt, Error> {
        use std::sync::atomic::Ordering::Relaxed;
        self.0
            .try_update(Relaxed, Relaxed, |n| (n < -1).then_some(n + 1))
            .map(pumpkin_protocol::VarInt)
            .map_err(|_| Error::Exhausted("virtual entity IDs"))
    }
}
