//! Retain only the previous drawing. Navigation never owns routes or inputs.
use super::ActiveScreen;
use crate::Error;
use forma::assets::{
    RunFont,
    positioning::{PAGE_LEVELS, PAGE_OFFSET, VALUE_LIMIT, VALUE_START, page_tint},
};
use forma_model::{Motion, RenderBudget};
use forma_render::{GlyphRun, GlyphStream, spacing};
use pumpkin::entity::player::Player;
use std::{sync::Arc, time::Duration};

#[derive(Clone)]
pub(super) struct Fade {
    previous: Arc<GlyphStream>,
    start: Duration,
    timing: Motion,
    level: u8,
}

const FULL: u8 = PAGE_LEVELS + 1;

fn supported(stream: &GlyphStream) -> bool {
    stream.advance == 0
        && stream.runs.iter().all(|r| {
            !matches!(r.font, RunFont::Native | RunFont::Uniform)
                && r.as_text().is_some_and(|text| {
                    // A clock glyph already uses all 24 tint bits for its endpoints.
                    r.font != RunFont::Ui
                        || !text.chars().any(|c| {
                            (VALUE_START..VALUE_START + VALUE_LIMIT as u32).contains(&u32::from(c))
                        })
                })
        })
}

fn blend(
    old: &GlyphStream,
    new: &GlyphStream,
    level: u8,
    budget: RenderBudget,
) -> Option<Arc<GlyphStream>> {
    if old.glyphs + new.glyphs > budget.glyphs
        || old.bytes + new.bytes > budget.component_bytes
        || !supported(new)
    {
        return None;
    }
    let mut stream = GlyphStream::default();
    for (source, opacity) in [(old, FULL - level), (new, level)] {
        let mut shift = |dx| {
            let text: String = spacing(dx).map(|p| p.0).collect();
            stream.glyphs += text.chars().count();
            GlyphRun::text(text, 0xffffff, RunFont::Ui)
        };
        stream.runs.push(shift(PAGE_OFFSET));
        stream
            .runs
            .extend(source.runs.iter().cloned().map(|mut run| {
                run.color = page_tint(run.color, opacity);
                run
            }));
        stream.runs.push(shift(-PAGE_OFFSET));
        stream.glyphs += source.glyphs;
    }
    stream.bytes = stream.component_bytes();
    (stream.glyphs <= budget.glyphs && stream.bytes <= budget.component_bytes)
        .then(|| Arc::new(stream))
}

impl<A> ActiveScreen<A> {
    pub(super) fn present_page(
        &mut self,
        player: &Player,
        frame: &crate::CanvasFrame<A>,
        replace: bool,
        redraw: bool,
    ) -> Result<(), Error> {
        let now = crate::visual_time();
        let fade = if replace {
            frame
                .motion
                .motion_for(forma_model::MotionRole::Presentation)
                .filter(|timing| {
                    redraw
                        && Duration::from_millis(u64::from(timing.duration_ms))
                            > forma_render::motion::MotionPolicy::Tick
                                .next(true, None)
                                .unwrap_or_default()
                        && supported(self.frame.stream())
                })
                .map(|timing| Fade {
                    previous: self.frame.shared_stream(),
                    start: now,
                    timing,
                    level: 0,
                })
        } else {
            self.fade.clone()
        };
        if let Some(mut fade) = fade {
            let (progress, done) = fade.timing.sample(now.saturating_sub(fade.start));
            if !done && !frame.motion.reduced {
                let level = (progress * f64::from(FULL))
                    .round()
                    .clamp(1., f64::from(PAGE_LEVELS)) as u8;
                if !redraw && level == fade.level {
                    return Ok(());
                }
                if let Some(stream) = blend(&fade.previous, frame.stream(), level, frame.budget()) {
                    match self
                        .compositor
                        .foreground(player, Some((stream, frame.budget())))
                    {
                        Ok(()) => {
                            fade.level = level;
                            self.fade = Some(fade);
                            return Ok(());
                        }
                        Err(Error::Engine(forma_model::EngineError::Budget { .. })) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        if redraw || self.fade.is_some() {
            self.compositor
                .foreground(player, Some((frame.shared_stream(), frame.budget())))?;
        }
        self.fade = None;
        Ok(())
    }
}

#[test]
fn transition_requires_both_pages_and_all_spacing_to_fit() {
    let mut page = GlyphStream::default();
    page.runs.push(GlyphRun::text("a", 0xffffff, RunFont::Ui));
    page.glyphs = 1;
    page.bytes = page.component_bytes();
    let budget = RenderBudget::default();
    for level in 1..=PAGE_LEVELS {
        let combined = blend(&page, &page, level, budget).unwrap();
        assert_eq!(combined.runs.len(), 6);
        assert_eq!(combined.runs[1].color, page_tint(0xffffff, FULL - level));
        assert_eq!(combined.runs[4].color, page_tint(0xffffff, level));
        assert!(
            blend(
                &page,
                &page,
                level,
                RenderBudget {
                    glyphs: combined.glyphs - 1,
                    ..budget
                }
            )
            .is_none()
        );
        assert!(
            blend(
                &page,
                &page,
                level,
                RenderBudget {
                    component_bytes: combined.bytes - 1,
                    ..budget
                }
            )
            .is_none()
        );
    }
    page.runs[0] = GlyphRun::text(
        char::from_u32(VALUE_START).unwrap().to_string(),
        0,
        RunFont::Ui,
    );
    assert!(!supported(&page));
    page.runs[0].font = RunFont::Native;
    assert!(!supported(&page));
}
