//! Host-independent resource discovery. Compilation and replay consume the same samples.
use forma_assets::GlyphIndex;
use forma_model::EngineError;
use forma_render::{CanvasFrame, NativeDialogFrame, WorldPanelFrame};

#[cfg(feature = "build")]
pub mod pack;

/// Coverage of declared lazy documents during resource discovery and replay.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Coverage {
    /// Initial, first, middle, last and explicitly registered windows.
    #[default]
    Quick,
    /// Traverse the document one viewport at a time, including nested lists.
    Full,
}

/// A resolved surface with its original action type.
pub enum Sample<A> {
    /// Screen or HUD.
    Canvas(forma_model::Resolved<A>),
    /// World canvas with its effective profile.
    WorldPanel(forma_model::Profile, forma_model::Resolved<A>),
    /// Native dialog.
    NativeDialog(Box<forma_render::NativeDialogSpec<A>>),
    /// Native form.
    NativeForm(forma_model::NativeForm),
}

struct Window {
    key: forma_model::NodeId,
    offset: u64,
    maximum: u64,
    height: u64,
}
fn windows(node: &forma_model::Node, out: &mut Vec<Window>) {
    if let Some(extent) = node.scroll.as_ref().and_then(|s| s.extent)
        && let forma_model::Size::Px(height) = node.style.height
        && height > 0
    {
        out.push(Window {
            key: forma_model::NodeId::from_path(node.key.as_str()),
            offset: extent.offset[1],
            maximum: extent.maximum[1],
            height: height.into(),
        });
    }
    for child in &node.children {
        windows(child, out);
    }
    for (_, child) in &node.variants {
        windows(child, out);
    }
}
fn find<'a>(
    tree: &'a forma_model::Node,
    key: &forma_model::NodeId,
) -> Option<&'a forma_model::Node> {
    if tree.key == key.as_str() {
        return Some(tree);
    }
    tree.children
        .iter()
        .chain(tree.variants.iter().map(|(_, n)| n))
        .find_map(|child| find(child, key))
}

/// A clonable host snapshot. Scrolling a child sample must leave its parent intact.
pub trait Scenario: Clone {
    /// Actions carried by this sample.
    type Action;
    /// Resolve the current snapshot.
    /// # Errors
    /// Rejects invalid declarations or unavailable observer state.
    fn resolve(&self) -> Result<Sample<Self::Action>, EngineError>;
    /// Resolve every independently measured panel in this scenario.
    /// # Errors
    /// Propagates invalid declarations.
    fn resolve_all(&self) -> Result<Vec<Sample<Self::Action>>, EngineError> {
        self.resolve().map(|sample| vec![sample])
    }
    /// Resolve a declared draft without activating any input bindings.
    /// # Errors
    /// Propagates errors from the expanded declaration.
    fn local(
        &self,
        _change: forma_model::LocalChange,
    ) -> Result<Vec<Sample<Self::Action>>, EngineError> {
        Ok(Vec::new())
    }
    /// Set a vertical viewport offset for the next resolution.
    fn scroll(&mut self, key: forma_model::NodeId, offset: u64);
}

/// Visit initial and nested document windows. Remove observed viewport keys
/// from the caller's list across all locales and appearance variants.
/// # Errors
/// Propagates resolution, missing viewport and visitor failures.
pub fn discover<S: Scenario>(
    state: &S,
    coverage: Coverage,
    missing: &mut Vec<&forma_model::NodeId>,
    visit: &mut impl FnMut(Sample<S::Action>) -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    walk(state, coverage, None, missing, visit)
}

