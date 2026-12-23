use crate::{
    Engine,
    composite::{DialogSegment, Raster, VisibleAction},
    plan::RenderPlan,
};
use forma_assets::{Glyph, GlyphIndex, GlyphPlacement, GlyphTransaction, Ink, RunFont};
use forma_font_compiler::{
    FlatMetrics, GlyphStream, RecipeRecorder, StampKind, TILE_SIZES, tile_rect,
};
use forma_model::{Bindings, EngineError, Profile};
use forma_projection::{Hit, Projection};

use std::sync::Arc;

/// Apply surface capabilities once, before compilation or rendering.
/// Keep the sources used by patches consistent with the initial hit list.
pub(super) fn project<A>(
    engine: &Engine<'_>,
    profile: Profile,
    view: impl Into<forma_model::Resolved<A>>,
    target: FlatMetrics,
    capabilities: forma_model::Capabilities,
) -> Result<(Projection, Bindings<A>), EngineError> {
    let (tree, actions) = view.into().into_shared_parts();
    capabilities.validate(&tree)?;
    let mut scene = if capabilities.tooltip {
        engine.project_with_tooltips(&tree, profile)?
    } else {
        engine.project(&tree, profile)?
    };
    crate::images::prepare(&[], &mut scene, Some(target))?;
    Ok((scene, actions))
}

#[derive(Clone, Debug)]
pub(super) struct DialogPlan {
    base: Arc<GlyphStream>,
    native: Arc<[forma_font_compiler::Stamp]>,
    pub scene: Option<RenderPlan>,
    pub exit: Option<Arc<VisibleAction>>,
}

impl DialogPlan {
    pub fn stream(
        &self,
        index: &GlyphIndex,
        profile: Profile,
        targets: &[Hit],
        previous: Option<&GlyphStream>,
    ) -> Result<Arc<GlyphStream>, EngineError> {
        let visual = self
            .scene
            .as_ref()
            .map(RenderPlan::visual_opacity)
            .transpose()?
            .flatten();
        let mut raster = visual
            .as_ref()
            .or(self.scene.as_ref())
            .map(|plan| Raster::flat(plan, index, &self.native))
            .transpose()?;
        if let Some(exit) = &self.exit {
            let target = targets
                .iter()
                .find(|target| target.area.key == exit.key.as_str())
                .ok_or_else(|| EngineError::Unreachable(exit.key.to_string()))?;
            exit.validate(index, target, raster.as_ref())?;
            if let Some(overlay) = &mut raster {
                overlay.protected = Some(target.area.bounds);
            }
        }
        match raster {
            Some(overlay) => {
                let draw = |step| {
                    append(
                        index,
                        profile,
                        FlatMetrics::Dialog,
                        &self.base,
                        &overlay,
                        step,
                        previous,
                    )
                    .map(Arc::new)
                };
                if !overlay.can_reduce() {
                    draw(1)
                } else {
                    forma_font_compiler::retry_sampling(draw)
                }
            }
            None => Ok(Arc::clone(&self.base)),
        }
    }
}

pub(super) fn append(
    index: &GlyphIndex,
    profile: Profile,
    metrics: FlatMetrics,
    base: &GlyphStream,
    overlay: &Raster<'_>,
    step: i32,
    previous: Option<&GlyphStream>,
) -> Result<GlyphStream, EngineError> {
    let mut rows = Vec::new();
    let step = if overlay.can_reduce() { step } else { 1 };
    let mut count = base.glyphs + overlay.native.len();
    let result = if metrics == FlatMetrics::Dialog && !overlay.native.is_empty() {
        let mut stamps = Vec::new();
        overlay
            .dialog_segments(step, |part| {
                let (area, color, alpha) = match part {
                    DialogSegment::Span(r, c, a) => (r, c, a),
                    DialogSegment::Stamp(stamp) => {
                        stamps.push(stamp.clone());
                        return Ok(());
                    }
                };
                tile_rect(area, |tile| {
                    count += 1;
                    profile.check_budget("flat tiles", count, profile.budget.glyphs)?;
                    let row = tile.top / i32::from(metrics.stride());
                    let top = row * i32::from(metrics.stride());
                    let (code, advance) = index.measure(&Glyph {
                        ink: if alpha == 255 {
                            Ink::Solid
                        } else {
                            Ink::Coverage(alpha)
                        },
                        width: tile.width as u16,
                        height: tile.height as u16,
                        placement: GlyphPlacement::Flat((tile.top - top) as u16),
                    })?;
                    stamps.push(forma_font_compiler::Stamp {
                        hide_unsupported: false,
                        anchor: Default::default(),
                        left: tile.left,
                        top,
                        kind: StampKind::Char(code),
                        advance,
                        color,
                        font: RunFont::Ui,
                        style: Default::default(),
                    });
                    Ok(())
                })
            })
            .and_then(|()| {
                stamps.sort_by_key(|s| s.top);
                forma_font_compiler::append_rows_reusing(
                    index,
                    profile,
                    base.clone(),
                    metrics,
                    std::iter::empty(),
                    &stamps,
                    previous,
                )
            })
    } else {
        overlay
            .spans(step, |rect, color, alpha, _| {
                tile_rect(rect, |tile| {
                    count += 1;
                    profile.check_budget("flat tiles", count, profile.budget.glyphs)?;
                    rows.push((tile.top / i32::from(metrics.stride()), tile, alpha, color));
                    Ok(())
                })
            })
            .and_then(|()| {
                rows.sort_unstable_by_key(|(row, tile, ..)| (*row, tile.left, tile.top));
                forma_font_compiler::append_rows_reusing(
                    index,
                    profile,
                    base.clone(),
                    metrics,
                    rows.iter()
                        .map(|&(_, tile, alpha, color)| (tile, alpha, color)),
                    &overlay.native,
                    previous,
                )
            })
    };
    result.map(|mut stream| {
        stream.downsample = stream.downsample.max((step > 1).then_some(step as u8));
        stream
    })
}

