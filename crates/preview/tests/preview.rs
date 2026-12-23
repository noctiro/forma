//! Exercise preview sessions, pixel output and the local HTTP server.
use forma_assets::{Atlas, Mask};
use forma_model::{DENSITY, ImageFit, Node, Paint, Profile, Rect, Role};
use forma_preview::{PreviewBundle, RasterOptions, Rasterizer, WorldHover};
use forma_projection::TextCatalog;
use forma_render::{Engine, WorldPanelFrame};

fn sample_world() -> Result<(Atlas, WorldPanelFrame<()>), forma_model::EngineError> {
    let mut atlas = Atlas::default();
    atlas.register_mask(
        "faint",
        Mask {
            width: 1,
            height: 1,
            alpha: vec![20],
        },
    )?;
    atlas.register_mask(
        "solid",
        Mask {
            width: 1,
            height: 1,
            alpha: vec![36],
        },
    )?;
    let text = TextCatalog::default();
    let engine = Engine::new(&text);
    let view = Node::<()>::stack("root").size(120, 80).children([
        Node::new("faint-panel")
            .at(0, 0)
            .size(40, 20)
            .paint(Paint::Image(forma_model::ImageSpec::new(
                forma_model::PixelImage::new(forma_model::SpriteRef::new("faint", 1, 1)).tiled(),
            ))),
        Node::new("solid-panel")
            .at(50, 0)
            .size(40, 20)
            .paint(Paint::Image(forma_model::ImageSpec::new(
                forma_model::PixelImage::new(forma_model::SpriteRef::new("solid", 1, 1)).tiled(),
            ))),
        Node::new("btn")
            .at(20, 30)
            .size(60, 24)
            .role(Role::Button)
            .on_click(())
            .bg_rgb(0x203040),
    ]);
    let frame = WorldPanelFrame::compile(&engine, &mut atlas, Profile::new(120, 80), view)?;
    atlas.seal();
    Ok((atlas, frame))
}

#[test]
fn world_cursor_hints_share_the_focus_plane_without_creating_actions() {
    use forma_model::{CursorIcon, CursorPalette};
    let mut atlas = Atlas::default();
    let frame = WorldPanelFrame::compile(
        &Engine::default(),
        &mut atlas,
        Profile::new(120, 80),
        Node::<()>::stack("root")
            .child(
                Node::new("brush")
                    .at(6, 8)
                    .size(70, 40)
                    .cursor(CursorIcon::Crosshair),
            )
            .child(Node::new("small").at(88, 10).size(16, 16).enabled(false)),
    )
    .unwrap();
    atlas.seal();
    assert!(frame.targets().is_empty());
    assert!(frame.interaction_bounds().is_none());
    let marker = |x| {
        frame
            .pointer_at(x, 14.)
            .world_marker(CursorPalette::HighContrast)
            .unwrap()
    };
    for (x, icon, has_badge) in [
        (10., CursorIcon::Crosshair, true),
        (90., CursorIcon::NotAllowed, false),
    ] {
        let mut mark = marker(x);
        assert_eq!(mark.icon, Some(icon));
        let (profile, shown) = forma_render::world_focus(atlas.index(), mark).unwrap();
        mark.icon = None;
        let (same, corners) = forma_render::world_focus(atlas.index(), mark).unwrap();
        assert_eq!(profile, same);
        assert_eq!(shown != corners, has_badge);
    }
    let bundle = PreviewBundle::from_atlas(&atlas).unwrap();
    let pixels = Rasterizer::new(&bundle)
        .rasterize_world_panel(
            &frame,
            Some(WorldHover::Hint(0)),
            Rect::new(0, 0, 120, 80),
            RasterOptions::world(),
        )
        .unwrap();
    assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
}

#[test]
fn world_rasterizer_applies_alpha_cutoff_and_focus_marks() {
    let (atlas, frame) = sample_world().expect("sample world");
    let bundle = PreviewBundle::from_atlas(&atlas).expect("from_atlas");
    let raster = Rasterizer::new(&bundle);
    let region = Rect::new(0, 0, 120, 80);

    let clipped = raster
        .rasterize_world_panel(&frame, None, region, RasterOptions::world())
        .expect("rasterize world with cutoff");
    let unclipped = raster
        .rasterize_world_panel(&frame, None, region, RasterOptions::default())
        .expect("rasterize world without cutoff");
    let stride = 120 * usize::from(DENSITY);
    let pixel_alpha = |buf: &[u8], x: usize, y: usize| -> u8 {
        let px = x * usize::from(DENSITY) + 1;
        let py = y * usize::from(DENSITY) + 1;
        buf[(py * stride + px) * 4 + 3]
    };
    assert_eq!(pixel_alpha(&clipped, 10, 10), 0);
    assert_eq!(pixel_alpha(&unclipped, 10, 10), 20);
    assert_eq!(pixel_alpha(&clipped, 60, 10), 36);

    let focused = raster
        .rasterize_world_panel(
            &frame,
            Some(WorldHover::Control(0)),
            region,
            RasterOptions::world(),
        )
        .expect("rasterize focused world");
    assert_ne!(focused, clipped);
    let outer_has_focus = (15..20).any(|x| (25..30).any(|y| pixel_alpha(&focused, x, y) > 0));
    assert!(
        outer_has_focus,
        "expected focus corner outside target bounds"
    );
    let encoded = PreviewBundle::encode(&atlas).expect("encode bundle");
    let decoded = PreviewBundle::decode(&encoded).expect("decode bundle");
    let replay = Rasterizer::new(&decoded)
        .rasterize_world_panel(
            &frame,
            Some(WorldHover::Control(0)),
            region,
            RasterOptions::world(),
        )
        .expect("rasterize decoded bundle");
    assert_eq!(replay, focused);
}

