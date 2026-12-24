//! Exercise scene projection, retained layers, picking and frame updates.
mod support;

use forma_assets::{Atlas, GlyphIndex, GlyphPlacement, Ink};
use forma_model::{
    Affine2, Background, Direction, DisplayList, EngineError, Font, Insets, Layer, Node, Position,
    Rect, Rgba, Size, Style, Typography,
};
use forma_render::{CanvasFrame, Damage, Engine, FramePatch, NativeDialogFrame, NativeDialogSpec};

#[test]
fn retained_targets_share_long_keys_and_preserve_semantic_text() -> Result<(), EngineError> {
    let key = "preferences-audio-output-device-selection";
    let label = "Choose the current audio output device";
    let description = "Switch to a different output without changing the volume";
    let view = Node::new(key)
        .size(96, 24)
        .dynamic()
        .named(label)
        .description(description)
        .on_click(1_u8);
    let mut atlas = Atlas::default();
    let base = CanvasFrame::compile(&Engine::default(), &mut atlas, view)?.into_runtime();
    let moved = base.patched(atlas.index(), FramePatch::default().translate(key, 4, 0))?;
    let target = &moved.targets()[0];
    assert!(!target.regions.spilled());
    assert_eq!(
        target.area.key.as_ptr(),
        base.targets()[0].area.key.as_ptr()
    );
    assert_eq!(target.area.key.as_ptr(), base.semantics[0].key.as_ptr());

    let hidden = moved.patched(atlas.index(), FramePatch::default().visible(key, false))?;
    let node = &hidden.semantics[0];
    assert_eq!(node.label.as_ptr(), base.semantics[0].label.as_ptr());
    assert!(node.target.is_none());
    assert!(base.semantics[0].target.is_some());
    let json = serde_json::to_value(node).unwrap();
    assert_eq!(json["key"], key);
    assert_eq!(json["label"], label);
    assert_eq!(json["description"], description);
    assert_eq!(
        &serde_json::from_value::<forma_projection::Semantics>(json).unwrap(),
        node
    );
    Ok(())
}

fn stream_chars(stream: &forma_font_compiler::GlyphStream) -> impl Iterator<Item = char> + '_ {
    stream
        .runs
        .iter()
        .filter_map(|run| run.as_text().map(str::chars))
        .flatten()
}

fn at(key: &str, left: i16, top: i16, width: u16, height: u16) -> Node<u8> {
    Node::new(key).styled(Style {
        position: Position::Fixed(left, top),
        width: Size::Px(width),
        height: Size::Px(height),
        ..Default::default()
    })
}

#[test]
fn partial_style_and_layer_settings_accept_only_declared_fields() {
    use serde_json::{from_value, json};

    let style: Style = from_value(json!({"typography": {"size": 18}})).unwrap();
    assert_eq!(style.typography.size, 18);
    assert_eq!(style.typography.weight, Typography::default().weight);
    let layer: Layer = from_value(json!({"opacity": 128})).unwrap();
    assert_eq!(layer.opacity, 128);
    assert!(layer.visible);
    for invalid in [
        json!({"min_width": 10}),
        json!({"background": null}),
        json!({"typography": {"font_size": 18}}),
    ] {
        assert!(from_value::<Style>(invalid).is_err());
    }
    assert!(from_value::<Layer>(json!({"alpha": 128})).is_err());
}

#[test]
fn projected_scenes_require_complete_layout_and_paint_records() {
    use forma_projection::{LayoutSnapshot, Primitive};

    let view = Node::new("panel").size(40, 20).bg_rgb(0x102030);
    let scene = Engine::default()
        .project(&view, forma_model::Profile::new(40, 20))
        .unwrap();
    let mut layout = serde_json::to_value(&scene.layout).unwrap();
    assert_eq!(
        serde_json::from_value::<LayoutSnapshot>(layout.clone()).unwrap(),
        scene.layout
    );
    layout.as_object_mut().unwrap().remove("lines");
    assert!(serde_json::from_value::<LayoutSnapshot>(layout).is_err());

    let paint = &scene.display_list[0];
    let record = serde_json::to_value(paint).unwrap();
    assert_eq!(
        &serde_json::from_value::<Primitive>(record.clone()).unwrap(),
        paint
    );
    for field in ["local_clip", "options"] {
        let mut incomplete = record.clone();
        incomplete.as_object_mut().unwrap().remove(field);
        assert!(serde_json::from_value::<Primitive>(incomplete).is_err());
    }
}

