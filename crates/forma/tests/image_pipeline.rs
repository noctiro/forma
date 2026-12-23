//! Cross-surface image and drawing regression tests.
use forma_assets::Atlas;
use forma_layout::Engine;
use forma_model::{Affine2, DisplayList, ImageSpec, Node, Profile, Rect, SpriteRef, Style};
use forma_render::{CanvasFrame, FramePatch};

#[test]
fn invalid_crop_on_patch_returns_error() {
    let dims = Rect::new(0, 0, 32, 32);
    let list = DisplayList::record(|p| {
        p.image(
            dims,
            ImageSpec::new(
                forma_model::PixelImage::new(SpriteRef::new("one", 16, 16))
                    .crop(Rect::new(0, 0, 88, 8)),
            ),
        )
    });
    let r = Engine::default().record(Profile::new(96, 96), dims, dims, &Style::default(), &list);
    assert!(r.is_err());
}
#[test]
fn group_must_not_change_layout_boxes() {
    let mut atlas = Atlas::default();
    let root =
        Node::<()>::stack("root").child(Node::new("owner").at(8, 8).size(80, 40).dynamic().draw(
            |p| {
                p.transform(Rect::new(10, 10, 24, 24), Affine2::translation(3, 4), |p| {
                    p.mask(Rect::new(0, 0, 8, 8), vec![255u8; 64], 0xffffff)
                })
            },
        ));
    let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, root).unwrap();
    let area = frame
        .layout_boxes()
        .iter()
        .find(|b| b.key == "owner")
        .unwrap()
        .bounds;
    assert_eq!(area, Rect::new(8, 8, 80, 40));
}

use forma_model::{Capabilities, ImageRef, NativeAsset};
use forma_render::WorldPanelFrame;
#[test]
fn grouped_redraw_replaces_whole_list() {
    let mut a = Atlas::default();
    let n = Node::<()>::new("owner").size(50, 50).dynamic().draw(|p| {
        p.mask(Rect::new(0, 0, 8, 8), vec![255u8; 64], 0x11ff00);
        p.opacity(128, |p| {
            p.mask(Rect::new(10, 10, 8, 8), vec![255u8; 64], 0xffffff)
        });
    });
    let frame = CanvasFrame::compile(&Engine::default(), &mut a, n).unwrap();
    a.seal();
    let replacement = DisplayList::record(|p| {
        for (x, alpha) in [(1, 128), (14, 192)] {
            p.opacity(alpha, |p| {
                p.mask(Rect::new(x, 1, 8, 8), vec![255; 64], 0xff88ff)
            });
        }
    });
    let changed = frame
        .patched(
            a.index(),
            FramePatch::default().redraw("owner", replacement),
        )
        .unwrap();
    assert_ne!(frame.stream(), changed.stream());
    assert!(changed.stream().glyphs > 0);
    let patch = FramePatch::default().redraw("owner", DisplayList::default());
    let out = changed.patched(a.index(), patch).unwrap();
    assert_eq!(out.stream().glyphs, 0, "grouped redraw kept old drawing");
}
#[test]
fn no_group_pulse_in_world() {
    let n = Node::<()>::new("n").size(32, 32).draw(|p| {
        p.opacity(128, |p| {
            p.pulse(|p| p.mask(Rect::new(0, 0, 8, 8), vec![255u8; 64], 0xffffff))
        })
    });
    assert!(Capabilities::WORLD_PANEL.validate(&n).is_err());
}
#[test]
fn native_pulse_is_unsupported() {
    let n = Node::<()>::new("n").size(32, 32).draw(|p| {
        p.pulse(|p| {
            p.image(
                Rect::new(0, 0, 20, 20),
                NativeAsset::item("minecraft:item/apple"),
            )
        })
    });
    let mut a = Atlas::default();
    let frame = CanvasFrame::compile(&Engine::default(), &mut a, n);
    assert!(
        frame.is_err(),
        "shader animating native assets? reported success"
    );
}
#[test]
fn partially_clipped_recovers() {
    let mut a = Atlas::default();
    a.register_image(
        "art",
        forma_assets::Image::from_rgba(2, 2, vec![255; 16]).unwrap(),
    )
    .unwrap();
    let n = Node::<()>::stack("container").child(
        Node::image(
            "n",
            ImageSpec::new(NativeAsset::item("minecraft:item/apple"))
                .on_unsupported(forma_model::UnsupportedPolicy::Hide),
        )
        .size(40, 40)
        .at(-10, 10)
        .dynamic(),
    );
    let f = WorldPanelFrame::compile(&Engine::default(), &mut a, Profile::new(64, 64), n).unwrap();
    assert!(f.planes().is_empty());
    let shown = f
        .patched(a.index(), FramePatch::default().translate("n", 20, 0))
        .unwrap();
    assert!(shown.planes()[0].id.is_native(), "did not return to native");
}
#[test]
fn partially_clipped_in_decl_but_fully_visible_on_display() {
    let mut a = Atlas::default();
    let n = Node::<()>::stack("container").child(
        Node::image("n", NativeAsset::item("minecraft:item/apple"))
            .size(40, 40)
            .at(-10, 10)
            .with_layer(|l| l.transform = Affine2::translation(20, 0)),
    );
    let f = WorldPanelFrame::compile(&Engine::default(), &mut a, Profile::new(64, 64), n).unwrap();
    assert!(f.planes()[0].id.is_native());
}
#[test]
fn cropped_bitmap_fits_by_crop() {
    let n = Node::stack("container").child(
        Node::image(
            "n",
            ImageSpec::new(
                forma_model::PixelImage::new(ImageRef::new("art", 32, 32))
                    .crop(Rect::new(0, 0, 24, 12)),
            ),
        )
        .size(40, 40),
    );
    let projection = Engine::default().project(&n, Profile::new(64, 64)).unwrap();
    assert_eq!(projection.display_list[0].bounds.height, 20);
}