#[cfg(all(feature = "build", feature = "server", not(target_arch = "wasm32")))]
#[test]
fn dev_server_serves_the_workbench_module_over_tcp() {
    use forma_preview::{ServerConfig, Workbench, spawn};
    use std::io::{Read, Write};
    use std::net::TcpStream;

    let preview = Workbench::new("Server Test").world(
        "board",
        "Board",
        |_| {
            forma_runtime::world::panel_with(
                forma_model::View::from_node(Node::new("tile").size(60, 24).bg_rgb(0x203040)),
                forma_runtime::world::PanelOptions::new().resolution([120, 80]),
            )
        },
        |_, (): ()| Ok(()),
    );
    let session = preview.into_session().expect("session");
    let server = spawn(session, ServerConfig { port: 0 }).expect("spawn");
    let addr = server.addr();

    let request = |raw: &str| -> (String, Vec<u8>) {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream.write_all(raw.as_bytes()).expect("write");
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).expect("read");
        let pos = buf
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("http headers");
        let head = String::from_utf8_lossy(&buf[..pos]).into_owned();
        (head, buf[pos + 4..].to_vec())
    };

    let (head, html) = request("GET / HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
    let document = String::from_utf8_lossy(&html);
    let module = document
        .split_once("data-module=\"")
        .and_then(|(_, tail)| tail.split_once('"'))
        .expect("workbench module path")
        .0;
    assert!(module.starts_with("/workbench-") && module.ends_with(".wasm"));
    let (head, wasm) = request(&format!("GET {module} HTTP/1.1\r\nHost: localhost\r\n\r\n"));
    assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
    assert!(head.contains("Content-Type: application/wasm"));
    assert!(head.contains(&format!("Content-Length: {}", wasm.len())));
    assert!(wasm.starts_with(b"\0asm"));

    let mut sse = TcpStream::connect(addr).expect("connect sse");
    sse.write_all(b"GET /api/events HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .expect("write sse");
    let mut sse_buf = [0_u8; 256];
    let count = sse.read(&mut sse_buf).expect("read sse header");
    let sse_head = String::from_utf8_lossy(&sse_buf[..count]);
    assert!(sse_head.contains("text/event-stream"), "{sse_head}");
    assert!(sse_head.contains("event: boot"), "{sse_head}");

    server.shutdown();
}

#[cfg(feature = "build")]
#[test]
fn workbench_routes_actions_across_surfaces_and_tracks_motion() {
    use forma_model::{Easing, Layer, Motion};
    use forma_preview::Workbench;
    use forma_render::{Anchor, HudPlacement};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Copy)]
    enum CountAction {
        Add(u32),
    }

    let shared = Arc::new(Mutex::new(false));
    let count = Arc::new(Mutex::new(0_u32));
    let submitted = Arc::new(Mutex::new(String::new()));
    let wb = Workbench::new("Expressive")
        .on_reset({
            let count = Arc::clone(&count);
            let shared = Arc::clone(&shared);
            move || {
                *count.lock().expect("lock") = 0;
                *shared.lock().expect("lock") = false;
            }
        })
        .screen(
            "counter",
            "Counter",
            {
                let count = Arc::clone(&count);
                let shared = Arc::clone(&shared);
                move |_| {
                    let moved = *shared.lock().expect("lock");
                    let value = *count.lock().expect("lock");
                    let mover = Node::new("mover")
                        .size(40, 20)
                        .bg_rgb(if value > 0 { 0x00ff00 } else { 0xff0000 })
                        .layer(Layer {
                            opacity: if moved { 255 } else { 80 },
                            ..Layer::default()
                        })
                        .transition(Motion::new().duration_ms(200).easing(Easing::Linear))
                        .role(Role::Button)
                        .on_click(CountAction::Add(1));
                    Node::stack("root").size(120, 80).child(mover)
                }
            },
            {
                let count = Arc::clone(&count);
                let shared = Arc::clone(&shared);
                move |ctx, CountAction::Add(delta)| {
                    *count.lock().expect("lock") += *delta;
                    *shared.lock().expect("lock") = true;
                    ctx.status("Incremented");
                    Ok(())
                }
            },
        )
        .world(
            "board",
            "Board",
            |_| {
                forma_runtime::world::panel_with(
                    forma_model::View::from_node(
                        Node::stack("root").size(120, 80).child(
                            Node::new("open-counter")
                                .at(10, 10)
                                .size(40, 20)
                                .role(Role::Button)
                                .on_click(())
                                .bg_rgb(0x334455),
                        ),
                    ),
                    forma_runtime::world::PanelOptions::new().resolution([120, 80]),
                )
            },
            |ctx, ()| {
                ctx.open_page("counter");
                ctx.status("Opened counter");
                Ok(())
            },
        )
        .hud_stack("hud", "Multi HUD", |_| {
            vec![
                (
                    HudPlacement {
                        anchor: Anchor::TopLeft,
                        margin: 8,
                        offset: [0, 0],
                    },
                    Node::new("a").size(20, 10).bg_rgb(0x112233),
                ),
                (
                    HudPlacement {
                        anchor: Anchor::BottomRight,
                        margin: 8,
                        offset: [0, 0],
                    },
                    Node::new("b").size(20, 10).bg_rgb(0x445566),
                ),
            ]
        })
        .native_form(
            "note",
            "Note",
            {
                let submitted = Arc::clone(&submitted);
                move || {
                    forma_model::NativeForm::new("Note")
                        .text(
                            "note",
                            "Enter note",
                            submitted.lock().expect("lock").clone(),
                            24,
                        )
                        .toggle("public", "Public", false)
                }
            },
            {
                let submitted = Arc::clone(&submitted);
                move |ctx, value| {
                    if let Some(text) = value {
                        *submitted.lock().expect("lock") = text.text("note").expect("note").into();
                    }
                    ctx.back();
                    Ok(())
                }
            },
        );

    let mut session = wb.into_session().expect("workbench session");
    let first: serde_json::Value =
        serde_json::from_str(&session.render().expect("render 1")).expect("json");
    assert_eq!(first["presentation"], "Screen");
    assert!(first["nextMs"].is_null());
    let gen1 = first["generation"].as_u64().expect("gen") as u32;
    session.dispatch(gen1, 0).expect("dispatch");
    let second: serde_json::Value =
        serde_json::from_str(&session.render().expect("render 2")).expect("json");
    assert_eq!(second["nextMs"], 50);
    assert_eq!(second["status"], "Incremented");
    session.advance(250).expect("advance");
    let third: serde_json::Value =
        serde_json::from_str(&session.render().expect("render 3")).expect("json");
    assert!(third["nextMs"].is_null());
    assert_eq!(*count.lock().expect("lock"), 1);

    session.open(1).expect("open world board");
    let world_snap: serde_json::Value =
        serde_json::from_str(&session.render().expect("render world")).expect("json");
    assert_eq!(world_snap["presentation"], "WorldPanel");
    let world_gen = world_snap["generation"].as_u64().expect("gen") as u32;
    session
        .dispatch_panel_for_test(world_gen, 0, 0)
        .expect("click world button");
    let jumped: serde_json::Value =
        serde_json::from_str(&session.render().expect("render jumped")).expect("json");
    assert_eq!(jumped["entry"], 0);
    assert_eq!(jumped["status"], "Opened counter");

    session.open(2).expect("open HUD stack");
    let hud_snap: serde_json::Value =
        serde_json::from_str(&session.render().expect("render HUD")).expect("json");
    assert_eq!(hud_snap["presentation"], "Hud");
    assert_eq!(hud_snap["frame"]["allowsCursorPrediction"], false);
    assert!(hud_snap["focused"].is_null());
    assert!(
        hud_snap["frame"]["semantics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["target"].is_null())
    );
    assert!(
        session
            .dispatch(hud_snap["generation"].as_u64().unwrap() as u32, 0)
            .is_err()
    );
    assert!(!session.pixels_hd().expect("HUD pixels").is_empty());

    session.open(0).expect("open the form from a page");
    session.render().expect("render opener");
    session.open(3).expect("open text input");
    let input_snap: serde_json::Value =
        serde_json::from_str(&session.render().expect("render input")).expect("json");
    assert_eq!(input_snap["presentation"], "NativeForm");
    let input_gen = input_snap["generation"].as_u64().expect("gen") as u32;
    assert!(
        session
            .form(input_gen, Some(forma_model::FormValues::default()))
            .is_err()
    );
    let values = forma_model::FormValues(
        [
            ("note".into(), forma_model::FormValue::Text("hello".into())),
            ("public".into(), forma_model::FormValue::Bool(true)),
        ]
        .into(),
    );
    session.form(input_gen, Some(values)).expect("submit input");
    let back_snap: serde_json::Value =
        serde_json::from_str(&session.render().expect("render after input")).expect("json");
    assert_eq!(back_snap["entry"], 0);
    assert_eq!(submitted.lock().expect("lock").as_str(), "hello");

    session.reset();
    session.render().expect("render reset");
    assert_eq!(*count.lock().expect("lock"), 0);
    assert!(!*shared.lock().expect("lock"));

    let invalid = Workbench::new("Bad").hud(
        "bad",
        "Bad HUD",
        HudPlacement {
            anchor: Anchor::TopLeft,
            margin: 2000,
            offset: [0, 0],
        },
        |_| Node::new("oversized-margin").size(20, 10),
    );
    assert!(invalid.build_atlas().is_err());
}

