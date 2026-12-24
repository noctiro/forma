use crate::{FramePatch, GlyphStream, LINE_HEIGHT, flat};
use forma_assets::{Atlas, Glyph, GlyphIndex, Ink};
use forma_font_compiler::{FlatMetrics, tile_rect};
use forma_layout::Engine;
use forma_model::{ActionId, Bindings, EngineError, Node, Profile, Rect, RenderBudget};
use forma_projection::{Hit, Projection, TargetId};
use std::collections::HashMap;
use std::sync::Arc;

/// Default dialog drawing width in logical pixels.
pub const NATIVE_DIALOG_WIDTH: u16 = 400;
/// Default dialog drawing height in logical pixels.
pub const NATIVE_DIALOG_HEIGHT: u16 = 180;
/// Horizontal padding reserved on each side of the dialog drawing.
pub const NATIVE_DIALOG_TEXT_PADDING: u16 = 4;
/// Largest drawing width that leaves room for padding and line advance.
pub const NATIVE_DIALOG_MAX_WIDTH: u16 = 1024 - 2 * NATIVE_DIALOG_TEXT_PADDING - 1;
/// Largest supported dialog drawing height in logical pixels.
pub const NATIVE_DIALOG_MAX_HEIGHT: u16 = 1024;

/// A clickable tile belonging to one visible dialog target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotspot {
    /// Text row containing this tile.
    pub row: u16,
    /// Clickable rectangle in logical dialog coordinates.
    pub bounds: Rect,
    /// All tiles of a control share this frame-local target.
    pub target: TargetId,
    action: ActionId,
    /// Glyph representing this tile in the client text component.
    pub glyph: char,
}

/// A native dialog tree with optional timing and rendering limits.
#[must_use]
pub struct NativeDialogSpec<Action> {
    root: Node<Action>,
    profile: Profile,
    mode: forma_model::NativeDialogMode,
}

impl<Action> NativeDialogSpec<Action> {
    /// Use the default dialog dimensions and rendering budget.
    pub fn new(mode: forma_model::NativeDialogMode, root: Node<Action>) -> Self {
        Self {
            root,
            profile: Profile::new(NATIVE_DIALOG_WIDTH, NATIVE_DIALOG_HEIGHT),
            mode,
        }
    }
    /// Set the logical drawing width and height.
    pub fn size(mut self, width: u16, height: u16) -> Self {
        self.profile = self.profile.size(width, height);
        self
    }
    /// Set the limits for glyph count and encoded component size.
    pub fn budget(mut self, budget: RenderBudget) -> Self {
        self.profile.budget = budget;
        self
    }
    /// Whether the native dialog updates after opening.
    pub fn is_live(&self) -> bool {
        matches!(self.mode, forma_model::NativeDialogMode::Live { .. })
    }
    /// Allocated dialog dimensions and budget.
    pub fn profile(&self) -> Profile {
        self.profile
    }
    /// Inspect the declaration before projection.
    pub fn root(&self) -> &Node<Action> {
        &self.root
    }
    /// Borrow the declaration for editing before projection.
    pub fn root_mut(&mut self) -> &mut Node<Action> {
        &mut self.root
    }
    /// Translate every action while preserving presentation and exit settings.
    pub fn map_actions<B>(self, map: impl FnMut(Action) -> B) -> NativeDialogSpec<B> {
        NativeDialogSpec {
            root: self.root.map_actions(map),
            profile: self.profile,
            mode: self.mode,
        }
    }
    fn project(self, engine: &Engine<'_>) -> Result<DialogScene<Action>, EngineError> {
        project(engine, self.profile, self.mode, self.root)
    }
}