use forma_model::{ImageFit, Insets};
#[test]
fn sprite_uses_scaled_mask() {
    let mut a = Atlas::default();
    a.register_mask(
        "mark",
        forma_assets::Mask {
            width: 2,
            height: 1,
            alpha: vec![30, 222],
        },
    )
    .unwrap();
    let n = Node::image(
        "n",
        ImageSpec::new(SpriteRef::new("mark", 2, 1)).fit(ImageFit::Fill),
    );
    let p = Engine::default().project(&n, Profile::new(4, 1)).unwrap();
    let strm = forma_font_compiler::compile(&mut a, p.static_batch().unwrap()).unwrap();
    let mut alpha: Vec<u8> = vec![];
    for ch in strm
        .runs
        .iter()
        .filter_map(|r| r.as_text())
        .flat_map(|t| t.chars())
    {
        if let Some(g) = a.lookup(ch) {
            alpha.extend(&a.alpha(g)[..usize::from(g.width)])
        }
    }
    assert_eq!(alpha, vec![30u8, 30, 222, 222]);
}
#[test]
fn nine_slice_sampling_independent_of_declaration_order() {
    let mut a = Atlas::default();
    a.register_image(
        "mark",
        forma_assets::Image::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap(),
    )
    .unwrap();
    let image = ImageRef::new("mark", 2, 1);
    let n1 = Node::image("n", ImageSpec::new(image.clone()).fit(ImageFit::Fill));
    let n2 = Node::image(
        "n",
        ImageSpec::new(forma_model::PixelImage::new(image).nine_slice(Insets::default())),
    );
    let p1 = Engine::default().project(&n1, Profile::new(4, 1)).unwrap();
    let p2 = Engine::default().project(&n2, Profile::new(4, 1)).unwrap();
    let mut b = Atlas::default();
    b.register_image(
        "mark",
        forma_assets::Image::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap(),
    )
    .unwrap();
    let _ = forma_font_compiler::compile(&mut a, p1.static_batch().unwrap()).unwrap();
    let _ = forma_font_compiler::compile(&mut a, p2.static_batch().unwrap()).unwrap();
    let _ = forma_font_compiler::compile(&mut b, p2.static_batch().unwrap()).unwrap();
    let _ = forma_font_compiler::compile(&mut b, p1.static_batch().unwrap()).unwrap();
    let aa = forma_font_compiler::render(a.index(), p1.static_batch().unwrap()).unwrap();
    let bb = forma_font_compiler::render(b.index(), p1.static_batch().unwrap()).unwrap();
    let inks = |atlas: &Atlas, stream: &forma_font_compiler::GlyphStream| {
        stream
            .runs
            .iter()
            .filter_map(|r| r.as_text())
            .flat_map(|t| t.chars())
            .filter_map(|ch| atlas.lookup(ch).map(|g| g.ink.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(inks(&a, &aa), inks(&b, &bb));
}

use forma_model::{Background, ViewportFit};
use std::time::Duration;
#[test]
fn animated_background_preserves_viewport_after_sealing() {
    let mut a = Atlas::default();
    a.register_image(
        "anim",
        forma_assets::Image::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap(),
    )
    .unwrap();
    let spec = ImageSpec::new(
        forma_model::PixelSheet::new(ImageRef::new("anim", 2, 1), 2, 1)
            .play(4)
            .unwrap(),
    );
    let mut n = Node::<()>::stack("root").child(
        Node::new("n")
            .size(32, 32)
            .background(Background::Image(spec))
            .background_viewport(ViewportFit::Fill),
    );
    let _ = CanvasFrame::compile(&Engine::default(), &mut a, n.clone()).unwrap();
    a.seal();
    n.sample_images(Duration::from_millis(250));
    CanvasFrame::render(&Engine::default(), a.index(), n).unwrap();
}
#[test]
fn nested_replay_inherits_outer_effect() {
    let inner = DisplayList::record(|p| {
        p.opacity(128, |p| {
            p.mask(Rect::new(0, 0, 4, 4), vec![255u8; 16], 0xffffff)
        })
    });
    let n = Node::stack("holder").draw(|p| p.pulse(|p| p.replay(&inner)));
    let scene = Engine::default().project(&n, Profile::new(32, 32)).unwrap();
    assert!(scene.display_list[0].options.effect.animated());
}
#[test]
fn reduced_stops_background() {
    let spec = ImageSpec::new(
        forma_model::PixelSheet::new(ImageRef::new("anim", 2, 1), 2, 1)
            .play(4)
            .unwrap(),
    );
    let mut n = Node::<()>::stack("root").background(Background::Image(spec));
    n.reduce_motion();
    assert!(n.image_sources().all(|src| src.animation().is_none()));
}
#[test]
fn typed_sprite_crop_invalid_returns_err_on_frame_patch() {
    let mut a = Atlas::default();
    let n = Node::<()>::new("owner").size(32, 32).dynamic();
    let frame = CanvasFrame::compile(&Engine::default(), &mut a, n).unwrap();
    let list = DisplayList::record(|p| {
        p.image(
            Rect::new(0, 0, 24, 24),
            ImageSpec::new(
                forma_model::PixelImage::new(SpriteRef::new("bad", 16, 16))
                    .crop(Rect::new(0, 0, 80, 80)),
            ),
        )
    });
    let patch = FramePatch::default().redraw("owner", list);
    assert!(frame.patched(a.index(), patch).is_err());
}
#[test]
fn image_declared_dimensions_match_registered_pixels() {
    let mut a = Atlas::default();
    a.register_image(
        "art",
        forma_assets::Image::from_rgba(2, 2, vec![255; 16]).unwrap(),
    )
    .unwrap();
    let n = Node::<()>::stack("root")
        .child(Node::image("n", ImageRef::new("art", 24, 12)).size(40, 40));
    assert!(CanvasFrame::compile(&Engine::default(), &mut a, n).is_err());
}

#[test]
fn runtime_sampling_survives_index_round_trip() {
    for enabled in [false, true] {
        let strategy = if enabled {
            forma_assets::PixelStrategy::PrecompileAndRetain
        } else {
            forma_assets::PixelStrategy::Precompile
        };
        let mut atlas = Atlas::default();
        atlas
            .register_image(
                "art",
                forma_assets::PixelRegistration::new(
                    forma_assets::Image::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 128])
                        .unwrap(),
                )
                .strategy(strategy),
            )
            .unwrap();
        atlas
            .register_mask(
                "art",
                forma_assets::PixelRegistration::new(forma_assets::Mask {
                    width: 2,
                    height: 1,
                    alpha: vec![255, 128],
                })
                .strategy(strategy),
            )
            .unwrap();
        let sources = [
            forma_model::PixelRef::from(ImageRef::new("art", 2, 1)),
            forma_model::PixelRef::from(SpriteRef::new("art", 2, 1)),
        ];
        let node = Node::<()>::new("owner").size(48, 48).dynamic();
        let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, node).unwrap();
        atlas.seal();
        let bytes = atlas.index().encode().unwrap();
        let index = forma_assets::GlyphIndex::decode(&bytes).unwrap();
        for source in sources {
            let view = Node::<()>::stack("root")
                .child(Node::image("art", source.clone()).size(12, 12).at(4, 4));
            let result = CanvasFrame::compile(&Engine::default(), &mut atlas, view);
            assert_eq!(result.is_ok(), enabled, "{:?}", result.err());
            let list = DisplayList::record(|p| {
                p.clip(Rect::new(3, 3, 6, 4), |p| {
                    p.image(
                        Rect::new(1, 2, 13, 9),
                        ImageSpec::new(
                            forma_model::PixelImage::new(source).crop(Rect::new(1, 0, 1, 1)),
                        ),
                    )
                })
            });
            let result = frame.patched(&index, FramePatch::default().redraw("owner", list));
            if enabled {
                assert!(result.unwrap().stream().glyphs > 0)
            } else {
                assert!(result.is_err());
            }
        }
        assert_eq!(index.encode().unwrap(), bytes);
    }
}

