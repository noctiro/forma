use crate::positioning::{BAND, Material, ORIGIN_X, ORIGIN_Y, STRIDE, TAG};
use crate::{HUD_OVERLAY, cursor};
use forma_model::CursorIcon;
use serde_json::json;
use std::fmt::Write;
use std::io;

fn weight<T>(o: &forma_model::Oscillator<T>) -> String {
    use forma_model::Wave;
    let x = format!(
        "fract(GameTime * (24000.0 / {}.0) + {}.0 / 256.0)",
        o.ticks, o.phase
    );
    match o.wave {
        Wave::Cosine => format!("0.5 + 0.5 * cos(6.2831853 * {x})"),
        Wave::Triangle => format!("abs(2.0 * {x} - 1.0)"),
        Wave::Square => format!("1.0 - step(0.5, {x})"),
    }
}
fn modulation(effect: forma_model::Effect) -> String {
    let alpha = effect.opacity.map_or_else(
        || "1.0".into(),
        |o| {
            let [a, b] = o.range;
            format!("(mix({a}.0, {b}.0, {}) / 255.0)", weight(&o))
        },
    );
    let rgb = effect.color.map_or_else(
        || "vec3(1.0)".into(),
        |o| {
            let color = |[r, g, b]: [u8; 3]| format!("vec3({r}.0,{g}.0,{b}.0)");
            format!(
                "(mix({}, {}, {}) / 255.0)",
                color(o.range[0]),
                color(o.range[1]),
                weight(&o)
            )
        },
    );
    format!("vec4({rgb},{alpha})")
}

fn overlay_texture() -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, 8, 8);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()?
        .write_image_data(&[255; 8 * 8 * 3])?;
    Ok(data)
}

fn cursor_texture() -> io::Result<Vec<u8>> {
    let side = usize::from(cursor::SIDE * cursor::DENSITY);
    let width = side * CursorIcon::ALL.len();
    let height = side * cursor::PALETTES.len();
    let mut pixels = vec![0; width * height * 4];
    for (row, palette) in cursor::PALETTES.iter().copied().enumerate() {
        for (col, icon) in CursorIcon::ALL.iter().copied().enumerate() {
            let tile = cursor::rgba(icon, palette);
            for (y, line) in tile.chunks_exact(side * 4).enumerate() {
                let start = ((row * side + y) * width + col * side) * 4;
                pixels[start..start + line.len()].copy_from_slice(line);
            }
            // The bitmap provider trims transparent columns. An invisible
            // alpha of 1 fixes the advance at 9, below the shader cutoff.
            pixels[((row * side) * width + (col + 1) * side) * 4 - 1] = 1;
        }
    }
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&pixels)?;
    Ok(data)
}

pub(super) fn write(
    write: &mut impl FnMut(&str, &[u8]) -> io::Result<()>,
    materials: &[Material],
    values: &[forma_model::ValuePaint],
    objects: &[crate::positioning::ObjectTemplate],
) -> io::Result<()> {
    let mut cases = String::new();
    for (index, material) in materials.iter().enumerate() {
        let clip = material.clip;
        let opacity = f32::from(material.opacity) / 255.0;
        writeln!(
            cases,
            "case {index}: mapping = ivec2({}, {}); modulation = vec4(1.0,1.0,1.0,{opacity:.6}) * {}; return vec4({}, {}, {}, {});",
            material.fit as u8, u8::from(material.canvas_fill),
            modulation(material.effect),
            clip.left,
            clip.top,
            clip.right(),
            clip.bottom()
        )
        .map_err(io::Error::other)?;
    }
    let mut templates = String::new();
    for (i, paint) in values.iter().enumerate() {
        use forma_model::ValueShape;
        let b = paint.bounds;
        let [_, r, g, blue] = paint.color.to_be_bytes();
        let (kind, k, l) = match paint.shape {
            ValueShape::Bar { radius, reverse } => (i32::from(reverse), i32::from(radius), 0),
            ValueShape::Vertical => (2, 0, 0),
            ValueShape::Ring(w) => (3, i32::from(w), 0),
            ValueShape::Opacity => (4, 0, 0),
            ValueShape::Offset([x, y]) => (5, x.into(), y.into()),
        };
        writeln!(templates,"case {i}: box = vec4({}, {}, {}, {}); ink = vec4({r}, {g}, {blue}, 255)/255.0; params = vec3({kind}, {k}, {l}); break;",b.left,b.top,b.width,b.height).map_err(io::Error::other)?;
    }
    let mut windows = String::new();
    for (i, t) in objects.iter().enumerate() {
        let [w, h] = t.size;
        let c = t.clip;
        writeln!(
            windows,
            "case {i}: size=vec2({w},{h}); return vec4({}, {}, {}, {});",
            c.left,
            c.top,
            c.right(),
            c.bottom()
        )
        .map_err(io::Error::other)?;
    }
    let canvas = include_str!("hud/canvas.glsl")
        .replace("@WINDOWS@", &windows)
        .replace("@VALUE_TAG@", &crate::positioning::VALUE_TAG.to_string())
        .replace("@TEMPLATES@", &templates)
        .replace("@STRIDE@", &STRIDE.to_string())
        .replace("@ORIGIN_X@", &ORIGIN_X.to_string())
        .replace("@ORIGIN_Y@", &ORIGIN_Y.to_string())
        .replace("@ROWS@", &crate::positioning::BANK_ROWS.to_string())
        .replace("@GAP@", &crate::positioning::BANK_GAP.to_string())
        .replace("@TAG@", &(TAG - 10).to_string())
        .replace("@BAND@", &BAND.to_string())
        .replace("@CASES@", &cases)
        .replace("@CURSOR_SIDE@", &cursor::SIDE.to_string())
        .replace("@WIDTH@", &forma_model::CANVAS_WIDTH.to_string())
        .replace("@HEIGHT@", &forma_model::CANVAS_HEIGHT.to_string());
    let vector_glsl = forma_vector::generate_glsl();
    for (path, source) in [
        ("assets/forma/shaders/include/canvas.glsl", canvas.as_str()),
        (
            "assets/forma/shaders/include/vector.glsl",
            vector_glsl.as_str(),
        ),
        (
            "assets/minecraft/shaders/core/text.vsh",
            include_str!("hud/text.vsh"),
        ),
        (
            "assets/minecraft/shaders/core/text.fsh",
            include_str!("hud/text.fsh"),
        ),
    ] {
        write(path, source.as_bytes())?;
    }
    write("assets/forma/textures/ui/overlay.png", &overlay_texture()?)?;
    write("assets/forma/textures/ui/cursors.png", &cursor_texture()?)?;
    let chars = cursor::PALETTES.map(|p| {
        CursorIcon::ALL
            .into_iter()
            .map(|i| cursor::glyph(i, p))
            .collect::<String>()
    });
    let advances: std::collections::BTreeMap<_, _> = crate::spaces()
        .filter(|(_, n)| matches!(n, -4096 | -9 | 4096))
        .collect();
    let feedback = vec![
        json!({"type":"space", "advances":advances}),
        json!({"type":"bitmap","file":"forma:ui/overlay.png","ascent":7,"height":8,"chars":[HUD_OVERLAY.to_string()]}),
        json!({"type":"bitmap","file":"forma:ui/cursors.png","ascent":7,"height":8,"chars":chars}),
    ];
    write("assets/forma/font/tip.json", &super::font_json(feedback)?)?;
    write(
        "assets/forma/font/hud.json",
        &super::font_json(vec![json!({"type":"reference","id":"forma:ui"})])?,
    )
}
