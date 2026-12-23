//! Run with `cargo bench -p forma-preview --features build --bench session`.
#[cfg(not(target_arch = "wasm32"))]
mod native {
    use criterion::Criterion;
    use forma_assets::Image;
    use forma_model::{
        DisplayList, ImageRef, Node, Profile, Rect, Resolved, Role, Shape, Shortcut, Style, View,
        VirtualList,
    };
    use forma_preview::{PreviewBundle, PreviewSession, Workbench};
    use forma_render::{Atlas, CanvasFrame, Engine, FramePatch, WorldPanelFrame};
    use forma_runtime::{Command, Effects, Program, Timers};
    use std::{hint::black_box, time::Duration};

    type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

    fn grid(count: i16, layered: bool) -> Node<i16> {
        (0..count).fold(Node::stack("page"), |page, id| {
            let control = Node::new(format!("control-{id}"))
                .role(Role::Button)
                .on_click(id);
            let control = if layered {
                control
                    .styled(Style {
                        layer: id % 3,
                        ..Style::default()
                    })
                    .at((id % 32) * 28, (id / 32) * 19)
                    .size(24, 17)
                    .on_shortcut(Shortcut::ShiftLeft, id)
            } else {
                control.at((id % 16) * 54, (id / 16) * 35).size(48, 28)
            };
            page.child(control)
        })
    }

    fn session(count: i16, layered: bool, with_assets: bool) -> Result<PreviewSession<Workbench>> {
        let mut app = Workbench::new("Bench").screen(
            "grid",
            "Grid",
            move |_| grid(count, layered),
            |_, _| Ok(()),
        );
        if with_assets {
            for index in 0..16 {
                let image = Image::from_rgba(256, 256, vec![index; 256 * 256 * 4])?;
                app = app.image(&ImageRef::owned(index.to_string(), 256, 256), image)?;
            }
        }
        let mut session = app.into_session()?;
        assert_eq!(
            session.render()?.matches("\"target\":").count(),
            count as usize
        );
        Ok(session)
    }

    fn delayed() -> Result<PreviewSession<Workbench>> {
        let program = Program::new(
            || (),
            |_, ()| {
                (0..4096).fold(Effects::none(), |effects, _| {
                    effects.then(Command::After(Duration::from_secs(86_400), ()))
                })
            },
        )
        .screen("start", |_| {
            View::from_node(Node::new("control").size(40, 20).on_click(()))
        });
        let mut session = Workbench::program("Timers", program)?.into_session()?;
        let mut initial: serde_json::Value = serde_json::from_str(&session.render()?)?;
        session.dispatch(serde_json::from_value(initial["generation"].take())?, 0)?;
        session.render()?;
        Ok(session)
    }

    fn measure_frame(
        criterion: &mut Criterion,
        name: &str,
        mut session: PreviewSession<Workbench>,
    ) {
        criterion.bench_function(name, |b| {
            b.iter(|| {
                let snapshot = session.advance(16).and_then(|()| session.render());
                assert!(snapshot.is_ok(), "render failed: {snapshot:?}");
                black_box(snapshot)
            });
        });
    }

    fn measure_connections(criterion: &mut Criterion) -> Result<()> {
        for players in [1, 32, 128, 512] {
            let program = Program::<_, ()>::with_model(
                || vec![0u8; 1024 * 1024],
                |model, (), _| {
                    black_box(model.read());
                    Effects::none()
                },
            )
            .screen("start", |_| {
                View::from_node(Node::new("control").size(36, 36).on_click(()))
            });
            let mut session = Workbench::program("Connections", program)?
                .players(players)
                .into_session()?;
            for slot in 0..players {
                session.switch_player(slot)?;
                session.render()?;
            }
            let mut frame = session.render()?;
            criterion.bench_function(
                &format!("read-only action with {players} connections"),
                |b| {
                    b.iter(|| {
                        let result = (|| -> Result<()> {
                            let mut snapshot: serde_json::Value = serde_json::from_str(&frame)?;
                            session.dispatch(
                                serde_json::from_value(snapshot["generation"].take())?,
                                0,
                            )?;
                            frame = session.render()?;
                            Ok(())
                        })();
                        assert!(result.is_ok(), "dispatch failed: {result:?}");
                    });
                },
            );
            measure_frame(
                criterion,
                &format!("idle with {players} connections"),
                session,
            );
        }
        Ok(())
    }