#[test]
fn unsupported_native_effects_follow_the_image_policy() {
    use forma_model::UnsupportedPolicy::{Error, Hide, IgnoreEffects};
    let compile = |policy| {
        let spec = ImageSpec::new(NativeAsset::item("minecraft:item/apple"))
            .tint(0x123456)
            .on_unsupported(policy);
        CanvasFrame::compile(
            &Engine::default(),
            &mut Atlas::default(),
            Node::<()>::image("item", spec).size(24, 24),
        )
    };
    assert!(compile(Error).is_err());
    let hidden = compile(Hide).unwrap();
    assert_eq!(hidden.stream().glyphs, 0);
    assert!(hidden.layout_boxes().iter().any(|b| b.key == "item"));
    assert!(compile(IgnoreEffects).is_ok());
}

#[test]
fn reduction_reaches_effects_and_sheets_in_nested_draws() {
    let sheet = forma_model::PixelSheet::new(ImageRef::new("anim", 2, 1), 2, 1)
        .play(4)
        .unwrap();
    let mut node = Node::<()>::new("owner")
        .draw(|p| p.opacity(128, |p| p.pulse(|p| p.image(Rect::new(0, 0, 8, 8), sheet))));
    assert!(node.has_effects());
    assert!(node.image_sources().any(|s| s.animation().is_some()));
    node.reduce_motion();
    assert!(!node.has_effects());
    assert!(node.image_sources().all(|s| s.animation().is_none()));
}

#[test]
fn runtime_world_sampling_can_tile_an_unseen_destination() {
    let mut atlas = Atlas::default();
    let image = ImageRef::new("tiles", 2, 1);
    atlas
        .register_image(
            "tiles",
            forma_assets::PixelRegistration::new(
                forma_assets::Image::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 128]).unwrap(),
            )
            .strategy(forma_assets::PixelStrategy::PrecompileAndRetain),
        )
        .unwrap();
    let profile = Profile::new(64, 64);
    let root = |w| {
        Node::<()>::stack("root").child(
            Node::image(
                "art",
                ImageSpec::new(forma_model::PixelImage::new(image.clone()).tiled()),
            )
            .size(w, 4)
            .at(3, 5),
        )
    };
    WorldPanelFrame::compile(&Engine::default(), &mut atlas, profile, root(8)).unwrap();
    atlas.seal();
    let frame =
        WorldPanelFrame::render(&Engine::default(), atlas.index(), profile, root(13)).unwrap();
    assert!(!frame.planes().is_empty());
}

mod regression {
    use forma_assets::{Atlas, Image};
    use forma_layout::Engine;
    use forma_model::*;
    use forma_render::{CanvasFrame, FramePatch, WorldPanelFrame};

    const B: Rect = Rect::new(16, 16, 16, 16);
    fn record(list: &DisplayList) -> Result<Vec<forma_projection::Primitive>, EngineError> {
        let r = Rect::new(0, 0, 64, 64);
        Engine::default()
            .record(Profile::new(64, 64), r, r, &Style::default(), list)
            .map(|p| p.0)
    }
    #[test]
    fn cover_cannot_escape_box() {
        let ops = record(&DisplayList::record(|p| {
            p.clip(Rect::new(0, 0, 64, 64), |p| {
                p.image(
                    B,
                    ImageSpec::new(ImageRef::new("a", 4, 1)).fit(ImageFit::Cover),
                )
            })
        }))
        .unwrap();
        assert_eq!(ops[0].bounds.intersect(ops[0].clip), Some(B));
    }
    #[test]
    fn invalid_bitmap_crop_rejected() {
        let img =
            ImageSpec::new(PixelImage::new(ImageRef::new("x", 2, 2)).crop(Rect::new(3, 3, 1, 1)));
        assert!(record(&DisplayList::record(|p| p.image(B, img))).is_err());
    }
    #[test]
    fn grouped_redraw_from_empty() {
        let mut a = Atlas::default();
        let frame = CanvasFrame::compile(
            &Engine::default(),
            &mut a,
            Node::<()>::new("root").size(50, 50).dynamic(),
        )
        .unwrap();
        a.seal();
        let list = DisplayList::record(|p| p.opacity(128, |p| p.fill(B, 0xff0000)));
        let result = frame
            .patched(a.index(), FramePatch::default().redraw("root", list))
            .unwrap();
        assert!(result.stream().glyphs > 0);
    }
    #[test]
    fn ignore_pulse_world() {
        let img = ImageSpec::new(NativeAsset::item("minecraft:item/apple"))
            .on_unsupported(UnsupportedPolicy::IgnoreEffects);
        let n = Node::<()>::new("n")
            .size(64, 64)
            .draw(|p| p.pulse(|p| p.image(B, img)));
        WorldPanelFrame::compile(
            &Engine::default(),
            &mut Atlas::default(),
            Profile::new(64, 64),
            n,
        )
        .unwrap();
    }
    #[test]
    fn dynamic_sampling_inside_nested_box() {
        let mut a = Atlas::default();
        a.register_image(
            "a",
            forma_assets::PixelRegistration::new(Image::from_rgba(2, 1, vec![128; 8]).unwrap())
                .strategy(forma_assets::PixelStrategy::PrecompileAndRetain),
        )
        .unwrap();
        let image = ImageRef::new("a", 2, 1);
        let root =
            Node::<()>::stack("root").child(Node::new("child").size(48, 48).at(3, 4).dynamic());
        let frame = CanvasFrame::compile(&Engine::default(), &mut a, root).unwrap();
        a.seal();
        let list = DisplayList::record(|p| p.opacity(150, |p| p.image(B, image)));
        assert!(
            frame
                .patched(a.index(), FramePatch::default().redraw("child", list))
                .unwrap()
                .stream()
                .glyphs
                > 0
        );
    }
    #[test]
    fn indexed_image_dimension_mismatch_rejected() {
        let mut a = Atlas::default();
        a.register_image("a", Image::from_rgba(2, 1, vec![128; 8]).unwrap())
            .unwrap();
        let view = |w| {
            Node::<()>::image(
                "art",
                ImageSpec::new(ImageRef::new("a", w, 1)).fit(ImageFit::Fill),
            )
            .size(32, 32)
        };
        CanvasFrame::compile(&Engine::default(), &mut a, view(2)).unwrap();
        a.seal();
        assert!(CanvasFrame::render(&Engine::default(), a.index(), view(3)).is_err());
    }
    #[test]
    fn invalid_bitmap_crop_at_compile() {
        let mut a = Atlas::default();
        a.register_image("x", Image::from_rgba(2, 2, vec![128; 16]).unwrap())
            .unwrap();
        let img =
            ImageSpec::new(PixelImage::new(ImageRef::new("x", 2, 2)).crop(Rect::new(3, 3, 1, 1)));
        assert!(
            CanvasFrame::compile(
                &Engine::default(),
                &mut a,
                Node::<()>::image("art", img).size(32, 32)
            )
            .is_err()
        );
    }
    #[test]
    fn cover_stream_equivalent_for_redundant_clip() {
        let mut a = Atlas::default();
        a.register_image("a", Image::from_rgba(4, 1, vec![128; 16]).unwrap())
            .unwrap();
        let mut streams = vec![];
        for clipped in [false, true] {
            let view = Node::<()>::new("n").size(64, 64).draw(|p| {
                let draw = |p: &mut Painter<'_>| {
                    p.image(
                        B,
                        ImageSpec::new(ImageRef::new("a", 4, 1)).fit(ImageFit::Cover),
                    )
                };
                if clipped {
                    p.clip(Rect::new(0, 0, 64, 64), draw)
                } else {
                    draw(p)
                }
            });
            streams.push(
                CanvasFrame::compile(&Engine::default(), &mut a, view)
                    .unwrap()
                    .shared_stream(),
            );
        }
        assert_eq!(streams[0], streams[1]);
    }
}

