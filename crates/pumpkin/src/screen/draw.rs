use crate::{Error, send_packet, text};
use forma_model::Rect;
use forma_render::{GlyphStream, cursor::CursorMark};
use pumpkin::entity::player::Player;
use pumpkin_data::packet::clientbound::play::{SET_SUBTITLE_TEXT, SET_TITLE_TEXT};
use pumpkin_protocol::{
    ClientPacket, MultiVersionJavaPacket,
    java::client::play::{CClearTitle, CTitleAnimation},
    ser::WritingError,
};
use pumpkin_util::version::JavaMinecraftVersion;
use std::io::Write;

pub(crate) enum RawTitleNbtPacket<'a> {
    Single(&'a GlyphStream),
    Composed(&'a super::segments::Composition),
}

impl MultiVersionJavaPacket for RawTitleNbtPacket<'_> {
    fn to_id(version: JavaMinecraftVersion) -> i32 {
        SET_TITLE_TEXT.to_id(version)
    }
}

impl ClientPacket for RawTitleNbtPacket<'_> {
    fn write_packet_data(
        &self,
        write: impl Write,
        _version: &JavaMinecraftVersion,
    ) -> Result<(), WritingError> {
        match self {
            Self::Single(stream) => text::write_stream(stream, write),
            Self::Composed(parts) => parts.write(write),
        }
    }
}

pub(crate) fn title(stream: &GlyphStream) -> RawTitleNbtPacket<'_> {
    RawTitleNbtPacket::Single(stream)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CursorFeedback {
    pub cursor: Option<CursorMark>,
    pub bounds: Option<Rect>,
    pub pressed: bool,
}

impl CursorFeedback {
    pub(super) fn packet(&self) -> Result<bytes::Bytes, WritingError> {
        let version = pumpkin_data::packet::CURRENT_MC_VERSION;
        // The empty NBT string takes 3 bytes. A visible subtitle has a
        // 73-byte root and closing marker, plus 33 bytes per colored mark.
        let count = 4 * usize::from(self.bounds.is_some()) + usize::from(self.cursor.is_some());
        let payload = if count == 0 { 3 } else { 73 + 33 * count };
        let prefix = pumpkin_protocol::VarInt(Self::to_id(version)).written_size();
        let mut data = Vec::with_capacity(prefix + payload);
        self.write_packet(&version, &mut data)?;
        Ok(data.into())
    }
}

impl MultiVersionJavaPacket for CursorFeedback {
    fn to_id(version: JavaMinecraftVersion) -> i32 {
        SET_SUBTITLE_TEXT.to_id(version)
    }
}

impl ClientPacket for CursorFeedback {
    fn write_packet_data(
        &self,
        write: impl Write,
        _: &JavaMinecraftVersion,
    ) -> Result<(), WritingError> {
        let mut marks = [(forma_render::HUD_OVERLAY, 0_u32); 5];
        let mut count = 0;
        if let Some(rect) = self.bounds {
            for (corner, (_, color)) in (0_u32..4).zip(&mut marks) {
                let x = if corner & 1 == 0 {
                    rect.left
                } else {
                    rect.right()
                };
                let y = if corner & 2 == 0 {
                    rect.top
                } else {
                    rect.bottom()
                };
                *color = x as u32 | (y as u32) << 10 | corner << 20 | u32::from(self.pressed) << 22;
            }
            count = 4;
        }
        if let Some(cursor) = self.cursor {
            marks[count] = (cursor.glyph, cursor.color);
            count += 1;
        }
        text::write_feedback(
            &marks[..count],
            &mut pumpkin_nbt::serializer::NbtWriteHelperJava::new(write),
        )
        .map_err(|err| WritingError::Message(err.to_string()))
    }
}

pub(super) fn start(player: &Player) -> Result<(), Error> {
    send_packet(player, &CTitleAnimation::new(0, i32::MAX / 2, 0))
}

