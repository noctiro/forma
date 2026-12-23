//! Verify text shaping, font selection and glyph replay across the rendering pipeline.
mod support;
use forma_assets::{Atlas, Glyph, Ink};
use forma_font_compiler::render;
use forma_layout::{Engine, FontBook};
use forma_model::{EngineError, Font, Node, Paint, Profile, RichText, Style, TextSpan, Typography};
use std::sync::Arc;

#[test]
fn native_flat_rows_snap_to_the_nearest_complete_line_for_static_and_retained_views() {
    use forma::drawing::{GlyphStream, NativeDialogFrame, NativeDialogSpec, WorldPanelFrame};

    let row = |stream: &GlyphStream| {
        let text: String = stream.runs.iter().filter_map(|run| run.as_text()).collect();
        text.split_once("Hi").unwrap().0.matches('\n').count()
    };
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    for retained in [false, true] {
        for (top, height, dialog_row, world_row) in [(14, 40, 2, 1), (17, 40, 2, 2), (17, 26, 1, 1)]
        {
            let label = Node::<()>::text("label", "Hi")
                .font(forma_model::Font::Native)
                .size(48, 9)
                .at(0, top);
            let root = Node::stack("root").child(if retained { label.dynamic() } else { label });
            let spec = NativeDialogSpec::new(forma_model::NativeDialogMode::Snapshot, root.clone())
                .size(80, height);
            let dialog = NativeDialogFrame::compile(&engine, &mut atlas, spec).unwrap();
            assert_eq!(row(dialog.stream()), dialog_row);
            let world =
                WorldPanelFrame::compile(&engine, &mut atlas, Profile::new(80, height), root)
                    .unwrap();
            assert_eq!(row(world.planes().last().unwrap().as_ref()), world_row);
        }
    }
}

#[test]
fn mixed_type_sizes_native_text_and_inline_items_share_a_baseline() {
    use forma_model::NativeAsset;
    use forma_projection::{DrawOp, native_metrics};

    let rich = RichText::new()
        .span(TextSpan::new("Atlas").font(Font::baked()).size(24))
        .span(TextSpan::new("地圖").font(Font::Native))
        .image(NativeAsset::item("minecraft:item/map"))
        .span(TextSpan::new("12").font(Font::baked_charset("12")).size(12));
    let fonts = support::fonts();
    let scene = Engine::new(&fonts)
        .project(&Node::text("title", rich), Profile::new(250, 48))
        .unwrap();
    let lines = &scene.layout.lines;
    assert_eq!(lines.len(), 4);
    let baseline = lines[0].baseline;
    assert!(lines.iter().all(|run| run.baseline == baseline));
    let native = lines.iter().find(|run| run.text == "地圖").unwrap();
    assert_eq!(native.bounds.top + native_metrics::BASELINE, baseline);
    assert_eq!(native.bounds.height, native_metrics::LINE_HEIGHT);
    let item = scene
        .display_list
        .iter()
        .find(|draw| matches!(draw.op, DrawOp::NativeAsset { .. }))
        .unwrap();
    assert_eq!(item.bounds.top, native.bounds.top);
}

#[test]
fn slots_prepare_the_entire_alphabet_without_drawing_it() {
    use forma_assets::GlyphIndex;
    let slot = |value: &str| {
        Node::new("name")
            .font(Font::baked_charset("Aa_9"))
            .paint(Paint::Text(RichText::from(value)))
    };
    let fonts = support::fonts();
    let profile = Profile::new(100, 24);
    let projection = Engine::new(&fonts).project(&slot(""), profile).unwrap();
    assert!(projection.display_list.is_empty());
    let mut atlas = Atlas::default();
    forma_font_compiler::compile(&mut atlas, projection.static_batch().unwrap()).unwrap();
    atlas.set_text(fonts.into_catalog()).unwrap();
    let bytes = atlas.index().encode().unwrap();
    let index = GlyphIndex::decode(&bytes).unwrap();
    let engine = Engine::new(index.text());
    let filled = engine.project(&slot("Aa_9"), profile).unwrap();
    assert_eq!(filled.layout.lines.len(), 4);
    assert!(render(&index, filled.static_batch().unwrap()).is_ok());
    assert!(matches!(
        engine.project(&slot("!"), profile),
        Err(EngineError::MissingGlyph(_))
    ));
}