#[test]
fn sheet_crops_are_cell_relative_for_both_resource_kinds() {
    use forma_model::{Insets, PixelRef, PixelSheet};
    for source in [
        PixelRef::from(SpriteRef::new("sheet", 12, 5)),
        PixelRef::from(ImageRef::new("sheet", 12, 5)),
    ] {
        let pixels = PixelSheet::new(source, 2, 1)
            .play(3)
            .unwrap()
            .crop(Rect::new(1, 1, 4, 3));
        let art = pixels.clone().nine_slice(Insets::all(1));
        assert_eq!(
            art.frames().unwrap().collect::<Vec<_>>(),
            [Rect::new(1, 1, 4, 3), Rect::new(7, 1, 4, 3)]
        );
        assert!(pixels.clone().nine_slice(Insets::all(2)).frames().is_none());
        assert!(
            pixels
                .clone()
                .crop(Rect::new(5, 1, 2, 1))
                .frames()
                .is_none()
        );
        assert!(PixelSheet::new(pixels.resource(), 0, 1).play(2).is_err());
    }
}

#[test]
fn dense_sampling_from_negative_origins_round_trips() {
    use forma_model::{Insets, PixelImage, PixelRef};
    let mut atlas = Atlas::default();
    atlas
        .register_mask(
            "dense",
            forma_assets::PixelRegistration::new(forma_assets::Mask {
                width: 15,
                height: 15,
                alpha: vec![192; 225],
            })
            .dense(),
        )
        .unwrap();
    atlas
        .register_image(
            "dense",
            forma_assets::PixelRegistration::new(
                forma_assets::Image::from_rgba(15, 15, vec![255; 900]).unwrap(),
            )
            .dense(),
        )
        .unwrap();
    for source in [
        PixelRef::from(SpriteRef::new("dense", 5, 5)),
        PixelRef::from(ImageRef::new("dense", 5, 5)),
    ] {
        let spec = PixelImage::new(source)
            .crop(Rect::new(1, 1, 3, 3))
            .nine_slice(Insets::all(1));
        let node = Node::<()>::new("owner")
            .size(30, 30)
            .draw(|p| p.image(Rect::new(-5, -4, 18, 18), spec));
        let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, node.clone()).unwrap();
        let index = forma_assets::GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
        assert_eq!(
            frame.stream(),
            CanvasFrame::render(&Engine::default(), &index, node)
                .unwrap()
                .stream()
        );
    }
}

#[test]
fn static_layers_bake_vector_transforms_and_reject_runtime_scopes() {
    use forma_model::StaticLayerRef;
    let target = StaticLayerRef::new("test:group", 64, 64);
    let view = Node::new("root").size(64, 64).draw(|p| {
        p.transform(Rect::new(4, 5, 12, 12), Affine2::translation(17, 2), |p| {
            p.circle([5., 5.], 4., 0xffffff)
        })
    });
    let layer = Engine::default()
        .compile_layer(&target, view, Atlas::default().index())
        .unwrap();
    layer.validate(&target).unwrap();
    assert_eq!(layer.commands().next().unwrap().0, Rect::new(21, 7, 12, 12));
    let runtime = Node::new("root")
        .size(64, 64)
        .draw(|p| p.opacity(128, |p| p.fill(Rect::new(0, 0, 12, 12), 0xffffff)));
    assert!(
        Engine::default()
            .compile_layer(&target, runtime, Atlas::default().index())
            .is_err()
    );
}

#[test]
fn parent_clip_stays_fixed_while_the_local_viewport_moves() {
    use forma_model::Painter;
    for vector in [false, true] {
        for clipped in [false, true] {
            let view = Node::<()>::new("n").size(64, 64).draw(|p| {
                let draw = |p: &mut Painter<'_>| {
                    p.transform(Rect::new(0, 0, 16, 16), Affine2::translation(20, 0), |p| {
                        let b = Rect::new(0, 0, 16, 16);
                        if vector {
                            p.fill(b, 0x00ccff)
                        } else {
                            p.mask(b, vec![255; 256], 0x00ccff)
                        }
                    })
                };
                if clipped {
                    p.clip(Rect::new(0, 0, 8, 8), draw)
                } else {
                    draw(p)
                }
            });
            let frame =
                CanvasFrame::compile(&Engine::default(), &mut Atlas::default(), view).unwrap();
            assert_eq!(frame.stream().glyphs == 0, clipped, "vector={vector}");
        }
    }
}