pub(super) fn page(player: &Player, stream: &super::segments::Composition) -> Result<(), Error> {
    crate::transport::send_with(player, |_| stream.packet())
}

pub(super) fn cursor_feedback(
    player: &Player,
    cursor_feedback: CursorFeedback,
) -> Result<(), Error> {
    crate::transport::send_with(player, |_| cursor_feedback.packet())
}

pub(super) fn clear_pointer(player: &Player) -> Result<(), Error> {
    cursor_feedback(player, CursorFeedback::default())
}
pub(super) fn clear(player: &Player) -> Result<(), Error> {
    send_packet(player, &CClearTitle::new(true))
}

#[test]
fn subtitles_match_pumpkin_for_pointer_focus_press_and_clear() {
    use forma_render::{HUD_BACK, HUD_FORWARD, HUD_OVERLAY, spacing};
    use pumpkin_nbt::{deserializer::NbtReadHelperJava, tag::NbtTag};
    use pumpkin_protocol::java::client::play::CSubtitle;
    use pumpkin_util::text::{
        TextComponent,
        color::{ARGBColor, RGBColor},
    };
    use std::io::Cursor;
    let version = &pumpkin_data::packet::CURRENT_MC_VERSION;
    let cursor = Some(CursorMark::new(
        [959., 539.],
        forma_model::CursorIcon::Arrow,
        Default::default(),
    ));
    let bounds = Some(Rect::new(0, 0, 20, 10));
    let mark = format!(
        "{HUD_OVERLAY}{}",
        spacing(-9).map(|(c, _)| c).collect::<String>()
    );
    let decode = |packet: &[u8]| {
        let mut cursor = Cursor::new(packet);
        let tag = NbtTag::deserialize(&mut NbtReadHelperJava::new(&mut cursor)).unwrap();
        assert_eq!(cursor.position() as usize, packet.len());
        tag
    };
    for (cursor_feedback, colors) in [
        (CursorFeedback::default(), &[][..]),
        (
            CursorFeedback {
                cursor,
                ..Default::default()
            },
            &[0x9f9c7e_u32][..],
        ),
        (
            CursorFeedback {
                bounds,
                ..Default::default()
            },
            &[0, 0x100014, 0x202800, 0x302814][..],
        ),
        (
            CursorFeedback {
                cursor: Some(CursorMark::new(
                    [480., 270.],
                    forma_model::CursorIcon::Arrow,
                    Default::default(),
                )),
                bounds,
                pressed: true,
            },
            &[0x400000, 0x500014, 0x602800, 0x702814, 0x8fd5c0][..],
        ),
    ] {
        let mut expected = TextComponent::empty();
        if !colors.is_empty() {
            expected = TextComponent::text(HUD_BACK.to_string())
                .font("forma:tip".into())
                .shadow_color(ARGBColor::new(0, 0, 0, 0));
            for color in colors {
                let mark = if color & 0x800000 != 0 {
                    mark.replace(HUD_OVERLAY, "\u{e100}")
                } else {
                    mark.clone()
                };
                let [_, r, g, b] = color.to_be_bytes();
                expected =
                    expected.add_child(TextComponent::text(mark).color_rgb(RGBColor::new(r, g, b)));
            }
            expected = expected.add_child(TextComponent::text(HUD_FORWARD.to_string()));
        }
        let mut reference = Vec::new();
        CSubtitle::new(&expected)
            .write_packet_data(&mut reference, version)
            .unwrap();
        let mut actual = Vec::new();
        cursor_feedback
            .write_packet_data(&mut actual, version)
            .unwrap();
        assert_eq!(
            cursor_feedback.packet().unwrap(),
            cursor_feedback.serialize_packet(version).unwrap()
        );
        assert_eq!(actual.len(), reference.len());
        assert_eq!(decode(&actual), decode(&reference));
        assert!(
            cursor_feedback
                .write_packet_data(&mut [0; 2][..], version)
                .is_err()
        );
    }
}
