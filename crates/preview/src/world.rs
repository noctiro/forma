//! Public spatial draw data. Bindings and retained state stay in the owning session.
use crate::WorkbenchAction;
use forma_runtime::world::{Ray, SpatialId};

use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct ObjectSlots {
    pub objects: std::collections::HashMap<SpatialId, usize>,
    pub panels: std::collections::HashMap<SpatialId, usize>,
    pub names: Arc<[String]>,
    pub rects: Vec<[i32; 4]>,
}

/// One spatial frame and its packed panel texture dimensions.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorldScene {
    /// Logical width and height of the panel atlas.
    pub size: [i32; 2],
    /// Visible objects in stable hierarchy order.
    pub objects: Vec<WorldObject>,
    /// Projected pickup position and whether a primary click can place it.
    #[serde(default)]
    pub drop_preview: Option<([f64; 3], bool)>,
}
impl WorldScene {
    /// Project the current observer's geometry and assign independent panel rectangles.
    /// # Errors
    /// Reports invalid resolutions or unrepresentable raster dimensions.
    pub fn project<M>(
        instance: &forma_runtime::world::WorldInstance<M>,
    ) -> Result<Self, forma_model::EngineError> {
        Self::indexed(instance, |_, _| {})
    }
    pub(crate) fn indexed<M>(
        instance: &forma_runtime::world::WorldInstance<M>,
        mut record: impl FnMut(SpatialId, usize),
    ) -> Result<Self, forma_model::EngineError> {
        use forma_model::EngineError;
        use forma_runtime::world::Visual;
        let mut scene = WorldScene {
            drop_preview: None,
            size: [1, 0],
            objects: Vec::new(),
        };
        let (mut x, mut y, mut row) = (0i32, 0i32, 0i32);
        for (id, pose, node, captured) in instance.display_nodes() {
            let scale = pose.scale();
            let mut object = WorldObject {
                name: String::new(),
                position: pose.position(),
                rotation: pose.quaternion(),
                size: node.size().map(|s| s * scale),
                panel: None,
                facing: forma_runtime::world::Facing::Fixed,
                captured,
            };
            match &node.visual {
                Some(Visual::Item(item)) => {
                    object.name = item.model.as_ref().unwrap_or(&item.id).clone()
                }
                Some(Visual::Block(block)) => object.name = block.id.clone(),
                Some(Visual::Panel(_, billboard)) => {
                    let (width, [w, h]) = node
                        .panel_size()
                        .ok_or(EngineError::InvalidState("missing canvas size"))?;
                    let dim = |v| {
                        u16::try_from(v).map_err(|_| EngineError::Field("panel dimensions".into()))
                    };
                    let (w, h) = (i32::from(dim(w)?), i32::from(dim(h)?));
                    if x > 0 && x + w > 2048 {
                        x = 0;
                        y = y
                            .checked_add(row)
                            .ok_or(EngineError::Unavailable("world raster height"))?;
                        row = 0;
                    }
                    object.panel = Some([x, y, w, h]);
                    x += w;
                    row = row.max(h);
                    scene.size[0] = scene.size[0].max(x);
                    scene.size[1] = y
                        .checked_add(row)
                        .ok_or(EngineError::Unavailable("world raster height"))?;
                    object.facing = *billboard;
                    object.name = node.key().unwrap_or("panel").into();
                    object.size = [
                        width * scale,
                        width * scale * f64::from(h) / f64::from(w),
                        0.,
                    ];
                    object.name = node
                        .panel_namespace()
                        .ok_or(EngineError::InvalidState("missing panel identity"))?
                        .as_str()
                        .to_owned();
                }
                None => continue,
            }
            record(id, scene.objects.len());
            scene.objects.push(object);
        }
        scene.size[1] = scene.size[1].max(1);
        Ok(scene)
    }

    /// Rectangles in panel traversal order.
    pub fn panels(&self) -> impl Iterator<Item = [i32; 4]> + '_ {
        self.objects.iter().filter_map(|o| o.panel)
    }
}
/// One native model or textured panel.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorldObject {
    /// Resource name or panel key.
    pub name: String,
    /// World origin, or offset from the aim point while captured.
    pub position: [f64; 3],
    /// Orientation as an xyzw quaternion.
    pub rotation: [f64; 4],
    /// Physical dimensions after hierarchical scaling.
    pub size: [f64; 3],
    /// Panel source rectangle in logical pixels.
    pub panel: Option<[i32; 4]>,
    /// The local observer is positioning this source.
    #[serde(default)]
    pub captured: bool,
    /// Face the camera.
    pub facing: forma_runtime::world::Facing,
}
/// Result of resolving an authorized camera ray.
pub enum WorldTarget<A> {
    /// Primary and secondary handlers.
    Action(Option<A>, Option<A>),
    /// The current observer owns a pickup. Secondary input always releases it.
    Captured {
        /// Try placing at the authorized destination.
        place: Option<A>,
        /// Release without changing the application model.
        cancel: A,
    },
    /// Logical pixel and optional primary and secondary actions for uncovered panel space.
    Panel(usize, [i32; 2], Option<A>, Option<A>),
}
impl Retained {
    // A ticket fixes object membership, names and atlas coordinates. Never
    // mutate a frame that is still held by another snapshot or transaction.
    pub fn refresh<M>(
        &mut self,
        instance: &forma_runtime::world::WorldInstance<M>,
        preview: Option<([f64; 3], bool)>,
    ) -> Option<(Arc<WorldScene>, Arc<ObjectSlots>)> {
        let released = self
            .held
            .filter(|&id| Some(id) != instance.captured())
            .and_then(|id| instance.subtree_ids(id))
            .unwrap_or_default();
        let dirty = instance.changes_since(self.sample)?;
        if !dirty.is_empty()
            || self.scene.drop_preview != preview
            || self.held != instance.captured()
        {
            let scene = Arc::get_mut(&mut self.scene)?;
            for id in dirty.iter().chain(released).chain(instance.held_nodes()) {
                let Some(&slot) = self.slots.objects.get(id) else {
                    continue;
                };
                let (_, pose, node, captured) = instance.display_node(*id)?;
                let object = &mut scene.objects[slot];
                object.captured = captured;
                object.position = pose.position();
                object.rotation = pose.quaternion();
                object.size = if let Some([_, _, w, h]) = object.panel {
                    let width = node.panel_size()?.0 * pose.scale();
                    [width, width * f64::from(h) / f64::from(w), 0.]
                } else {
                    node.size().map(|s| s * pose.scale())
                };
            }
            scene.drop_preview = preview;
        }
        self.held = instance.captured();
        self.sample = instance.sample_revision();
        Some((Arc::clone(&self.scene), Arc::clone(&self.slots)))
    }
}
pub(crate) type PanelTracks =
    Arc<std::collections::HashMap<String, Arc<forma_render::motion::Tracks>>>;