#[test]
fn missing_fonts_do_not_silently_use_system_metrics() {
    assert!(FontBook::new("zh-CN", []).is_ok());
    assert!(FontBook::new("ar", [vec![0, 1, 0, 0]]).is_err());
    let view = Node::new("label")
        .styled(Style {
            typography: Typography {
                font: Font::baked(),
                ..Typography::default()
            },
            ..Default::default()
        })
        .paint(Paint::Text(RichText::from(TextSpan::new("Hello").color(0))));
    assert!(matches!(
        Engine::default().project(&view, Profile::new(100, 32)),
        Err(EngineError::Unavailable(_))
    ));
}

#[test]
fn masks_preserve_alpha_advance_and_lock_identity() {
    let mut atlas = Atlas::default();
    let alpha: Arc<[u8]> = Arc::from([0, 255, 0, 90, 255, 1]);
    let glyph = Glyph {
        ink: Ink::Mask(Arc::clone(&alpha)),
        width: 3,
        height: 2,
        placement: forma_assets::GlyphPlacement::Flat(0),
    };
    let code = atlas.intern(glyph.clone()).unwrap();
    assert_eq!(atlas.advance(code), Some(4));
    assert_eq!(atlas.alpha(&glyph).len(), 21);
    assert_eq!(&atlas.alpha(&glyph)[..6], alpha.as_ref());
    let unpadded = Glyph {
        placement: forma_assets::GlyphPlacement::Flat(7),
        ..glyph.clone()
    };
    assert_eq!(atlas.alpha(&unpadded).as_ptr(), alpha.as_ptr());
    let restored = forma_assets::GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
    assert_eq!(restored.measure(&glyph), Ok((code, 4)));
    assert!(
        atlas
            .intern(Glyph {
                ink: Ink::Mask(Arc::from([1, 0, 0, 1, 1, 0])),
                ..glyph
            })
            .is_err()
    );
    let view = Node::new("mask").paint(Paint::Mask {
        alpha,
        color: 0xabcdef,
    });
    let projection = Engine::default()
        .project(&view, Profile::new(3, 2))
        .unwrap();
    let stream = render(&restored, projection.static_batch().unwrap()).unwrap();
    assert_eq!(
        stream.runs[0].as_text().and_then(|t| t.chars().next()),
        Some(code)
    );
    assert_eq!((stream.advance, stream.peak), (3, 4));
}

#[test]
fn shaped_text_and_clipping_replay_without_a_font_book() {
    let fonts = support::fonts();
    let view = Node::new("scroll")
        .styled(Style {
            scroll: [0, 3],
            ..Default::default()
        })
        .child(
            Node::new("label")
                .font(Font::baked())
                .paint(Paint::Text(RichText::from(
                    TextSpan::new("Ae\u{301}B\n\nCD").color(0xff00aa),
                ))),
        );
    let profile = Profile::new(90, 54);
    let projection = Engine::new(&fonts).project(&view, profile).unwrap();
    assert_eq!(projection.layout.lines.first().unwrap().text, "Ae\u{301}B");
    assert_eq!(projection.layout.lines.last().unwrap().text, "CD");
    assert_eq!(projection.display_list[0].clip.top, 0);
    assert_eq!(projection.display_list.last().unwrap().clip.bottom(), 54);
    let mut atlas = Atlas::default();
    let expected =
        forma_font_compiler::compile(&mut atlas, projection.static_batch().unwrap()).unwrap();
    atlas.set_text(fonts.into_catalog()).unwrap();
    atlas.seal();
    let index = forma_assets::GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
    let engine = Engine::new(index.text());
    let replay = engine.project(&view, profile).unwrap();
    assert_eq!(
        render(&index, replay.static_batch().unwrap()).unwrap(),
        expected
    );
    assert!(engine.project(&view, Profile::new(89, 54)).is_err());
}

