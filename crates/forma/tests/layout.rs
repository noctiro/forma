//! Verify sizing, custom layouts and indexed scrolling.
#![cfg(test)]

mod support;
use forma_assets::Atlas;
use forma_font_compiler::compile;
use forma_layout::{CustomLayout, Engine, Measure, RowIndex, ScrollAnchor, VirtualList};
use forma_model::{
    ActionId, Align, Boundary, EngineError, Font, Gap, GridArea, Insets, Layout, Node, Paint,
    Position, Profile, Rect, RichText, Side, Size, Style, TrackLimit, Typography,
};
use forma_projection::Projection;
use std::cell::Cell;

#[test]
fn material_overflow_rolls_back_the_entire_transaction() {
    use forma_assets::positioning::Material;
    let mut atlas = Atlas::default();
    let result = atlas.transaction(|transaction| {
        for width in 1..=63 {
            transaction.material(Material {
                clip: Rect::new(0, 0, width, 1),
                ..Material::default()
            })?;
        }
        Ok(())
    });
    assert_eq!(
        result,
        Err(EngineError::Budget {
            kind: "HUD materials",
            actual: 63,
            limit: 62
        })
    );
    let id = atlas
        .transaction(|transaction| transaction.material(Material::default()))
        .unwrap();
    assert_eq!(id, forma_assets::MaterialId::try_from(0).unwrap());
}

#[test]
fn tall_flat_canvases_do_not_alias_hud_materials() {
    use forma_assets::{GlyphIndex, GlyphPlacement, MaterialId};
    let mut atlas = Atlas::default();
    let view = Node::new("flat").draw(|painter| {
        for top in [1033, 1034, 1100, 4095] {
            painter.fill(Rect::new(0, top, 1, 1), 0xffffff);
        }
    });
    let projection = Engine::default()
        .project(&view, Profile::new(100, 4096))
        .unwrap();
    let stream = compile(&mut atlas, projection.static_batch().unwrap()).unwrap();
    let hud = Node::<u8>::new("hud").draw(|painter| painter.fill(Rect::new(0, 0, 1, 1), 0xffffff));
    forma_render::CanvasFrame::compile(&Engine::default(), &mut atlas, hud.clone()).unwrap();
    assert_eq!(atlas.glyphs().len(), 4);
    assert_eq!(atlas.glyphs()[1].placement, GlyphPlacement::Flat(1034));
    assert_eq!(
        atlas.index().tiles().next().unwrap().1.placement,
        GlyphPlacement::Hud(MaterialId::try_from(0).unwrap())
    );
    let bytes = atlas.index().encode().unwrap();
    let index = GlyphIndex::decode(&bytes).unwrap();
    assert_eq!(
        forma_font_compiler::render(&index, projection.static_batch().unwrap()).unwrap(),
        stream
    );
    forma_render::CanvasFrame::render(&Engine::default(), &index, hud).unwrap();
    assert!(MaterialId::try_from(61).is_ok());
    assert!(MaterialId::try_from(62).is_err());
    let mut file: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    file["materials"] = serde_json::json!([]);
    assert!(GlyphIndex::decode(&serde_json::to_vec(&file).unwrap()).is_err());
}

fn project(view: &Node, width: u16, height: u16) -> Projection {
    Engine::new(&support::fonts())
        .project(view, Profile::new(width, height))
        .unwrap()
}

fn bounds(projection: &Projection, key: &str) -> Rect {
    projection
        .layout
        .boxes
        .iter()
        .find(|area| area.key == key)
        .unwrap()
        .bounds
}

fn label(key: &str, value: &str) -> Node {
    Node::new(key)
        .styled(Style {
            typography: Typography {
                font: Font::baked(),
                size: 8,
                line_height: 9,
                ..Default::default()
            },
            ..Default::default()
        })
        .paint(Paint::Text(RichText::from(value)))
}

fn item(key: &str, width: u16, height: u16) -> Node {
    Node::new(key).styled(Style {
        width: Size::Px(width),
        height: Size::Px(height),
        ..Default::default()
    })
}