#[test]
fn sheet_selection_is_explicit_and_projection_is_bounded() {
    use forma_model::{PixelSheet, StaticLayerRef};
    let sheet = PixelSheet::new(ImageRef::new("grid", 128, 128), 128, 128);
    assert!(sheet.play(0).is_err());
    assert!(sheet.frame(16384).is_err());
    let view = Node::image("sheet", sheet.play(30).unwrap()).size(16, 16);
    let scene = Engine::default()
        .project(&view, Profile::new(32, 32))
        .unwrap();
    assert_eq!(scene.display_list.len(), 1);
    assert!(scene.preload.is_empty());
    let mut resources = Atlas::default();
    resources
        .register_image(
            "grid",
            forma_assets::Image::from_rgba(128, 128, vec![255; 128 * 128 * 4]).unwrap(),
        )
        .unwrap();
    let mut still = Node::image("still", sheet.frame(16383).unwrap()).size(16, 16);
    still.reduce_motion();
    let layer = Engine::default()
        .compile_layer(
            &StaticLayerRef::new("test:still", 16, 16),
            still,
            resources.index(),
        )
        .unwrap();
    assert!(
        matches!(layer.commands().next().unwrap().1,forma_projection::DrawOp::Image{source,animation:None,..} if *source==Rect::new(127,127,1,1))
    );
}

#[test]
fn animation_budget_is_atomic_and_runtime_is_explicit() {
    use forma_assets::{GlyphIndex, Image, PixelStrategy};
    use forma_model::{EngineError, PixelSheet};
    let r = ImageRef::new("grid", 3, 1);
    let mut atlas = Atlas::default();
    atlas
        .register_image(
            "grid",
            Image::from_rgba(3, 1, vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]).unwrap(),
        )
        .unwrap();
    atlas.set_image_frame_budget(1);
    let mut view = Node::<()>::image("art", PixelSheet::new(&r, 3, 1).play(3).unwrap()).size(4, 4);
    let before = atlas.index().encode().unwrap();
    assert!(matches!(
        CanvasFrame::compile(&Engine::default(), &mut atlas, view.clone()),
        Err(EngineError::ImageBudget { limit: 1, .. })
    ));
    assert_eq!(atlas.index().encode().unwrap(), before);
    let mut atlas = Atlas::default();
    atlas.set_image_frame_budget(1);
    atlas
        .register_image(
            "grid",
            forma_assets::PixelRegistration::new(
                Image::from_rgba(3, 1, vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255])
                    .unwrap(),
            )
            .strategy(PixelStrategy::Runtime),
        )
        .unwrap();
    let first = CanvasFrame::compile(&Engine::default(), &mut atlas, view.clone()).unwrap();
    atlas.seal();
    let index = GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
    view.sample_images(std::time::Duration::from_millis(400));
    let second = CanvasFrame::render(&Engine::default(), &index, view).unwrap();
    assert_ne!(first.stream(), second.stream());
}

#[test]
fn invalid_hidden_images_and_failed_effects_leave_no_resources() {
    use forma_model::UnsupportedPolicy;
    let mut a = Atlas::default();
    let n = Node::<()>::new("image").size(32, 32).draw(|p| {
        p.pulse(|p| {
            p.image(
                Rect::new(0, 0, 20, 20),
                ImageSpec::new(ImageRef::new("missing", 8, 8))
                    .on_unsupported(UnsupportedPolicy::Hide),
            )
        })
    });
    assert!(WorldPanelFrame::compile(&Engine::default(), &mut a, Profile::new(64, 64), n).is_err());
    let before = a.index().encode().unwrap();
    let n = Node::<()>::new("n").size(32, 32).draw(|p| {
        p.mask(Rect::new(0, 0, 8, 8), vec![255; 64], 0xff00ff);
        p.pulse(|p| {
            p.image(
                Rect::new(0, 0, 20, 20),
                NativeAsset::item("minecraft:item/apple"),
            )
        });
    });
    assert!(CanvasFrame::compile(&Engine::default(), &mut a, n).is_err());
    assert_eq!(before, a.index().encode().unwrap());
}
#[test]
fn layer_policies_and_resource_validation_agree() {
    use forma_model::{StaticLayerRef, UnsupportedPolicy};
    let target = StaticLayerRef::new("test:layer", 32, 32);
    for policy in [UnsupportedPolicy::Hide, UnsupportedPolicy::IgnoreEffects] {
        let n = Node::new("n").size(32, 32).draw(|p| {
            p.pulse(|p| {
                p.image(
                    Rect::new(0, 0, 20, 20),
                    ImageSpec::new(ImageRef::new("a", 3, 3)).on_unsupported(policy),
                )
            })
        });
        let mut a = Atlas::default();
        assert!(
            Engine::default()
                .compile_layer(&target, n.clone(), a.index())
                .is_err()
        );
        a.register_image(
            "a",
            forma_assets::Image::from_rgba(3, 3, vec![255; 36]).unwrap(),
        )
        .unwrap();
        let layer = Engine::default()
            .compile_layer(&target, n, a.index())
            .unwrap();
        assert_eq!(
            layer.commands().len() == 0,
            policy == UnsupportedPolicy::Hide
        );
        a.register_layer(&target, layer).unwrap();
    }
}
#[test]
fn extreme_fit_and_removed_fields() {
    let s = ImageSpec::new(ImageRef::new("wide", 65535, 1))
        .anchor(forma_model::Anchor::BottomRight)
        .fit(ImageFit::Cover);
    assert_eq!(s.place(Rect::new(0, 0, 64, 32768)).unwrap().right(), 64);
    let mut json = serde_json::to_value(s).unwrap();
    json["style"] = serde_json::json!({"crop":[0,0,1,1]});
    assert!(serde_json::from_value::<ImageSpec>(json).is_err());
}