#[test]
fn native_text_respects_the_same_line_limit_for_breaks_and_wrapping() {
    use forma_model::NativeAsset;
    use forma_projection::DrawOp;

    let view = |content, max_lines| {
        Node::text("message", content).styled(Style {
            typography: Typography {
                font: Font::Native,
                max_lines: Some(max_lines),
                ..Typography::default()
            },
            ..Style::default()
        })
    };
    let rich = RichText::new()
        .push("one   \n")
        .span(TextSpan::new("two").color(0x123456))
        .push("\nthree")
        .image(NativeAsset::item("minecraft:item/map"));
    let scene = Engine::default()
        .project(&view(rich, 2), Profile::new(120, 64))
        .unwrap();
    let lines = &scene.layout.lines;
    assert_eq!(
        lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        ["one", "two"]
    );
    assert!(lines[0].baseline < lines[1].baseline);
    assert!(
        !scene
            .display_list
            .iter()
            .any(|p| matches!(p.op, DrawOp::NativeAsset { .. }))
    );
    let wrapped = Engine::default()
        .project(
            &view(RichText::new().push("one two three"), 1),
            Profile::new(24, 64),
        )
        .unwrap();
    assert_eq!(wrapped.layout.lines.len(), 1);
    assert_eq!(wrapped.layout.lines[0].text, "one");
    assert!(matches!(
        Engine::default().project(&view(RichText::new().push("one"), 0), Profile::new(24, 64)),
        Err(EngineError::Layout(_))
    ));
}

#[test]
fn packaged_single_lines_realign_only_when_the_full_text_fits() {
    use forma_layout::TextProvider;
    use forma_model::TextAlign;
    use forma_projection::Constraint;
    for align in [TextAlign::Start, TextAlign::Center, TextAlign::End] {
        let fonts = support::fonts();
        let style = Typography {
            align,
            ..Default::default()
        };
        let source = fonts
            .paragraph("Audio", &style, Constraint::Wrap(180))
            .unwrap();
        let catalog = fonts.into_catalog();
        let resized = catalog
            .paragraph("Audio", &style, Constraint::Wrap(144))
            .unwrap();
        let expected = support::fonts()
            .paragraph("Audio", &style, Constraint::Wrap(144))
            .unwrap();
        assert_eq!(resized.lines[0].bounds, expected.lines[0].bounds);
        assert_eq!(resized.lines[0].id, source.lines[0].id);
        assert!(
            catalog
                .paragraph("Audio", &style, Constraint::Wrap(10))
                .is_err()
        );
        assert!(
            catalog
                .paragraph("Other", &style, Constraint::Wrap(144))
                .is_err()
        );
    }
}

#[test]
fn world_separates_graphics_and_native_ink_and_reuses_the_unedited_plane() {
    use forma::drawing::{FramePatch, WorldPanelFrame};
    use forma_model::{Background, Rgba};
    for dynamic in [false, true] {
        let mut atlas = Atlas::default();
        let root = Node::<()>::stack("root")
            .child(
                Node::text("label", "Total points 0")
                    .at(0, 10)
                    .font(Font::Native)
                    .size(90, 10),
            )
            .child(
                Node::new("thumb")
                    .size(4, 16)
                    .at(100, 0)
                    .background(Background::Solid(Rgba::rgb(0xffffff))),
            );
        let root = if dynamic { root.dynamic() } else { root };
        let frame =
            WorldPanelFrame::compile(&Engine::default(), &mut atlas, Profile::new(120, 40), root)
                .unwrap();
        assert_eq!(frame.planes().len(), 2);
        let text = frame.plane_ids().position(|id| id.is_native()).unwrap();
        assert!(frame.plane_ids().all(|id| id.is_dynamic() == dynamic));
        assert!(
            frame.planes()[text]
                .stream
                .runs
                .iter()
                .any(|r| r.as_text().is_some_and(|s| s.contains("Total points 0")))
        );
        if dynamic {
            let next = frame
                .patched(atlas.index(), FramePatch::default().translate("root", 0, 1))
                .unwrap();
            assert!(Arc::ptr_eq(
                &next.planes()[text].stream,
                &frame.planes()[text].stream
            ));
            assert!(!Arc::ptr_eq(
                &next.planes()[1 - text].stream,
                &frame.planes()[1 - text].stream
            ));
        }
    }
}