fn project<A>(
    engine: &Engine<'_>,
    profile: Profile,
    mode: forma_model::NativeDialogMode,
    root: impl Into<forma_model::Resolved<A>>,
) -> Result<DialogScene<A>, EngineError> {
    if !(1..=NATIVE_DIALOG_MAX_WIDTH).contains(&profile.width)
        || !(1..=NATIVE_DIALOG_MAX_HEIGHT).contains(&profile.height)
    {
        return Err(EngineError::Layout(format!(
            "dialog width must be 1..={NATIVE_DIALOG_MAX_WIDTH}, height 1..={NATIVE_DIALOG_MAX_HEIGHT}"
        )));
    }
    let exit = match mode {
        forma_model::NativeDialogMode::Snapshot => None,
        forma_model::NativeDialogMode::Live { exit } => Some(exit),
    };
    let mut root = root.into();
    let locals = root.tree().locals.clone();
    if exit.is_none() {
        root.tree().check_images(engine.pixels)?;
        root.tree_mut().freeze_images();
    }
    let (projection, actions) = flat::project(
        engine,
        profile,
        root,
        forma_font_compiler::FlatMetrics::Dialog,
        if exit.is_some() {
            forma_model::Capabilities::LIVE_NATIVE_DIALOG
        } else {
            forma_model::Capabilities::NATIVE_DIALOG
        },
    )?;
    let moving = projection
        .sources
        .iter()
        .filter(|source| source.layer.is_some() && source.action.is_some())
        .filter_map(|source| source.id)
        .collect();
    Ok(DialogScene {
        locals,
        projection,
        actions,
        moving,
        exit,
    })
}
impl<Action> From<Node<Action>> for NativeDialogSpec<Action> {
    fn from(root: Node<Action>) -> Self {
        Self::new(forma_model::NativeDialogMode::Snapshot, root)
    }
}
struct DialogScene<Action> {
    locals: Option<Arc<forma_model::LocalDeclaration>>,
    projection: Projection,
    actions: Bindings<Action>,
    moving: Vec<TargetId>,
    exit: Option<forma_model::NodeId>,
}

/// A prepared native dialog with a drawing stream and clickable tiles.
#[derive(Debug, Clone)]
pub struct NativeDialogFrame<Action> {
    #[doc(hidden)]
    pub locals: Option<Arc<forma_model::LocalDeclaration>>,
    exit: Option<TargetId>,
    plan: Option<flat::DialogPlan>,
    profile: Profile,
    stream: Arc<GlyphStream>,
    /// Control labels and states associated with this dialog.
    pub semantics: Arc<[forma_projection::Semantics]>,
    hotspots: Arc<[Hotspot]>,
    moving: Arc<[TargetId]>,
    targets: Arc<[Hit]>,
    boxes: Arc<[forma_projection::BoxInfo]>,
    bindings: Arc<Bindings<Action>>,
}