#[test]
fn rgba_images_support_autotiling_cropping_tinting_nineslice_and_dynamic_layers() {
    use forma_assets::Image;
    use forma_model::{Affine2, ImageFit, ImageRef, Insets, Layer};
    use forma_render::CanvasFrame;

    const LARGE: ImageRef = ImageRef::new("test:large", 300, 40);
    const FRAME: ImageRef = ImageRef::new("test:frame", 12, 12);

    let mut large_rgba = Vec::with_capacity(300 * 40 * 4);
    for y in 0..40_u16 {
        for x in 0..300_u16 {
            // Left half red-ish, right half blue-ish, alpha=1 sanitized to 2.
            let a = if x == 299 {
                0
            } else if x == 0 {
                1
            } else {
                255
            };
            large_rgba.extend_from_slice(&[
                ((u32::from(x) * 255) / 300) as u8,
                (y * 6) as u8,
                200,
                a,
            ]);
        }
    }
    let large_img = Image::from_rgba(300, 40, large_rgba).expect("large rgba");
    // Verify alpha=1 was sanitized to 2.
    assert_eq!(large_img.rgba[3], 2);

    let mut frame_rgba = Vec::with_capacity(12 * 12 * 4);
    for y in 0..12 {
        for x in 0..12 {
            let border = !(4..8).contains(&x) || !(4..8).contains(&y);
            if border {
                frame_rgba.extend_from_slice(&[255, 180, 60, 255]);
            } else {
                frame_rgba.extend_from_slice(&[20, 40, 80, 200]);
            }
        }
    }
    let frame_img = Image::from_rgba(12, 12, frame_rgba).expect("frame rgba");

    let mut atlas = Atlas::default();
    atlas
        .register_image(LARGE.name.to_string(), large_img)
        .expect("register large");
    atlas
        .register_image(FRAME.name.to_string(), frame_img)
        .expect("register frame");

    let text = TextCatalog::default();
    let engine = Engine::new(&text);
    let view = Node::<()>::stack("root")
        .size(400, 200)
        .child(
            Node::image("hero", LARGE)
                .at(10, 10)
                .size(300, 40)
                .fit(ImageFit::Fill),
        )
        .child(Node::new("crop").at(10, 60).size(40, 20).draw(|p| {
            p.image(
                Rect::new(0, 0, 40, 20),
                forma_model::ImageSpec::new(
                    forma_model::PixelImage::new(LARGE).crop(Rect::new(200, 10, 40, 20)),
                )
                .fit(forma_model::ImageFit::Fill)
                .tint(0x80ff80),
            );
        }))
        .child(
            Node::new("nine")
                .at(60, 60)
                .size(60, 30)
                .paint(Paint::Image(forma_model::ImageSpec::new(
                    forma_model::PixelImage::new(FRAME).nine_slice(Insets::all(4)),
                ))),
        )
        .child(
            Node::new("rot")
                .at(140, 60)
                .size(12, 12)
                .layer(Layer {
                    transform: Affine2::rotation(0.4).expect("rot"),
                    opacity: 200,
                    ..Layer::default()
                })
                .paint(Paint::Image(
                    forma_model::ImageSpec::new(FRAME).fit(ImageFit::Fill),
                )),
        );

    let frame = CanvasFrame::compile(&engine, &mut atlas, view.clone()).expect("compile hud");
    atlas.seal();

    let encoded_index = atlas.index().encode().expect("encode index");
    let decoded_index = forma_assets::GlyphIndex::decode(&encoded_index).expect("decode index");
    let replayed = CanvasFrame::render(&engine, &decoded_index, view).expect("replay hud");
    assert_eq!(frame.stream(), replayed.stream());

    let direct = PreviewBundle::from_atlas(&atlas).expect("from_atlas");
    let bundle_bytes = PreviewBundle::encode(&atlas).expect("encode bundle");
    let decoded = PreviewBundle::decode(&bundle_bytes).expect("decode bundle");
    let region = Rect::new(0, 0, 400, 200);
    let px_a = Rasterizer::new(&direct)
        .rasterize_canvas(&frame, region, RasterOptions::default())
        .expect("rasterize direct");
    let px_b = Rasterizer::new(&decoded)
        .rasterize_canvas(&frame, region, RasterOptions::default())
        .expect("rasterize decoded");
    assert_eq!(px_a, px_b);

    // Check pixel inside hero image has non-zero blue channel and is full color.
    let stride = 400 * usize::from(DENSITY);
    let sample_at = |x: usize, y: usize| -> [u8; 4] {
        let px = x * usize::from(DENSITY) + 1;
        let py = y * usize::from(DENSITY) + 1;
        let off = (py * stride + px) * 4;
        [px_a[off], px_a[off + 1], px_a[off + 2], px_a[off + 3]]
    };
    let hero_right = sample_at(290, 30);
    assert!(hero_right[0] > 200 && hero_right[2] == 200 && hero_right[3] == 255);
    let frame_border = sample_at(61, 61);
    assert_eq!(frame_border, [255, 180, 60, 255]);
    let frame_inner = sample_at(80, 75);
    assert_eq!(frame_inner, [20, 40, 80, 200]);

    // Check export packs both RGBA and GrayscaleAlpha strips cleanly.
    let out = tempfile::tempdir().expect("tempdir");
    let mut export_atlas = Atlas::default();
    let img_png = {
        let mut buf = Vec::new();
        let mut enc = png::Encoder::new(&mut buf, 2, 2);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .expect("hdr")
            .write_image_data(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0])
            .expect("data");
        buf
    };
    let decoded_png = Image::from_png(&img_png).expect("from_png");
    assert_eq!((decoded_png.width, decoded_png.height), (2, 2));
    export_atlas
        .register_image("test:png", decoded_png)
        .expect("reg png");
    let png_view = Node::<()>::image("p", ImageRef::new("test:png", 2, 2));
    CanvasFrame::compile(&engine, &mut export_atlas, png_view).expect("compile png");
    export_atlas
        .stage_hud_archive(out.path())
        .expect("stage")
        .publish()
        .expect("publish");
    assert!(out.path().join("forma.zip").is_file());
}