#[test]
fn custom_font_is_shared_by_pack_layout_and_native_output() {
    use forma::drawing::{GlyphIndex, WorldPanelFrame};
    use forma_assets::{FontFace, GlyphMetrics, NativeFonts, positioning};
    let glyph = GlyphMetrics::new(4.25, 0.5).unwrap();
    let face = FontFace::new("qa:test".into(), [('i', glyph)].into()).unwrap();
    let fonts = NativeFonts::external("test".into(), Some(face), None).unwrap();
    let mut atlas = Atlas::with_native_fonts(fonts);
    let root = Node::<()>::text("label", "iii\u{e000}")
        .font(Font::Native)
        .size(21, 10);
    let profile = Profile::new(21, 20);
    let engine = Engine::default();
    let frame = WorldPanelFrame::compile(&engine, &mut atlas, profile, root.clone()).unwrap();
    let index = GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
    let replay = WorldPanelFrame::render(&engine, &index, profile, root).unwrap();
    assert_eq!(frame.planes(), replay.planes());
    assert_eq!(
        index.native_fonts().measure("iii", false, false).units(),
        12 * 65536 + 49152
    );
    let stream = &frame.planes()[0].stream;
    let text: String = stream.runs.iter().filter_map(|run| run.as_text()).collect();
    assert!(text.contains("iii�"));
    assert!(text.contains(positioning::FRACTIONS[1]));
    assert_eq!(stream.advance, 21);
}

#[test]
fn fractional_provider_does_not_accumulate_drift_at_any_hud_anchor() {
    use forma::drawing::{Anchor, CanvasFrame, RunFont};
    use forma_assets::{FontFace, GlyphMetrics, NativeFonts, positioning};
    use forma_render::viewport_offset;

    let face = FontFace::new(
        "qa:test".into(),
        [
            ('A', GlyphMetrics::new(16. / 3., 1.).unwrap()),
            ('B', GlyphMetrics::new(5.25, 1.).unwrap()),
        ]
        .into(),
    )
    .unwrap();
    let fonts = NativeFonts::external("source".into(), Some(face), None).unwrap();
    let mut atlas = Atlas::with_native_fonts(fonts.clone());
    let input = "AAAB".repeat(20);
    let view = Node::<()>::text("label", input.clone())
        .font(Font::Native)
        .size(600, 10)
        .at(0, 300);
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, view).unwrap();
    for anchor in [
        Anchor::Center,
        Anchor::TopLeft,
        Anchor::TopRight,
        Anchor::BottomLeft,
        Anchor::BottomRight,
        Anchor::Top,
        Anchor::Bottom,
        Anchor::Left,
        Anchor::Right,
    ] {
        let base = viewport_offset(anchor) as f32;
        let mut x = base;
        let mut origin = None;
        let mut wanted = 0_f64;
        let mut consumed = 0;
        for run in &frame.stream().runs {
            for ch in run.as_text().unwrap().chars() {
                if let Some(advance) = positioning::advance(ch) {
                    x += advance as f32;
                } else if let Some(f) = positioning::fraction(ch) {
                    x += f32::from(f) / 65536.;
                } else if run.font == RunFont::Ui {
                    let correction = positioning::correction_units(ch).unwrap();
                    assert!(fonts.corrections().any(|v| v == correction));
                    x += correction as f32 / 65536.;
                } else {
                    let start = *origin.get_or_insert(x);
                    assert!(
                        (f64::from(x - start) - wanted).abs() <= 0.251,
                        "{anchor:?}, {consumed}"
                    );
                    let w = if ch == 'A' { 16. / 3. } else { 5.25 };
                    x += w as f32;
                    wanted += w;
                    consumed += 1;
                }
            }
        }
        assert_eq!(consumed, input.len());
        assert_eq!(x, base, "{anchor:?}");
    }
}

