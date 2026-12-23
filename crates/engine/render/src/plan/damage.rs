use super::RenderPlan;
use forma_model::Rect;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Pixel changes relative to the immediately preceding frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "regions", rename_all = "snake_case")]
pub enum Damage {
    /// Reuse all pixels. Input or semantic data may still have changed.
    None,
    /// Repaint the complete surface.
    Full,
    /// Replace these rectangles in logical surface coordinates.
    Regions(Vec<Rect>),
}

// Each rectangle becomes a separate pixel request. Keep both the number of
// requests and the work per changed primitive bounded.
const MAX_REGIONS: usize = 8;

#[derive(Default)]
struct Regions(Vec<Rect>);

fn area(rect: Rect) -> i64 {
    i64::from(rect.width) * i64::from(rect.height)
}

impl Regions {
    fn add(&mut self, mut rect: Rect) {
        let mut i = 0;
        while i < self.0.len() {
            let other = self.0[i];
            let union = rect.union(other);
            if union == other {
                return;
            }
            // Merge touching or overlapping areas when the new request costs
            // no more pixels than the two separate requests.
            if area(union) <= area(rect) + area(other) {
                self.0.remove(i);
                rect = union;
            } else {
                i += 1;
            }
        }
        if self.0.len() < MAX_REGIONS {
            self.0.push(rect);
        } else if let Some(nearest) = self
            .0
            .iter_mut()
            .min_by_key(|other| area(other.union(rect)) - area(**other))
        {
            *nearest = nearest.union(rect);
        }
    }

    fn finish(self, canvas: Rect) -> Damage {
        if self.0.is_empty() {
            Damage::None
        } else if self.0.iter().copied().map(area).sum::<i64>() >= area(canvas) {
            Damage::Full
        } else {
            Damage::Regions(self.0)
        }
    }
}

/// Client effects outside retained layers still need repainting when the clock advances.
#[derive(Debug, Clone, Default)]
pub(crate) struct StaticEffects(Option<Arc<[Rect]>>);

impl StaticEffects {
    pub(crate) fn collect(projection: &forma_projection::Projection) -> Self {
        let mut regions = Regions::default();
        let mut record = |items: &[forma_projection::Primitive]| {
            for item in items {
                if item.options.effect.animated()
                    && let Some(rect) = item.bounds.intersect(item.clip)
                {
                    regions.add(rect);
                }
            }
        };
        if projection.layers.is_empty() {
            record(&projection.display_list);
        } else {
            for span in &projection.spans {
                if span.kind == forma_projection::PaintKind::Static {
                    record(&projection.display_list[span.items.clone()]);
                }
            }
        }
        Self((!regions.0.is_empty()).then(|| regions.0.into()))
    }

    fn regions(&self) -> Regions {
        Regions(self.0.as_deref().unwrap_or_default().to_vec())
    }

    pub(crate) fn damage(&self, canvas: Rect) -> Damage {
        self.regions().finish(canvas)
    }
}

impl RenderPlan {
    pub fn damage_since(&self, previous: &Self, static_effects: &StaticEffects) -> Damage {
        if !Arc::ptr_eq(&self.nodes, &previous.nodes) {
            return Damage::Full;
        }
        let mut damage = static_effects.regions();
        for (part, old) in self.fragments.iter().zip(previous.fragments.iter()) {
            let Some(index) = part.layer else {
                continue;
            };
            let now = &self.layer_states[index];
            let before = &previous.layer_states[index];
            if !part.has_effect && now == before && Arc::ptr_eq(&part.recipe, &old.recipe) {
                continue;
            }
            for bounds in [before.visible, now.visible].into_iter().flatten() {
                damage.add(bounds);
            }
        }
        damage.finish(self.profile.bounds())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_regions_keep_every_fragment_including_previously_merged_ones() {
        let mut regions = Regions::default();
        let rects: Vec<_> = (0..512)
            .map(|n| Rect::new((n * 113) % 790, (n * 43) % 460, n % 17 + 1, n % 21 + 1))
            .collect();
        for &rect in &rects {
            regions.add(rect);
        }
        assert!(regions.0.len() <= MAX_REGIONS);
        for rect in rects {
            assert!(
                regions
                    .0
                    .iter()
                    .any(|region| region.intersect(rect) == Some(rect))
            );
        }
    }

    #[test]
    fn touching_strips_share_one_request_and_full_coverage_falls_back_to_one_frame() {
        let canvas = Rect::new(0, 0, 40, 20);
        let mut regions = Regions::default();
        regions.add(Rect::new(0, 0, 16, 20));
        regions.add(Rect::new(16, 0, 12, 20));
        assert_eq!(regions.0, [Rect::new(0, 0, 28, 20)]);
        regions.add(Rect::new(28, 0, 12, 20));
        assert_eq!(regions.finish(canvas), Damage::Full);
    }
}