    fn measure_preview(criterion: &mut Criterion) -> Result<()> {
        let source = ImageRef::owned("tiles", 192, 128);
        let rgba = (0..192 * 128)
            .flat_map(|i| [i as u8, (i / 192) as u8, 96, (i % 251) as u8])
            .collect();
        let app = Workbench::new("Bench")
            .image(&source, Image::from_rgba(192, 128, rgba)?)?
            .hud("layers", "Layers", Default::default(), move |_| {
                Node::stack("page")
                    .size(960, 540)
                    .bg_rgb(0x1b2233)
                    .child(
                        Node::new("panel")
                            .at(16, 16)
                            .size(704, 384)
                            .bg_rgb(0x698cff)
                            .opacity(128),
                    )
                    .child(
                        Node::image("tiles", source.clone())
                            .at(32, 32)
                            .size(192, 128),
                    )
            });
        let atlas = app.build_atlas()?;
        let bytes = PreviewBundle::encode(&atlas)?;
        PreviewBundle::decode(&bytes)?;
        let mut group = criterion.benchmark_group("preview resources");
        group.bench_function("share atlas", |b| {
            b.iter(|| black_box(PreviewBundle::from_atlas(black_box(&atlas))))
        });
        group.bench_function("encode", |b| {
            b.iter(|| black_box(PreviewBundle::encode(black_box(&atlas))))
        });
        group.bench_function("decode", |b| {
            b.iter(|| black_box(PreviewBundle::decode(black_box(&bytes))))
        });
        group.finish();

        let mut session = PreviewSession::with_app(app, PreviewBundle::from_atlas(&atlas)?);
        drop(atlas);
        session.render()?;
        let mut full = session.pixels_hd()?;
        let mut tile = session.pixels(48, 56, 128, 72)?;
        assert!(!full.is_empty() && tile.windows(2).any(|w| w[0] != w[1]));
        let mut group = criterion.benchmark_group("RGBA");
        group.bench_function("allocate full HUD", |b| {
            b.iter(|| black_box(session.pixels_hd()))
        });
        for (name, region, image) in [
            ("reuse full HUD", Rect::new(0, 0, 960, 540), &mut full),
            ("reuse 128x72 tile", Rect::new(48, 56, 128, 72), &mut tile),
        ] {
            group.bench_function(name, |b| {
                b.iter(|| {
                    let result = session.pixels_into(black_box(region), black_box(image));
                    assert!(result.is_ok());
                });
            });
        }
        group.finish();
        Ok(())
    }

    fn measure_layer_updates(criterion: &mut Criterion) -> Result<()> {
        let mut group = criterion.benchmark_group("retained input");
        for tips in [false, true] {
            let mut root = Node::stack("page").size(940, 520);
            for i in 0_i16..400 {
                let mut button = Node::new(format!("control-{i}"))
                    .size(32, 14)
                    .at(i % 20 * 44 + 12, i / 20 * 22 + 8)
                    .dynamic()
                    .on_click(i);
                if tips {
                    button = button.tooltip(
                        Node::stack("hint")
                            .size(92, 36)
                            .child(
                                Node::text("title", "Item name")
                                    .font(forma_model::Font::Native)
                                    .size(86, 14),
                            )
                            .child(
                                Node::text("description", "Description")
                                    .font(forma_model::Font::Native)
                                    .at(0, 16)
                                    .size(86, 14),
                            ),
                    );
                }
                root = root.child(button);
            }
            let mut atlas = Atlas::default();
            let frame = CanvasFrame::compile(&Engine::default(), &mut atlas, root)?.into_runtime();
            assert_eq!(frame.targets().len(), 400);
            let name = if tips { "with hints" } else { "plain" };
            for action in ["move", "hide", "fade"] {
                let patch = || match action {
                    "move" => FramePatch::default().translate("control-0", 4, 0),
                    "hide" => FramePatch::default().visible("control-0", false),
                    _ => FramePatch::default().opacity("control-0", 128),
                };
                let updated = frame.patched(atlas.index(), patch())?;
                assert_eq!(
                    updated.targets().len(),
                    if action == "hide" { 399 } else { 400 }
                );
                group.bench_function(format!("{action} {name}"), |b| {
                    b.iter(|| black_box(frame.patched(atlas.index(), patch())));
                });
            }
        }
        group.finish();
        Ok(())
    }

