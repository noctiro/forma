use super::*;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Metrics(pub f32, pub f32);

// Differences between the two Java 26.4 unihex settings. The vanilla
// generator checks these against the client assets on every invocation.
pub(super) fn japanese(map: &mut Map) {
    for (ch, width) in [
        ('\u{fe45}', 5.),
        ('\u{fe46}', 5.),
        ('\u{26951}', 7.),
        ('\u{2967f}', 6.),
        ('\u{3106c}', 8.),
    ] {
        map.entry(ch).or_insert(Metrics(width, 0.5));
    }
}

pub(super) fn builtin(id: &str, force: bool, jp: bool, map: &mut Map) {
    if jp && !matches!(id, "minecraft:include/default" | "minecraft:include/space") {
        japanese(map);
    }
    if id == "minecraft:include/space" {
        map.entry(' ').or_insert(Metrics(4., 1.));
        map.entry('\u{200c}').or_insert(Metrics(0., 1.));
        return;
    }
    let uniform = matches!(id, "minecraft:uniform" | "minecraft:include/unifont")
        || id == "minecraft:default" && force;
    for ch in (0..=0x10ffff).filter_map(char::from_u32) {
        if forma_projection::native_metrics::sanitize(ch) != Some(ch) {
            continue;
        }
        let Some(m) = NativeFonts::vanilla(ch, uniform) else {
            continue;
        };
        let bold = (m.advance(true).units() - m.advance(false).units()) as f32 / 65536.;
        let space = matches!(ch, ' ' | '\u{200c}');
        if match id {
            "minecraft:include/default" => space || bold != 1.,
            "minecraft:include/unifont" => space,
            _ => false,
        } {
            continue;
        }
        map.entry(ch)
            .or_insert_with(|| Metrics(m.advance(false).units() as f32 / 65536., bold));
    }
}

pub(super) fn bitmap(map: &mut Map, p: &Value, data: &[u8]) -> Result<()> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let len = reader
        .output_buffer_size()
        .context("invalid texture size")?;
    ensure!(len <= LIMIT as usize, "oversized font texture");
    let mut buf = vec![0; len];
    let info = reader.next_frame(&mut buf)?;
    let width = info.width as usize;
    let rows = p["chars"].as_array().context("missing characters")?;
    let cols = rows
        .first()
        .and_then(Value::as_str)
        .context("empty bitmap font")?
        .chars()
        .count();
    ensure!(
        cols > 0 && width.is_multiple_of(cols) && (info.height as usize).is_multiple_of(rows.len()),
        "invalid bitmap grid"
    );
    let cw = width / cols;
    let ch = info.height as usize / rows.len();
    let height = p
        .get("height")
        .map(|v| v.as_u64().context("invalid bitmap height"))
        .transpose()?
        .unwrap_or(8);
    ensure!(
        (1..=4096).contains(&height) && p["ascent"].as_i64().is_some_and(|a| a <= height as i64),
        "invalid bitmap height or ascent"
    );
    let scale = height as f32 / ch as f32;
    let channels = info.color_type.samples();
    for (row, s) in rows.iter().enumerate() {
        let s = s.as_str().context("invalid character row")?;
        ensure!(s.chars().count() == cols, "inconsistent bitmap grid");
        for (col, c) in s.chars().enumerate() {
            if c == '\0' {
                continue;
            }
            let ink = (0..cw)
                .rev()
                .find(|x| {
                    (0..ch).any(|y| {
                        let i = (row * ch + y) * width + col * cw + x;
                        channels % 2 == 1 || buf[(i + 1) * channels - 1] != 0
                    })
                })
                .map_or(0, |x| x + 1);
            map.entry(c)
                .or_insert_with(|| Metrics((ink as f32 * scale).round() + 1., 1.));
        }
    }
    Ok(())
}

pub(super) fn unihex(map: &mut Map, p: &Value, bytes: Vec<u8>) -> Result<()> {
    let mut ranges = Vec::new();
    for r in p["size_overrides"].as_array().into_iter().flatten() {
        let from = r["from"]
            .as_str()
            .context("missing from")?
            .parse::<char>()?;
        let to = r["to"].as_str().context("missing to")?.parse::<char>()?;
        let left = r["left"].as_i64().context("missing left")?;
        let right = r["right"].as_i64().context("missing right")?;
        ensure!(
            from <= to && (-32..=32).contains(&left) && left <= right && right <= 32,
            "invalid size override"
        );
        ranges.push((from..=to, (right - left + 1) as u32));
    }
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    let mut remaining = LIMIT;
    for i in 0..archive.len() {
        let file = archive.by_index(i)?;
        if !file.name()?.ends_with(".hex") {
            continue;
        }
        let data = read(file)?;
        remaining = remaining
            .checked_sub(data.len() as u64)
            .context("oversized unihex archive")?;
        for line in std::str::from_utf8(&data)?.lines() {
            let (cp, bits) = line.split_once(':').context("invalid unihex line")?;
            let Some(c) = char::from_u32(u32::from_str_radix(cp, 16)?) else {
                continue;
            };
            ensure!(
                bits.is_ascii() && matches!(bits.len(), 32 | 64 | 96 | 128),
                "invalid unihex glyph"
            );
            let n = bits.len() / 16;
            let mut mask = 0u32;
            for row in bits.as_bytes().chunks_exact(n) {
                mask |= u32::from_str_radix(std::str::from_utf8(row)?, 16)?;
            }
            let span = if mask == 0 {
                n as u32 * 4 + 1
            } else {
                32 - mask.leading_zeros() - mask.trailing_zeros()
            };
            let width = ranges
                .iter()
                .find(|(range, _)| range.contains(&c))
                .map_or(span, |(_, w)| *w);
            map.entry(c).or_insert(Metrics((width / 2 + 1) as f32, 0.5));
        }
    }
    Ok(())
}

pub(super) fn ttf(
    ft: &mut freetype::FreeType,
    map: &mut Map,
    p: &Value,
    bytes: &[u8],
) -> Result<()> {
    let number = |key: &str, default: f64| -> Result<f32> {
        Ok(p.get(key)
            .map(|v| v.as_f64().with_context(|| format!("invalid TTF {key}")))
            .transpose()?
            .unwrap_or(default) as f32)
    };
    let size = number("size", 11.)?;
    let scale = number("oversample", 1.)?;
    let ppem = (size * scale).round();
    ensure!(
        scale > 0. && (1.0..=4096.).contains(&ppem),
        "invalid TrueType size or oversample"
    );
    // Minecraft applies the shift to the outline, not its horizontal advance.
    if let Some(shift) = p.get("shift") {
        ensure!(
            shift
                .as_array()
                .is_some_and(|a| a.len() == 2 && a.iter().all(Value::is_number)),
            "invalid TTF shift"
        );
    }
    let mut skip = BTreeSet::new();
    if let Some(value) = p.get("skip") {
        for s in value
            .as_array()
            .map_or_else(|| std::slice::from_ref(value), Vec::as_slice)
        {
            skip.extend(s.as_str().context("invalid skip list")?.chars());
        }
    }
    ft.measure(bytes, ppem as u32, |c, width| {
        if !skip.contains(&c) {
            map.entry(c).or_insert(Metrics(width / scale, 1.));
        }
    })
}
