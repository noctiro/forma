//! Image selection is a rendering decision. Layout only measures artwork.
use forma_assets::positioning::ObjectQuad;
use forma_font_compiler::FlatMetrics;
use forma_model::EngineError;
use forma_projection::{DrawOp, Projection};

pub(super) fn unsupported(
    templates: &[forma_assets::positioning::ObjectTemplate],
    target: Option<FlatMetrics>,
    quad: ObjectQuad,
) -> Option<&'static str> {
    match target {
        None if quad.encode_with(templates).is_err() => Some("HUD image geometry"),
        Some(metrics) => metrics.unsupported_image(quad),
        _ => None,
    }
}
pub(super) fn error(
    target: Option<FlatMetrics>,
    node: String,
    feature: &'static str,
) -> EngineError {
    EngineError::Unsupported {
        node,
        feature,
        surface: match target {
            None => "HUD",
            Some(FlatMetrics::World) => "world panel",
            Some(FlatMetrics::Dialog) => "native dialog",
        },
    }
}
pub(super) fn collect(scene: &Projection, transaction: &mut forma_assets::GlyphTransaction<'_>) {
    let canvas = scene.layout.profile.bounds();
    for item in scene.display_list.iter().chain(&scene.preload).chain(
        scene
            .spans
            .iter()
            .filter_map(|s| s.states.as_deref())
            .flat_map(|s| s.alternatives.iter().flat_map(|(items, _)| items)),
    ) {
        if !matches!(item.op, DrawOp::NativeAsset { .. }) {
            continue;
        }
        let size = [item.bounds.width, item.bounds.height];
        let mut register = |clip| {
            transaction.object_template(forma_assets::positioning::ObjectTemplate { size, clip })
        };
        register(canvas);
        if item.bounds.intersect(item.clip) != Some(item.bounds) {
            register(item.clip);
        }
        for region in &scene.scroll_regions {
            if item.bounds.intersect(region.clip).is_some() {
                register(region.clip);
            }
        }
    }
}
pub(super) fn prepare(
    templates: &[forma_assets::positioning::ObjectTemplate],
    scene: &mut Projection,
    target: Option<FlatMetrics>,
) -> Result<(), EngineError> {
    let profile = scene.layout.profile.bounds();
    let prepare = |item: &mut forma_projection::Primitive, retained: bool| {
        let key = &scene.layout.boxes[item.node].key;
        prepare_item(item, target, key)?;
        if retained {
            return Ok(());
        }
        let DrawOp::NativeAsset { .. } = &item.op else {
            return Ok(());
        };
        let bounds = item.bounds;
        let Some(visible) = bounds
            .intersect(item.clip)
            .and_then(|r| r.intersect(profile))
        else {
            return Ok(());
        };
        if let Some(reason) = unsupported(
            templates,
            target,
            ObjectQuad {
                bounds,
                visible,
                angle: 0,
                alpha: 255,
            },
        ) {
            if item.unsupported.unwrap_or_default() == forma_model::UnsupportedPolicy::Hide {
                item.clip = Default::default();
            } else {
                return Err(error(target, key.clone(), reason));
            }
        }
        Ok(())
    };
    if scene.spans.is_empty() {
        for item in scene.display_list.iter_mut().chain(&mut scene.preload) {
            prepare(item, false)?;
        }
    }
    for span in &mut scene.spans {
        let retained = span.kind != forma_projection::PaintKind::Static;
        for item in scene.display_list[span.items.clone()]
            .iter_mut()
            .chain(&mut scene.preload[span.preload.clone()])
        {
            prepare(item, retained)?;
        }
        if let Some(states) = &mut span.states {
            for (items, _) in &mut states.alternatives {
                for item in items {
                    prepare(item, true)?;
                }
            }
        }
    }
    Ok(())
}

/// Decorations require host artwork even before a retained pose is applied.
pub(super) fn prepare_item(
    item: &mut forma_projection::Primitive,
    target: Option<FlatMetrics>,
    key: &str,
) -> Result<(), EngineError> {
    item.prepare_image(
        target.is_some(),
        key,
        match target {
            None => "HUD",
            Some(FlatMetrics::World) => "world panel",
            Some(FlatMetrics::Dialog) => "native dialog",
        },
    )
}