#[test]
fn runtime_vectors_render_across_hud_dialog_and_world_with_svg_and_gradients() {
    use forma_assets::VectorSupport;
    use forma_model::{Corners, Fill, Gradient, GradientStop, LineCap, LineJoin, Path, Stroke};
    use forma_render::{CanvasFrame, NativeDialogFrame, NativeDialogSpec};
    use std::sync::Arc;

    let svg = r##"
        <svg viewBox="0 0 64 64">
            <rect x="4" y="4" width="56" height="56" rx="10" fill="#1e293b"/>
            <path d="M16 44 L32 14 L48 44 Z" fill="#38bdf8" fill-opacity="0.75" stroke="#f8fafc" stroke-width="3"/>
        </svg>
    "##;
    let svg_graphic = Arc::new(forma_vector::parse_svg(svg).expect("parse svg"));

    let make_scene = || {
        let linear = Gradient::linear(
            [0.0, 0.0],
            [48.0, 0.0],
            vec![
                GradientStop::new(0.0, 0xffef4444),
                GradientStop::new(1.0, 0xff3b82f6),
            ],
        )
        .bands(5);
        let radial = Gradient::radial(
            [24.0, 24.0],
            22.0,
            vec![
                GradientStop::new(0.0, 0xfffef08a),
                GradientStop::new(1.0, 0xffe11d48),
            ],
        )
        .bands(5);
        Node::<()>::stack("vec-root")
            .size(200, 100)
            .child(
                Node::image("svg", Arc::clone(&svg_graphic))
                    .at(8, 12)
                    .size(48, 48),
            )
            .child(Node::new("canvas").at(72, 12).size(118, 76).draw(move |p| {
                let r_bounds = Rect::new(0, 0, 48, 24);
                p.fill_path(
                    r_bounds,
                    Arc::new(Path::rounded_rect(r_bounds, Corners::uniform(4))),
                    Fill::gradient(linear.clone()),
                );
                p.fill_path(
                    Rect::new(0, 28, 48, 48),
                    Arc::new(Path::circle(24.0, 24.0, 20.0)),
                    Fill::gradient(radial),
                );
                p.stroke_path(
                    Rect::new(66, 22, 32, 32),
                    Arc::new(Path::circle(16.0, 16.0, 13.0)),
                    Stroke::new(3.5, 0x22c55e)
                        .cap(LineCap::Round)
                        .join(LineJoin::Round),
                );
            }))
    };

    let mut atlas = Atlas::default();
    atlas
        .enable_vectors(VectorSupport::all())
        .expect("enable vectors");
    let text = TextCatalog::default();
    let engine = Engine::new(&text);

    let hud = CanvasFrame::compile(&engine, &mut atlas, make_scene()).expect("compile hud vectors");
    let dialog = NativeDialogFrame::compile(
        &engine,
        &mut atlas,
        NativeDialogSpec::new(forma_model::NativeDialogMode::Snapshot, make_scene()).size(200, 100),
    )
    .expect("compile dialog vectors");
    let world = WorldPanelFrame::compile(&engine, &mut atlas, Profile::new(200, 100), make_scene())
        .expect("compile world vectors");
    atlas.seal();

    let encoded_idx = atlas.index().encode().expect("encode index");
    let decoded_idx = forma_assets::GlyphIndex::decode(&encoded_idx).expect("decode index");
    let hud_replayed =
        CanvasFrame::render(&engine, &decoded_idx, make_scene()).expect("replay hud vectors");
    assert_eq!(hud.stream(), hud_replayed.stream());

    let bundle_bytes = PreviewBundle::encode(&atlas).expect("encode bundle");
    let bundle = PreviewBundle::decode(&bundle_bytes).expect("decode bundle");
    let raster = Rasterizer::new(&bundle);
    let region = Rect::new(0, 0, 200, 100);

    let hud_px = raster
        .rasterize_canvas(&hud, region, RasterOptions::default())
        .expect("rasterize hud");
    let dialog_px = raster
        .rasterize_native_dialog(&dialog, region, RasterOptions::default())
        .expect("rasterize dialog");
    let world_px = raster
        .rasterize_world_panel(&world, None, region, RasterOptions::world())
        .expect("rasterize world");

    let stride = 200 * usize::from(DENSITY);
    let sample_at = |buf: &[u8], x: usize, y: usize| -> [u8; 4] {
        let px = x * usize::from(DENSITY) + 1;
        let py = y * usize::from(DENSITY) + 1;
        let off = (py * stride + px) * 4;
        [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
    };

    for (name, buf) in [
        ("hud", &hud_px),
        ("dialog", &dialog_px),
        ("world", &world_px),
    ] {
        // Inside rounded SVG background
        let bg = sample_at(buf, 16, 20);
        assert!(bg[3] > 200, "{name} svg background alpha was {}", bg[3]);
        // Center of triangle (composited light blue over dark slate)
        let tri = sample_at(buf, 32, 38);
        assert!(tri[2] > tri[0] && tri[3] > 200, "{name} triangle {tri:?}");
        // Left vs right of linear gradient bar
        let g_left = sample_at(buf, 78, 24);
        let g_right = sample_at(buf, 114, 24);
        assert!(g_left[0] > g_left[2], "{name} grad left {g_left:?}");
        assert!(g_right[2] > g_right[0], "{name} grad right {g_right:?}");
        // Radial gradient center
        let rad = sample_at(buf, 96, 64);
        assert!(rad[0] > 200 && rad[1] > 180, "{name} radial center {rad:?}");
    }
}

#[test]
fn dynamic_rotating_vector_layer_reencodes_carrier_glyphs_and_shape_path_hits() {
    use forma_assets::{RunFont, VectorSupport};
    use forma_model::{Affine2, Fill, PathBuilder, Shape};
    use forma_render::{CanvasFrame, FramePatch};
    use std::sync::Arc;

    let mut diamond = PathBuilder::default();
    diamond.move_to(20.0, 2.0);
    diamond.line_to(38.0, 20.0);
    diamond.line_to(20.0, 38.0);
    diamond.line_to(2.0, 20.0);
    diamond.close();
    let diamond = Arc::new(diamond.build());

    let view = Node::stack("root")
        .size(160, 100)
        .child(
            Node::new("spin")
                .at(20, 20)
                .size(40, 40)
                .dynamic()
                .draw(|p| {
                    let mut b = PathBuilder::default();
                    b.move_to(20.0, 4.0);
                    b.line_to(36.0, 36.0);
                    b.line_to(4.0, 36.0);
                    b.close();
                    p.fill_path(
                        Rect::new(0, 0, 40, 40),
                        Arc::new(b.build()),
                        Fill::solid(0x38bdf8),
                    );
                }),
        )
        .child(
            Node::new("diamond-btn")
                .at(90, 20)
                .size(40, 40)
                .hit_shape(Shape::Path(Arc::clone(&diamond)))
                .role(Role::Button)
                .on_click(42_u8)
                .draw(move |p| {
                    p.fill_path(
                        Rect::new(0, 0, 40, 40),
                        Arc::clone(&diamond),
                        Fill::solid(0xf59e0b),
                    );
                }),
        );

    let mut atlas = Atlas::default();
    atlas
        .enable_vectors(VectorSupport::all())
        .expect("enable vectors");
    let text = TextCatalog::default();
    let engine = Engine::new(&text);

    let hud = CanvasFrame::compile(&engine, &mut atlas, view.clone()).expect("compile hud");
    let world = WorldPanelFrame::compile(&engine, &mut atlas, Profile::new(160, 100), view)
        .expect("compile world");
    atlas.seal();

    // Verify Shape::Path hit testing on both HUD and World:
    // Center of diamond (110, 40) hits; corner inside bounding box (92, 22) misses.
    assert_eq!(
        hud.at(110.0, 40.0).and_then(|i| hud.action(i).copied()),
        Some(42)
    );
    assert!(hud.at(92.0, 22.0).is_none());
    assert_eq!(world.pick(110.0, 40.0).map(|(a, _)| *a), Some(42));
    assert!(world.pick(92.0, 22.0).is_none());

    // Rotate and translate the dynamic vector layer; confirm carrier glyphs re-encode crisply.
    let tx = Affine2::rotation(0.6)
        .expect("rotation")
        .then(Affine2::translation(10, 6))
        .expect("translate");
    let rotated = hud
        .patched(atlas.index(), FramePatch::default().transform("spin", tx))
        .expect("patched");
    let has_carrier = rotated
        .stream()
        .runs
        .iter()
        .any(|run| matches!(run.font, RunFont::Carrier(_)));
    assert!(
        has_carrier,
        "rotated vector layer should emit carrier glyphs"
    );

    let bundle = PreviewBundle::from_atlas(&atlas).expect("bundle");
    let px = Rasterizer::new(&bundle)
        .rasterize_canvas(
            &rotated,
            Rect::new(0, 0, 160, 100),
            RasterOptions::default(),
        )
        .expect("rasterize");
    let stride = 160 * usize::from(DENSITY);
    let at = |x: usize, y: usize| -> [u8; 4] {
        let off = ((y * usize::from(DENSITY) + 1) * stride + (x * usize::from(DENSITY) + 1)) * 4;
        [px[off], px[off + 1], px[off + 2], px[off + 3]]
    };
    let shifted = at(48, 48);
    assert!(shifted[2] > 200 && shifted[3] == 255, "shifted {shifted:?}");
}

#[test]
fn native_text_cjk_baked_assets_and_gradients_across_all_surfaces() {
    use forma_assets::{RunFont, VectorSupport};
    use forma_model::{
        Background, Font, Gradient, GradientStop, NativeAsset, PlayerProfile, RichText, TextAlign,
        TextSpan, Typography,
    };
    use forma_projection::{Constraint, Paragraph, PreparedLine, TextKey};
    use forma_render::{CanvasFrame, NativeDialogFrame, NativeDialogSpec, RunContent};
    use std::sync::Arc;

    let baked_typo = Typography {
        font: Font::baked(),
        size: 10,
        line_height: 12,
        weight: 400,
        tracking: 0,
        align: TextAlign::Start,
        ..Typography::default()
    };
    let mut catalog = TextCatalog::default();
    let w = 24_i32;
    let h = 10_i32;
    let alpha: Arc<[u8]> =
        vec![255; (w * i32::from(DENSITY) * h * i32::from(DENSITY)) as usize].into();
    let para = Arc::new(Paragraph {
        width: w,
        height: h,
        baseline: Some(8),
        lines: vec![PreparedLine {
            id: 77,
            text: "BAKED".into(),
            bounds: Rect::new(0, 0, w, h),
            baseline: 8,
            rtl: false,
            truncated: false,
            alpha: Some(alpha),
        }],
    });
    for constraint in [
        Constraint::MinContent,
        Constraint::MaxContent,
        Constraint::Wrap(200),
        Constraint::Wrap(184),
    ] {
        catalog.insert(
            TextKey("BAKED".into(), baked_typo.clone(), constraint),
            Arc::clone(&para),
        );
    }

    let rich = RichText::new()
        .image(NativeAsset::item("minecraft:item/diamond"))
        .span(TextSpan::new(" Hello 世界 ").bold().color(0xffd700))
        .image(NativeAsset::PlayerHead {
            profile: PlayerProfile {
                uuid: None,
                name: Some("Alex".into()),
            },
            hat: true,
        });

    let root = Node::<u8>::column("panel")
        .size(200, 120)
        .padding(8)
        .gap(6)
        .background(Background::Gradient(
            Gradient::linear(
                [0.0, 0.0],
                [0.0, 120.0],
                vec![
                    GradientStop::rgb(0.0, 0x1e293b),
                    GradientStop::rgb(1.0, 0x0f172a),
                ],
            )
            .bands(8),
        ))
        .child(
            Node::new("baked-heading")
                .size(184, 12)
                .typography(baked_typo)
                .paint(Paint::Text(RichText::from("BAKED"))),
        )
        .child(
            Node::text("mixed", rich)
                .font(forma_model::Font::Native)
                .size(184, 12),
        )
        .child(
            Node::image("sword", NativeAsset::item("minecraft:item/diamond_sword"))
                .size(8, 8)
                .on_click(1),
        );

    let mut atlas = Atlas::default();
    atlas
        .enable_vectors(VectorSupport::all())
        .expect("enable vectors");
    let engine = Engine::new(&catalog);

    let hud = CanvasFrame::compile(&engine, &mut atlas, root.clone()).expect("hud");
    let dialog = NativeDialogFrame::compile(
        &engine,
        &mut atlas,
        NativeDialogSpec::new(forma_model::NativeDialogMode::Snapshot, root.clone()).size(200, 120),
    )
    .expect("dialog");
    let world =
        WorldPanelFrame::compile(&engine, &mut atlas, Profile::new(200, 120), root).expect("world");
    atlas.seal();

    for (name, streams) in [
        ("hud", vec![hud.stream()]),
        ("dialog", vec![dialog.stream()]),
        ("world", world.planes().iter().map(AsRef::as_ref).collect()),
    ] {
        let runs = || streams.iter().flat_map(|stream| &stream.runs);
        assert!(
            runs().any(|r| {
                r.font == RunFont::Native
                    && r.bold
                    && r.as_text().is_some_and(|t| t.contains("Hello 世界"))
            }),
            "{name} missing bold native CJK+Latin run: {streams:?}"
        );
        assert!(
            runs().any(|r| {
                matches!(&r.content, RunContent::AtlasSprite { sprite, .. } if sprite == "minecraft:item/diamond")
            }),
            "{name} missing AtlasSprite run: {streams:?}"
        );
        assert!(
            runs().any(|r| matches!(&r.content, RunContent::PlayerHead { .. })),
            "{name} missing PlayerHead run: {streams:?}"
        );
    }
    assert!(
        hud.stream().runs.iter().any(|r| r.font == RunFont::Ui),
        "hud missing baked RunFont::Ui run"
    );

    let bundle = PreviewBundle::from_atlas(&atlas).expect("bundle");
    let raster = Rasterizer::new(&bundle);
    let region = Rect::new(0, 0, 200, 120);
    for (name, px) in [
        (
            "hud",
            raster
                .rasterize_canvas(&hud, region, RasterOptions::default())
                .expect("raster hud"),
        ),
        (
            "dialog",
            raster
                .rasterize_native_dialog(&dialog, region, RasterOptions::default())
                .expect("raster dialog"),
        ),
        (
            "world",
            raster
                .rasterize_world_panel(&world, None, region, RasterOptions::world())
                .expect("raster world"),
        ),
    ] {
        assert!(
            px.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
            "{name} raster output unexpectedly blank"
        );
    }
}

#[cfg(feature = "build")]
#[test]
fn animated_sheets_replay_multiple_precompiled_frames() {
    use forma_assets::Image;
    use forma_model::ImageRef;
    use forma_preview::{PreviewSession, Workbench};
    let sheet = ImageRef::new("sprite-sheet", 4, 2);
    let colors = [0xff0000_u32, 0xff0000, 0x0000ff, 0x0000ff];
    let pixels = colors
        .into_iter()
        .cycle()
        .take(8)
        .flat_map(|color| {
            let [_, r, g, b] = color.to_be_bytes();
            [r, g, b, 255]
        })
        .collect();
    let workbench = Workbench::new("Animation")
        .image(&sheet, Image::from_rgba(4, 2, pixels).expect("image"))
        .expect("register image")
        .hud(
            "animation",
            "Animation",
            forma_render::HudPlacement {
                anchor: forma_render::Anchor::TopLeft,
                ..Default::default()
            },
            move |_| {
                Node::new("sheet").size(20, 20).paint(Paint::Image(
                    forma_model::ImageSpec::new(
                        forma_model::PixelSheet::new(sheet.clone(), 2, 1)
                            .play(2)
                            .unwrap(),
                    )
                    .fit(ImageFit::Fill),
                ))
            },
        );
    let atlas = workbench.build_atlas().expect("atlas");
    let mut session = PreviewSession::with_app(
        workbench,
        PreviewBundle::from_atlas(&atlas).expect("bundle"),
    );
    session.render().expect("first render");
    let first = session.pixels(5, 5, 1, 1).expect("first pixels");
    assert_eq!(&first[..4], &[255, 0, 0, 255]);
    session.advance(500).expect("advance");
    session.render().expect("second render");
    let next = session.pixels(5, 5, 1, 1).expect("second pixels");
    assert_eq!(&next[..4], &[0, 0, 255, 255]);

    session.open(0).expect("open a fresh mount");
    session.render().expect("remount");
    assert_eq!(
        session.pixels(5, 5, 1, 1).expect("first pixels again"),
        first
    );
}

#[cfg(feature = "build")]
#[test]
fn only_displayed_motion_schedules_preview_redraws() {
    use forma_model::Animation;
    for case in 0..3 {
        let workbench = forma_preview::Workbench::new("Motion").screen(
            "page",
            "Page",
            move |_| {
                let base = Node::<()>::new("root").size(40, 40).bg_rgb(0xaabbcc);
                match case {
                    0 => base.draw(|p| p.pulse(|p| p.fill(Rect::new(0, 0, 12, 12), 0xffffff))),
                    1 => base.at_width(
                        2000,
                        Node::new("root").animate(Animation::rotate_turns(1).repeat_forever()),
                    ),
                    _ => base.tooltip(
                        Node::new("tooltip").animate(Animation::fade_in().repeat_forever()),
                    ),
                }
            },
            |_, _| Ok(()),
        );
        let mut session = workbench.into_session().unwrap();
        let frame: serde_json::Value = serde_json::from_str(&session.render().unwrap()).unwrap();
        assert_eq!(frame["nextMs"].as_u64(), (case == 0).then_some(50));
    }
}

#[cfg(feature = "build")]
#[test]
fn finished_clip_posts_one_message_after_publication() {
    use forma_model::{Animation, AnimationOutcome, Input};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let received = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&received);
    let mut session = forma_preview::Workbench::new("Motion")
        .screen(
            "page",
            "Page",
            |_| {
                Node::new("root")
                    .size(40, 40)
                    .bg_rgb(0xaabbcc)
                    .animate(Animation::fade_in().duration_ms(100))
                    .on_animation(())
            },
            move |ctx, ()| {
                assert!(matches!(
                    ctx.input(),
                    Input::Animation(AnimationOutcome::Finished)
                ));
                count.fetch_add(1, Ordering::Relaxed);
                Ok(())
            },
        )
        .into_session()
        .unwrap();
    session.render().unwrap();
    session.advance(100).unwrap();
    let frame: serde_json::Value = serde_json::from_str(&session.render().unwrap()).unwrap();
    assert_eq!(received.load(Ordering::Relaxed), 0);
    assert_eq!(frame["nextMs"], 1);
    for delay in [1, 50, 100] {
        session.advance(delay).unwrap();
        session.render().unwrap();
        assert_eq!(received.load(Ordering::Relaxed), 1);
    }
}

