//! Compile declarations to foreground frames and update their retained rendering plans.

mod input;
mod scroll;
mod value;
pub use input::CanvasFeedback;
pub(crate) use input::Interaction;
#[cfg(test)]
mod tests;

use super::{
    Damage, Engine, FramePatch, GlyphStream,
    bindings::ActionBindings,
    plan::{RenderPlan, StaticEffects},
};
use forma_assets::{Atlas, GlyphIndex};
use forma_font_compiler::RecipeRecorder;
use forma_model::{Bindings, EngineError, Node, Profile, RenderBudget};
use forma_projection::Projection;
use std::sync::Arc;

pub use forma_model::{CANVAS_HEIGHT, CANVAS_WIDTH};

/// A foreground canvas with rendering data, semantic nodes and typed input bindings.
#[derive(Clone, Debug)]
pub struct CanvasFrame<Action> {
    modal_node: Option<usize>,
    hovered_tooltip: Option<String>,
    interaction: crate::canvas::Interaction,
    declaration: Option<Arc<Node>>,
    #[doc(hidden)]
    pub locals: Option<Arc<forma_model::LocalDeclaration>>,
    #[doc(hidden)]
    pub design: forma_model::DesignIndex,
    stream: Arc<GlyphStream>,
    plan: Option<RenderPlan>,
    static_effects: StaticEffects,
    budget: RenderBudget,
    routes: input::Shortcuts,
    targets: Arc<crate::bindings::Targets>,
    boxes: Arc<[forma_projection::BoxInfo]>,
    /// Labels, roles and model state for projected controls.
    pub semantics: Arc<[forma_projection::Semantics]>,
    /// Canvas motion settings used for focus and retained scrolling.
    pub motion: Arc<forma_model::MotionSettings>,
    /// Visual defaults for the canvas cursor.
    pub cursor_style: forma_model::CursorStyle,
    /// Key of the active modal scope, if any.
    pub modal: Option<String>,
    order: Arc<[usize]>,
    bindings: Arc<ActionBindings<Action>>,
}

impl<Action> CanvasFrame<Action> {
    /// Record the resources needed for this canvas and build its first frame.
    ///
    /// # Errors
    ///
    /// Reports invalid layout, unsupported drawing, unavailable assets or exceeded default
    /// limits.
    pub fn compile(
        engine: &Engine<'_>,
        atlas: &mut Atlas,
        view: impl Into<forma_model::Resolved<Action>>,
    ) -> Result<Self, EngineError> {
        Self::compile_with_budget(engine, atlas, view, RenderBudget::default())
    }

    /// Compile with an explicit rendering budget.
    ///
    /// # Errors
    ///
    /// Reports projection or glyph allocation failures and drawings that exceed `budget`.
    pub fn compile_with_budget(
        engine: &Engine<'_>,
        atlas: &mut Atlas,
        view: impl Into<forma_model::Resolved<Action>>,
        budget: RenderBudget,
    ) -> Result<Self, EngineError> {
        if atlas.is_sealed() {
            return Self::render_with_budget(engine, atlas.index(), view, budget);
        }
        let (tree, actions) = view.into().into_shared_parts();
        forma_model::Capabilities::SCREEN.validate(&tree)?;
        atlas.transaction(|tx| {
            if tree.has_effects() {
                let mut still = (*tree).clone();
                still.clear_effects();
                let (still, bindings) = forma_model::Resolved::from(still).into_shared_parts();
                CanvasFrame::<forma_model::ActionId>::collect_view(
                    engine, tx, still, bindings, budget,
                )?;
            }
            Self::collect_view(engine, tx, tree, actions, budget)
        })
    }
    fn collect_view(
        engine: &Engine<'_>,
        transaction: &mut forma_assets::GlyphTransaction<'_>,
        tree: Arc<Node>,
        actions: Bindings<Action>,
        budget: RenderBudget,
    ) -> Result<Self, EngineError> {
        let atlas = &*transaction;
        let mut profile = Profile::new(CANVAS_WIDTH, CANVAS_HEIGHT);
        profile.budget = budget;
        let mut projection = engine
            .with_resources(atlas.index().layers(), atlas.index().native_fonts())
            .with_pixels(atlas.index())
            .project_with_tooltips(&tree, profile)?;
        crate::images::collect(&projection, transaction);
        crate::images::prepare(
            transaction.index().object_templates(),
            &mut projection,
            None,
        )?;
        value::collect(transaction, &tree, &projection.layout.boxes);
        crate::discover_vectors(transaction, &projection, None)?;
        let recorder = RecipeRecorder::collect(transaction, projection.layout.profile);
        Self::build(recorder, projection, actions, tree)
    }