#[test]
fn hidden_padded_box_and_modal_reactivate_without_relayout() {
    let mut button = at("button", 0, 0, 16, 16).on_click(1);
    button.style.padding = Insets::all(8);
    button.style.appearance.background = Some(Background::Solid(Rgba::rgb(0x123456)));
    let modal = at("modal", 0, 0, 16, 16)
        .role(forma_model::Role::Modal)
        .layer(Layer {
            visible: false,
            ..Default::default()
        })
        .child(button);
    let root = Node::new("root")
        .child(at("under", 0, 0, 16, 16).on_click(2))
        .child(modal);
    let mut atlas = Atlas::default();
    let hidden = CanvasFrame::compile(&Engine::default(), &mut atlas, root).unwrap();
    assert_eq!(hidden.at(1., 1.), Some(0));
    assert_eq!(hidden.stream().glyphs, 0);
    let shown = hidden
        .patched(atlas.index(), FramePatch::default().visible("modal", true))
        .unwrap();
    assert_eq!(shown.at(1., 1.), Some(1));
    assert_eq!(shown.modal.as_deref(), Some("modal"));
    assert!(shown.stream().glyphs > 0);
    let restored = shown
        .patched(atlas.index(), FramePatch::default().opacity("modal", 0))
        .unwrap();
    assert_eq!(restored.targets(), hidden.targets());
    assert_eq!(restored.modal, None);
}

#[test]
fn retained_mask_respects_fixed_parent_and_cannot_bypass_scene_planning() {
    let child = at("child", 0, 0, 16, 8)
        .dynamic()
        .on_click(1)
        .draw(|painter| {
            painter.clip(Rect::new(0, 0, 16, 8), |painter| {
                painter.mask(Rect::new(0, 0, 16, 8), vec![255; 128], 0xffffff)
            });
        });
    let root = Node::new("root").child(at("parent", 10, 10, 8, 8).child(child));
    let engine = Engine::default();
    let projection = engine
        .project(
            &root.clone().map_actions(|_| forma_model::ActionId(0)),
            forma_model::Profile::new(100, 100),
        )
        .unwrap();
    assert!(matches!(
        projection.static_batch(),
        Err(EngineError::Unavailable(_))
    ));
    let mut atlas = Atlas::default();
    let frame = CanvasFrame::compile(&engine, &mut atlas, root).unwrap();
    assert_eq!(frame.bounds(0), Some(Rect::new(10, 10, 8, 8)));
    let mut pen = 0;
    for code in stream_chars(frame.stream()) {
        if let Some(glyph) = atlas.lookup(code) {
            let (left, top) = forma_assets::positioning::decode(pen);
            assert!(
                left >= 10
                    && left + i32::from(glyph.width) <= 18
                    && top >= 10
                    && top + i32::from(glyph.height) <= 18
            );
        }
        pen += atlas.advance(code).unwrap();
    }
    assert!(frame.stream().glyphs > 0);
}

#[test]
fn translucent_pulse_preserves_material_and_rejects_only_overlapping_effects() {
    let page = |left| {
        Node::new("root").child(
            at("group", 10, 10, 16, 8)
                .layer(Layer {
                    opacity: 128,
                    ..Default::default()
                })
                .draw(|painter| {
                    painter.fill(Rect::new(left, 0, 8, 8), 0x123456);
                    painter.pulse(|painter| painter.fill(Rect::new(0, 0, 8, 8), 0xffffff));
                }),
        )
    };
    let mut atlas = Atlas::default();
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, page(8)).unwrap();
    let mut effects = [false; 2];
    for glyph in stream_chars(frame.stream()).filter_map(|code| atlas.lookup(code)) {
        let GlyphPlacement::Hud(tag) = glyph.placement else {
            panic!("unexpected flat glyph")
        };
        assert_eq!(glyph.ink, Ink::Coverage(128));
        effects[usize::from(
            atlas.index().material_at(tag).unwrap().effect == forma_model::Effect::pulse(),
        )] = true;
    }
    assert_eq!(effects, [true, true]);
    let covered = frame
        .patched(
            atlas.index(),
            FramePatch::default().redraw(
                "group",
                DisplayList::record(|painter| {
                    painter.pulse(|painter| painter.fill(Rect::new(0, 0, 8, 8), 0xffffff));
                    painter.fill(Rect::new(0, 0, 8, 8), 0x123456);
                }),
            ),
        )
        .unwrap();
    assert!(
        stream_chars(covered.stream())
            .filter_map(|code| atlas.lookup(code))
            .all(|glyph| matches!(
                glyph.placement,
                GlyphPlacement::Hud(tag) if atlas.index().material_at(tag).unwrap().effect == forma_model::Effect::NONE
            ))
    );
    assert!(matches!(
        CanvasFrame::compile(&Engine::default(), &mut atlas, page(7)),
        Err(EngineError::Unavailable(_))
    ));
}