#[test]
fn independent_rgb_and_opacity_waves_survive_bundle_roundtrip() {
    use forma_model::{Effect, Oscillator, Wave};
    use forma_render::CanvasFrame;
    let effect = Effect::opacity(Oscillator {
        wave: Wave::Square,
        ticks: 40.try_into().unwrap(),
        phase: 0,
        range: [128, 255],
    })
    .with_color(Oscillator {
        wave: Wave::Triangle,
        ticks: 20.try_into().unwrap(),
        phase: 128,
        range: [[255, 0, 0], [0, 0, 255]],
    });
    let mut atlas = Atlas::default();
    let node = Node::<()>::new("material").size(8, 8).draw(|p| {
        p.effect(effect, |p| p.fill(Rect::new(0, 0, 8, 8), 0xffffff));
    });
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, node.clone()).unwrap();
    atlas.seal();
    let bundle = PreviewBundle::decode(&PreviewBundle::encode(&atlas).unwrap()).unwrap();
    let raster = Rasterizer::new(&bundle);
    let sample = |frame, elapsed_secs| {
        let pixels = raster
            .rasterize_canvas(
                frame,
                Rect::new(2, 2, 1, 1),
                RasterOptions {
                    elapsed_secs,
                    ..Default::default()
                },
            )
            .unwrap();
        <[u8; 4]>::try_from(&pixels[..4]).unwrap()
    };
    assert_eq!(sample(&frame, 0.), [255, 0, 0, 255]);
    assert_eq!(sample(&frame, 0.5), [0, 0, 255, 255]);
    assert_eq!(sample(&frame, 1.), [255, 0, 0, 128]);
    assert_eq!(sample(&frame, 1200.), sample(&frame, 0.));
    let mut still = node;
    still.reduce_motion();
    let reduced = CanvasFrame::render(&Engine::default(), atlas.index(), still).unwrap();
    assert_eq!(sample(&reduced, 1.), [255; 4]);
}

