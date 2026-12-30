//! The same local drawing must survive packing, clipping and host placement.
#![cfg(all(feature = "preview-build", not(target_arch = "wasm32")))]
use forma::{
    PassiveNode,
    assets::GlyphIndex,
    model::{ImageFit, Node, Paint, Position},
    prelude::*,
    preview::Workbench,
    render::{
        CanvasFrame, Engine, NativeDialogFrame, NativeDialogSpec, WorldPanelFrame, catalog::Catalog,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

const ART: StaticLayerRef = StaticLayerRef::new("test:art", 72, 28);

fn decoration() -> PassiveNode {
    Node::stack("art")
        .size(72, 28)
        .bg_rgb(0x234567)
        .child(Node::text("ink", "Static").at(3, 4).size(62, 18))
}

fn place(layer: PassiveNode) -> PassiveNode {
    Node::stack("root")
        .size(160, 72)
        .child(layer.position(Position::Absolute(17, 6)))
}

#[test]
fn packaged_layer_matches_live_decoration_across_presentations() -> Result<(), EngineError> {
    let mut catalog = Catalog::new("en-US", [])?;
    catalog.static_layer(&ART, decoration())?;
    let baked = || place(Node::static_layer("art", ART));
    let profile = Profile::new(160, 72);
    let dialog =
        |node| NativeDialogSpec::new(forma_model::NativeDialogMode::Snapshot, node).size(160, 72);
    let mut views = catalog.views();
    views.screen(baked())?;
    views.world_panel(profile, baked())?;
    views.native_dialog(dialog(baked()))?;
    let atlas = catalog.finish()?;
    let bytes = atlas.index().encode()?;
    let index = GlyphIndex::decode(&bytes)?;
    assert_eq!(index.encode()?, bytes);
    let engine = Engine::new(index.text());
    let live = || place(decoration());
    let hud = CanvasFrame::render(&engine, &index, baked())?;
    assert_eq!(
        hud.stream(),
        CanvasFrame::render(&engine, &index, live())?.stream()
    );
    assert_eq!(hud.layout_boxes().len(), 2);
    assert_eq!(
        WorldPanelFrame::render(&engine, &index, profile, baked())?.planes(),
        WorldPanelFrame::render(&engine, &index, profile, live())?.planes()
    );
    assert_eq!(
        NativeDialogFrame::render(&engine, &index, dialog(baked()))?.stream(),
        NativeDialogFrame::render(&engine, &index, dialog(live()))?.stream()
    );
    let mut bad: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    bad["layers"][0][1]["items"][0]["node"] = 100.into();
    assert!(GlyphIndex::decode(&serde_json::to_vec(&bad).unwrap()).is_err());
    Ok(())
}

#[test]
fn drawing_a_packaged_layer_can_be_patched_without_changing_input() -> Result<(), EngineError> {
    use forma::drawing::{CanvasFrame, DisplayList, Engine, FramePatch, Node, StaticLayerRef};
    let view = |left| {
        Node::stack("root").size(160, 72).child(
            Node::new("slot")
                .at(8, 8)
                .size(90, 40)
                .dynamic()
                .on_click(42)
                .draw(|p| p.static_layer(left, 5, ART)),
        )
    };
    let mut catalog = Catalog::new("en-US", [])?;
    catalog.static_layer(&ART, decoration())?;
    let mut views = catalog.views();
    views.screen(view(0))?;
    views.screen(view(10))?;
    let atlas = catalog.finish()?;
    let index = atlas.index();
    let engine = Engine::new(index.text());
    let first = CanvasFrame::render(&engine, index, view(0))?;
    let redraw = |layer| {
        FramePatch::default().redraw(
            "slot",
            DisplayList::record(|p| p.static_layer(10, 5, layer)),
        )
    };
    let next = first.patched(index, redraw(ART))?;
    assert_ne!(next.stream(), first.stream());
    assert_eq!(
        next.stream(),
        CanvasFrame::render(&engine, index, view(10))?.stream()
    );
    assert_eq!(first.layout_boxes(), next.layout_boxes());
    assert_eq!(next.action(0), Some(&42));
    let bad = StaticLayerRef::new("test:art", 71, 28);
    assert!(next.patched(index, redraw(bad)).is_err());
    assert_eq!(next.action(0), Some(&42));
    Ok(())
}

#[test]
fn factory_only_runs_at_build_and_private_content_stays_live() -> Result<(), EngineError> {
    static BUILDS: AtomicUsize = AtomicUsize::new(0);
    let program = Program::new(
        || 1_u8,
        |count, _: (), _| {
            count.set(*count.read() + 1);
        },
    )
    .static_layer(&ART, || {
        BUILDS.fetch_add(1, Ordering::Relaxed);
        Visual::compose(|ctx| {
            assert_eq!(ctx.capabilities, forma::model::Capabilities::STATIC_LAYER);
            ctx.child(0, Visual::from_node(decoration()))
        })
    })
    .screen("menu", |value| {
        stack([static_layer(ART), button(value.to_string()).on_press(())])
    })
    .hud(
        SurfaceSpec::memoized("hud"),
        HudPlacement::default(),
        |_| static_layer(ART),
    )
    .sample(2);
    assert!(program.surface("hud")?.is_memoized());
    assert!(!program.surface("menu")?.is_memoized());
    let workbench = Workbench::program("layer", program)?;
    assert_eq!(BUILDS.load(Ordering::Relaxed), 0);
    let atlas = workbench.build_atlas()?;
    let index = GlyphIndex::decode(&atlas.index().encode()?)?;
    workbench.validate(&index)?;
    workbench.validate(&index)?;
    assert_eq!(BUILDS.load(Ordering::Relaxed), 1);
    Ok(())
}

#[test]
fn unsupported_layers_and_bad_references_fail_early() -> Result<(), EngineError> {
    let mut catalog = Catalog::new("en-US", [])?;
    for invalid in [
        StaticLayerRef::new("missing_namespace", 16, 16),
        StaticLayerRef::new("test:bad:name", 16, 16),
        StaticLayerRef::new("test:zero", 0, 16),
        StaticLayerRef::new("test:oversize", 16, 4097),
    ] {
        let app = Program::new(|| (), |_, (), _| ())
            .static_layer(&invalid, || Visual::from_node(decoration()))
            .hud("hud", HudPlacement::default(), |_| static_layer(ART));
        assert!(app.validate().is_err());
        assert!(catalog.static_layer(&invalid, decoration()).is_err());
    }
    let animated = Paint::Image(
        forma_model::ImageSpec::new(
            forma_model::PixelSheet::new(ImageRef::new("test:strip", 16, 8), 2, 1)
                .play(4)
                .unwrap(),
        )
        .fit(ImageFit::Fill),
    );
    let mut focus = decoration();
    focus.focus.group = true;
    let mut extent = decoration();
    extent.scroll_mut().extent = Some(Default::default());
    for root in [
        decoration().at_width(100, Node::new("inactive").role(forma::model::Role::Modal)),
        focus,
        extent,
        decoration().sound(forma::model::SoundCue::UI_BUTTON_CLICK),
        decoration().scroll_thumb("track", [ThumbAxis::Fixed, ThumbAxis::Travel(20)]),
        decoration().dynamic(),
        decoration().paint(animated),
        decoration().at_width(100, Node::static_layer("nested", ART)),
        decoration().scrollable(ScrollAxis::Vertical),
    ] {
        assert!(catalog.static_layer(&ART, root).is_err());
    }
    assert!(
        catalog
            .views()
            .screen(PassiveNode::static_layer("missing", ART))
            .is_err()
    );
    // A fixed content offset only moves the drawing. No scroll region is needed.
    catalog.static_layer(&ART, decoration().scroll_offset(0, 8))?;
    assert!(catalog.static_layer(&ART, decoration()).is_err());
    let wrong = StaticLayerRef::new("test:art", 71, 28);
    assert!(
        catalog
            .views()
            .screen(PassiveNode::static_layer("bad", wrong))
            .is_err()
    );
    Ok(())
}