impl<Action> NativeDialogFrame<Action> {
    /// Compile a dialog and collect its drawing and interaction glyphs.
    ///
    /// # Errors
    ///
    /// Reports invalid dimensions, invalid exit controls, layout or resource budget failures.
    pub fn compile(
        engine: &Engine<'_>,
        atlas: &mut Atlas,
        spec: impl Into<NativeDialogSpec<Action>>,
    ) -> Result<Self, EngineError> {
        if atlas.is_sealed() {
            return Self::render(engine, atlas.index(), spec);
        }
        let mut scene = spec.into().project(
            &engine
                .with_resources(atlas.index().layers(), atlas.index().native_fonts())
                .with_pixels(atlas.index()),
        )?;
        atlas.transaction(|atlas| {
            crate::discover_vectors(atlas, &scene.projection, Some(FlatMetrics::Dialog))?;
            let plan = flat::compile(atlas, &mut scene.projection, scene.exit.take())?;
            let hotspots = Self::make_hits(
                &scene.projection.targets,
                scene.projection.layout.profile,
                &scene.moving,
                |glyph| atlas.intern(glyph),
            )?;
            Self::finish(atlas.index(), scene, plan, hotspots)
        })
    }
    /// Render a dialog using a previously compiled index.
    ///
    /// # Errors
    ///
    /// Reports invalid declarations, unavailable glyphs and exceeded rendering limits.
    pub fn render(
        engine: &Engine<'_>,
        index: &GlyphIndex,
        spec: impl Into<NativeDialogSpec<Action>>,
    ) -> Result<Self, EngineError> {
        Self::render_scene(
            index,
            spec.into().project(
                &engine
                    .with_resources(index.layers(), index.native_fonts())
                    .with_pixels(index),
            )?,
        )
    }
    /// Render a previously resolved tree without renumbering its actions.
    ///
    /// # Errors
    ///
    /// Reports invalid dialog dimensions, unreachable actions, missing resources or
    /// exceeded drawing limits.
    pub fn render_resolved(
        engine: &Engine<'_>,
        index: &GlyphIndex,
        profile: Profile,
        mode: forma_model::NativeDialogMode,
        view: forma_model::Resolved<Action>,
    ) -> Result<Self, EngineError> {
        Self::render_scene(
            index,
            project(
                &engine
                    .with_resources(index.layers(), index.native_fonts())
                    .with_pixels(index),
                profile,
                mode,
                view,
            )?,
        )
    }
    fn render_scene(
        index: &GlyphIndex,
        mut scene: DialogScene<Action>,
    ) -> Result<Self, EngineError> {
        let plan = flat::render(index, &mut scene.projection, scene.exit.take())?;
        let hotspots = Self::make_hits(
            &scene.projection.targets,
            scene.projection.layout.profile,
            &scene.moving,
            |glyph| index.measure(&glyph).map(|pair| pair.0),
        )?;
        Self::finish(index, scene, plan, hotspots)
    }
    fn make_hits(
        targets: &[Hit],
        profile: Profile,
        moving: &[TargetId],
        mut resolve: impl FnMut(Glyph) -> Result<char, EngineError>,
    ) -> Result<Arc<[Hotspot]>, EngineError> {
        let mut hotspots = Vec::with_capacity(targets.len());
        for target in targets {
            let Some(action) = target.primary_action else {
                continue;
            };
            let retained = moving.contains(&target.id);
            let mut emit = |bounds: Rect, relative: bool| {
                profile.check_budget("dialog hotspots", hotspots.len() + 1, 256)?;
                let row = if relative {
                    bounds.top as u16 / LINE_HEIGHT
                } else {
                    0
                };
                let glyph = resolve(Glyph {
                    ink: Ink::Hit,
                    width: bounds.width as u16,
                    height: bounds.height as u16,
                    placement: forma_assets::GlyphPlacement::Flat(
                        bounds.top as u16 - row * LINE_HEIGHT + LINE_HEIGHT,
                    ),
                })?;
                hotspots.push(Hotspot {
                    row,
                    bounds,
                    target: target.id,
                    action,
                    glyph,
                });
                Ok(())
            };
            if retained {
                for &area in &target.regions {
                    tile_rect(area, |tile| emit(tile, true))?;
                }
            } else {
                visible(target, |area| match emit(area, false) {
                    Err(EngineError::MissingGlyph(_)) => tile_rect(area, |tile| emit(tile, true)),
                    result => result,
                })?;
            }
        }
        hotspots.sort_by_key(|hit| hit.row);
        Ok(hotspots.into())
    }
    fn finish(
        index: &GlyphIndex,
        scene: DialogScene<Action>,
        plan: flat::DialogPlan,
        hotspots: Arc<[Hotspot]>,
    ) -> Result<Self, EngineError> {
        let profile = scene.projection.layout.profile;
        let targets = scene.projection.targets;
        let stream = plan.stream(index, profile, &targets, None)?;
        let exit = plan
            .exit
            .as_ref()
            .and_then(|exit| targets.iter().find(|hit| hit.area.key == exit.key.as_str()))
            .filter(|hit| hit.primary_action.is_some())
            .map(|hit| hit.id);
        let retained = exit.is_some() && plan.scene.is_some();
        Ok(Self {
            locals: scene.locals,
            profile,
            stream,
            hotspots,
            exit,
            plan: retained.then_some(plan),
            targets: if retained {
                targets.into()
            } else {
                Arc::default()
            },
            moving: scene.moving.into(),
            semantics: scene.projection.semantics.into(),
            boxes: scene.projection.layout.boxes.into(),
            bindings: Arc::new(scene.actions),
        })
    }
    /// Whether the retained drawing supports all requested edits.
    pub fn accepts(&self, patch: &FramePatch) -> bool {
        self.plan
            .as_ref()
            .and_then(|p| p.scene.as_ref())
            .is_some_and(|plan| plan.accepts(patch))
    }
    /// Apply supported edits and return a replacement dialog frame.
    ///
    /// # Errors
    ///
    /// Reports unsupported layers, geometry changes or missing drawing resources.
    pub fn patched(&self, index: &GlyphIndex, patch: FramePatch) -> Result<Self, EngineError>
    where
        Action: Clone,
    {
        let mut next = self.clone();
        let plan = next
            .plan
            .as_mut()
            .ok_or(EngineError::Unavailable("static dialog cannot be patched"))?;
        let scene = plan
            .scene
            .as_mut()
            .ok_or(EngineError::Unavailable("dialog has no retained layers"))?;
        let changes = scene.apply(index, patch, &mut next.semantics)?;
        if changes.hits {
            next.targets = scene.targets(&mut next.semantics)?.targets.into();
            next.hotspots = Self::make_hits(&next.targets, self.profile, &self.moving, |glyph| {
                index.measure(&glyph).map(|pair| pair.0)
            })?;
        }
        if changes.stream || changes.hits {
            next.stream = plan.stream(index, self.profile, &next.targets, Some(&self.stream))?;
        }
        Ok(next)
    }
    /// Keep one action per visible control when a static dialog releases its frame.
    pub fn into_actions(self) -> HashMap<TargetId, Action>
    where
        Action: Clone,
    {
        let mut actions = HashMap::new();
        for hit in self.hotspots.iter() {
            if let Some(action) = self.bindings.get(hit.action) {
                actions.entry(hit.target).or_insert_with(|| action.clone());
            }
        }
        actions
    }