    fn painted_tiles(count: i16) -> Node<()> {
        (0..count).fold(
            Node::stack("panel").dynamic().size(256, 192),
            |panel, id| {
                let color = if id % 2 == 0 { 0x2da479 } else { 0x295795 };
                panel.child(
                    Node::new(format!("tile-{id}"))
                        .at((id % 16) * 14 + 4, (id / 16) * 11 + 4)
                        .size(8, 8)
                        .dynamic()
                        .draw(|paint| paint.fill(Rect::new(0, 0, 8, 8), color)),
                )
            },
        )
    }

    fn measure_painted_updates(criterion: &mut Criterion) -> Result<()> {
        let mut group = criterion.benchmark_group("painted layers");
        let engine = Engine::default();
        let shift = || FramePatch::default().translate("tile-0", 2, 0);
        let fade = || FramePatch::default().opacity("tile-0", 128);
        let group_fade = || FramePatch::default().opacity("panel", 128);
        let recolor = || {
            FramePatch::default().redraw(
                "tile-0",
                DisplayList::record(|paint| paint.fill(Rect::new(0, 0, 8, 8), 0xdf7f31)),
            )
        };
        type Case = (&'static str, fn() -> FramePatch);
        let common: [Case; 2] = [("shift", shift), ("recolor", recolor)];
        let hud_only: [Case; 2] = [("fade", fade), ("group", group_fade)];
        for count in [8, 256] {
            let mut atlas = Atlas::default();
            let hud =
                CanvasFrame::compile(&engine, &mut atlas, painted_tiles(count))?.into_runtime();
            for (name, patch) in common.into_iter().chain(hud_only) {
                assert_ne!(hud.stream(), hud.patched(atlas.index(), patch())?.stream());
                group.bench_function(format!("hud {count} {name}"), |b| {
                    b.iter(|| black_box(hud.patched(atlas.index(), patch())));
                });
            }
            let mut atlas = Atlas::default();
            let world = WorldPanelFrame::compile(
                &engine,
                &mut atlas,
                Profile::new(256, 192),
                painted_tiles(count),
            )?;
            for (name, patch) in common {
                assert_ne!(
                    world.planes(),
                    world.patched(atlas.index(), patch())?.planes()
                );
                group.bench_function(format!("world {count} {name}"), |b| {
                    b.iter(|| black_box(world.patched(atlas.index(), patch())));
                });
            }
        }
        group.finish();
        Ok(())
    }

    fn measure_input(criterion: &mut Criterion) -> Result<()> {
        let engine = Engine::default();
        let mut atlas = Atlas::default();
        let frame = CanvasFrame::compile(&engine, &mut atlas, grid(768, true))?;
        criterion.bench_function("cursor lookup over 768 controls", |b| {
            let mut column = 0;
            b.iter(|| {
                column = (column + 17) % 960;
                black_box(frame.pointer_at(f64::from(column) + 0.5, 100.5).icon())
            });
        });
        let mut group = criterion.benchmark_group("input map");
        group.bench_function("768 keyboard hints", |b| {
            b.iter(|| {
                let hint = forma_runtime::input::key_hints(black_box(&frame));
                for hit in frame.targets() {
                    for key in Shortcut::ALL {
                        black_box(hint(hit.id.0, key));
                    }
                }
            });
        });
        for (name, shape) in [
            ("768 rectangles", Shape::Rectangle),
            ("768 rounded controls", Shape::rounded(4)),
        ] {
            let mut view = grid(768, true);
            for control in &mut view.children {
                control.hit_shape = Some(shape.clone());
            }
            let tree = Resolved::from(view);
            let mut scene = engine.project(tree.tree(), Profile::new(960, 540))?;
            assert_eq!(scene.targets.len(), 768);
            group.bench_function(name, |b| {
                b.iter(|| {
                    let hits = forma_layout::resolve_hits(
                        black_box(&scene.sources),
                        &mut scene.semantics,
                        None,
                    );
                    assert!(hits.is_ok());
                    black_box(hits)
                });
            });
        }
        group.finish();
        Ok(())
    }

    fn measure_feedback(criterion: &mut Criterion) -> Result<()> {
        let mut group = criterion.benchmark_group("local feedback");
        for count in [8, 768] {
            let layered = count == 768;
            let mut session = session(count, layered, false)?;
            let snapshot: serde_json::Value = serde_json::from_str(&session.render()?)?;
            let generation: u32 = serde_json::from_value(snapshot["generation"].clone())?;
            drop(snapshot);
            let mut right = false;
            group.bench_function(format!("focus {count}"), |b| {
                b.iter(|| {
                    right = !right;
                    let key = if right {
                        Shortcut::Right
                    } else {
                        Shortcut::Left
                    };
                    let update = session.navigate(generation, key);
                    assert!(matches!(update, Ok(Some(_))));
                    black_box(update)
                });
            });
            let mut over_first = false;
            let second = if layered { 29 } else { 55 };
            group.bench_function(format!("hover {count}"), |b| {
                b.iter(|| {
                    over_first = !over_first;
                    let point = [if over_first { 1 } else { second }, 2];
                    let update = session.hover(generation, Some(point));
                    assert!(matches!(update, Ok(Some(_))));
                    black_box(update)
                });
            });
        }
        group.finish();
        Ok(())
    }

    fn measure_controls(criterion: &mut Criterion) -> Result<()> {
        use forma_model::{Font, Theme};
        use forma_render::motion::Tracks;
        use forma_widgets::{checkbox, column, switch, tabs, text};
        let theme = Theme::dark().with_font(Font::Native);
        let view = |on| {
            column([
                switch("Music", on, |v| v).key("music"),
                checkbox("Loop", on, |v| v).key("loop"),
                tabs(
                    [(false, text("All")), (true, text("Saved trails"))],
                    on,
                    |v| v,
                )
                .key("tabs"),
            ])
            .resolve(&theme)
        };
        let mut atlas = Atlas::default();
        let engine = Engine::default();
        let start = view(false)?;
        let initial = CanvasFrame::compile(&engine, &mut atlas, start.clone())?;
        CanvasFrame::compile(&engine, &mut atlas, view(true)?)?;
        atlas.seal();
        let mut group = criterion.benchmark_group("controls");
        for (name, incremental) in [("rebuild", false), ("patch", true)] {
            let mut tracks = Tracks::default().retarget(start.tree(), Duration::ZERO, false)?;
            let mut frame = initial.clone();
            frame.bind_layout(atlas.index(), &mut tracks, Duration::ZERO)?;
            let mut tick = 0_u64;
            // Both paths reverse the same three controls every 75 ms. Only
            // the two samples between model updates can reuse the layout.
            let mut sample = || -> Result<_> {
                let now = Duration::from_millis(tick * 25);
                let changed = tick.is_multiple_of(3);
                if incremental && !changed {
                    let patch = tracks.patch(now)?.ok_or("expected a control patch")?;
                    assert!(frame.accepts(&patch));
                    frame = frame.patched(atlas.index(), patch)?;
                } else {
                    let mut next = view(tick % 6 < 3)?;
                    if changed {
                        tracks = tracks.retarget(next.tree(), now, false)?;
                    }
                    tracks.sample(next.tree_mut(), now)?;
                    frame = frame.reconcile(&engine, atlas.index(), next)?;
                    frame.bind_layout(atlas.index(), &mut tracks, now)?;
                }
                frame.set_interaction(
                    atlas.index(),
                    now,
                    Some(0),
                    Some(1),
                    changed.then_some(0),
                )?;
                tick += 1;
                Ok(frame.stream().glyphs)
            };
            group.bench_function(
                format!("{name} interrupted switch checkbox and tabs"),
                |b| {
                    b.iter(|| {
                        let result = sample();
                        assert!(result.is_ok(), "{result:?}");
                        black_box(result)
                    });
                },
            );
        }
        group.finish();
        Ok(())
    }

    fn measure_themed_feedback(criterion: &mut Criterion) -> Result<()> {
        use forma_model::{Color, Layout, PaintPatch, PartStyle, Theme};
        let mut group = criterion.benchmark_group("themed feedback");
        for count in [8, 192] {
            let theme = Theme::dark().with_style(
                PartStyle::default()
                    .hovered(PaintPatch::default().background(Color::Accent))
                    .pressed(PaintPatch::default().background(Color::Success)),
            );
            let view = View::<()>::compose(|ctx| {
                let mut root = ctx.node().layout(Layout::Stack);
                for i in 0..count {
                    let item = View::compose(|ctx| {
                        let node = ctx
                            .node()
                            .role(Role::Button)
                            .bg_rgb(ctx.theme.color(Color::Control));
                        Ok(ctx.style::<PartStyle>().apply(ctx, node))
                    })
                    .size(24, 17)
                    .at((i % 16) * 28, (i / 16) * 19)
                    .on_press(());
                    root = root.child(ctx.child(i as usize, item)?);
                }
                Ok(root)
            });
            let mut atlas = Atlas::default();
            let mut frame =
                CanvasFrame::compile(&Engine::default(), &mut atlas, view.resolve(&theme)?)?;
            atlas.seal();
            let mut right = false;
            group.bench_function(format!("hover {count}"), |b| {
                b.iter(|| {
                    right = !right;
                    let id = usize::from(right);
                    let updated = frame.set_interaction(
                        atlas.index(),
                        std::time::Duration::ZERO,
                        Some(id),
                        None,
                        None,
                    );
                    assert!(matches!(updated, Ok(true)));
                    black_box(frame.stream().glyphs)
                });
            });
            let mut pressed = false;
            group.bench_function(format!("press {count}"), |b| {
                b.iter(|| {
                    pressed = !pressed;
                    let updated = frame.set_interaction(
                        atlas.index(),
                        std::time::Duration::ZERO,
                        Some(0),
                        None,
                        pressed.then_some(0),
                    );
                    assert!(matches!(updated, Ok(true)));
                    black_box(frame.stream().glyphs)
                });
            });
        }
        let mut atlas = Atlas::default();
        let panel = View::<()>::compose(|ctx| {
            Ok(PartStyle::default()
                .hovered(PaintPatch::default().background(Color::Accent))
                .apply(ctx, ctx.node().bg_rgb(0x101010)))
        })
        .on_press(())
        .resolve(&Theme::dark())?;
        let base =
            WorldPanelFrame::compile(&Engine::default(), &mut atlas, Profile::new(64, 32), panel)?;
        atlas.seal();
        for count in [1, 10, 100] {
            group.bench_function(format!("world viewers {count}"), |b| {
                b.iter(|| {
                    let viewers: Vec<_> = (0..count)
                        .map(|_| {
                            base.with_interaction(atlas.index(), Duration::ZERO, Some(0), None)
                        })
                        .collect();
                    assert!(viewers.iter().all(|frame| matches!(frame, Ok(Some(_)))));
                    black_box(viewers)
                });
            });
        }
        group.finish();
        Ok(())
    }

    fn measure_timers(criterion: &mut Criterion) {
        let mut group = criterion.benchmark_group("timer delivery");
        for (name, count, batch) in [
            ("one deadline", 1, true),
            ("4096 together", 4096, true),
            ("4096 individually", 4096, false),
        ] {
            let mut queue = Timers::default();
            group.bench_function(name, |b| {
                b.iter(|| {
                    for i in 0..count {
                        queue.schedule(Duration::ZERO, Duration::from_millis(i), black_box(i));
                    }
                    if batch {
                        black_box(queue.take_due(Duration::MAX));
                    } else {
                        while let Some(next) = queue.next_due() {
                            black_box(queue.take_due(next));
                        }
                    }
                });
            });
        }
        group.finish();
    }

    fn measure_lists(criterion: &mut Criterion) -> Result<()> {
        let mut group = criterion.benchmark_group("100k rows");
        let strings = || VirtualList::new((0..100_000).map(|i| (format!("message-id-{i:08}"), 24)));
        group.bench_function("string keys", |b| {
            b.iter(|| {
                let list = strings();
                assert!(list.is_ok());
                black_box(list)
            });
        });
        let messages = strings()?;
        let keys: Vec<_> = (0..100)
            .map(|i| format!("message-id-{:08}", i * 997))
            .collect();
        group.bench_function("100 edited snapshots", |b| {
            b.iter(|| {
                let snapshots: Vec<_> = keys
                    .iter()
                    .map(|key| {
                        let mut list = messages.clone();
                        assert!(list.update(key, 26).is_ok());
                        list
                    })
                    .collect();
                black_box(snapshots)
            });
        });
        drop(messages);
        let numeric = || VirtualList::new((0..100_000_u64).map(|i| (i, 24)));
        group.bench_function("numeric keys", |b| {
            b.iter(|| {
                let list = numeric();
                assert!(list.is_ok());
                black_box(list)
            });
        });
        let source = numeric()?;
        for (name, height) in [("same height", 24), ("changed height", 22)] {
            group.bench_function(name, |b| {
                b.iter(|| {
                    let mut list = source.clone();
                    assert!(list.update(&32, height).is_ok());
                    black_box(list)
                });
            });
        }
        group.finish();
        Ok(())
    }

    fn measure_world_scroll(criterion: &mut Criterion) -> Result<()> {
        use std::sync::Arc;
        let mut atlas = Atlas::default();
        let mut tree = Node::stack("list")
            .size(140, 78)
            .scrollable(forma_model::ScrollAxis::Vertical);
        for row in 0..32_i16 {
            tree = tree.child(
                Node::new(format!("row-{row}"))
                    .at(0, row * 20)
                    .size(140, 18)
                    .on_click(row),
            );
        }
        let frame = Arc::new(WorldPanelFrame::compile(
            &Engine::default(),
            &mut atlas,
            Profile::new(160, 90),
            tree,
        )?);
        atlas.seal();
        let mut group = criterion.benchmark_group("world scroll");
        for count in [1, 10, 100] {
            for shared in [true, false] {
                let scope = if shared { "shared" } else { "per viewer" };
                group.bench_function(format!("{scope}/{count}"), |b| {
                    b.iter(|| {
                        let move_frame = || {
                            frame
                                .scrolled(atlas.index(), [7, 8], [0, 24])
                                .ok()
                                .and_then(|u| u.frame.map(Arc::new))
                        };
                        let frames = if shared {
                            vec![move_frame(); count]
                        } else {
                            (0..count).map(|_| move_frame()).collect()
                        };
                        assert!(frames.iter().all(Option::is_some));
                        black_box(frames)
                    });
                });
            }
        }
        group.finish();
        Ok(())
    }

    fn measure_world_sparse(criterion: &mut Criterion) -> Result<()> {
        use forma_runtime::{ConnectionId, PlayerId, Viewer, world};
        let viewer = Viewer {
            player: PlayerId(1),
            connection: ConnectionId(1),
        };
        let mut group = criterion.benchmark_group("world sparse");
        for size in [1, 16, 100, 1000, 10000] {
            let mut mount = world::WorldMount::<()>::default();
            mount.grant(viewer);
            mount.update(
                1,
                &[viewer],
                &forma_model::Theme::dark(),
                Duration::ZERO,
                || {
                    Ok(world::group((0..size).map(|i| {
                        let item = world::item("minecraft:diamond")
                            .position([f64::from(i), 0., 0.])
                            .on_press(());
                        if i == 0 {
                            item.animation(
                                world::translate_by([0., 1., 0.])
                                    .motion(forma_model::Motion::ease_out_ms(1_000_000)),
                            )
                        } else {
                            item
                        }
                    })))
                },
            )?;
            let mut picker = mount
                .presentation(viewer)
                .map(|(_, instance)| instance.picker());
            let mut now = Duration::ZERO;
            group.bench_function(format!("one moving/{size}"), |b| {
                b.iter(|| {
                    now += Duration::from_micros(1);
                    assert!(
                        mount
                            .sample_groups(now, |_, ids| {
                                assert_eq!(ids.len(), 1);
                            })
                            .is_ok()
                    );
                    picker = black_box(
                        mount
                            .presentation(viewer)
                            .map(|(_, instance)| instance.picker()),
                    );
                })
            });
            black_box(picker);
        }
        group.finish();
        Ok(())
    }

    fn measure_world_publication(criterion: &mut Criterion) {
        use forma_runtime::{ConnectionId, PlayerId, Viewer, world};
        let mut group = criterion.benchmark_group("world publication");
        for count in [1, 8, 32_u64] {
            let audience: Vec<_> = (0..count)
                .map(|id| Viewer {
                    player: PlayerId(id.into()),
                    connection: ConnectionId(id),
                })
                .collect();
            let theme = forma_model::Theme::dark();
            for mode in ["shared", "two teams", "personal"] {
                for cached in [false, true] {
                    let mut mount = world::WorldMount::<u128>::default();
                    for &viewer in &audience {
                        mount.grant(viewer);
                    }
                    let mut rev = 0_u64;
                    let mut publish = || {
                        rev += 1;
                        let subtree = |key: u128| {
                            let build = move || {
                                world::group((0..64).map(move |i| {
                                    world::item("minecraft:diamond")
                                        .position([f64::from(i), 0., 0.])
                                        .on_press(key)
                                }))
                                .child(world::panel(View::from("Station")))
                            };
                            if cached {
                                world::memo(key, build)
                            } else {
                                world::group([build()])
                            }
                        };
                        let branch = match mode {
                            "shared" => subtree(0),
                            "two teams" => world::variant(|v| v.player.0 % 2, subtree),
                            _ => world::for_viewer(move |v| subtree(v.player.0)),
                        };
                        let moving = world::block("minecraft:stone").position([
                            f64::from((rev % 2) as u8),
                            0.,
                            0.,
                        ]);
                        let result = mount.update(
                            rev,
                            &audience,
                            &theme,
                            Duration::from_millis(rev),
                            || Ok(world::group([branch, moving])),
                        );
                        assert!(matches!(black_box(result), Ok(true)));
                    };
                    publish();
                    let treatment = if cached { "memo" } else { "rebuild" };
                    group.bench_function(format!("{count}/{mode}/{treatment}"), |b| {
                        b.iter(&mut publish)
                    });
                }
            }
        }
        group.finish();
    }

    fn measure_motion(criterion: &mut Criterion) -> Result<()> {
        use forma_render::motion::{Animation, Tracks};
        let mut group = criterion.benchmark_group("motion");
        for count in [1, 64, 256] {
            let mut root = grid(768, true);
            for (i, node) in root.children.iter_mut().take(count).enumerate() {
                *node = node.clone().animate(
                    Animation::parallel([Animation::slide_to_x(20), Animation::fade_in()])
                        .duration_ms(400)
                        .delay(Duration::from_millis(i as u64))
                        .alternate()
                        .repeat_forever(),
                );
            }
            let tracks = Tracks::default().retarget(&root, Duration::ZERO, false)?;
            let now = Duration::from_millis(300);
            assert!(tracks.patch(now)?.is_some());
            group.bench_function(
                format!("patch {count} moving layers in 768 controls"),
                |b| b.iter(|| black_box(tracks.patch(black_box(now)))),
            );
            group.bench_function(
                format!("retarget {count} moving layers in 768 controls"),
                |b| b.iter(|| black_box(tracks.retarget(black_box(&root), now, false))),
            );
        }
        group.finish();
        Ok(())
    }

    pub fn run() -> Result<()> {
        let mut criterion = Criterion::default().configure_from_args();
        for (name, count, with_assets) in [
            ("8 controls", 8, false),
            ("8 controls with 4 MiB of images", 8, true),
            ("192 controls", 192, false),
        ] {
            measure_frame(&mut criterion, name, session(count, false, with_assets)?);
        }
        measure_frame(
            &mut criterion,
            "768 layered controls with shortcuts",
            session(768, true, false)?,
        );
        measure_frame(&mut criterion, "4096 pending timers", delayed()?);
        measure_motion(&mut criterion)?;
        measure_layer_updates(&mut criterion)?;
        measure_painted_updates(&mut criterion)?;
        measure_input(&mut criterion)?;
        measure_feedback(&mut criterion)?;
        measure_themed_feedback(&mut criterion)?;
        measure_controls(&mut criterion)?;
        measure_connections(&mut criterion)?;
        measure_preview(&mut criterion)?;
        measure_timers(&mut criterion);
        measure_lists(&mut criterion)?;
        measure_world_scroll(&mut criterion)?;
        measure_world_sparse(&mut criterion)?;
        measure_world_publication(&mut criterion);
        criterion.final_summary();
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(target_arch = "wasm32"))]
    native::run()?;
    Ok(())
}