pub(crate) struct Retained {
    pub previous_tracks: PanelTracks,
    pub tracks: std::sync::OnceLock<PanelTracks>,
    pub reusable: std::sync::OnceLock<Vec<bool>>,
    pub previous_pages:
        std::collections::HashMap<usize, forma_render::WorldPanelFrame<WorkbenchAction>>,
    pub scene: Arc<WorldScene>,
    pub slots: Arc<ObjectSlots>,
    pub sample: u64,
    pub held: Option<SpatialId>,
    pub ticket: forma_runtime::world::WorldInput,
    // Unmodified drawing for this publication. Feedback and scrolling always
    // operate on a private copy and cannot contaminate the shared baseline.
    pub drawing: Arc<std::sync::OnceLock<Vec<forma_render::WorldPanelFrame<WorkbenchAction>>>>,
    pub pointer: Arc<std::sync::Mutex<Option<Ray>>>,
    pub selected: std::sync::atomic::AtomicUsize,
    pub active: bool,
    pub cancel_capture: Arc<dyn Fn() + Send + Sync>,
    pub mount: Arc<dyn std::any::Any + Send + Sync>,
    pub inspect: Arc<dyn Fn(Ray) -> Option<String> + Send + Sync>,
    pub pick: Arc<dyn Fn(Ray) -> Option<WorldTarget<WorkbenchAction>> + Send + Sync>,
}

/// Compute diagnostics only on an explicit probe. Ordinary animation frames
/// contain no textual node tree or copies of other observers' declarations.
pub fn inspect<M: 'static>(
    mount: &forma_runtime::world::WorldMount<M>,
    viewer: forma_runtime::Viewer,
    ticket: forma_runtime::world::WorldInput,
    ray: Ray,
) -> Option<String> {
    use forma_runtime::world::{Transform3, Visual};
    use std::fmt::Write;

    fn pose(t: Transform3) -> String {
        format!(
            "{:.3?}  {:.1?}°  ×{:.3}",
            t.position(),
            t.angles(),
            t.scale()
        )
    }

    let (current, instance) = mount.presentation(viewer)?;
    if current != ticket {
        return None;
    }
    let nodes = instance.nodes().collect::<Vec<_>>();
    let mut text = format!(
        "Nodes {} · Observers {} · Timelines {}\n",
        nodes.len(),
        mount.presentation_count(),
        mount.spatial_count()
    );
    let index = |key| nodes.iter().position(|(id, _, _)| *id == key);
    if let Some((id, hit, _)) = instance.inspect(viewer, ticket, ray) {
        writeln!(
            text,
            "Hit #{} at {:.3?} (distance {:.3})",
            index(id)?,
            hit.world_position,
            hit.distance
        )
        .ok()?;
        if let Some(pixel) = hit.pixel {
            writeln!(text, "Panel pixel {:.1?}", pixel).ok()?;
        }
    } else {
        text.push_str("No geometric hit\n");
    }
    if let Some((id, _, _)) = instance.pick(viewer, ticket, ray) {
        writeln!(text, "Input candidate #{}", index(id)?).ok()?;
    }
    for (i, (_, world, node)) in nodes.iter().enumerate() {
        let label = match &node.visual {
            Some(Visual::Item(spec)) => spec.id.as_str(),
            Some(Visual::Block(spec)) => spec.id.as_str(),
            Some(Visual::Panel(..)) => "panel",
            None => "group",
        };
        write!(text, "\n#{i} {label} {}", node.key().unwrap_or_default()).ok()?;
        if let Some(parent) = instance.parent_index(i) {
            let local = nodes[parent]
                .1
                .inverse()
                .and_then(|t| t.compose(*world))
                .ok()?;
            write!(text, " ← #{parent}\nLocal {}", pose(local)).ok()?;
        }
        writeln!(text, "\nWorld {}", pose(*world)).ok()?;
        if let Some(shape) = node.shape() {
            writeln!(text, "Local bounds {shape:.3?}").ok()?;
        }
    }
    Some(text)
}