#[test]
fn timed_exit_requires_visible_subtree_pixels_after_clipping_and_occlusion() {
    let spec = |exit: Node<u8>| {
        NativeDialogSpec::new(
            forma_model::NativeDialogMode::Live {
                exit: forma_model::NodeId::from_path("exit"),
            },
            Node::new("root").child(exit),
        )
    };
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    let clipped = at("exit", 10, 10, 8, 8).on_click(1).draw(|painter| {
        let mut mask = vec![0; 64];
        mask[7] = 255;
        painter.clip(Rect::new(0, 0, 4, 8), |painter| {
            painter.mask(Rect::new(0, 0, 8, 8), mask, 0xffffff)
        });
    });
    assert!(matches!(
        NativeDialogFrame::compile(&engine, &mut atlas, spec(clipped)),
        Err(EngineError::Unreachable(_))
    ));
    assert!(atlas.glyphs().is_empty());
    let exit = at("exit", 10, 10, 8, 8)
        .on_click(1)
        .child(at("label", 0, 0, 8, 8).bg_rgb(0xffffff));
    let cover = at("cover", 10, 10, 8, 8)
        .hit(forma_model::HitBehavior::PassThrough)
        .bg_rgb(0);
    let root = Node::new("root").child(exit.clone()).child(cover.clone());
    assert!(matches!(
        NativeDialogFrame::compile(
            &engine,
            &mut atlas,
            NativeDialogSpec::new(
                forma_model::NativeDialogMode::Live {
                    exit: forma_model::NodeId::from_path("exit")
                },
                root
            )
        ),
        Err(EngineError::Unreachable(_))
    ));
    let root = Node::new("root").child(exit).child(cover.layer(Layer {
        visible: false,
        ..Default::default()
    }));
    let menu = NativeDialogFrame::compile(
        &engine,
        &mut atlas,
        NativeDialogSpec::new(
            forma_model::NativeDialogMode::Live {
                exit: forma_model::NodeId::from_path("exit"),
            },
            root,
        ),
    )
    .unwrap();
    assert!(matches!(
        menu.patched(atlas.index(), FramePatch::default().visible("cover", true)),
        Err(EngineError::Unreachable(_))
    ));
    assert_eq!(menu.at(10, 10), Some(&1));
}

#[test]
fn page_route_and_anchored_popup_follow_an_offscreen_layer_back_into_view() {
    let mut popup = at("popup", 0, 0, 12, 12).bg_rgb(0xabcdef).on_click(2);
    popup.style.position = Position::Anchor {
        target: "owner".into(),
        side: forma_model::Side::Bottom,
        gap: 4,
        boundary: forma_model::Boundary::Canvas,
    };
    let view = Node::new("root")
        .child(
            at("owner", -20, 32, 20, 20)
                .dynamic()
                .on_page_direction(|_| 1),
        )
        .child(popup);
    let mut atlas = Atlas::default();
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, view).unwrap();
    assert_eq!(frame.resolve_shortcut(None, Direction::Down), None);
    assert!(frame.targets().is_empty());
    let visible = frame
        .patched(
            atlas.index(),
            FramePatch::default().translate("owner", 50, 10),
        )
        .unwrap();
    assert_eq!(visible.resolve_shortcut(None, Direction::Down), Some(&1));
    assert_eq!(visible.targets()[0].area.clip, Rect::new(30, 66, 12, 12));
    let hidden = visible
        .patched(atlas.index(), FramePatch::default().visible("owner", false))
        .unwrap();
    assert_eq!(hidden.resolve_shortcut(None, Direction::Down), None);
    assert!(hidden.targets().is_empty());
}