    /// Render a declaration using an already compiled glyph index.
    ///
    /// # Errors
    ///
    /// Reports invalid layout, missing packaged resources or exceeded default limits.
    pub fn render(
        engine: &Engine<'_>,
        index: &GlyphIndex,
        view: impl Into<forma_model::Resolved<Action>>,
    ) -> Result<Self, EngineError> {
        Self::render_with_budget(engine, index, view, RenderBudget::default())
    }

    /// Render a packaged declaration with an explicit budget.
    ///
    /// # Errors
    ///
    /// Reports invalid geometry, missing glyphs or a drawing that exceeds `budget`.
    pub fn render_with_budget(
        engine: &Engine<'_>,
        index: &GlyphIndex,
        view: impl Into<forma_model::Resolved<Action>>,
        budget: RenderBudget,
    ) -> Result<Self, EngineError> {
        let (tree, actions) = view.into().into_shared_parts();
        forma_model::Capabilities::SCREEN.validate(&tree)?;
        Self::render_bound(engine, index, tree, actions, budget)
    }

    fn render_bound(
        engine: &Engine<'_>,
        index: &GlyphIndex,
        tree: Arc<Node>,
        actions: Bindings<Action>,
        budget: RenderBudget,
    ) -> Result<Self, EngineError> {
        let mut profile = Profile::new(CANVAS_WIDTH, CANVAS_HEIGHT);
        profile.budget = budget;
        let mut projection = engine
            .with_resources(index.layers(), index.native_fonts())
            .with_pixels(index)
            .project_with_tooltips(&tree, profile)?;
        crate::images::prepare(index.object_templates(), &mut projection, None)?;
        Self::build(
            RecipeRecorder::read(index, projection.layout.profile),
            projection,
            actions,
            tree,
        )
    }

    /// Reuse retained layers when possible, otherwise render the new declaration.
    /// Preserve feedback by control key and scroll offsets by viewport key.
    /// Changing the declared initial offset resets that viewport.
    ///
    /// # Errors
    ///
    /// Propagates failures from patching the previous frame or rendering its replacement.
    pub fn reconcile(
        &self,
        engine: &Engine<'_>,
        index: &GlyphIndex,
        view: impl Into<forma_model::Resolved<Action>>,
    ) -> Result<Self, EngineError>
    where
        Action: Clone,
    {
        let (tree, actions) = view.into().into_shared_parts();
        forma_model::Capabilities::SCREEN.validate(&tree)?;
        let patch = self
            .declaration
            .as_deref()
            .and_then(|old| FramePatch::between(old, &tree))
            .filter(|patch| self.accepts(patch));
        let mut next = if let Some(patch) = patch {
            // An identical declaration can still carry new application actions.
            let mut next = if patch.is_empty() {
                self.clone()
            } else {
                let mut patched = self.patched(index, patch)?;
                patched.declaration = Some(tree);
                patched
            };
            next.bindings = Arc::new(self.bindings.rebind(actions));
            next
        } else {
            let mut next = Self::render_bound(engine, index, tree, actions, self.budget)?;
            next.keep_scroll(index, self)?;
            next.with_interaction_from(index, self)?.unwrap_or(next)
        };
        next.motion = Arc::clone(&self.motion);
        next.cursor_style = self.cursor_style;
        Ok(next)
    }

    /// Release the declaration used for reconciliation while retaining the rendered frame.
    #[must_use]
    pub fn into_runtime(mut self) -> Self {
        self.declaration = None;
        self
    }

    /// Check whether every key in a patch addresses an editable layer.
    pub fn accepts(&self, patch: &FramePatch) -> bool {
        self.plan.as_ref().is_some_and(|plan| plan.accepts(patch))
    }