#[test]
fn cover_crops_the_canvas_and_keeps_clips_in_source_space() {
    use forma_model::ViewportFit;
    use forma_preview::PreviewViewport;
    use forma_render::CanvasFrame;
    let mut atlas = Atlas::default();
    let root = Node::<()>::new("art").size(960, 540).draw(|p| {
        p.viewport(ViewportFit::Cover, |p| {
            p.clip(Rect::new(120, 0, 120, 60), |p| {
                p.fill(Rect::new(100, 0, 160, 60), 0x123456)
            });
        });
    });
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, root).unwrap();
    let bundle = PreviewBundle::from_atlas(&atlas).unwrap();
    let raster = Rasterizer::new(&bundle);
    // 4:3 scales by 4/3 and crops 160 pixels from each horizontal edge.
    for (x, y, alpha) in [(0, 0, 255), (159, 79, 255), (160, 79, 0), (159, 80, 0)] {
        let pixels = raster
            .rasterize_viewport(
                &frame,
                PreviewViewport::Classic,
                Rect::new(x, y, 1, 1),
                RasterOptions::default(),
            )
            .unwrap();
        assert_eq!(pixels.len(), 4 * usize::from(DENSITY).pow(2));
        assert!(
            pixels.as_chunks::<4>().0.iter().all(|p| p[3] == alpha),
            "{x},{y}"
        );
    }
}