#[test]
fn shaped_lines_compile_at_the_measured_baselines() {
    let mut title = label("title", "ABC");
    title.style.typography.size = 20;
    title.style.typography.line_height = 28;
    let projection = project(&title, 29, 56);
    let lines = &projection.layout.lines;
    assert_eq!(lines.len(), 2);
    assert_eq!((&*lines[0].text, &*lines[1].text), ("AB", "C"));
    assert_eq!(lines[1].baseline - lines[0].baseline, 28);
    let mut atlas = Atlas::default();
    compile(&mut atlas, projection.static_batch().unwrap()).unwrap();
    assert_eq!(
        atlas
            .glyphs()
            .iter()
            .map(|glyph| glyph.placement)
            .collect::<Vec<_>>(),
        [0, 28].map(forma_assets::GlyphPlacement::Flat)
    );
    assert!(
        atlas
            .glyphs()
            .iter()
            .all(|glyph| matches!(glyph.ink, forma_assets::Ink::Dense(_)))
    );
}

#[test]
fn allocated_branch_controls_height_constraints_and_hits_in_every_layout() {
    for layout in [
        Layout::Column,
        Layout::Row,
        Layout::Flow,
        Layout::Stack,
        Layout::Grid(vec![Size::Fr(1)]),
        Layout::AutoGrid(90),
    ] {
        let wide = item("wide", 120, 36).on_click(ActionId(3));
        let mut root = Node::new("root")
            .styled(Style {
                layout,
                align: Align::Stretch,
                ..Default::default()
            })
            .child(
                Node::new("compact")
                    .styled(Style {
                        height: Size::Px(20),
                        ..Style::default()
                    })
                    .at_width(60, wide),
            );
        let result = project(&root, 120, 60);
        assert_eq!(bounds(&result, "compact").height, 36);
        assert_eq!(result.pick(1., 15.), Some(ActionId(3)));
        assert_eq!(result.pick(1., 36.), None);
        let wide = &mut root.children[0].variants[0].1.style;
        wide.height = Size::Auto;
        wide.constraints.aspect_ratio = Some((3, 1));
        wide.constraints.max_height = Some(33);
        assert_eq!(bounds(&project(&root, 120, 60), "compact").height, 33);
        assert_eq!(bounds(&project(&root, 59, 60), "compact").width, 59);
    }
}

#[test]
fn flex_freezes_bounded_items_and_protects_actions_in_both_directions() {
    let mut panel = Node::new("panel")
        .styled(Style {
            layout: Layout::Row,
            gap: Gap::all(2),
            ..Default::default()
        })
        .child(Node::new("body").styled(Style {
            constraints: forma::model::Constraints {
                min_width: 40,
                max_width: Some(53),
                grow: 2,
                shrink: 2,
                ..Default::default()
            },
            width: Size::Px(50),
            ..Default::default()
        }))
        .child(Node::new("summary").styled(Style {
            constraints: forma::model::Constraints {
                grow: 1,
                shrink: 1,
                ..Default::default()
            },
            width: Size::Px(50),
            ..Default::default()
        }))
        .child(item("edit", 18, 12).on_click(ActionId(4)));
    for (width, body, summary) in [(90, 40, 28), (122, 50, 50), (160, 53, 85)] {
        let result = project(&panel, width, 12);
        assert_eq!(bounds(&result, "body").width, body);
        assert_eq!(bounds(&result, "summary").width, summary);
        assert_eq!(bounds(&result, "edit").right(), i32::from(width));
        assert_eq!(result.pick(f64::from(width) - 1., 6.), Some(ActionId(4)));
    }
    panel.style.direction = Some(forma::model::LayoutDirection::Rtl);
    let mirrored = project(&panel, 90, 12);
    assert_eq!(bounds(&mirrored, "edit"), Rect::new(0, 0, 18, 12));
    assert_eq!(mirrored.pick(0., 0.), Some(ActionId(4)));
}

#[test]
fn empty_and_painted_leaves_have_no_implicit_line_box() {
    let root = Node::new("root")
        .child(Node::new("empty").on_click(ActionId(1)))
        .child(Node::new("fill").bg_rgb(1))
        .child(Node::new("drawing").draw(|painter| painter.fill(Rect::new(0, 0, 15, 30), 2)))
        .child(Node::new("padding").styled(Style {
            padding: Insets::all(3),
            ..Style::default()
        }))
        .child(Node::new("minimum").styled(Style {
            constraints: forma::model::Constraints {
                min_height: 7,
                ..Default::default()
            },
            ..Style::default()
        }))
        .child(item("next", 10, 10));
    let result = project(&root, 40, 60);
    assert_eq!(bounds(&result, "next").top, 13);
    assert!(result.targets.is_empty());
    assert!(result.display_list.is_empty());
}