#[test]
fn dialog_static_and_retained_native_lines_share_one_row_origin() {
    use forma::drawing::{NativeDialogFrame, NativeDialogSpec};
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    let label = |key: &'static str, value: &'static str, top| {
        Node::<()>::text(key, value)
            .font(Font::Native)
            .size(72, 9)
            .at(0, top)
    };
    for (a, b) in [(18, 36), (36, 0)] {
        let spec = || {
            NativeDialogSpec::new(
                forma_model::NativeDialogMode::Live {
                    exit: forma_model::NodeId::from_path("close"),
                },
                Node::stack("root")
                    .child(
                        Node::new("close")
                            .at(76, 54)
                            .size(16, 12)
                            .bg_rgb(0xffffff)
                            .on_click(()),
                    )
                    .child(label("fixed", "FIXED", a))
                    .child(label("moving", "MOVING", b).dynamic()),
            )
            .size(96, 72)
        };
        let compiled = NativeDialogFrame::compile(&engine, &mut atlas, spec()).unwrap();
        let rendered = NativeDialogFrame::render(&engine, atlas.index(), spec()).unwrap();
        let moved = rendered
            .patched(
                atlas.index(),
                forma::drawing::FramePatch::default().translate("moving", 0, 9),
            )
            .unwrap();
        for (frame, b) in [(compiled, b), (rendered, b), (moved, b + 9)] {
            let text: String = frame
                .stream()
                .runs
                .iter()
                .filter_map(|run| run.as_text())
                .collect();
            for (name, top) in [("FIXED", a), ("MOVING", b)] {
                assert_eq!(
                    text.split_once(name).unwrap().0.matches('\n').count() as i32,
                    i32::from(top) / 9
                );
            }
        }
    }
}

#[test]
fn hidden_world_content_releases_its_plane_until_restored() {
    use forma::drawing::{FramePatch, WorldPanelFrame};
    let mut atlas = Atlas::default();
    let root = Node::<()>::text("label", "Hi")
        .font(Font::Native)
        .size(48, 9)
        .dynamic();
    let frame =
        WorldPanelFrame::compile(&Engine::default(), &mut atlas, Profile::new(80, 40), root)
            .unwrap();
    assert_eq!(frame.planes().len(), 1);
    let hidden = frame
        .patched(atlas.index(), FramePatch::default().visible("label", false))
        .unwrap();
    assert!(hidden.planes().is_empty());
    let restored = hidden
        .patched(atlas.index(), FramePatch::default().visible("label", true))
        .unwrap();
    assert!(restored.plane_ids().eq(frame.plane_ids()));
    assert_eq!(restored.planes(), frame.planes());
}

#[test]
fn partially_clipped_native_lines_do_not_snap_back_onto_the_canvas() {
    use forma::drawing::{NativeDialogFrame, NativeDialogSpec, WorldPanelFrame};
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    for retained in [false, true] {
        let label = Node::<()>::text(
            "label",
            RichText::new().span(TextSpan::new("Hi").font(Font::Native)),
        )
        .size(48, 9)
        .at(0, -4);
        let root = Node::stack("root").child(if retained { label.dynamic() } else { label });
        let dialog = NativeDialogFrame::compile(
            &engine,
            &mut atlas,
            NativeDialogSpec::new(forma_model::NativeDialogMode::Snapshot, root.clone())
                .size(80, 40),
        )
        .unwrap();
        assert!(
            !dialog
                .stream()
                .runs
                .iter()
                .filter_map(|r| r.as_text())
                .any(|s| s.contains("Hi")),
            "retained={retained}"
        );
        let world =
            WorldPanelFrame::compile(&engine, &mut atlas, Profile::new(80, 40), root).unwrap();
        assert!(world.planes().is_empty(), "retained={retained}");
    }
}