#[test]
fn translucent_groups_keep_native_text_and_assets_in_paint_order() {
    use forma::drawing::{NativeAsset, RichText, RunContent, RunFont, TextSpan};

    let content = RichText::new()
        .push("Reset")
        .image(NativeAsset::item("minecraft:item/diamond"))
        .span(TextSpan::new("背包").font(Font::Uniform));
    let group = Node::stack("group")
        .size(120, 32)
        .opacity(160)
        .bg_rgb(0x263444)
        .child(
            Node::text("caption", content)
                .font(forma_model::Font::Native)
                .at(4, 8)
                .size(110, 16),
        )
        .child(at("stripe", 0, 30, 120, 2).bg_rgb(0x59f3b4));
    let root = Node::stack("page").child(group);
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    let initial = CanvasFrame::compile(&engine, &mut atlas, root.clone()).unwrap();
    atlas.seal();
    let frame = CanvasFrame::render(&engine, atlas.index(), root).unwrap();
    assert_eq!(initial.stream(), frame.stream());
    let runs = &frame.stream().runs;
    let back = runs.iter().position(|run| run.color == 0x263444).unwrap();
    let title = runs
        .iter()
        .position(|run| {
            run.font == RunFont::Native && run.as_text().is_some_and(|text| text.contains("Reset"))
        })
        .unwrap();
    let sprite = runs
        .iter()
        .position(|run| matches!(run.content, RunContent::AtlasSprite { .. }))
        .unwrap();
    let label = runs
        .iter()
        .position(|run| {
            run.font == RunFont::Uniform && run.as_text().is_some_and(|text| text.contains("背包"))
        })
        .unwrap();
    let front = runs.iter().position(|run| run.color == 0x59f3b4).unwrap();
    assert!(back < title && title < sprite && sprite < label && label < front);
    let hidden = frame
        .patched(atlas.index(), FramePatch::default().opacity("group", 0))
        .unwrap();
    assert!(hidden.stream().runs.is_empty());
}

#[test]
fn nested_mirror_rotation_and_group_opacity_share_pixel_geometry() {
    let engine = Engine::default();
    let mut atlas = Atlas::default();
    let tree = |transform, opacity| {
        Node::new("root").child(
            at("group", 100, 60, 40, 40)
                .layer(Layer {
                    transform,
                    opacity,
                    ..Default::default()
                })
                .child(at("base", 4, 8, 16, 8).bg_rgb(0x123456))
                .child(
                    at("button", 4, 8, 16, 8)
                        .layer(Layer {
                            transform: Affine2::scale(-1., 1.).unwrap(),
                            ..Default::default()
                        })
                        .bg_rgb(0xffcc00)
                        .on_click(1),
                ),
        )
    };
    let initial = CanvasFrame::compile(&engine, &mut atlas, tree(Affine2::IDENTITY, 255)).unwrap();
    let index = GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
    let turn = Affine2::rotation(std::f64::consts::FRAC_PI_2).unwrap();
    let next = initial
        .patched(
            &index,
            FramePatch::default()
                .transform("group", turn)
                .opacity("group", 128),
        )
        .unwrap();
    let rebuilt = CanvasFrame::render(&engine, &index, tree(turn, 128)).unwrap();
    let reconciled = initial.reconcile(&engine, &index, tree(turn, 128)).unwrap();
    assert_eq!(next.stream(), rebuilt.stream());
    assert_eq!(next.targets(), reconciled.targets());
    assert_eq!(next.bounds(0), Some(Rect::new(124, 64, 8, 16)));
    assert_eq!(next.local(0, 124, 64), Some([15, 7]));
    assert_eq!(next.at(123.5, 64.5), None);
    let glyphs: Vec<_> = stream_chars(next.stream())
        .filter_map(|code| atlas.lookup(code))
        .collect();
    assert!(!glyphs.is_empty());
    assert!(glyphs.iter().all(|glyph| glyph.ink == Ink::Coverage(128)));
    for patch in [
        FramePatch::default().opacity("group", 0),
        FramePatch::default().visible("group", false),
        FramePatch::default().transform("group", Affine2::scale(0., 1.).unwrap()),
    ] {
        let hidden = next.patched(&index, patch).unwrap();
        assert!(hidden.targets().is_empty());
        assert_eq!(hidden.stream().glyphs, 0);
    }
    assert!(Affine2::scale(f64::NAN, 1.).is_err());
}