pub(super) fn compile(
    atlas: &mut GlyphTransaction<'_>,
    projection: &mut Projection,
    key: Option<forma_model::NodeId>,
) -> Result<DialogPlan, EngineError> {
    let mut native = Vec::new();
    let deferred = (!projection.layers.is_empty()).then_some(&mut native);
    let mut trace = Vec::new();
    let base = Arc::new({
        let batch = projection.static_prefix();
        let sample = if let Some(key) = &key {
            let target = projection
                .targets
                .iter()
                .find(|target| target.area.key == key.as_str())
                .ok_or_else(|| EngineError::Unreachable(key.to_string()))?;
            Some((target.area.bounds, &mut trace))
        } else {
            None
        };
        forma_font_compiler::compile_dialog_base(atlas, batch, sample, deferred)?
    });
    let exit = key
        .map(|key| VisibleAction::new(projection, key, atlas.index(), trace).map(Arc::new))
        .transpose()?;
    if let Some(exit) = &exit {
        for (_, stamp) in &exit.ink {
            if matches!(stamp.font, RunFont::Ui | RunFont::Hud)
                && let StampKind::Char(code) = stamp.kind
            {
                atlas.retain_sample(code)?;
            }
        }
    }
    let scene = compile_layers(atlas, projection, FlatMetrics::Dialog)?;
    Ok(DialogPlan {
        base,
        native: native.into(),
        scene,
        exit,
    })
}

pub(super) fn compile_layers(
    atlas: &mut GlyphTransaction<'_>,
    projection: &mut Projection,
    metrics: FlatMetrics,
) -> Result<Option<RenderPlan>, EngineError> {
    if projection.layers.is_empty() {
        return Ok(None);
    }
    let moving_hits = projection
        .sources
        .iter()
        .any(|source| source.layer.is_some());
    for row in 0..metrics.stride() {
        atlas.require_tiles(GlyphPlacement::Flat(row), forma_assets::TileSet::Full)?;
        if metrics == FlatMetrics::Dialog && moving_hits {
            for width in TILE_SIZES {
                for height in TILE_SIZES {
                    atlas.intern(Glyph {
                        ink: Ink::Hit,
                        width,
                        height,
                        placement: GlyphPlacement::Flat(row + metrics.stride()),
                    })?;
                }
            }
        }
    }
    let mut recorder = RecipeRecorder::collect(atlas, projection.layout.profile);
    layers(&mut recorder, projection, metrics).map(Some)
}

fn layers(
    recorder: &mut RecipeRecorder<'_, '_>,
    projection: &mut Projection,
    metrics: FlatMetrics,
) -> Result<RenderPlan, EngineError> {
    let prefix = projection.static_prefix().span_count();
    RenderPlan::build(
        recorder,
        projection,
        crate::plan::Output::Flat { prefix, metrics },
    )
}

pub(super) fn render_layers(
    index: &GlyphIndex,
    projection: &mut Projection,
    metrics: FlatMetrics,
) -> Result<Option<RenderPlan>, EngineError> {
    if projection.layers.is_empty() {
        return Ok(None);
    }
    let mut recorder = RecipeRecorder::read(index, projection.layout.profile);
    layers(&mut recorder, projection, metrics).map(Some)
}

pub(super) fn render(
    index: &GlyphIndex,
    projection: &mut Projection,
    key: Option<forma_model::NodeId>,
) -> Result<DialogPlan, EngineError> {
    let mut native = Vec::new();
    let deferred = (!projection.layers.is_empty()).then_some(&mut native);
    let mut trace = Vec::new();
    let base = Arc::new({
        let batch = projection.static_prefix();
        forma_font_compiler::render_dialog_base(
            index,
            batch,
            key.as_ref()
                .and_then(|k| projection.targets.iter().find(|t| t.area.key == k.as_str()))
                .map(|t| (t.area.bounds, &mut trace)),
            deferred,
        )?
    });
    let exit = key
        .map(|key| VisibleAction::new(projection, key, index, trace).map(Arc::new))
        .transpose()?;
    let scene = render_layers(index, projection, FlatMetrics::Dialog)?;
    Ok(DialogPlan {
        base,
        native: native.into(),
        scene,
        exit,
    })
}