#[test]
fn auto_measurement_uses_allocated_width_and_excludes_absolute_children() {
    let mut floating = item("badge", 6, 60);
    floating.style.position = Position::Absolute(0, 0);
    let compact = label("compact", "ABCDEFGHI").at_width(30, label("wide", "HELLO"));
    let panel = Node::new("root")
        .child(
            Node::new("panel")
                .styled(Style {
                    padding: Insets::all(2),
                    gap: Gap::all(3),
                    margin: Insets::all(1),
                    ..Default::default()
                })
                .child(compact)
                .child(Node::new("image").styled(Style {
                    constraints: forma::model::Constraints {
                        aspect_ratio: Some((2, 1)),
                        max_height: Some(13),
                        ..Default::default()
                    },
                    ..Default::default()
                }))
                .child(floating),
        )
        .child(item("footer", 8, 4));
    let narrow = project(&panel, 30, 100);
    assert_eq!(bounds(&narrow, "compact"), Rect::new(3, 3, 24, 18));
    assert_eq!(bounds(&narrow, "image"), Rect::new(3, 24, 24, 12));
    assert_eq!(bounds(&narrow, "footer").top, 39);
    let wide = project(&panel, 36, 100);
    assert_eq!(bounds(&wide, "compact").height, 9);
    assert_eq!(bounds(&wide, "image").height, 13);
    assert_eq!(bounds(&wide, "footer").top, 31);
}

#[test]
fn flow_baselines_are_local_to_each_line() {
    let mut padded = label("padded", "B");
    padded.style.padding = Insets::all(3);
    let view = Node::new("wrap")
        .styled(Style {
            layout: Layout::Flow,
            align: Align::Baseline,
            gap: Gap::all(2),
            ..Default::default()
        })
        .child(label("plain", "A"))
        .child(padded)
        .child(label("next", "C"));
    let result = project(&view, 20, 40);
    assert_eq!(
        result
            .layout
            .lines
            .iter()
            .map(|line| line.baseline)
            .collect::<Vec<_>>(),
        [10, 10, 24]
    );
    assert_eq!(bounds(&result, "next").top, 17);
}

#[test]
fn grid_solves_column_then_row_spans_without_overlapping_occupied_cells() {
    let cell = |name, height| {
        Node::new(name).styled(Style {
            height: Size::Px(height),
            ..Default::default()
        })
    };
    let mut spanning = cell("two", 34);
    spanning.style.row_span = 2;
    let mut full = cell("full", 9);
    full.style.span = 3;
    let layout = Layout::Grid(vec![
        Size::MinMax {
            min: 12,
            max: TrackLimit::Px(18),
        },
        Size::Fr(1),
        Size::Fr(1),
    ]);
    let view = Node::new("grid")
        .styled(Style {
            layout,
            gap: Gap::all(2),
            ..Default::default()
        })
        .child(spanning)
        .child(cell("one", 10))
        .child(cell("next", 10))
        .child(cell("below", 10))
        .child(full);
    let result = project(&view, 101, 64);
    assert_eq!(bounds(&result, "two"), Rect::new(0, 0, 18, 34));
    assert_eq!(bounds(&result, "one"), Rect::new(20, 0, 40, 10));
    assert_eq!(bounds(&result, "next"), Rect::new(62, 0, 39, 10));
    assert_eq!(bounds(&result, "below"), Rect::new(20, 18, 40, 10));
    assert_eq!(bounds(&result, "full"), Rect::new(0, 36, 101, 9));
}