#[test]
fn local_clip_moves_with_the_layer_and_culls_before_tiling() {
    let mut atlas = Atlas::default();
    let view = Node::<u8>::new("canvas").dynamic().draw(|painter| {
        painter.clip(Rect::new(10, 20, 1, 1), |painter| {
            painter.fill(Rect::new(0, 0, 959, 539), 0x112233)
        });
    });
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, view).unwrap();
    assert!(frame.stream().glyphs < 12);
    let moved = frame
        .patched(
            atlas.index(),
            FramePatch::default().translate("canvas", 15, 12),
        )
        .unwrap();
    let mut pen = 0;
    for code in stream_chars(moved.stream()) {
        if let Some(glyph) = atlas.lookup(code) {
            assert_eq!((glyph.width, glyph.height), (1, 1));
            assert_eq!(forma_assets::positioning::decode(pen), (25, 32));
        }
        pen += atlas.advance(code).unwrap();
    }
}

#[test]
fn group_routes_do_not_escape_and_navigation_does_not_wrap_rows() {
    let tree = Node::new("page")
        .child(
            at("group", 0, 0, 50, 30)
                .dynamic()
                .on_direction(|_| 9)
                .child(at("inside", 0, 0, 20, 20).on_click(1)),
        )
        .child(at("right", 60, 0, 20, 20).on_click(2))
        .child(at("below", 0, 60, 20, 20).on_click(3));
    let mut atlas = Atlas::default();
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, tree).unwrap();
    let first = frame.at(5., 5.);
    let right = frame.at(65., 5.);
    assert_eq!(frame.resolve_shortcut(None, Direction::Up), None);
    assert_eq!(frame.resolve_shortcut(first, Direction::Up), Some(&9));
    assert_eq!(frame.resolve_shortcut(right, Direction::Up), None);
    assert_eq!(frame.neighbor(right, Direction::Right), right);
    assert_eq!(frame.traverse(right, false), frame.at(5., 65.));
    let hidden = frame
        .patched(atlas.index(), FramePatch::default().visible("group", false))
        .unwrap();
    assert_eq!(hidden.resolve_shortcut(first, Direction::Up), None);
}

#[test]
fn redraw_keeps_inferred_explicit_and_semantic_only_labels_consistent() {
    let fonts = support::fonts();
    let mut atlas = Atlas::default();
    let list = |label: &str| {
        DisplayList::record(|painter| {
            painter.text(
                Rect::new(0, 0, 128, 36),
                label,
                0xffffff,
                Typography {
                    font: Font::baked(),
                    ..Typography::default()
                },
            )
        })
    };
    let button = |label: &str| {
        at("button", 10, 10, 128, 36)
            .dynamic()
            .justify(forma_model::Align::End)
            .draw(|painter| painter.replay(&list(label)))
            .on_click(1)
    };
    for label in ["Start", "Stop"] {
        CanvasFrame::compile(
            &Engine::new(&fonts),
            &mut atlas,
            Node::new("root").child(button(label)),
        )
        .unwrap();
    }
    atlas.set_text(fonts.into_catalog()).unwrap();
    let index = GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
    let rebuilt = CanvasFrame::render(
        &Engine::new(index.text()),
        &index,
        Node::new("root").child(button("Stop")),
    )
    .unwrap();
    for explicit in [false, true] {
        let view = if explicit {
            button("Start").named("Playback")
        } else {
            button("Start")
        };
        let initial = CanvasFrame::render(
            &Engine::new(index.text()),
            &index,
            Node::new("root").child(view),
        )
        .unwrap();
        let next = initial
            .patched(&index, FramePatch::default().redraw("button", list("Stop")))
            .unwrap();
        assert_ne!(initial.stream(), next.stream());
        assert_eq!(next.stream(), rebuilt.stream());
        assert_eq!(
            next.semantics[0].label,
            if explicit { "Playback" } else { "Stop" }
        );
        let named = next
            .patched(&index, FramePatch::default().label("button", "Pause"))
            .unwrap();
        assert_eq!(named.damage_since(&next), Damage::None);
        assert_eq!(named.semantics[0].label, "Pause");
    }
}