    /// The control that closes a live native dialog.
    pub fn exit(&self) -> Option<TargetId> {
        self.exit
    }

    /// Compare exit target, clickable tiles and bindings independently of the drawing.
    pub fn same_interaction(&self, next: &Self) -> bool
    where
        Action: PartialEq,
    {
        self.exit == next.exit && self.hotspots == next.hotspots && self.bindings == next.bindings
    }

    /// Borrow the drawing stream used by this dialog.
    pub fn stream(&self) -> &GlyphStream {
        &self.stream
    }

    /// Share the current drawing without retaining bindings or layout data.
    pub fn shared_stream(&self) -> Arc<GlyphStream> {
        Arc::clone(&self.stream)
    }

    /// Return the limits used to validate this dialog.
    pub fn budget(&self) -> RenderBudget {
        self.profile.budget
    }

    /// Inspect the current layout boxes, accounting for retained edits.
    pub fn layout_boxes(&self) -> std::borrow::Cow<'_, [forma_projection::BoxInfo]> {
        match self.plan.as_ref().and_then(|plan| plan.scene.as_ref()) {
            Some(plan) => plan.layout_boxes(&self.boxes),
            None => std::borrow::Cow::Borrowed(&self.boxes),
        }
    }

    /// Logical drawing width excluding surrounding dialog padding.
    pub fn width(&self) -> u16 {
        self.stream.advance as u16
    }

    /// Logical drawing height in pixels.
    pub fn height(&self) -> u16 {
        self.profile.height
    }

    /// Borrow the clickable tiles, possibly several for one target.
    pub fn hotspots(&self) -> &[Hotspot] {
        &self.hotspots
    }

    /// Resolve a visible target index to its primary action.
    pub fn action(&self, index: usize) -> Option<&Action> {
        let hit = self.hotspots.iter().find(|hit| hit.target.0 == index)?;
        self.bindings.get(hit.action)
    }

    /// Look up the action at a logical dialog pixel.
    pub fn at(&self, horizontal: i32, vertical: i32) -> Option<&Action> {
        let hit = self
            .hotspots
            .iter()
            .find(|hit| hit.bounds.contains(horizontal.into(), vertical.into()))?;
        self.bindings.get(hit.action)
    }
}

fn visible(
    target: &Hit,
    mut emit: impl FnMut(Rect) -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let emit = |bounds: Rect| {
        for top in (bounds.top..bounds.bottom()).step_by(256) {
            for left in (bounds.left..bounds.right()).step_by(256) {
                emit(Rect::new(
                    left,
                    top,
                    (bounds.right() - left).min(256),
                    (bounds.bottom() - top).min(256),
                ))?;
            }
        }
        Ok(())
    };
    target.regions.iter().copied().try_for_each(emit)
}
