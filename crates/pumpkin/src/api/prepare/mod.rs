//! One client owns one resource index and one bounded directory of live frames.
//! Only numbered, immutable declarations cross the worker boundary.
mod worker;
use super::spec::Surface;
use crate::{declaration::Declaration, directory::Directory};
use forma_model::{EngineError, Profile, RenderBudget};
use forma_render::{
    CanvasFrame, CustomLayout, Engine, FramePatch, GlyphIndex, NativeDialogFrame, WorldPanelFrame,
};
use std::{
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use worker::{Notify, Worker};

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Config {
    Screen(
        Arc<forma_model::MotionSettings>,
        forma_model::CursorStyle,
        RenderBudget,
    ),
    Hud(RenderBudget),
    NativeDialog(Profile, forma_model::NativeDialogMode),
    World {
        profile: Profile,
        palette: forma_model::CursorPalette,
        reduced: bool,
    },
    NativeForm,
}
impl From<&Surface> for Config {
    fn from(surface: &Surface) -> Self {
        match surface {
            Surface::Screen {
                motion,
                cursor_style,
                budget,
                ..
            } => Self::Screen(Arc::clone(motion), *cursor_style, *budget),
            // Placement has already been resolved into the tree. Visibility,
            // ordering and the physical viewport offset belong to composition.
            Surface::Hud { budget, .. } => Self::Hud(*budget),
            Surface::NativeDialog { profile, mode } => Self::NativeDialog(*profile, mode.clone()),
            Surface::World {
                profile, options, ..
            } => Self::World {
                profile: *profile,
                palette: options.cursor_palette,
                reduced: options.motion == forma_render::motion::MotionPolicy::Reduced,
            },
            Surface::NativeForm(_) => Self::NativeForm,
        }
    }
}

#[derive(Clone)]
pub(super) enum Frame {
    Canvas(Arc<CanvasFrame<usize>>),
    NativeDialog(Arc<NativeDialogFrame<usize>>),
    World(Arc<WorldPanelFrame<usize>>),
    NativeForm,
}
impl Frame {
    pub(super) fn accepts(&self, patch: &FramePatch) -> bool {
        match self {
            Self::Canvas(frame) => frame.accepts(patch),
            Self::NativeDialog(frame) => frame.accepts(patch),
            Self::World(frame) => frame.accepts(patch),
            Self::NativeForm => false,
        }
    }
    pub(super) fn patched(
        &self,
        index: &GlyphIndex,
        patch: FramePatch,
    ) -> Result<Self, EngineError> {
        Ok(match self {
            Self::Canvas(frame) => Self::Canvas(Arc::new(frame.patched(index, patch)?)),
            Self::World(frame) => Self::World(Arc::new(frame.patched(index, patch)?)),
            Self::NativeDialog(frame) => Self::NativeDialog(Arc::new(frame.patched(index, patch)?)),
            Self::NativeForm => {
                return Err(EngineError::Unavailable("text input has no drawing layers"));
            }
        })
    }
    fn render(
        index: &GlyphIndex,
        config: &Config,
        source: &Declaration,
        layouts: &[LayoutRegistration],
    ) -> Result<Self, EngineError> {
        let mut engine = Engine::new(index.text());
        if source.custom {
            for &(name, layout) in layouts {
                engine.custom.insert(name.to_owned(), layout);
            }
        }
        let mut view = source.indexed.clone();
        // Host preferences can be stricter than the declaration's theme. Apply
        // them once per cached drawing, including viewer-only skins and tips.
        let reduced = matches!(config, Config::Screen(motion, ..) if motion.reduced)
            || matches!(config, Config::World { reduced: true, .. });
        if reduced && !source.presentation.is_some_and(|p| p.motion.reduced) {
            view.tree_mut().reduce_motion();
        }
        Ok(match config {
            Config::Screen(motion, cursor_style, budget) => {
                let mut frame =
                    CanvasFrame::render_with_budget(&engine, index, view, *budget)?.into_runtime();
                frame.motion = Arc::clone(motion);
                frame.cursor_style = *cursor_style;
                Self::Canvas(Arc::new(frame))
            }
            Config::Hud(budget) => Self::Canvas(Arc::new(
                CanvasFrame::render_with_budget(&engine, index, view, *budget)?.into_runtime(),
            )),
            Config::NativeDialog(profile, mode) => Self::NativeDialog(Arc::new(
                NativeDialogFrame::render_resolved(&engine, index, *profile, mode.clone(), view)?,
            )),
            Config::World {
                profile, palette, ..
            } => {
                let mut frame = WorldPanelFrame::render(&engine, index, *profile, view)?;
                frame.cursor_palette = *palette;
                Self::World(Arc::new(frame))
            }
            Config::NativeForm => Self::NativeForm,
        })
    }
}

pub(super) fn motion_layout(
    source: &Declaration,
    profile: Profile,
    index: &GlyphIndex,
    layouts: &[LayoutRegistration],
) -> Result<forma_render::motion::MotionLayout, EngineError> {
    let mut engine = Engine::new(index.text());
    if source.custom {
        for &(name, layout) in layouts {
            engine.custom.insert(name.to_owned(), layout);
        }
    }
    forma_render::motion::MotionLayout::measure(
        &engine.with_resources(index.layers(), index.native_fonts()),
        source,
        profile,
    )
}

type LayoutRegistration = (&'static str, &'static (dyn CustomLayout + Sync));

pub(super) struct Prepared {
    config: Config,
    pub(super) view: Option<Arc<Declaration>>,
    result: OnceLock<Result<Frame, EngineError>>,
    queued: OnceLock<Weak<Notify>>,
    expensive: AtomicBool,
}

impl Prepared {
    fn new(config: Config, view: Option<Arc<Declaration>>) -> Self {
        Self {
            config,
            view,
            result: OnceLock::new(),
            queued: OnceLock::new(),
            expensive: AtomicBool::new(false),
        }
    }
    pub(super) fn detached(config: Config, frame: Frame) -> Arc<Self> {
        Arc::new(Self {
            result: OnceLock::from(Ok(frame)),
            ..Self::new(config, None)
        })
    }
    pub(super) fn frame(&self) -> Result<&Frame, EngineError> {
        self.result
            .get()
            .ok_or(EngineError::InvalidState("frame is still being prepared"))?
            .as_ref()
            .map_err(Clone::clone)
    }
    pub(super) fn configured(&self, config: &Config) -> bool {
        self.config == *config
    }
    pub(super) fn matches(&self, config: &Config, view: &Declaration) -> bool {
        self.config == *config && self.view.as_ref().is_some_and(|old| old.same(view))
    }
    pub(super) fn expensive(&self) -> bool {
        self.expensive.load(Ordering::Relaxed)
    }
    pub(super) fn ready(&self) -> bool {
        self.result.get().is_some()
    }
    pub(super) fn finish(
        &self,
        index: &GlyphIndex,
        layouts: &[LayoutRegistration],
        patch: Option<(&Frame, FramePatch)>,
    ) -> Result<&Frame, EngineError> {
        self.result
            .get_or_init(|| {
                // The patch depends on one mount's previous frame. Only a
                // failure to render the declaration itself can be shared.
                if let Some((base, patch)) = patch
                    && let Ok(frame) = base.patched(index, patch)
                {
                    return Ok(frame);
                }
                let source = self
                    .view
                    .as_deref()
                    .ok_or(EngineError::InvalidState("missing frame source"))?;
                let start = Instant::now();
                let result = Frame::render(index, &self.config, source, layouts);
                self.expensive.store(
                    start.elapsed() >= Duration::from_millis(1),
                    Ordering::Relaxed,
                );
                result
            })
            .as_ref()
            .map_err(Clone::clone)
    }
}

#[derive(Default)]
pub(super) struct Frames {
    entries: Directory<Prepared, 256>,
    worker: Mutex<Option<Worker>>,
    stopped: AtomicBool,
}

impl Frames {
    pub(super) fn find(&self, config: Config, view: Arc<Declaration>) -> Arc<Prepared> {
        if view.custom || matches!(config, Config::NativeForm) {
            return Arc::new(Prepared::new(config, Some(view)));
        }
        self.entries.intern(
            view.fingerprint as usize,
            Prepared::new(config, Some(view)),
            |existing, candidate| {
                candidate
                    .view
                    .as_deref()
                    .is_some_and(|view| existing.matches(&candidate.config, view))
            },
        )
    }
}

#[cfg(test)]
mod tests;