#[test]
fn world_depth_uses_the_snapped_native_row_for_overlap() {
    use forma::drawing::WorldPanelFrame;
    let mut atlas = Atlas::default();
    for retained in [false, true] {
        // The last strip misses the layout box at y=14 but covers the row at y=10.
        let root = Node::<()>::stack("root")
            .child(Node::new("back").size(24, 2).bg_rgb(0x112233))
            .child(
                Node::text("label", "Hi")
                    .font(Font::Native)
                    .size(24, 9)
                    .at(0, 14),
            )
            .child(Node::new("front").size(24, 2).at(0, 10).bg_rgb(0xff0000));
        let frame = WorldPanelFrame::compile(
            &Engine::default(),
            &mut atlas,
            Profile::new(80, 40),
            if retained { root.dynamic() } else { root },
        )
        .unwrap();
        assert_eq!(
            frame
                .plane_ids()
                .map(|id| id.is_native())
                .collect::<Vec<_>>(),
            [false, true, false]
        );
    }
}

#[test]
fn world_images_batch_at_their_requested_scale_in_static_and_retained_panels() {
    use forma::drawing::WorldPanelFrame;
    for dynamic in [false, true] {
        let mut root = Node::<()>::stack("root");
        for i in 0..4 {
            root = root.child(
                Node::image(
                    format!("icon{i}"),
                    forma_model::NativeAsset::item("minecraft:item/diamond"),
                )
                .at(8 + 56 * i, 8)
                .size(40, 40),
            );
        }
        let root = if dynamic { root.dynamic() } else { root };
        let frame = WorldPanelFrame::compile(
            &Engine::default(),
            &mut Atlas::default(),
            Profile::new(224, 56),
            root,
        )
        .unwrap();
        assert_eq!(frame.planes().len(), 1);
        assert_eq!(
            frame.planes()[0].image,
            Some(forma_render::WorldImage {
                bounds: forma_model::Rect::new(8, 8, 40, 40),
                angle: 0,
                alpha: 255
            })
        );
    }
}

#[test]
fn native_images_use_requested_destination() {
    use forma_model::{ImageSpec, NativeAsset, Rect};
    use forma_projection::DrawOp;
    let image = ImageSpec::new(NativeAsset::item("minecraft:item/apple"));
    let root = Node::stack("root").child(Node::image("apple", image).height(28).at(7, 5));
    let scene = Engine::default()
        .project(&root, Profile::new(80, 48))
        .unwrap();
    let draw = &scene.display_list[0];
    assert_eq!(draw.bounds, Rect::new(7, 5, 28, 28));
    assert!(matches!(draw.op, DrawOp::NativeAsset { .. }));
}

#[test]
fn inline_image_reserves_requested_advance_and_aligns_to_text_baseline() {
    use forma_model::{InlineAlign, InlineImage, NativeAsset};
    use forma_projection::DrawOp;
    let rich = RichText::new()
        .image(
            InlineImage::new(NativeAsset::item("minecraft:item/apple"))
                .size(24, 24)
                .align(InlineAlign::Baseline)
                .gap(4),
        )
        .push("A");
    let scene = Engine::default()
        .project(
            &Node::text("text", rich).font(Font::Native),
            Profile::new(100, 48),
        )
        .unwrap();
    let image = scene
        .display_list
        .iter()
        .find(|p| matches!(p.op, DrawOp::NativeAsset { .. }))
        .unwrap();
    let text = &scene.layout.lines[0];
    assert_eq!(image.bounds.bottom(), text.baseline);
    assert_eq!(image.bounds.right() + 4, text.bounds.left);
}

#[test]
fn image_sampling_includes_background_and_inline_is_repeatable() {
    use forma_model::{Background, ImageRef, ImageSpec, InlineImage, Paint, TextRun};
    let image = ImageSpec::new(
        forma_model::PixelSheet::new(ImageRef::new("test:frames", 16, 8), 2, 1)
            .play(2)
            .unwrap(),
    );
    let mut node = Node::<()>::new("mixed").paint(Paint::Text(
        RichText::new().image(InlineImage::new(image.clone())),
    ));
    node.style.appearance.background = Some(Background::Image(image));
    for (ms, expected) in [(550, 1), (1050, 0), (600, 1)] {
        node.sample_images(std::time::Duration::from_millis(ms));
        let Some(Background::Image(bg)) = &node.style.appearance.background else {
            panic!()
        };
        let Some(Paint::Text(t)) = &node.paint else {
            panic!()
        };
        let TextRun::Image(run) = &t.runs[0] else {
            panic!()
        };
        assert_eq!(
            bg.source().pixels().unwrap().region().unwrap().left,
            expected * 8
        );
        assert_eq!(bg, &run.image);
        assert_eq!(node.image_sources().count(), 2);
    }
}