#[test]
fn dialog_reuses_baselines_and_click_tiles_at_unseen_positions() {
    let tree = |top| {
        Node::new("root").child(
            at("moving", 12, 0, 16, 16).on_click(0).at_width(
                8,
                Node::new("wide")
                    .height(16)
                    .layer(Layer {
                        transform: Affine2::translation(0, top),
                        ..Default::default()
                    })
                    .bg_rgb(0x234567)
                    .on_click(1),
            ),
        )
    };
    let mut atlas = Atlas::default();
    let initial = NativeDialogFrame::compile(
        &Engine::default(),
        &mut atlas,
        NativeDialogSpec::new(
            forma_model::NativeDialogMode::Live {
                exit: forma_model::NodeId::from_path("moving"),
            },
            tree(0),
        ),
    )
    .unwrap();
    let index = GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
    for top in [1, 8, 9, 10, 47, 164] {
        let menu = NativeDialogFrame::render(
            &Engine::default(),
            &index,
            NativeDialogSpec::new(
                forma_model::NativeDialogMode::Live {
                    exit: forma_model::NodeId::from_path("moving"),
                },
                tree(top),
            ),
        )
        .unwrap();
        let patched = initial
            .patched(&index, FramePatch::default().translate("moving", 0, top))
            .unwrap();
        assert!(patched.same_interaction(&menu));
        assert_eq!(patched.stream(), menu.stream());
        assert_eq!(menu.at(12, top), Some(&1));
        assert_eq!(menu.at(12, top - 1), None);
        let hit = menu.hotspots()[0];
        assert_eq!(patched.exit(), Some(hit.target));
        assert_eq!(patched.action(hit.target.0), Some(&1));
        assert_eq!(
            atlas.lookup(hit.glyph).unwrap().placement,
            GlyphPlacement::Flat((top % 9 + 9) as u16)
        );
        assert_eq!(i32::from(hit.row), top / 9);
        let mut baseline = 0;
        let mut painted = false;
        for code in stream_chars(menu.stream()) {
            if code == '\n' {
                baseline += 9;
            }
            if let Some(glyph) = atlas.lookup(code) {
                let GlyphPlacement::Flat(offset) = glyph.placement else {
                    panic!("HUD stamp in dialog");
                };
                assert_eq!(baseline + i32::from(offset), top);
                painted = true;
            }
        }
        assert!(painted);
        assert_eq!(
            menu.stream().bytes,
            menu.stream().component().to_string().len()
        );
        assert_eq!(menu.exit(), Some(forma_projection::TargetId(0)));
    }
    assert!(matches!(
        initial.patched(&index, FramePatch::default().visible("moving", false)),
        Err(EngineError::Unreachable(_))
    ));
    assert_eq!(initial.at(12, 0), Some(&1));
}

#[test]
fn empty_retained_parent_draws_before_its_child_when_patched() {
    let tree = |filled| {
        let mut parent = at("group", 20, 30, 16, 16).dynamic();
        if filled {
            parent = parent.draw(|painter| painter.fill(Rect::new(0, 0, 16, 16), 0x112233));
        }
        Node::new("root").child(parent.child(at("child", 0, 0, 8, 8).dynamic().bg_rgb(0xabcdef)))
    };
    let mut atlas = Atlas::default();
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, tree(false)).unwrap();
    let next = frame
        .reconcile(&Engine::default(), atlas.index(), tree(true))
        .unwrap();
    let full = CanvasFrame::render(&Engine::default(), atlas.index(), tree(true)).unwrap();
    assert_eq!(next.stream(), full.stream());
}