fn walk<S: Scenario>(
    state: &S,
    coverage: Coverage,
    within: Option<&forma_model::NodeId>,
    missing: &mut Vec<&forma_model::NodeId>,
    visit: &mut impl FnMut(Sample<S::Action>) -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let mut matched = within.is_none();
    for sample in state.resolve_all()? {
        let mut documents = Vec::new();
        let locals = match &sample {
            Sample::Canvas(view) | Sample::WorldPanel(_, view) => {
                if let Some(key) = within {
                    let Some(list) = find(view.tree(), key) else {
                        continue;
                    };
                    matched = true;
                    for child in &list.children {
                        windows(child, &mut documents);
                    }
                } else {
                    missing.retain(|key| {
                        !find(view.tree(), key).is_some_and(|n| {
                            matches!(n.style.overflow, forma_model::Overflow::Scroll(_))
                        })
                    });
                    windows(view.tree(), &mut documents);
                }
                view.tree().locals.clone()
            }
            Sample::NativeDialog(dialog) => dialog.root().locals.clone(),
            Sample::NativeForm(_) => None,
        };
        // Resolve each declared alternative once. Following declarations in an
        // alternative recursively would multiply independent controls' states.
        visit(sample)?;
        for change in locals.iter().flat_map(|d| &d.samples) {
            for open in state.local(change.clone())? {
                visit(open)?;
            }
        }
        for doc in documents {
            let mut next = state.clone();
            let mut window = |offset| {
                if offset == doc.offset {
                    return Ok(());
                }
                next.scroll(doc.key.clone(), offset);
                walk(&next, coverage, Some(&doc.key), missing, visit)
            };
            match coverage {
                Coverage::Quick => {
                    window(0)?;
                    if doc.maximum > 1 {
                        window(doc.maximum / 2)?;
                    }
                    if doc.maximum > 0 {
                        window(doc.maximum)?;
                    }
                }
                Coverage::Full => {
                    let mut offset = 0;
                    loop {
                        window(offset)?;
                        if offset == doc.maximum {
                            break;
                        }
                        offset = offset.saturating_add(doc.height).min(doc.maximum);
                    }
                }
            }
        }
    }
    if !matched {
        return Err(EngineError::Layout("missing sampled viewport".into()));
    }
    Ok(())
}

impl<A> Sample<A> {
    /// Register this resolved window with the build catalog.
    #[cfg(feature = "build")]
    /// # Errors
    /// Reports invalid forms or failures while collecting view resources.
    pub fn compile(self, views: &mut forma_render::catalog::Views<'_>) -> Result<(), EngineError> {
        match self {
            Sample::Canvas(view) => views.screen(view),
            Sample::WorldPanel(profile, view) => views.world_panel(profile, view),
            Sample::NativeDialog(spec) => views.native_dialog(*spec),
            Sample::NativeForm(form) => form.validate(),
        }
    }
}

/// Replay statistics for a sequence of resolved windows.
pub struct Replay {
    largest: usize,
    step: u8,
}
impl Default for Replay {
    fn default() -> Self {
        Self {
            largest: 0,
            step: 1,
        }
    }
}
impl Replay {
    /// Render a window using only the supplied index and accumulate its budget.
    /// # Errors
    /// Reports missing resources, invalid forms or exceeded rendering budgets.
    pub fn render<A>(
        &mut self,
        engine: &forma_layout::Engine<'_>,
        index: &GlyphIndex,
        sample: Sample<A>,
    ) -> Result<(), EngineError> {
        let mut measure = |stream: &forma_render::GlyphStream| {
            self.step = self.step.max(stream.downsample.unwrap_or(1));
            stream.bytes
        };
        let bytes = match sample {
            Sample::Canvas(view) => measure(CanvasFrame::render(engine, index, view)?.stream()),
            Sample::NativeDialog(spec) => {
                measure(NativeDialogFrame::render(engine, index, *spec)?.stream())
            }
            Sample::WorldPanel(profile, view) => {
                WorldPanelFrame::render(engine, index, profile, view)?
                    .planes()
                    .iter()
                    .map(|plane| measure(&plane.stream))
                    .sum()
            }
            Sample::NativeForm(form) => {
                form.validate()?;
                0
            }
        };

        self.largest = self.largest.max(bytes);
        Ok(())
    }
    /// Largest stream size and coarsest sampling step.
    pub fn budget(&self) -> (usize, u8) {
        (self.largest, self.step)
    }
}