#[test]
fn world_images_keep_natural_size_pose_and_reject_partial_clips() {
    use forma::drawing::{FramePatch, WorldPanelFrame};
    let mut atlas = Atlas::default();
    let root = Node::<()>::stack("root").child(
        Node::image(
            "icon",
            forma_model::NativeAsset::item("minecraft:item/apple"),
        )
        .size(8, 8)
        .at(20, 20)
        .dynamic(),
    );
    let frame =
        WorldPanelFrame::compile(&Engine::default(), &mut atlas, Profile::new(64, 64), root)
            .unwrap();
    let faded = frame
        .patched(atlas.index(), FramePatch::default().opacity("icon", 128))
        .unwrap();
    assert_eq!(faded.planes()[0].image.unwrap().alpha, 128);
    let scaled = frame
        .patched(
            atlas.index(),
            FramePatch::default().transform("icon", forma_model::Affine2::scale(2., 2.).unwrap()),
        )
        .unwrap();
    assert_eq!(scaled.planes()[0].image.unwrap().bounds.width, 16);
    assert!(matches!(
        frame.patched(
            atlas.index(),
            FramePatch::default().translate("icon", -24, 0)
        ),
        Err(EngineError::Unsupported { .. })
    ));
    assert_eq!(frame.planes()[0].image.unwrap().alpha, 255);
}

#[test]
fn retained_pixels_stay_visible_when_partly_clipped() {
    use forma::drawing::{FramePatch, WorldPanelFrame};
    use forma_model::ImageRef;
    let mut atlas = Atlas::default();
    atlas
        .register_image(
            "test:apple",
            forma_assets::Image::from_rgba(2, 2, vec![255; 16]).unwrap(),
        )
        .unwrap();
    let root = Node::<()>::stack("root").child(
        Node::image("icon", ImageRef::new("test:apple", 2, 2))
            .size(40, 40)
            .at(10, 10)
            .dynamic(),
    );
    let profile = Profile::new(64, 64);
    WorldPanelFrame::compile(&Engine::default(), &mut atlas, profile, root.clone()).unwrap();
    atlas.seal();
    let original =
        WorldPanelFrame::render(&Engine::default(), atlas.index(), profile, root).unwrap();
    let clipped = original
        .patched(
            atlas.index(),
            FramePatch::default().translate("icon", -15, 0),
        )
        .unwrap();
    assert_eq!(clipped.planes().len(), 1);
    assert!(!clipped.planes()[0].id.is_native());
    let restored = clipped
        .patched(atlas.index(), FramePatch::default().translate("icon", 0, 0))
        .unwrap();
    assert_eq!(restored.planes(), original.planes());
}

#[test]
fn hiding_a_world_image_preserves_other_display_ids_and_streams() {
    use forma::drawing::{FramePatch, WorldPanelFrame};
    let mut atlas = Atlas::default();
    let icon = |key, y| {
        Node::<()>::image(key, forma_model::NativeAsset::item("minecraft:item/apple"))
            .size(16, 16)
            .at(10, y)
            .dynamic()
    };
    let root = Node::stack("root")
        .child(icon("first", 4))
        .child(icon("second", 32));
    let frame =
        WorldPanelFrame::compile(&Engine::default(), &mut atlas, Profile::new(64, 64), root)
            .unwrap();
    assert_eq!(frame.planes().len(), 2);
    let hidden = frame
        .patched(atlas.index(), FramePatch::default().visible("first", false))
        .unwrap();
    assert_eq!(hidden.planes().len(), 1);
    assert_eq!(hidden.planes()[0].id, frame.planes()[1].id);
    assert!(Arc::ptr_eq(
        &hidden.planes()[0].stream,
        &frame.planes()[1].stream
    ));
    let restored = hidden
        .patched(atlas.index(), FramePatch::default().visible("first", true))
        .unwrap();
    assert_eq!(restored.planes(), frame.planes());
}
