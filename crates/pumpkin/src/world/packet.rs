//! One canonical Java packet per visible text plane. Tracking decisions and
//! per-connection transforms remain with Pumpkin.
use crate::{Error, text::write_stream};
use bytes::Bytes;
use forma_render::GlyphStream;
use pumpkin_data::{packet::CURRENT_MC_VERSION, tracked_data::text_display};
use pumpkin_protocol::{
    ClientPacket, MultiVersionJavaPacket, VarInt,
    java::client::play::{CSetEntityMetadata, Metadata, MetadataSerializer},
    ser::WritingError,
};
use pumpkin_util::version::JavaMinecraftVersion;
use std::io::Write;

struct RawText<'a>(&'a GlyphStream);

impl MetadataSerializer for RawText<'_> {
    fn write_metadata(
        &self,
        writer: &mut impl std::io::Write,
        _version: &JavaMinecraftVersion,
    ) -> Result<(), WritingError> {
        write_stream(self.0, writer)
    }
}

pub(super) struct TextPacket(Bytes);

impl TextPacket {
    pub fn bytes(&self) -> Bytes {
        self.0.clone()
    }
}

// Pumpkin's tracker asks for a ClientPacket and broadcasts just once. It
// writes the packet ID itself. The archived body already includes the entity ID.
impl MultiVersionJavaPacket for TextPacket {
    fn to_id(version: JavaMinecraftVersion) -> i32 {
        if version == CURRENT_MC_VERSION {
            CSetEntityMetadata::to_id(version)
        } else {
            -1
        }
    }
}

impl ClientPacket for TextPacket {
    fn write_packet_data(
        &self,
        mut writer: impl Write,
        version: &JavaMinecraftVersion,
    ) -> Result<(), WritingError> {
        if *version != CURRENT_MC_VERSION {
            return Err(WritingError::UnsupportedVersion(*version));
        }
        let prefix = VarInt(Self::to_id(*version)).written_size();
        writer.write_all(&self.0[prefix..])?;
        Ok(())
    }
}

pub(super) fn text_metadata(entity: VarInt, stream: &GlyphStream) -> Result<TextPacket, Error> {
    // The checked JSON budget is a capacity hint. Keep only the final bytes.
    let hint = if stream.bytes == 0 {
        stream.component_bytes()
    } else {
        stream.bytes
    };
    let mut data = Vec::with_capacity(hint.min(64 * 1024));
    CSetEntityMetadata::new(entity, Box::default()).write_packet(&CURRENT_MC_VERSION, &mut data)?;
    Metadata::new(text_display::TEXT, RawText(stream)).write(&mut data, &CURRENT_MC_VERSION)?;
    data.push(0xff);
    Ok(TextPacket(data.into_boxed_slice().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forma::assets::RunFont;
    use crate::text::stream_to_nbt;
    use forma_model::NativeAsset;
    use forma_render::{GlyphRun, RunContent};
    use pumpkin_nbt::{Nbt, deserializer::NbtReadHelperJava};
    use pumpkin_protocol::{ServerPacket, ser::NetworkReadExt};

    #[test]
    fn text_display_metadata_keeps_native_atlas_and_player_objects() {
        let profile = NativeAsset::player_head([1, 2, 3, 4]).hat(false);
        let stream = GlyphStream {
            runs: [NativeAsset::item("minecraft:item/diamond"), profile]
                .into_iter()
                .map(|asset| GlyphRun {
                    anchor: Default::default(),
                    content: RunContent::from_asset(asset),
                    ..GlyphRun::text("", 0xffffff, RunFont::Native)
                })
                .collect(),
            ..GlyphStream::default()
        };
        let packet = text_metadata(VarInt(42), &stream).unwrap();
        let bytes = packet.bytes();
        let mut body = &bytes[..];
        assert_eq!(
            body.get_var_int().unwrap(),
            VarInt(CSetEntityMetadata::to_id(CURRENT_MC_VERSION))
        );
        let metadata = CSetEntityMetadata::read(&mut body, &CURRENT_MC_VERSION).unwrap();
        assert_eq!(metadata.entity_id, VarInt(42));
        assert_eq!(metadata.metadata.last(), Some(&0xff));
        let expected = stream_to_nbt(&stream);
        let mut payload = &metadata.metadata[1..metadata.metadata.len() - 1];
        let _serializer = payload.get_var_int().unwrap();
        assert_eq!(payload.len(), stream.title_nbt_bytes());
        let decoded =
            Nbt::read_unnamed(&mut NbtReadHelperJava::new(std::io::Cursor::new(payload))).unwrap();
        assert_eq!(decoded.root_tag, expected);
        for key in ["minecraft:items", "minecraft:item/diamond", "player", "hat"] {
            assert!(
                payload
                    .windows(key.len())
                    .any(|segment| segment == key.as_bytes())
            );
        }
    }

    #[test]
    fn pairing_and_tracker_packets_match_pumpkin_and_keep_one_backing_buffer() {
        let stream = GlyphStream {
            runs: vec![GlyphRun::text("a\0中🍎", 0x3def93, RunFont::Ui)],
            ..GlyphStream::default()
        };
        let mut fields = Vec::new();
        Metadata::new(text_display::TEXT, RawText(&stream))
            .write(&mut fields, &CURRENT_MC_VERSION)
            .unwrap();
        fields.push(0xff);
        for entity in [i32::MIN, -42, 0, 127, 128, i32::MAX] {
            let reference =
                CSetEntityMetadata::new(VarInt(entity), fields.clone().into_boxed_slice())
                    .serialize_packet(&CURRENT_MC_VERSION)
                    .unwrap();
            let packet = text_metadata(VarInt(entity), &stream).unwrap();
            let queued = packet.bytes();
            assert_eq!(queued.as_ptr(), packet.bytes().as_ptr());
            assert_eq!(
                pumpkin::net::java::JavaClient::encode_packet(&packet).unwrap(),
                reference
            );
            assert_eq!(
                packet.serialize_packet(&CURRENT_MC_VERSION).unwrap(),
                reference
            );
            assert!(
                packet
                    .serialize_packet(&JavaMinecraftVersion::V_1_8)
                    .is_err()
            );
            assert!(
                packet
                    .write_packet_data(&mut [0; 2][..], &CURRENT_MC_VERSION)
                    .is_err()
            );
            drop(packet);
            assert_eq!(queued, reference);
        }
    }
}