#[test]
fn index_rejects_a_recipe_that_draws_outside_the_clip() {
    let mut atlas = Atlas::default();
    atlas
        .register_image(
            "test",
            forma_assets::Image::from_rgba(2, 2, vec![255; 16]).unwrap(),
        )
        .unwrap();
    let view = Node::<()>::image("icon", ImageRef::new("test", 2, 2)).size(32, 32);
    CanvasFrame::compile(&Engine::default(), &mut atlas, view).unwrap();
    let mut file: serde_json::Value =
        serde_json::from_slice(&atlas.index().encode().unwrap()).unwrap();
    let key = &mut file["slices"][0][0];
    assert!(key["source"]["Pixels"].is_object());
    key["clip"] = serde_json::json!([5, 5, 12, 12]);
    assert!(forma_assets::GlyphIndex::decode(&serde_json::to_vec(&file).unwrap()).is_err());
}

#[test]
fn replay_every_precompiled_frame_after_sealing() {
    use forma_assets::{GlyphIndex, Image, PixelStrategy};
    use forma_model::PixelSheet;
    for strategy in [
        PixelStrategy::Precompile,
        PixelStrategy::PrecompileAndRetain,
        PixelStrategy::Runtime,
    ] {
        let mut atlas = Atlas::default();
        let bitmap = ImageRef::new("sheet", 2, 1);
        atlas
            .register_image(
                "sheet",
                forma_assets::PixelRegistration::new(
                    Image::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap(),
                )
                .strategy(strategy),
            )
            .unwrap();

        let mut view = Node::<()>::stack("root").child(
            Node::image("art", PixelSheet::new(&bitmap, 2, 1).play(2).unwrap())
                .at(2, 2)
                .size(8, 8)
                .dynamic(),
        );
        let first = CanvasFrame::compile(&Engine::default(), &mut atlas, view.clone()).unwrap();
        atlas.seal();
        let index = GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
        view.sample_images(std::time::Duration::from_millis(500));
        let next = CanvasFrame::render(&Engine::default(), &index, view).unwrap();
        assert_ne!(next.stream(), first.stream());
    }
}

mod resource_contract {
    use super::*;
    use forma_assets::{GlyphIndex, Image, Mask, PixelRegistration, PixelStrategy};
    use forma_model::{ImageRef, Paint, PaintPatch, PixelSheet};
    use forma_render::{NativeDialogFrame, WorldPanelFrame};

    const ART: ImageRef = ImageRef::new("probe", 2, 1);
    fn artwork() -> Image {
        Image {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 128, 0, 255, 0, 128],
        }
    }
    fn register(a: &mut Atlas, strategy: PixelStrategy) -> Result<(), forma_model::EngineError> {
        a.register_image(
            "probe",
            PixelRegistration::new(artwork()).strategy(strategy),
        )
    }
    #[test]
    fn runtime_budget_is_local_and_line_offsets_are_reused() {
        for strategy in [PixelStrategy::PrecompileAndRetain, PixelStrategy::Runtime] {
            let mut a = Atlas::default();
            register(&mut a, strategy).unwrap();
            let profile = Profile::new(68, 2048);
            let engine = Engine::default();
            WorldPanelFrame::compile(&engine, &mut a, profile, Node::<()>::stack("empty")).unwrap();
            assert_eq!(a.glyphs().len(), 0);
            let hud = Node::<()>::stack("root").child(Node::new("box").bg_rgb(0xaabbcc).size(2, 2));
            CanvasFrame::compile(&engine, &mut a, hud).unwrap();
            assert_eq!(a.glyphs().len(), 1);
            let world =
                |y| Node::<()>::stack("root").child(Node::image("icon", ART).at(1, y).size(8, 4));
            WorldPanelFrame::compile(&engine, &mut a, profile, world(4)).unwrap();
            assert!(a.glyphs().len() <= 43);
            a.seal();
            let index = GlyphIndex::decode(&a.index().encode().unwrap()).unwrap();
            let panel = WorldPanelFrame::render(&engine, &index, profile, world(2013)).unwrap();
            assert!(!panel.planes().is_empty());
        }
    }
    #[test]
    fn world_redraw_supports_early_and_late_registration() {
        for late in [true, false] {
            let mut a = Atlas::default();
            if !late {
                register(&mut a, PixelStrategy::Runtime).unwrap();
            }
            let n =
                Node::<()>::stack("root").child(Node::new("box").at(1, 2).size(32, 32).dynamic());
            let frame =
                WorldPanelFrame::compile(&Engine::default(), &mut a, Profile::new(64, 64), n)
                    .unwrap();
            if late {
                register(&mut a, PixelStrategy::Runtime).unwrap();
            }
            a.seal();
            let index = GlyphIndex::decode(&a.index().encode().unwrap()).unwrap();
            let list = DisplayList::record(|p| p.image(Rect::new(2, 2, 16, 8), ART));
            let next = frame
                .patched(&index, FramePatch::default().redraw("box", list))
                .unwrap();
            assert!(!next.planes().is_empty());
        }
    }
    #[test]
    fn snapshot_and_replacement_start_at_the_opening_cell() {
        let mut a = Atlas::default();
        register(&mut a, PixelStrategy::Precompile).unwrap();
        a.set_image_frame_budget(0);
        let sheet = PixelSheet::new(ART, 2, 1);
        let mut n = Node::<()>::image("art", sheet.play(2).unwrap()).size(8, 8);
        n.sample_images(std::time::Duration::from_millis(500));
        let sampled = n.image_sources().next().unwrap().clone();
        assert_eq!(sampled.pixels().unwrap().region().unwrap().left, 1);
        let encoded = serde_json::to_vec(&sampled).unwrap();
        let restored: forma_model::ImageSource = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(restored.pixels().unwrap().region().unwrap().left, 0);
        let mut paint = None;
        PaintPatch::default()
            .image_source(sampled)
            .apply(&mut Style::default(), &mut paint, &[]);
        assert!(matches!(paint,Some(Paint::Image(s)) if s.source()==&restored));
        let root = Node::<()>::stack("root").child(n);
        NativeDialogFrame::compile(&Engine::default(), &mut a, root).unwrap();
        let first =
            Node::<()>::stack("root").child(Node::image("art", sheet.frame(0).unwrap()).size(8, 8));
        NativeDialogFrame::render(&Engine::default(), a.index(), first).unwrap();
    }
    #[test]
    fn transparent_padding_does_not_change_artwork() {
        let mut a = Atlas::default();
        for len in [0, 1, 3] {
            let m = Mask {
                width: 2,
                height: 1,
                alpha: vec![0; len],
            };
            assert!(artwork().masked(&m).is_err());
            assert!(a.register_mask("bad", m).is_err());
        }
        let image = Image::from_rgba(2, 1, vec![255, 0, 0, 255, 0, 0, 0, 0]).unwrap();
        a.register_image("probe", image).unwrap();
        let root = Node::<()>::stack("root").child(Node::image("icon", ART).size(2, 1));
        CanvasFrame::compile(&Engine::default(), &mut a, root).unwrap();
        assert!(a.glyphs().iter().any(|g| g.ink.is_rgba() && g.width == 1));
        for (name, d) in [("mask", 1u16), ("dense", 3)] {
            let width = 257 * d;
            let mask = Mask {
                width,
                height: d,
                alpha: vec![0; usize::from(width * d)],
            };
            let reg = PixelRegistration::new(mask);
            let r = a
                .register_mask(name, if d == 1 { reg } else { reg.dense() })
                .unwrap();
            let root = Node::<()>::stack("root").child(Node::image("icon", r).size(257, 1));
            let f = CanvasFrame::compile(&Engine::default(), &mut a, root).unwrap();
            assert_eq!(f.stream().glyphs, 0);
        }
    }
    #[test]
    fn a_later_dialog_fill_covers_a_sampled_image() {
        let mut atlas = Atlas::default();
        register(&mut atlas, PixelStrategy::Runtime).unwrap();
        let root = |color| {
            Node::<()>::new("panel").draw(|p| {
                let area = Rect::new(2, 16, 16, 8);
                p.image(area, ART);
                p.fill(area, color);
            })
        };
        let engine = Engine::default();
        let before = NativeDialogFrame::compile(&engine, &mut atlas, root(0x112233)).unwrap();
        atlas.seal();
        let after = NativeDialogFrame::render(&engine, atlas.index(), root(0x112233)).unwrap();
        assert_eq!(before.stream(), after.stream());
        assert!(before.stream().runs.iter().any(|run| run.color == 0x112233));
        assert!(
            before
                .stream()
                .runs
                .iter()
                .all(|run| !matches!(run.color, 0xff0000 | 0x00ff00))
        );
        let other = NativeDialogFrame::render(&engine, atlas.index(), root(0x445566)).unwrap();
        assert_ne!(before.stream(), other.stream());
    }
    #[test]
    fn missing_sampling_dependencies_are_rejected_at_decode() {
        let mut a = Atlas::default();
        register(&mut a, PixelStrategy::Runtime).unwrap();
        let root = Node::<()>::stack("root").child(Node::image("icon", ART).size(12, 6));
        CanvasFrame::compile(&Engine::default(), &mut a, root.clone()).unwrap();
        let mut data: serde_json::Value =
            serde_json::from_slice(&a.index().encode().unwrap()).unwrap();
        let mut undeclared = data.clone();
        undeclared["sampling"] = serde_json::json!([]);
        let index = GlyphIndex::decode(&serde_json::to_vec(&undeclared).unwrap()).unwrap();
        assert!(CanvasFrame::render(&Engine::default(), &index, root).is_err());
        data["tiles"] = serde_json::json!([]);
        assert!(GlyphIndex::decode(&serde_json::to_vec(&data).unwrap()).is_err());
    }
}