#[test]
fn percentages_conserve_shared_edges_and_fractional_minima_only_bind_when_needed() {
    let mut panel = Node::new("grid")
        .child(item("start", 0, 12))
        .child(item("end", 0, 12));
    for layout in [Layout::Grid(vec![Size::Percent(50); 2]), Layout::Row] {
        panel.style.layout = layout;
        for child in &mut panel.children {
            child.style.width = if panel.style.layout == Layout::Row {
                Size::Percent(50)
            } else {
                Size::Auto
            };
        }
        let result = project(&panel, 101, 12);
        assert_eq!(bounds(&result, "start").width, 51);
        assert_eq!(bounds(&result, "end").right(), 101);
    }
    for child in &mut panel.children {
        child.style.width = Size::Auto;
    }
    panel.style.layout = Layout::Grid(vec![
        Size::MinMax {
            min: 40,
            max: TrackLimit::Fr(1),
        },
        Size::Fr(1),
    ]);
    for (width, first) in [(100, 50), (70, 40)] {
        let result = project(&panel, width, 12);
        assert_eq!(bounds(&result, "start").width, first);
        assert_eq!(bounds(&result, "end").right(), i32::from(width));
    }
}

#[test]
fn template_names_decouple_source_order_from_placement_and_reject_conflicts() {
    let area = |column| GridArea {
        column,
        row: 0,
        columns: 1,
        rows: 1,
    };
    let template = |column| Layout::Template {
        columns: vec![Size::MaxContent, Size::Fr(1)],
        areas: [("right".into(), area(column)), ("left".into(), area(0))].into(),
    };
    let mut panel = Node::new("template")
        .child(label("right", "OK").on_click(ActionId(1)))
        .child(label("left", "ABC").on_click(ActionId(2)));
    panel.style.layout = template(1);
    let result = project(&panel, 60, 15);
    assert_eq!(bounds(&result, "right").left, 17);
    assert_eq!(
        result
            .targets
            .iter()
            .map(|hit| hit.primary_action.unwrap().0)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    panel.style.layout = template(0);
    assert!(
        Engine::new(&support::fonts())
            .project(&panel, result.layout.profile)
            .is_err()
    );
}

fn overlay(key: &str, target: &str) -> Node {
    let mut popup = item(key, 30, 12).bg_rgb(0xffff00).on_click(ActionId(5));
    popup.style.layer = 2;
    popup.style.position = Position::Anchor {
        target: target.into(),
        side: Side::Bottom,
        gap: 2,
        boundary: Boundary::Canvas,
    };
    popup
}

#[test]
fn portal_flips_clamps_and_uses_the_same_clip_for_font_and_hit_map() {
    let mut target = item("trigger", 8, 8);
    target.style.position = Position::Absolute(86, 38);
    let mut panel = Node::new("panel").child(
        item("card", 90, 40)
            .child(overlay("tip", "trigger"))
            .child(target),
    );
    panel.children[0].style.scroll[0] = 1;
    let result = project(&panel, 100, 48);
    assert_eq!(bounds(&result, "tip"), Rect::new(70, 24, 30, 12));
    let plan = compile(&mut Atlas::default(), result.static_batch().unwrap()).unwrap();
    assert_eq!(result.pick(99., 35.), Some(ActionId(5)));
    assert_eq!(result.pick(99., 36.), None);
    assert!(!plan.runs.is_empty());
    panel.children[0].style.scroll[1] = 46;
    let hidden = project(&panel, 100, 48);
    assert!(hidden.targets.is_empty());
    assert!(hidden.display_list.is_empty());
}

#[test]
fn overlay_dependencies_resolve_forward_references_or_return_diagnostics() {
    let panel = Node::new("root")
        .child(overlay("second", "first"))
        .child(overlay("first", "base"))
        .child(item("base", 8, 8));
    let result = project(&panel, 60, 60);
    assert_eq!(bounds(&result, "second").top, 24);
    let cycle = Node::new("root")
        .child(overlay("second", "first"))
        .child(overlay("first", "second"));
    assert!(
        matches!(Engine::default().project(&cycle, result.layout.profile), Err(EngineError::Layout(message)) if message.contains("cyclic"))
    );
    assert!(
        Engine::new(&support::fonts())
            .project(&panel, Profile::new(60, 60))
            .is_ok()
    );
}

#[test]
fn sticky_and_fixed_items_use_local_viewport_while_relative_items_scroll() {
    let mut title = item("title", 50, 9);
    title.style.position = Position::StickyTop(1);
    title.style.layer = 3;
    let mut body = item("body", 50, 30);
    body.style.position = Position::Relative(2, 2);
    let mut fixed = item("fixed", 6, 6);
    fixed.style.position = Position::Fixed(30, 20);
    let view = Node::new("root")
        .styled(Style {
            scroll: [3, 10],
            padding: Insets::all(2),
            ..Default::default()
        })
        .child(title.on_click(ActionId(6)))
        .child(body.on_click(ActionId(7)))
        .child(fixed);
    let result = project(&view, 60, 40);
    assert_eq!(bounds(&result, "title").top, 3);
    assert_eq!(bounds(&result, "body"), Rect::new(1, 3, 50, 30));
    assert_eq!(bounds(&result, "fixed"), Rect::new(32, 22, 6, 6));
    assert_eq!(result.pick(4., 5.), Some(ActionId(6)));
    assert_eq!(result.pick(1., 5.), None);
}

#[test]
fn virtual_list_reanchors_after_measurement_and_reorder_and_builds_only_visible_rows() {
    let mut list = VirtualList::new((0..10_000).map(|key| (key, 10)))
        .unwrap()
        .window(25)
        .unwrap();
    assert_eq!(list.scroll_by(50_005), 0);
    let anchor = ScrollAnchor {
        key: 5000,
        offset: 5,
    };
    list.update(&4, 99).unwrap();
    assert_eq!(list.anchor(), Some(anchor.clone()));
    let mut reversed = VirtualList::new((0..10_000).rev().map(|key| (key, 10)))
        .unwrap()
        .window(25)
        .unwrap();
    assert!(reversed.restore(&anchor));
    let viewport = reversed.viewport("list", |key| {
        item(&key.to_string(), 40, 10).on_click(ActionId(*key))
    });
    assert_eq!(viewport.children.len(), 3);
    let result = project(&viewport, 40, 25);
    assert_eq!(
        result
            .targets
            .iter()
            .map(|hit| hit.primary_action.unwrap().0)
            .collect::<Vec<_>>(),
        [5000, 4999, 4998]
    );
    assert_eq!(result.pick(0., 4.), Some(ActionId(5000)));
    assert_eq!(result.pick(0., 5.), Some(ActionId(4999)));
    assert_eq!(result.pick(0., 25.), None);
    assert_eq!(reversed.scroll_by(-50_000), -5);
    assert_eq!(reversed.scroll_by(100_000), 25);
}

#[test]
fn dynamic_prefix_index_matches_linear_scan_at_every_edge() {
    let mut heights = [2, 7, 0, 3, 4, 6, 8, 9, 5];
    let mut rows = RowIndex::new(heights);
    assert!(rows.visible(3, 0).is_empty());
    for (index, height) in [(0, 3), (8, 1), (2, 9), (4, 0), (7, 12)] {
        assert_eq!(rows.update(index, height), Some(heights[index]));
        heights[index] = height;
        let mut edges = vec![0_u64];
        for value in heights {
            edges.push(edges.last().unwrap() + u64::from(value));
        }
        for scroll in 0..=edges[heights.len()] + 2 {
            let first = edges.partition_point(|edge| *edge <= scroll) - 1;
            let end = edges
                .partition_point(|edge| *edge < scroll + 7)
                .min(heights.len());
            assert_eq!(rows.visible(scroll, 7), first..end.max(first));
        }
    }
    assert_eq!(rows.update(usize::MAX, 1), None);
}

#[test]
fn nested_intrinsic_measurements_are_cached_for_the_projection_only() {
    struct Custom(Cell<usize>);
    impl CustomLayout for Custom {
        fn measure(&self, width: Option<i32>, _: &[&Node]) -> Result<Measure, EngineError> {
            self.0.set(self.0.get() + 1);
            Ok(Measure {
                width: width.unwrap_or(15),
                height: 18,
                baseline: Some(9),
            })
        }
        fn arrange(&self, bounds: Rect, _: &[&Node]) -> Result<Vec<Rect>, EngineError> {
            Ok(vec![bounds])
        }
    }
    let custom = Custom(Cell::new(0));
    let fonts = support::fonts();
    let mut engine = Engine::new(&fonts);
    engine.custom.insert("custom".into(), &custom);
    let mut view = Node::new("custom")
        .styled(Style {
            layout: Layout::Custom("custom".into()),
            ..Default::default()
        })
        .child(label("inner", "ABC"));
    for depth in 0..32 {
        view = Node::new(format!("parent-{depth}")).child(view);
    }
    for (count, width) in [(1, 50), (2, 60)] {
        let result = engine.project(&view, Profile::new(width, 60)).unwrap();
        assert_eq!(bounds(&result, "inner"), Rect::new(0, 0, width.into(), 18));
        assert_eq!(custom.0.get(), count);
    }
    let leaf = Node::new("leaf").styled(Style {
        layout: Layout::Custom("custom".into()),
        width: Size::MaxContent,
        ..Style::default()
    });
    let result = engine
        .project(&Node::new("root").child(leaf), Profile::new(60, 60))
        .unwrap();
    assert_eq!(bounds(&result, "leaf"), Rect::new(0, 0, 15, 18));
}

#[test]
fn invalid_geometry_and_excess_depth_are_reported() {
    let profile = Profile::new(80, 60);
    let engine = Engine::default();
    let mut leaf = Node::new("bad");
    leaf.style.constraints.aspect_ratio = Some((0, 1));
    assert!(matches!(
        engine.project(&Node::new("root").child(leaf), profile),
        Err(EngineError::Layout(_))
    ));
    let mut grid = Node::new("grid").child(Node::new("span"));
    grid.style.layout = Layout::Grid(vec![Size::Fr(1)]);
    grid.children[0].style.row_span = u16::MAX;
    assert!(matches!(
        engine.project(&grid, profile),
        Err(EngineError::Layout(_))
    ));
    let mut nested = label("bottom", "A");
    for depth in 0..132 {
        nested = Node::new(format!("ancestor-{depth}")).child(nested);
    }
    assert!(matches!(
        engine.project(&nested, profile),
        Err(EngineError::Layout(_))
    ));
}

#[test]
fn rtl_scrolling_starts_at_the_right_and_keeps_physical_coordinates() {
    use forma::i18n::LayoutDirection;
    let mut viewport = Node::row("list")
        .size(100, 32)
        .scrollable(forma_model::ScrollAxis::Horizontal)
        .child(Node::new("first").size(90, 24))
        .child(Node::new("second").size(90, 24))
        .child(
            Node::new("pinned")
                .size(6, 6)
                .position(Position::Fixed(7, 2)),
        );
    viewport.inherit_direction(LayoutDirection::Rtl);
    let start = project(&viewport, 100, 32);
    assert_eq!(bounds(&start, "first").right(), 100);
    assert_eq!(bounds(&start, "second").left, -80);
    assert_eq!(start.scroll_regions[0].maximum[0], 80);
    viewport.style.scroll = [80, 0];
    let end = project(&viewport, 100, 32);
    assert_eq!(bounds(&end, "second").left, 0);
    assert_eq!(bounds(&end, "pinned").left, 7);
}

#[test]
fn a_cover_uses_the_final_flow_box_and_rejects_cross_scope_dependencies() {
    let cover = |target: &str| {
        Node::new("marker").position(Position::Cover {
            target: target.into(),
        })
    };
    let engine = Engine::default();
    let profile = Profile::new(200, 60);
    let group = Node::row("group")
        .padding(4)
        .gap(8)
        .child(cover("selected").size(180, 58))
        .child(Node::new("a").size(28, 24))
        .child(
            Node::new("selected")
                .size(36, 24)
                .position(Position::Relative(5, 2)),
        );
    let scene = engine.project(&group, profile).unwrap();
    let bounds = |key| {
        scene
            .layout
            .boxes
            .iter()
            .find(|b| b.key == key)
            .unwrap()
            .bounds
    };
    assert_eq!(bounds("marker"), bounds("selected"));
    assert_eq!(bounds("marker"), Rect::new(45, 6, 36, 24));
    for target in [
        "marker", "missing", "fixed", "absolute", "sticky", "other", "nested",
    ] {
        let invalid = Node::row("group")
            .child(cover(target))
            .child(Node::new("fixed").position(Position::Fixed(1, 1)))
            .child(Node::new("absolute").at(1, 1))
            .child(Node::new("sticky").position(Position::StickyTop(0)))
            .child(Node::new("other").position(Position::Cover {
                target: "item".into(),
            }))
            .child(Node::row("item").child(Node::new("nested")));
        assert!(
            matches!(
                engine.project(&invalid, profile),
                Err(EngineError::Layout(_))
            ),
            "{target}"
        );
    }
}