#[test]
fn recipe_limit_is_shared_across_fragments() {
    let tile = |key| {
        at(key, 0, 0, 255, 255).dynamic().draw(|painter| {
            for _ in 0..230 {
                painter.fill(Rect::new(0, 0, 255, 255), 0x112233);
            }
        })
    };
    let mut atlas = Atlas::default();
    let root = Node::new("root").child(tile("first")).child(tile("second"));
    assert!(matches!(
        CanvasFrame::compile(&Engine::default(), &mut atlas, root),
        Err(EngineError::Budget {
            kind: "recipe stamps",
            actual: 65_537,
            limit: 65_536
        })
    ));
    assert!(atlas.glyphs().is_empty());
}

#[test]
fn dialogs_require_a_primary_binding_and_keep_disabled_targets_inactive() {
    let engine = Engine::default();
    let mut atlas = Atlas::default();
    let secondary = Node::new("more").size(36, 18).on_secondary("more");
    assert!(matches!(
        NativeDialogFrame::compile(
            &engine,
            &mut atlas,
            NativeDialogSpec::new(forma_model::NativeDialogMode::Snapshot, secondary)
        ),
        Err(EngineError::Unsupported {
            feature: "secondary activation",
            surface: "native dialog",
            ..
        })
    ));

    let root = Node::row("actions")
        .child(
            Node::new("first")
                .size(36, 18)
                .on_click("open")
                .on_secondary("more"),
        )
        .child(Node::new("last").size(36, 18).on_click("close"));
    assert!(matches!(
        NativeDialogFrame::compile(
            &engine,
            &mut atlas,
            NativeDialogSpec::new(forma_model::NativeDialogMode::Snapshot, root)
        ),
        Err(EngineError::Unsupported {
            feature: "secondary activation",
            surface: "native dialog",
            ..
        })
    ));
    let root = Node::row("actions")
        .child(Node::new("first").size(36, 18).on_click("open"))
        .child(
            Node::new("disabled")
                .size(36, 18)
                .enabled(false)
                .on_click("disabled"),
        )
        .child(Node::new("last").size(36, 18).on_click("close"));
    let initial = NativeDialogFrame::compile(
        &engine,
        &mut atlas,
        NativeDialogSpec::new(forma_model::NativeDialogMode::Snapshot, root.clone()),
    )
    .unwrap();
    let rendered = NativeDialogFrame::render(
        &engine,
        atlas.index(),
        NativeDialogSpec::new(forma_model::NativeDialogMode::Snapshot, root),
    )
    .unwrap();
    for frame in [&initial, &rendered] {
        assert_eq!(frame.action(0), Some(&"open"));
        assert_eq!(frame.action(1), None);
        assert_eq!(frame.action(2), Some(&"close"));
    }
}

#[test]
fn dialog_actions_use_visible_targets_even_when_binding_slots_differ() {
    let root = Node::row("actions")
        .child(
            Node::new("open")
                .size(64, 18)
                .on_click("compact")
                .at_width(48, Node::new("wide").size(64, 18).on_click("wide")),
        )
        .child(Node::new("close").size(36, 18).on_click("close"));
    let engine = Engine::default();
    let mut atlas = Atlas::default();
    let compiled = NativeDialogFrame::compile(&engine, &mut atlas, root.clone()).unwrap();
    let rendered = NativeDialogFrame::render(&engine, atlas.index(), root).unwrap();
    for frame in [compiled, rendered] {
        let target = |key| {
            frame
                .semantics
                .iter()
                .find(|s| s.key == key)
                .unwrap()
                .target
                .unwrap()
                .0
        };
        assert_eq!(frame.at(1, 1), Some(&"wide"));
        assert_eq!(frame.action(target("open")), Some(&"wide"));
        assert_eq!(frame.action(target("close")), Some(&"close"));
        assert_eq!(frame.action(2), None);
    }
}

#[test]
fn timed_alpha_survives_translucent_layer_composition() {
    use forma_model::{Effect, Wave};
    let effect = Effect::opacity(forma_model::Oscillator {
        wave: Wave::Triangle,
        ticks: 20.try_into().unwrap(),
        phase: 64,
        range: [20, 230],
    });
    let page = Node::new("root").child(at("group", 10, 10, 16, 8).opacity(128).draw(|p| {
        p.effect(effect, |p| p.fill(Rect::new(0, 0, 8, 8), 0xff0022));
        p.fill(Rect::new(8, 0, 8, 8), 0x33ff00);
    }));
    let mut atlas = Atlas::default();
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, page).unwrap();
    assert!(stream_chars(frame.stream()).filter_map(|code|atlas.lookup(code)).any(|g|matches!(g.placement,GlyphPlacement::Hud(id) if atlas.index().material_at(id).unwrap().effect==effect)));
}