    /// Apply a retained-layer update and recompute affected rendering and input data.
    ///
    /// # Errors
    ///
    /// Rejects unknown or incompatible layers and reports geometry, resource or budget
    /// failures.
    pub fn patched(&self, index: &GlyphIndex, patch: FramePatch) -> Result<Self, EngineError>
    where
        Action: Clone,
    {
        let mut next = self.clone();
        next.declaration = None;
        let plan = next
            .plan
            .as_mut()
            .ok_or(EngineError::Unavailable("HUD frame has no retained layers"))?;
        let changes = plan.apply(index, patch, &mut next.semantics)?;
        if changes.hits {
            next.targets = crate::bindings::Targets::shared(plan.targets(&mut next.semantics)?);
            next.modal = plan.modal().map(|item| item.key.clone());
            next.modal_node = plan.modal().map(|item| item.node);
            next.order = Self::order(&next.targets.hits);
        }
        if changes.stream {
            let stream = plan.stream(index, Some(&self.stream))?;
            next.stream = Arc::new(stream);
        }
        Ok(next)
    }

    fn build(
        mut recorder: RecipeRecorder<'_, '_>,
        mut projection: Projection,
        actions: Bindings<Action>,
        tree: Arc<Node>,
    ) -> Result<Self, EngineError> {
        let order = Self::order(&projection.targets);
        let static_effects = StaticEffects::collect(&projection);
        let bindings = ActionBindings::for_projection(actions, &projection);
        let modal_node = forma_layout::active_modal(&projection.modals, &projection.layer_states)
            .map(|item| item.node);
        let profile = projection.layout.profile;
        let (plan, stream) = if projection.layers.is_empty() {
            for item in &projection.preload {
                recorder.preload(item, None)?;
            }
            let stream = recorder.assemble_static(&projection.display_list)?;
            (None, stream)
        } else {
            let plan =
                RenderPlan::build(&mut recorder, &mut projection, crate::plan::Output::Screen)?;
            let stream = plan.stream(recorder.index(), None)?;
            (Some(plan), stream)
        };
        Ok(Self {
            static_effects,
            modal_node,
            hovered_tooltip: None,
            interaction: Default::default(),
            locals: tree.locals.clone(),
            design: tree.design,
            declaration: plan.as_ref().map(|_| tree),
            plan,
            budget: profile.budget,
            routes: projection.routes.into(),
            stream: Arc::new(stream),
            semantics: projection.semantics.into(),
            modal: projection.modal,
            motion: Default::default(),
            cursor_style: Default::default(),
            order,
            bindings: Arc::new(bindings),
            targets: crate::bindings::Targets::shared(forma_projection::ResolvedHits {
                targets: projection.targets,
                cursors: projection.cursors,
            }),
            boxes: projection.layout.boxes.into(),
        })
    }

    /// Resolve geometry animations against this frame's original layout.
    /// # Errors
    /// Reports an invalid sampled transform or glyph update.
    pub fn bind_layout(
        &mut self,
        index: &GlyphIndex,
        tracks: &mut crate::motion::Tracks,
        now: std::time::Duration,
    ) -> Result<(), EngineError>
    where
        Action: Clone,
    {
        let patch = tracks.bind_layout(&self.boxes, now)?;
        if !patch.is_empty() {
            *self = self.patched(index, patch)?;
        }
        Ok(())
    }
    /// Return the current positions after retained transforms and scrolling.
    pub fn layout_boxes(&self) -> std::borrow::Cow<'_, [forma_projection::BoxInfo]> {
        match &self.plan {
            Some(plan) => plan.layout_boxes(&self.boxes),
            None => std::borrow::Cow::Borrowed(&self.boxes),
        }
    }

    /// Return the configured rendering limits.
    pub fn budget(&self) -> RenderBudget {
        self.budget
    }

    /// Share the current glyph stream without cloning its contents.
    pub fn shared_stream(&self) -> Arc<GlyphStream> {
        Arc::clone(&self.stream)
    }

    /// Borrow the current glyph stream.
    pub fn stream(&self) -> &GlyphStream {
        &self.stream
    }

    /// Identify regions to repaint relative to an earlier frame using the same atlas.
    /// Identical static glyphs only require repainting time-dependent effects.
    pub fn damage_since(&self, previous: &Self) -> Damage {
        if self.stream.downsample != previous.stream.downsample {
            return Damage::Full;
        }
        match (&self.plan, &previous.plan) {
            (Some(plan), Some(old)) => plan.damage_since(old, &self.static_effects),
            (None, None) if self.stream == previous.stream => self
                .static_effects
                .damage(Profile::new(CANVAS_WIDTH, CANVAS_HEIGHT).bounds()),
            _ => Damage::Full,
        }
    }
}
