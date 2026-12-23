//! Share the run format between owned dialog components and streamed Java packets.
use forma_render::{GlyphRun, GlyphStream, RunContent};
use pumpkin_nbt::{
    COMPOUND_ID, END_ID, LIST_ID, STRING_ID,
    compound::NbtCompound,
    serializer::{NbtWriteHelper, NbtWriteHelperJava},
    tag::NbtTag,
};
use pumpkin_protocol::ser::WritingError;
use pumpkin_util::text::TextComponent;

fn profile_nbt(profile: &forma_model::PlayerProfile) -> NbtCompound {
    let mut tag = NbtCompound::new();
    if let Some(name) = &profile.name {
        tag.put_string("name", name.clone());
    }
    if let Some(uuid) = profile.uuid {
        tag.put(
            "id",
            NbtTag::IntArray(uuid.into_iter().map(|part| part as i32).collect()),
        );
    }
    tag
}

enum Field<'a> {
    Text(&'a str),
    Ascii(std::fmt::Arguments<'a>),
    Color(u32),
    Tag(NbtTag),
}

fn run_fields<E>(
    run: &GlyphRun,
    text_override: Option<&str>,
    mut emit: impl FnMut(&str, Field<'_>) -> Result<(), E>,
) -> Result<(), E> {
    match &run.content {
        RunContent::Text(text) => {
            emit("text", Field::Text(text_override.unwrap_or(text)))?;
        }
        RunContent::AtlasSprite { atlas, sprite } => {
            emit("object", Field::Text("atlas"))?;
            emit("atlas", Field::Text(atlas))?;
            emit("sprite", Field::Text(sprite))?;
        }
        RunContent::PlayerHead { profile, hat } => {
            let player = TextComponent::player_sprite(profile_nbt(profile), *hat)
                .to_nbt_compound_for_version(&pumpkin_data::packet::CURRENT_MC_VERSION);
            for (name, tag) in player {
                emit(&name, Field::Tag(tag))?;
            }
        }
    }
    run_attributes(run, emit)
}

fn run_attributes<E>(
    run: &GlyphRun,
    mut emit: impl FnMut(&str, Field<'_>) -> Result<(), E>,
) -> Result<(), E> {
    if !run.font.is_default() && run.as_text().is_some() {
        emit("font", Field::Ascii(format_args!("{}", run.font)))?;
    }
    if run.color > 0xffffff {
        emit("color", Field::Ascii(format_args!("#{:06x}", run.color)))?;
    } else if run.color != 0xffffff {
        emit("color", Field::Color(run.color))?;
    }
    for (name, enabled) in [
        ("bold", run.bold),
        ("italic", run.italic),
        ("underlined", run.underline),
        ("strikethrough", run.strikethrough),
    ] {
        if enabled {
            emit(name, Field::Tag(NbtTag::Byte(1)))?;
        }
    }
    Ok(())
}

pub(crate) fn run_to_nbt(run: &GlyphRun, text_override: Option<&str>) -> NbtCompound {
    let mut part = NbtCompound::new();
    let Ok(()) = run_fields(run, text_override, |name, value| {
        match value {
            Field::Text(text) => part.put_string(name, text.to_owned()),
            Field::Ascii(value) => part.put_string(name, value.to_string()),
            Field::Color(value) => part.put_string(name, format!("#{value:06x}")),
            Field::Tag(tag) => part.put(name, tag),
        }
        Ok::<_, std::convert::Infallible>(())
    });
    part
}

fn write_color(
    out: &mut impl NbtWriteHelper,
    rgb: u32,
    digits: &[u8; 16],
) -> pumpkin_nbt::serializer::Result<()> {
    let mut hex = [b'#'; 7];
    let mut color = rgb;
    for byte in hex[1..].iter_mut().rev() {
        *byte = digits[(color & 15) as usize];
        color >>= 4;
    }
    out.write_u8(STRING_ID)?;
    out.write_string("color")?;
    out.write_i16(7)?;
    out.write_slice(&hex)
}

fn write_field(
    out: &mut impl NbtWriteHelper,
    name: &str,
    field: Field<'_>,
) -> pumpkin_nbt::serializer::Result<()> {
    match field {
        Field::Text(text) => {
            out.write_u8(STRING_ID)?;
            out.write_string(name)?;
            out.write_string(text)
        }
        Field::Color(rgb) => write_color(out, rgb, b"0123456789abcdef"),
        Field::Ascii(value) => {
            use std::io::Write;
            // Font IDs (at most "forma:vf255/255") are ASCII.
            // Their Java string length is exactly the number of bytes written.
            let mut buffer = std::io::Cursor::new([0; 32]);
            buffer
                .write_fmt(value)
                .map_err(pumpkin_nbt::Error::Incomplete)?;
            let len = buffer.position() as usize;
            out.write_u8(STRING_ID)?;
            out.write_string(name)?;
            out.write_i16(len as i16)?;
            out.write_slice(&buffer.get_ref()[..len])
        }
        Field::Tag(tag) => {
            out.write_u8(tag.get_type_id())?;
            out.write_string(name)?;
            tag.serialize_data(out)
        }
    }
}

// Write the unnamed compound directly into the packet. Pumpkin handles
// Java's modified UTF-8, tag payloads and numeric byte order.
pub(crate) fn write_header(
    count: usize,
    out: &mut impl NbtWriteHelper,
) -> pumpkin_nbt::serializer::Result<()> {
    out.write_u8(COMPOUND_ID)?;
    write_field(out, "text", Field::Text(""))?;
    write_field(out, "font", Field::Text("forma:ui"))?;
    write_field(out, "shadow_color", Field::Tag(NbtTag::Int(0)))?;
    write_field(out, "bold", Field::Tag(NbtTag::Byte(0)))?;
    write_field(out, "italic", Field::Tag(NbtTag::Byte(0)))?;
    write_extra(count, out)
}

fn write_extra(count: usize, out: &mut impl NbtWriteHelper) -> pumpkin_nbt::serializer::Result<()> {
    let len = i32::try_from(count).map_err(|_| pumpkin_nbt::Error::LargeLength(count))?;
    out.write_u8(LIST_ID)?;
    out.write_string("extra")?;
    out.write_u8(if len == 0 { END_ID } else { COMPOUND_ID })?;
    out.write_i32(len)
}

// Feedback travels as a subtitle. Each mark is an equal-advance tile and an RGB payload.
// The final plain string uses Java NBT's wrapper for a mixed component list.
pub(crate) fn write_feedback(
    marks: &[(char, u32)],
    out: &mut impl NbtWriteHelper,
) -> pumpkin_nbt::serializer::Result<()> {
    use forma::projection::SmolStr;
    use forma_render::{HUD_BACK, HUD_FORWARD, spacing};
    if marks.is_empty() {
        out.write_u8(STRING_ID)?;
        return out.write_string("");
    }
    let mut code = [0; 4];
    out.write_u8(COMPOUND_ID)?;
    write_field(out, "text", Field::Text(HUD_BACK.encode_utf8(&mut code)))?;
    write_field(out, "font", Field::Text("forma:tip"))?;
    write_field(out, "shadow_color", Field::Tag(NbtTag::Int(0)))?;
    write_extra(marks.len() + 1, out)?;
    for &(glyph, color) in marks {
        let mark: SmolStr = std::iter::once(glyph)
            .chain(spacing(-9).map(|(ch, _)| ch))
            .collect();
        write_field(out, "text", Field::Text(&mark))?;
        write_color(out, color, b"0123456789ABCDEF")?;
        out.write_u8(END_ID)?;
    }
    write_field(out, "", Field::Text(HUD_FORWARD.encode_utf8(&mut code)))?;
    out.write_u8(END_ID)?;
    out.write_u8(END_ID)
}

// One NBT string can span the viewport prefix, borrowed content and suffix.
// Count Java's encoded bytes before writing the unsigned 16-bit length.
pub(crate) fn write_text_run(
    run: &GlyphRun,
    parts: [&str; 3],
    out: &mut impl NbtWriteHelper,
) -> pumpkin_nbt::serializer::Result<()> {
    let encoded = parts.map(pumpkin_nbt::cesu8::to_java_cesu8);
    let length = encoded.iter().map(|part| part.len()).sum::<usize>();
    let len = u16::try_from(length).map_err(|_| pumpkin_nbt::Error::LargeLength(length))?;
    out.write_u8(STRING_ID)?;
    out.write_string("text")?;
    out.write_slice(&len.to_be_bytes())?;
    for part in encoded {
        out.write_slice(&part)?;
    }
    run_attributes(run, |name, field| write_field(out, name, field))?;
    out.write_u8(END_ID)
}

pub(crate) fn write_runs<'a>(
    runs: impl IntoIterator<Item = &'a GlyphRun>,
    out: &mut impl NbtWriteHelper,
) -> pumpkin_nbt::serializer::Result<()> {
    for run in runs {
        run_fields(run, None, |name, field| write_field(out, name, field))?;
        out.write_u8(END_ID)?;
    }
    Ok(())
}

pub(crate) fn write_stream(
    stream: &GlyphStream,
    writer: impl std::io::Write,
) -> Result<(), WritingError> {
    let mut out = NbtWriteHelperJava::new(writer);
    write_header(stream.runs.len(), &mut out)
        .and_then(|()| write_runs(&stream.runs, &mut out))
        .and_then(|()| out.write_u8(END_ID))
        .map_err(|error| WritingError::Message(error.to_string()))
}

#[cfg(test)]
pub(crate) fn stream_to_nbt(stream: &GlyphStream) -> NbtCompound {
    let mut root = NbtCompound::new();
    root.put_string("text", String::new());
    root.put("font", "forma:ui");
    root.put_int("shadow_color", 0);
    root.put_bool("bold", false);
    root.put_bool("italic", false);
    let extra: Vec<NbtTag> = stream
        .runs
        .iter()
        .map(|run| run_to_nbt(run, None).into())
        .collect();
    root.put_list("extra", extra);
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use forma::drawing::{CarrierFont, CarrierSurface, RunFont};
    use pumpkin_nbt::{Nbt, deserializer::NbtReadHelperJava};
    use std::io::Cursor;

    #[test]
    fn streaming_matches_owned_components_for_empty_styled_and_modified_utf8_text() {
        let mut stream = GlyphStream::default();
        let verify = |stream: &GlyphStream| {
            let mut bytes = Vec::new();
            write_stream(stream, &mut bytes).unwrap();
            assert_eq!(bytes.len(), stream.title_nbt_bytes());
            let mut cursor = Cursor::new(bytes.as_slice());
            let decoded = Nbt::read_unnamed(&mut NbtReadHelperJava::new(&mut cursor)).unwrap();
            assert_eq!(decoded.root_tag, stream_to_nbt(stream));
            assert_eq!(cursor.position() as usize, bytes.len());
        };
        verify(&stream);
        for font in [
            RunFont::Ui,
            RunFont::Hud,
            RunFont::Uniform,
            RunFont::Native,
            RunFont::Carrier(CarrierFont {
                surface: CarrierSurface::Hud,
                size: 64,
                variant: 0,
            }),
            RunFont::Carrier(CarrierFont {
                surface: CarrierSurface::Flat,
                size: 255,
                variant: 255,
            }),
        ] {
            stream.runs.push(GlyphRun {
                bold: true,
                italic: true,
                underline: true,
                strikethrough: true,
                ..GlyphRun::text("音量\0\n🎵", 0x0012ab, font)
            });
        }
        verify(&stream);
    }

    #[test]
    fn stream_writer_propagates_truncated_output_and_oversized_strings() {
        let mut stream = GlyphStream::default();
        assert!(write_stream(&stream, &mut [0; 8][..]).is_err());
        stream
            .runs
            .push(GlyphRun::text("音".repeat(22_000), 0xffffff, RunFont::Ui));
        assert!(write_stream(&stream, Vec::new()).is_err());
    }
}
