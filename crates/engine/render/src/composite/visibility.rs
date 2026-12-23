use super::{Filter, Pixel, Raster, sample_pixel, stamp_source};
use forma_assets::GlyphIndex;
use forma_font_compiler::Stamp;
use forma_model::{EngineError, Rect};
use forma_projection::{Hit, Projection};
use std::sync::OnceLock;

#[derive(Debug)]
pub(crate) struct VisibleAction {
    witness: OnceLock<[i32; 2]>,
    owners: Box<[bool]>,
    pub(crate) ink: Box<[(usize, Stamp)]>,
    pub(crate) key: forma_model::NodeId,
}

impl VisibleAction {
    pub(crate) fn new(
        projection: &Projection,
        key: forma_model::NodeId,
        index: &GlyphIndex,
        mut ink: Vec<(usize, Stamp)>,
    ) -> Result<Self, EngineError> {
        let source = projection
            .sources
            .iter()
            .find(|source| source.area.key == key.as_str() && source.action.is_some())
            .ok_or_else(|| EngineError::Unreachable(key.to_string()))?;
        let mut owners = Vec::with_capacity(projection.parents.len());
        for (node, parent) in projection.parents.iter().enumerate() {
            owners.push(node == source.node || parent.is_some_and(|parent| owners[parent]));
        }

        // Earlier draws cannot occlude this action. Keep subsequent overlapping stamps in paint order.
        let mut started = false;
        let mut retained = 0;
        for position in 0..ink.len() {
            let (node, stamp) = &ink[position];
            started |= owners[*node];
            if started {
                let (_, bounds) = stamp_source(index, stamp)?;
                if source.area.bounds.intersect(bounds).is_some() {
                    ink.swap(retained, position);
                    retained += 1;
                }
            }
        }
        ink.truncate(retained);
        Ok(Self {
            key,
            owners: owners.into_boxed_slice(),
            ink: ink.into_boxed_slice(),
            witness: OnceLock::new(),
        })
    }

    pub(crate) fn validate(
        &self,
        index: &GlyphIndex,
        target: &Hit,
        overlay: Option<&Raster<'_>>,
    ) -> Result<(), EngineError> {
        if let Some(&[left, top]) = self.witness.get() {
            let point = [f64::from(left) + 0.5, f64::from(top) + 0.5];
            if target.contains(point[0], point[1])
                && overlay.is_none_or(|overlay| {
                    !overlay
                        .draws
                        .iter()
                        .any(|draw| draw.area.contains(point[0], point[1]))
                })
            {
                return Ok(());
            }
        }
        let mut buffers = overlay.map(Raster::buffers).unwrap_or_default();
        let mut pixels = Vec::new();
        for region in &target.regions {
            for top in (region.top..region.bottom()).step_by(16) {
                let band = Rect::new(
                    region.left,
                    top,
                    region.width,
                    (region.bottom() - top).min(16),
                );
                pixels.clear();
                pixels.resize((band.width * band.height) as usize, Pixel::default());
                for (node, stamp) in &self.ink {
                    let (source, bounds) = stamp_source(index, stamp)?;
                    let Some(area) = bounds.intersect(band) else {
                        continue;
                    };
                    let color = if self.owners[*node] { 0xffffff } else { 0 };
                    for row in area.top..area.bottom() {
                        for left in area.left..area.right() {
                            let offset = ((row - top) * band.width + left - band.left) as usize;
                            Pixel::new(
                                color,
                                sample_pixel(source, bounds, left, row, color, true)?.alpha(),
                            )
                            .over(&mut pixels[offset]);
                        }
                    }
                }
                if let Some(overlay) = overlay
                    && overlay
                        .draws
                        .iter()
                        .any(|draw| draw.area.intersect(band).is_some())
                {
                    overlay.paint(
                        &overlay.draws,
                        band,
                        Filter::Contribution(&self.owners),
                        &mut buffers,
                        None,
                    )?;
                    for (base, mut front) in pixels.iter_mut().zip(buffers[0].iter().copied()) {
                        front.quantize();
                        front.over(base);
                    }
                } else if let Some(offset) = pixels
                    .iter()
                    .position(|pixel| pixel.color() != 0 && pixel.alpha() != 0)
                {
                    self.witness.get_or_init(|| {
                        [
                            band.left + offset as i32 % band.width,
                            band.top + offset as i32 / band.width,
                        ]
                    });
                    return Ok(());
                }
                if pixels
                    .iter()
                    .any(|pixel| pixel.color() != 0 && pixel.alpha() != 0)
                {
                    return Ok(());
                }
            }
        }
        Err(EngineError::Unreachable(self.key.to_string()))
    }
}