#[test]
fn structural_changes_must_rebuild_the_input_and_animation_bindings() {
    let before = Node::new("item").dynamic().on_animation(1);
    let mut changed = before.clone();
    changed.design = forma::model::DesignIndex(1);
    assert!(FramePatch::between(&before, &changed).is_none());
    let mut owner = before.clone();
    owner.locals = Some(Default::default());
    assert!(FramePatch::between(&before, &owner).is_none());
    let rebound = before.clone().on_animation(2);
    assert!(FramePatch::between(&before, &rebound).is_none());
    let passive = before.clone().with_layer(|layer| layer.draw_only = true);
    assert!(FramePatch::between(&before, &passive).is_none());
    let snapped = before
        .clone()
        .with_layer(|layer| layer.snap_translation = true);
    assert!(FramePatch::between(&before, &snapped).is_none());
}

#[test]
fn pixel_snapping_only_affects_pure_translation_during_composition() {
    let bounds = Rect::new(5, 9, 13, 17);
    let translation = Affine2::try_from([1., 0., 0., 1., -1.75, 2.25]).unwrap();
    let mut layer = Layer {
        transform: translation,
        ..Default::default()
    };
    assert_eq!(layer.matrix(bounds).unwrap(), translation);
    layer.snap_translation = true;
    assert_eq!(layer.matrix(bounds).unwrap().offset(), Some([-2, 2]));
    assert_eq!(layer.transform, translation);
    for transform in [
        Affine2::scale(1.5, 2.).unwrap(),
        Affine2::rotation(0.25).unwrap(),
    ] {
        layer.transform = transform.then(translation).unwrap();
        let unsnapped = Layer {
            snap_translation: false,
            ..layer
        };
        assert_eq!(
            layer.matrix(bounds).unwrap(),
            unsnapped.matrix(bounds).unwrap()
        );
    }
}

#[test]
fn viewport_mapping_is_scoped_to_background_ink_even_with_reduced_motion() {
    use forma_model::Effect;
    let mut root: Node<u8> = Node::new("root").draw(|p| {
        p.effect(Effect::pulse(), |p| p.backdrop(Rgba::rgba(0x030914, 112)));
        p.fill(Rect::new(12, 10, 8, 8), 0xffffff);
    });
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    CanvasFrame::compile(&engine, &mut atlas, root.clone()).unwrap();
    root.reduce_motion();
    assert!(!root.has_effects());
    let frame = CanvasFrame::render(&engine, atlas.index(), root).unwrap();
    let mut area = [0u32; 2];
    for glyph in stream_chars(frame.stream()).filter_map(|code| atlas.lookup(code)) {
        let GlyphPlacement::Hud(tag) = glyph.placement else {
            panic!("expected HUD ink")
        };
        let effect = atlas.index().material_at(tag).unwrap().effect;
        assert!(!effect.animated());
        area[usize::from(
            atlas.index().material_at(tag).unwrap().fit == forma_model::ViewportFit::Fill,
        )] += u32::from(glyph.width) * u32::from(glyph.height);
    }
    assert_eq!(area, [64, 4]);
}

#[test]
fn static_backdrop_keeps_foreground_damage_local() {
    let mut atlas = Atlas::default();
    let root = Node::<u8>::stack("root")
        .size(960, 540)
        .draw(|p| p.backdrop(Rgba::rgba(0, 112)))
        .child(at("panel", 48, 36, 20, 12).dynamic().bg_rgb(0xff0000));
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, root).unwrap();
    atlas.seal();
    let next = frame
        .patched(atlas.index(), FramePatch::default().opacity("panel", 128))
        .unwrap();
    assert_eq!(
        next.damage_since(&frame),
        Damage::Regions(vec![Rect::new(48, 36, 20, 12)])
    );
}