#[test]
fn dialog_reorders_and_moves_sampled_art_after_packaging() {
    use forma_assets::{GlyphIndex, Image, PixelRegistration, PixelStrategy};
    use forma_render::NativeDialogFrame;
    for strategy in [PixelStrategy::Runtime, PixelStrategy::PrecompileAndRetain] {
        let mut atlas = Atlas::default();
        atlas
            .register_image(
                "swap",
                PixelRegistration::new(
                    Image::from_rgba(2, 1, vec![255, 0, 0, 128, 0, 255, 0, 128]).unwrap(),
                )
                .strategy(strategy),
            )
            .unwrap();
        let view = |after: bool, x, w| {
            Node::<()>::new("p").draw(|p| {
                let area = Rect::new(30, 18, 1, 1);
                if !after {
                    p.fill(area, 0x123456);
                }
                p.image(
                    Rect::new(x, 18, w, w / 2),
                    forma_model::ImageRef::new("swap", 2, 1),
                );
                if after {
                    p.fill(area, 0x123456);
                }
            })
        };
        let e = Engine::default();
        NativeDialogFrame::compile(&e, &mut atlas, view(false, 0, 16)).unwrap();
        atlas.seal();
        let index = GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
        for (x, w) in [(0, 16), (28, 16), (0, 160)] {
            NativeDialogFrame::render(&e, &index, view(true, x, w)).unwrap();
        }
    }
}

#[test]
fn dialog_native_order_respects_an_opaque_cover() {
    use forma_model::NativeAsset;
    use forma_render::NativeDialogFrame;
    let mut atlas = Atlas::default();
    let engine = Engine::default();
    let draw = |front: bool| {
        Node::<()>::new("native").draw(|p| {
            let area = Rect::new(4, 18, 8, 8);
            let item = NativeAsset::item("minecraft:item/apple");
            if front {
                p.fill(area, 0x123456);
            }
            p.image(area, item);
            if !front {
                p.fill(area, 0x123456);
            }
        })
    };
    NativeDialogFrame::compile(&engine, &mut atlas, draw(true)).unwrap();
    atlas.seal();
    let index = forma_assets::GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
    for front in [false, true] {
        let frame = NativeDialogFrame::render(&engine, &index, draw(front)).unwrap();
        assert_eq!(
            frame.stream().runs.iter().any(|r| r.as_text().is_none()),
            front
        );
    }
}

#[test]
fn sampling_target_and_tile_registration_are_atomic() {
    use forma_assets::{GlyphPlacement, MaterialId, SamplingTarget, TileSet};
    let mut atlas = Atlas::default();
    let initial = atlas.index().encode().unwrap();
    let result = atlas.transaction(|tx| {
        tx.require_tiles(GlyphPlacement::Flat(0), TileSet::Full)?;
        tx.require_sampling(SamplingTarget::Hud(MaterialId::try_from(0)?))
    });
    assert!(result.is_err());
    assert_eq!(atlas.index().encode().unwrap(), initial);
    assert!(
        atlas
            .transaction(|tx| tx.require_tiles(GlyphPlacement::Flat(10), TileSet::Strips))
            .is_err()
    );
    assert_eq!(atlas.index().encode().unwrap(), initial);
}

#[test]
fn dialog_sampling_retries_only_when_over_budget() {
    use forma_assets::{Image, PixelRegistration, PixelStrategy};
    use forma_render::{NativeDialogFrame, NativeDialogSpec};
    let mut a = Atlas::default();
    let data = (0..32 * 32)
        .flat_map(|i| [if (i + i / 32) % 2 == 0 { 255 } else { 0 }, 40, 90, 255])
        .collect();
    a.register_image(
        "checker",
        PixelRegistration::new(Image::from_rgba(32, 32, data).unwrap())
            .strategy(PixelStrategy::Runtime),
    )
    .unwrap();
    let spec = || {
        NativeDialogSpec::from(
            Node::<()>::stack("root")
                .child(Node::image("icon", ImageRef::new("checker", 32, 32)).size(32, 32)),
        )
        .budget(forma_model::RenderBudget {
            glyphs: 256,
            component_bytes: 4096,
        })
    };
    let frame = NativeDialogFrame::compile(&Engine::default(), &mut a, spec()).unwrap();
    assert!(frame.stream().glyphs <= 256);
    assert_eq!(frame.stream().downsample, Some(2));
    a.seal();
    let replay = NativeDialogFrame::render(&Engine::default(), a.index(), spec()).unwrap();
    assert_eq!(replay.stream(), frame.stream());
}

#[test]
fn frame_budgets_apply_to_the_whole_drawing() {
    use forma::drawing::*;
    use forma::model::{NativeDialogMode, NodeId};

    let mut atlas = Atlas::default();
    let data = (0..32 * 32)
        .flat_map(|i| [if (i + i / 32) % 2 == 0 { 255 } else { 0 }, 40, 90, 255])
        .collect();
    atlas
        .register_image(
            "checker",
            PixelRegistration::new(Image::from_rgba(32, 32, data).unwrap())
                .strategy(PixelStrategy::Runtime),
        )
        .unwrap();
    let e = Engine::default();
    let checker = || {
        Node::<()>::image("icon", ImageRef::new("checker", 32, 32))
            .at(0, 0)
            .size(32, 32)
    };
    let extra = || {
        Node::<()>::new("extra")
            .at(48, 0)
            .size(8, 8)
            .bg_rgb(0xff0000)
            .dynamic()
    };
    for retained in 0..4 {
        let root = match retained {
            0 => Node::stack("root").child(checker()),
            1 => Node::stack("root").child(checker()).child(extra()),
            2 => Node::stack("root").child(extra()).child(checker()),
            _ => Node::stack("root")
                .child(checker().dynamic())
                .child(extra()),
        };
        let budget = RenderBudget {
            glyphs: 256,
            component_bytes: 4096,
        };
        let frame = CanvasFrame::compile_with_budget(&e, &mut atlas, root.clone(), budget).unwrap();
        assert_eq!(frame.stream().downsample, Some(2));
        let index = GlyphIndex::decode(&atlas.index().encode().unwrap()).unwrap();
        assert_eq!(
            CanvasFrame::render_with_budget(&e, &index, root, budget)
                .unwrap()
                .stream(),
            frame.stream()
        );
    }
    let exit = || {
        Node::<()>::new("exit")
            .at(48, 0)
            .size(8, 8)
            .bg_rgb(0xFF0000)
            .on_click(())
    };
    for retained in 0..4 {
        let root = match retained {
            0 => Node::stack("root").child(checker()).child(exit()),
            1 => Node::stack("root").child(checker()).child(exit().dynamic()),
            2 => Node::stack("root").child(exit()).child(checker().dynamic()),
            _ => Node::stack("root")
                .child(exit().dynamic())
                .child(checker().dynamic()),
        };
        for mode in [
            NativeDialogMode::Snapshot,
            NativeDialogMode::Live {
                exit: NodeId::from_path("exit"),
            },
        ] {
            let spec = || {
                NativeDialogSpec::new(mode.clone(), root.clone())
                    .size(72, 64)
                    .budget(RenderBudget {
                        glyphs: 256,
                        component_bytes: 4096,
                    })
            };
            let f = NativeDialogFrame::compile(&e, &mut atlas, spec()).unwrap();
            assert_eq!(f.stream().downsample, Some(2));
            assert_eq!(
                NativeDialogFrame::render(&e, atlas.index(), spec())
                    .unwrap()
                    .stream(),
                f.stream()
            );
        }
    }
    for layer in 0..3 {
        let x = checker();
        let y = Node::<()>::image("second", ImageRef::new("checker", 32, 32))
            .at(0, 0)
            .size(32, 32);
        let root = Node::stack("root")
            .child(if layer == 2 { x.dynamic() } else { x })
            .child(if layer == 0 { y } else { y.dynamic() });
        for glyphs in [3000, 2056, 1500, 512] {
            let mut p = Profile::new(64, 64);
            p.budget = RenderBudget {
                glyphs,
                component_bytes: 1000000,
            };
            let f = WorldPanelFrame::compile(&e, &mut atlas, p, root.clone()).unwrap();
            assert!(f.planes().iter().map(|v| v.stream.glyphs).sum::<usize>() <= glyphs);
            assert_eq!(
                WorldPanelFrame::render(&e, atlas.index(), p, root.clone())
                    .unwrap()
                    .planes(),
                f.planes()
            );
        }
    }
}
#[test]
fn live_exit_tracks_static_and_moving_vector_ink() {
    use forma::drawing::*;
    use forma::model::{NativeDialogMode, NodeId};
    let mut atlas = Atlas::default();
    let e = Engine::default();
    let exit = || {
        Node::<()>::new("exit")
            .at(3, 5)
            .size(2, 2)
            .bg_rgb(0xff0000)
            .on_click(())
    };
    let live = || NativeDialogMode::Live {
        exit: NodeId::from_path("exit"),
    };
    let v = std::sync::Arc::new(
        parse_svg(r##"<svg viewBox="0 0 8 8"><path d="M0 8 L4 0 L8 8 Z" fill="#ffffff"/></svg>"##)
            .unwrap(),
    );
    let vec = |key| {
        Node::<()>::image(key, std::sync::Arc::clone(&v))
            .at(0, 0)
            .size(8, 8)
            .hit(HitBehavior::PassThrough)
    };

    for cover in [vec("cover"), vec("cover").dynamic()] {
        let spec = NativeDialogSpec::new(live(), Node::stack("root").child(exit()).child(cover))
            .size(72, 64);
        assert!(matches!(
            NativeDialogFrame::compile(&e, &mut atlas, spec),
            Err(EngineError::Unreachable(_))
        ));
    }
    let spec = NativeDialogSpec::new(
        live(),
        Node::stack("root").child(Node::image("exit", v).at(0, 0).size(8, 8).on_click(())),
    )
    .size(72, 64);
    NativeDialogFrame::compile(&e, &mut atlas, spec).unwrap();
}
