//! Borrowed spatial declarations and batch resolution for authorized viewers.
mod bounds;
pub use bounds::WorldBounds;
mod picking;
mod resources;
pub use picking::WorldPicker;
pub use resources::{BlockSpec, ItemDisplay, ItemSpec};
mod interaction;
mod memo;
mod mount;
pub use memo::memo;
mod scopes;
use crate::Viewer;
use forma_model::{Binding, Capabilities, EngineError, HitBehavior, Motion, Resolved, Theme, View};
use forma_spatial::Placement;
pub use forma_spatial::{
    Animation3, Hit, LocalHit, Ray, Shape, SpatialId, SpatialInstance, SpatialLayout, Transform3,
    arc, follow_path, grid, linear, parallel, radial, rotate_by, scale_by, sequence, stack,
    stagger, translate_by,
};
pub use interaction::{Activation, preview_position};
pub use mount::{Observer, WorldMount};
pub use scopes::{AnimationEvent, WorldNodeId};
use std::{collections::HashMap, sync::Arc, time::Duration};

/// How a world panel is oriented relative to viewers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Facing {
    /// Use the configured rotation. Interactive panels require this mode.
    #[default]
    Fixed,
    /// Rotate around the vertical axis to face the viewer.
    Vertical,
    /// Turn toward the viewer's camera on both axes.
    Camera,
}

impl Facing {
    /// Resolve the viewer-relative pose used for inspection and preview.
    /// # Errors
    /// Rejects a coincident or non-finite viewing direction.
    pub fn orient(
        self,
        pose: Transform3,
        mut eye: [f64; 3],
    ) -> Result<Transform3, forma_spatial::Invalid> {
        match self {
            Self::Fixed => return Ok(pose),
            Self::Vertical => eye[1] = pose.position()[1],
            Self::Camera => {}
        }
        pose.facing(eye)
    }
}
/// Physical and logical dimensions of an embedded canvas.
#[derive(Clone, Copy, Debug)]
pub struct PanelOptions {
    width: f64,
    resolution: [u32; 2],
    fit: Option<(forma_model::ScrollAxis, u16, u16)>,
    facing: Facing,
}
impl Default for PanelOptions {
    fn default() -> Self {
        Self::new()
    }
}
impl PanelOptions {
    /// A one-unit wide 320 by 180 canvas.
    pub const fn new() -> Self {
        Self {
            width: 1.,
            resolution: [320, 180],
            fit: None,
            facing: Facing::Fixed,
        }
    }
    /// Width in world units. The logical aspect ratio determines height.
    pub fn width(mut self, w: f64) -> Self {
        self.width = w;
        self
    }
    /// Logical drawing resolution.
    pub fn resolution(mut self, size: [u32; 2]) -> Self {
        self.resolution = size;
        self
    }
    /// Fit height to wrapped content, clamped in logical pixels.
    #[must_use]
    pub fn fit_height(mut self, min: u16, max: u16) -> Self {
        self.fit = Some((forma_model::ScrollAxis::Vertical, min, max));
        self
    }
    /// Fit the intrinsic width, preserving physical units per logical pixel.
    #[must_use]
    pub fn fit_width(mut self, min: u16, max: u16) -> Self {
        self.fit = Some((forma_model::ScrollAxis::Horizontal, min, max));
        self
    }
    /// Face the viewer and disable panel interaction.
    pub fn facing(mut self, facing: Facing) -> Self {
        self.facing = facing;
        self
    }
}
/// Owned display inputs independent of any particular host.
pub enum Visual<M> {
    /// Item resource name.
    Item(ItemSpec),
    /// Block state descriptor.
    Block(BlockSpec),
    /// Resolved UI and camera-facing flag.
    Panel(Box<Resolved<Binding<M>>>, Facing),
}
trait GroupKey: std::any::Any + Send + Sync {
    fn equals(&self, other: &dyn GroupKey) -> bool;
}
impl<K: Eq + Send + Sync + 'static> GroupKey for K {
    fn equals(&self, other: &dyn GroupKey) -> bool {
        (other as &dyn std::any::Any).downcast_ref::<K>() == Some(self)
    }
}
#[derive(Clone)]
pub(crate) struct ScopeKey(Arc<dyn GroupKey>);

// Return a replacement only when the key changed. Compare the concrete
// value on the stack before putting a new key behind a shared pointer.
pub(crate) type Dependency<S> =
    Arc<dyn Fn(&S, Option<&ScopeKey>) -> Option<ScopeKey> + Send + Sync>;
/// Declaration identity and optional explicit model dependencies.
pub struct WorldSpec<S> {
    pub(crate) spec: crate::SurfaceSpec,
    pub(crate) dependency: Option<Dependency<S>>,
}
impl<S, T: Into<crate::SurfaceSpec>> From<T> for WorldSpec<S> {
    fn from(id: T) -> Self {
        Self {
            spec: id.into(),
            dependency: None,
        }
    }
}

/// Retain a world across unrelated model writes. The key must cover every model
/// value used by the declaration, including action bindings. Observer appearance,
/// viewport and authorization are checked independently.
pub fn memoized<S, K: Eq + Send + Sync + 'static>(
    id: impl Into<crate::SurfaceSpec>,
    key: impl Fn(&S) -> K + Send + Sync + 'static,
) -> WorldSpec<S> {
    WorldSpec {
        spec: id.into(),
        dependency: Some(Arc::new(move |model, previous| {
            let next = key(model);
            let same = previous.is_some_and(|old| old.0.equals(&next));
            (!same).then(|| ScopeKey(Arc::new(next)))
        })),
    }
}
impl PartialEq for ScopeKey {
    fn eq(&self, other: &Self) -> bool {
        self.0.equals(other.0.as_ref())
    }
}
impl Eq for ScopeKey {}
#[derive(Clone, Default, PartialEq, Eq, Hash)]
struct Site(Vec<Segment>);
#[derive(Clone, PartialEq, Eq, Hash)]
enum Segment {
    Identity(String),
    Key(String),
    Index(usize),
}
impl Site {
    fn child(&self, props: &Properties, index: usize) -> Self {
        if let Some(id) = &props.identity {
            return Self(vec![Segment::Identity(id.clone())]);
        }
        let mut site = self.clone();
        site.0.push(
            props
                .key
                .clone()
                .map_or(Segment::Index(index), Segment::Key),
        );
        site
    }
}
type Scope = Vec<(Site, ScopeKey)>;
type Branch<'a, M> =
    Box<dyn FnOnce(&[Viewer]) -> Vec<(Vec<Viewer>, ScopeKey, WorldView<'a, M>)> + 'a>;
enum Body<'a, M> {
    Empty,
    Item(ItemSpec),
    Block(BlockSpec),
    Panel(Box<View<'a, M>>, PanelOptions),
    Branch(Branch<'a, M>),
    Memo(ScopeKey, Box<dyn FnOnce() -> WorldView<'a, M> + 'a>),
}
/// Activation policy while this node or an ancestor is moving.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MotionHit {
    /// Block ordinary input until the movement stops.
    #[default]
    Block,
    /// Use the current sampled pose throughout the movement.
    Follow,
}

struct Properties {
    motion_hit: MotionHit,
    key: Option<String>,
    identity: Option<String>,
    position: [f64; 3],
    rotation: [f64; 3],
    scale: f64,
    pivot: [f64; 3],
    shared_element: Option<Arc<str>>,
    entrance: Option<Transform3>,
    presentation_motion: Option<Motion>,
    layout: SpatialLayout,
    layout_transition: Motion,
    transition: Motion,
    animation: Option<Animation3>,
    shape: Option<Shape>,
    geometry: Option<Arc<dyn Fn(Ray) -> Option<LocalHit> + Send + Sync>>,
    size: [f64; 3],
    behavior: HitBehavior,
    visible: bool,
    pickable: bool,
    payload: Option<ScopeKey>,
    drop_type: Option<std::any::TypeId>,
}
/// Authorized hit delivered to a spatial message factory.
#[derive(Clone, Copy, Debug)]
pub struct WorldEvent {
    /// Initiating connection.
    pub viewer: Viewer,
    /// Current hit target.
    pub target: SpatialId,
    /// Logical target when the declaration has an explicit identity.
    pub target_node: Option<WorldNodeId>,
    /// Logical captured source when explicitly identified.
    pub source_node: Option<WorldNodeId>,
    /// Captured source for a placement.
    pub source: Option<SpatialId>,
    /// Intersection at activation.
    pub hit: Hit,
}
type DropAction<M> = Arc<dyn Fn(WorldEvent, Option<&dyn std::any::Any>) -> Option<M> + Send + Sync>;
type Action<M> = Arc<dyn Fn(WorldEvent) -> M + Send + Sync>;
fn map_action<M: 'static, N: 'static>(
    action: Action<M>,
    f: Arc<dyn Fn(M) -> N + Send + Sync>,
) -> Action<N> {
    Arc::new(move |event| f(action(event)))
}
/// Child bounds before applying the parent layout.
#[derive(Debug, Clone, Copy)]
pub struct ChildMeasure<'a> {
    /// Stable sibling label, if supplied.
    pub key: Option<&'a str>,
    /// Measured dimensions in local units.
    pub size: [f64; 3],
    /// Transform applied after placement.
    pub local: Transform3,
}
type ChildLayout<'a> =
    Box<dyn Fn(&[ChildMeasure<'_>], &mut [Transform3]) -> Result<(), EngineError> + 'a>;
/// A one-shot component borrowing a model for one resolution batch.
#[must_use]
pub struct WorldView<'a, M> {
    body: Body<'a, M>,
    props: Properties,
    press: Option<Action<M>>,
    secondary: Option<Action<M>>,
    drop_action: Option<DropAction<M>>,
    children: Vec<Self>,
    custom_layout: Option<ChildLayout<'a>>,
}
fn node<M>(body: Body<'_, M>) -> WorldView<'_, M> {
    WorldView {
        body,
        custom_layout: None,
        props: Properties {
            motion_hit: MotionHit::default(),
            key: None,
            identity: None,
            position: [0.; 3],
            rotation: [0.; 3],
            scale: 1.,
            pivot: [0.; 3],
            shared_element: None,
            entrance: None,
            presentation_motion: None,
            layout: stack(),
            layout_transition: Motion::immediate(),
            transition: Motion::immediate(),
            animation: None,
            shape: None,
            geometry: None,
            size: [1.; 3],
            behavior: HitBehavior::Auto,
            visible: true,
            pickable: false,
            payload: None,
            drop_type: None,
        },
        press: None,
        secondary: None,
        drop_action: None,
        children: Vec::new(),
    }
}
/// Group children under a common transform.
pub fn group<'a, M>(children: impl IntoIterator<Item = WorldView<'a, M>>) -> WorldView<'a, M> {
    let mut result = node(Body::Empty);
    result.children.extend(children);
    result
}
/// Display an item.
pub fn item<'a, M>(id: impl Into<ItemSpec>) -> WorldView<'a, M> {
    node(Body::Item(id.into()))
}
/// Display a block.
pub fn block<'a, M>(id: impl Into<BlockSpec>) -> WorldView<'a, M> {
    node(Body::Block(id.into()))
}
/// Invisible picking geometry.
pub fn region<'a, M>(shape: Shape) -> WorldView<'a, M> {
    let mut v = node(Body::Empty);
    v.props.shape = Some(shape);
    v
}
/// Embed a two-dimensional view.
pub fn panel<M>(view: View<'_, M>) -> WorldView<'_, M> {
    panel_with(view, PanelOptions::new())
}
/// Embed a view with explicit dimensions.
pub fn panel_with<M>(view: View<'_, M>, options: PanelOptions) -> WorldView<'_, M> {
    node(Body::Panel(Box::new(view), options))
}
/// Build one branch per equal key, in first-observed order.
pub fn variant<'a, K: Eq + Clone + Send + Sync + 'static, M: 'a>(
    select: impl Fn(Viewer) -> K + 'a,
    build: impl Fn(K) -> WorldView<'a, M> + 'a,
) -> WorldView<'a, M> {
    node(Body::Branch(Box::new(move |viewers| {
        let mut groups: Vec<(K, Vec<Viewer>)> = Vec::new();
        for &v in viewers {
            let k = select(v);
            if let Some((_, members)) = groups.iter_mut().find(|(key, _)| key == &k) {
                members.push(v)
            } else {
                groups.push((k, vec![v]))
            }
        }
        groups
            .into_iter()
            .map(|(key, members)| (members, ScopeKey(Arc::new(key.clone())), build(key)))
            .collect()
    })))
}
#[derive(Clone, PartialEq, Eq)]
struct Personal(Viewer);
/// Build a private subtree for each login.
pub fn for_viewer<'a, M: 'a>(build: impl Fn(Viewer) -> WorldView<'a, M> + 'a) -> WorldView<'a, M> {
    node(Body::Branch(Box::new(move |viewers| {
        viewers
            .iter()
            .map(|&viewer| {
                (
                    vec![viewer],
                    ScopeKey(Arc::new(Personal(viewer))),
                    build(viewer),
                )
            })
            .collect()
    })))
}

impl<'a, M: 'static> WorldView<'a, M> {
    /// Compose a custom component.
    pub fn compose(build: impl FnOnce() -> Self) -> Self {
        build()
    }
    /// Append a child.
    pub fn child(mut self, v: Self) -> Self {
        self.children.push(v);
        self
    }
    /// Match siblings by name.
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.props.key = Some(key.into());
        self
    }
    /// Preserve identity across changes of parent.
    pub fn identity(mut self, key: impl Into<String>) -> Self {
        self.props.identity = Some(key.into());
        self
    }
    /// Link successive visible objects by pose, without carrying authority or bindings.
    pub fn shared_element(mut self, key: impl Into<Arc<str>>) -> Self {
        self.props.shared_element = Some(key.into());
        self
    }
    /// Relative public entrance for a new object without a visible predecessor.
    pub fn enter_from(mut self, offset: Transform3) -> Self {
        self.props.entrance = Some(offset);
        self
    }
    /// Local translation.
    pub fn position(mut self, p: [f64; 3]) -> Self {
        self.props.position = p;
        self
    }
    /// Minecraft yaw, pitch and roll in degrees.
    pub fn rotation(mut self, r: [f64; 3]) -> Self {
        self.props.rotation = r;
        self
    }
    /// Local rotation center.
    pub fn pivot(mut self, p: [f64; 3]) -> Self {
        self.props.pivot = p;
        self
    }
    /// Positive uniform scale.
    pub fn scale(mut self, s: f64) -> Self {
        self.props.scale = s;
        self
    }
    /// Child placement.
    pub fn layout(mut self, l: SpatialLayout) -> Self {
        self.custom_layout = None;
        self.props.layout = l;
        self
    }
    /// Fill one transform per visible child after measuring the content.
    /// This callback can borrow the model and runs only during resolution.
    pub fn custom_layout(
        mut self,
        place: impl Fn(&[ChildMeasure<'_>], &mut [Transform3]) -> Result<(), EngineError> + 'a,
    ) -> Self {
        self.custom_layout = Some(Box::new(place));
        self
    }
    /// Animate changes to direct children's layout frames independently of
    /// their own position, rotation, scale and relative animation.
    pub fn layout_transition(mut self, motion: Motion) -> Self {
        self.props.layout_transition = motion;
        self
    }

    /// Apply a relative clip after the node's own transform.
    pub fn animation(mut self, clip: Animation3) -> Self {
        self.props.animation = Some(clip);
        self
    }
    /// Animate changes to the local target.
    pub fn transition(mut self, m: Motion) -> Self {
        self.props.transition = m;
        self.props.presentation_motion = Some(m);
        self
    }
    /// Include this subtree in the presentation.
    pub fn visible(mut self, b: bool) -> Self {
        self.props.visible = b;
        self
    }
    /// Model dimensions in local units. Leaves descendant transforms unchanged.
    pub fn model_size(mut self, size: [f64; 3]) -> Self {
        self.props.size = size;
        self
    }
    /// Use a pure local-space intersection function inside a centered bounding box.
    pub fn custom_hit(
        mut self,
        size: [f64; 3],
        hit: impl Fn(Ray) -> Option<LocalHit> + Send + Sync + 'static,
    ) -> Self {
        self.props.shape = Some(Shape::Box(size));
        self.props.geometry = Some(Arc::new(hit));
        self
    }
    /// Override picking geometry.
    pub fn hit_shape(mut self, s: Shape) -> Self {
        self.props.geometry = None;
        self.props.shape = Some(s);
        self
    }
    /// Control occlusion.
    pub fn hit_behavior(mut self, b: HitBehavior) -> Self {
        self.props.behavior = b;
        self
    }
    /// Choose whether this target accepts input while moving.
    pub fn motion_hit(mut self, policy: MotionHit) -> Self {
        self.props.motion_hit = policy;
        self
    }
    /// Handle a secondary press when no object is held.
    pub fn on_secondary(
        mut self,
        action: impl Fn(WorldEvent) -> M + Send + Sync + 'static,
    ) -> Self {
        self.secondary = Some(Arc::new(action));
        self
    }
    /// Start a connection-local capture on the first press.
    pub fn pickable(mut self) -> Self {
        self.props.payload = None;
        self.props.pickable = true;
        self
    }
    /// Capture an application value. Changing the value retires an active pickup.
    pub fn pickable_with<T: Eq + Send + Sync + 'static>(mut self, value: T) -> Self {
        self.props.pickable = true;
        self.props.payload = Some(ScopeKey(Arc::new(value)));
        self
    }
    /// Accept only captured values of type T. The value belongs to the source.
    pub fn on_drop_typed<T: Send + Sync + 'static>(
        mut self,
        action: impl Fn(WorldEvent, &T) -> M + Send + Sync + 'static,
    ) -> Self {
        self.props.drop_type = Some(std::any::TypeId::of::<T>());
        self.drop_action = Some(Arc::new(move |event, value| {
            Some(action(event, value?.downcast_ref()?))
        }));
        self
    }
    /// Emit this message when a captured object is placed here.
    pub fn on_drop(self, message: M) -> Self
    where
        M: Clone + Send + Sync,
    {
        self.on_drop_with(move |_| message.clone())
    }
    /// Construct a message from an authorized source and destination.
    pub fn on_drop_with(
        mut self,
        action: impl Fn(WorldEvent) -> M + Send + Sync + 'static,
    ) -> Self {
        self.props.drop_type = None;
        self.drop_action = Some(Arc::new(move |event, _| Some(action(event))));
        self
    }
    /// Message dispatched for primary activation.
    pub fn on_press(self, message: M) -> Self
    where
        M: Clone + Send + Sync,
    {
        self.on_press_with(move |_| message.clone())
    }
    /// Construct a message lazily, including for non-cloneable message types.
    pub fn on_press_with(
        mut self,
        action: impl Fn(WorldEvent) -> M + Send + Sync + 'static,
    ) -> Self {
        self.press = Some(Arc::new(action));
        self
    }
    /// Adapt component messages, including deferred branches and panels.
    pub fn map<N: 'static>(self, f: impl Fn(M) -> N + Send + Sync + 'static) -> WorldView<'a, N> {
        self.map_with(Arc::new(f))
    }
    fn map_with<N: 'static>(self, f: Arc<dyn Fn(M) -> N + Send + Sync>) -> WorldView<'a, N> {
        let children = self
            .children
            .into_iter()
            .map(|v| v.map_with(Arc::clone(&f)))
            .collect();
        let drop_action = self.drop_action.map(|action| {
            let map = Arc::clone(&f);
            Arc::new(move |event, value: Option<&dyn std::any::Any>| {
                action(event, value).map(&*map)
            }) as DropAction<N>
        });
        let secondary = self
            .secondary
            .map(|action| map_action(action, Arc::clone(&f)));
        let press = self.press.map(|action| map_action(action, Arc::clone(&f)));
        let body = match self.body {
            Body::Empty => Body::Empty,
            Body::Memo(key, build) => Body::Memo(key, Box::new(move || build().map_with(f))),
            Body::Item(s) => Body::Item(s),
            Body::Block(s) => Body::Block(s),
            Body::Panel(v, o) => Body::Panel(Box::new(v.map(move |m| f(m))), o),
            Body::Branch(make) => Body::Branch(Box::new(move |vs| {
                make(vs)
                    .into_iter()
                    .map(|(members, key, v)| (members, key, v.map_with(Arc::clone(&f))))
                    .collect()
            })),
        };
        WorldView {
            body,
            props: self.props,
            custom_layout: self.custom_layout,
            children,
            press,
            secondary,
            drop_action,
        }
    }
}
/// Immutable resolved content shared by all members of a branch.
pub struct Node<M> {
    panel_identity: Option<Arc<PanelIdentity>>,
    panel_size: Option<(f64, [u32; 2])>,
    scope: Arc<Scope>,
    props: Properties,
    local: Transform3,
    /// Owned display inputs, absent for groups and regions.
    pub visual: Option<Visual<M>>,
    /// Primary binding for this snapshot.
    press: Option<Action<M>>,
    secondary: Option<Action<M>>,
    drop_action: Option<DropAction<M>>,
}
impl<M> Node<M> {
    /// Whether this node can be a visual origin for a later publication.
    pub fn has_shared_element(&self) -> bool {
        self.props.shared_element.is_some()
    }
    /// Physical dimensions in node coordinates, independent of descendants.
    pub fn size(&self) -> [f64; 3] {
        if let Some((w, [x, y])) = self.panel_size {
            return [w, w * f64::from(y) / f64::from(x), 0.];
        }
        if self.visual.is_some() {
            self.props.size
        } else {
            self.props.shape.map_or([0.; 3], Shape::size)
        }
    }
    /// Logical namespace shared by this panel's viewport, commands and bindings.
    pub fn panel_namespace(&self) -> Option<&forma_model::NodeId> {
        self.panel_identity.as_ref().map(|p| &p.id)
    }
    /// Physical panel width and logical resolution, independent of hit shape.
    pub fn panel_size(&self) -> Option<(f64, [u32; 2])> {
        self.panel_size
    }
    /// Whether a primary hit can start capture or issue a message.
    pub fn accepts_press(&self) -> bool {
        self.props.behavior != HitBehavior::PassThrough
            && (self.props.pickable || self.press.is_some())
    }
    /// Whether a secondary press has an action on this object.
    pub fn accepts_secondary(&self) -> bool {
        self.props.behavior != HitBehavior::PassThrough && self.secondary.is_some()
    }
    /// Whether a held source may be offered to this target.
    pub fn accepts_drop(&self) -> bool {
        self.props.behavior != HitBehavior::PassThrough && self.drop_action.is_some()
    }

    /// Local picking geometry.
    pub fn shape(&self) -> Option<Shape> {
        self.props.shape
    }
    /// Identity retained across reparenting within the same ownership scope.
    pub fn identity(&self) -> Option<&str> {
        self.props.identity.as_deref()
    }

    /// Sibling name for diagnostics.
    pub fn key(&self) -> Option<&str> {
        self.props.key.as_deref()
    }
}
type Entry<M> = (Option<usize>, Arc<Node<M>>);
/// Owned parent-first declaration scoped to one login.
pub struct ResolvedTree<M> {
    reduced: bool,
    viewer: Viewer,
    nodes: Vec<Entry<M>>,
    ends: Vec<usize>,
    panels: Vec<usize>,
    entrances: Vec<usize>,
    memos: HashMap<Site, Vec<memo::Cached>>,
    path: Vec<usize>,
    frames: Vec<(Transform3, Motion)>,
}
impl<M> ResolvedTree<M> {
    fn append(&mut self, parent: Option<usize>, node: &Arc<Node<M>>, frame: (Transform3, Motion)) {
        let index = self.nodes.len();
        if node.panel_identity.is_some() {
            self.panels.push(index);
        }
        if node.props.shared_element.is_some() || node.props.entrance.is_some() {
            self.entrances.push(index);
        }
        self.nodes.push((parent, Arc::clone(node)));
        self.frames.push(frame);
        self.ends.push(index + 1);
    }
    fn same_placement(&self, other: &Self) -> bool {
        self.reduced == other.reduced
            && self.frames == other.frames
            && self.nodes.iter().zip(&other.nodes).all(|((p, a), (q, b))| {
                p == q
                    && (Arc::ptr_eq(a, b)
                        || (a.local == b.local
                            && a.props.pivot == b.props.pivot
                            && a.scope == b.scope
                            && a.props.key == b.props.key
                            && a.props.identity == b.props.identity
                            && a.props.transition == b.props.transition
                            && a.props.animation == b.props.animation))
            })
    }
    fn empty(viewer: Viewer) -> Self {
        Self {
            viewer,
            reduced: false,
            memos: HashMap::new(),
            nodes: Vec::new(),
            ends: Vec::new(),
            panels: Vec::new(),
            entrances: Vec::new(),
            path: Vec::new(),
            frames: Vec::new(),
        }
    }
}
fn invalid(_: forma_spatial::Invalid) -> EngineError {
    EngineError::Layout("invalid world geometry, hierarchy or duplicate identity".into())
}
// Panel identities belong to the last committed declaration, including offscreen nodes.
struct PanelIdentity {
    scope: Arc<Scope>,
    site: Site,
    id: forma_model::NodeId,
}
#[derive(Default, Clone)]
struct PanelKeys {
    next: u64,
    live: Vec<Arc<PanelIdentity>>,
    seen: std::collections::HashSet<forma_model::NodeId>,
}
impl PanelKeys {
    fn get(&mut self, path: &BranchPath) -> Result<Arc<PanelIdentity>, EngineError> {
        let site = &path.site;
        if let Some(key) = self
            .live
            .iter()
            .find(|k| &k.site == site && k.scope == path.scope)
        {
            self.seen.insert(key.id.clone());
            return Ok(Arc::clone(key));
        }
        self.next = self
            .next
            .checked_add(1)
            .ok_or(EngineError::InvalidState("panel identity exhausted"))?;
        let key = Arc::new(PanelIdentity {
            scope: Arc::clone(&path.scope),
            site: site.clone(),
            id: forma_model::NodeId::new(format!("panel-{}", self.next)),
        });
        self.seen.insert(key.id.clone());
        self.live.push(Arc::clone(&key));
        Ok(key)
    }
}
struct ResolveContext<'a, M> {
    history: Option<&'a HashMap<Viewer, WorldInstance<M>>>,
    boundaries: usize,
    engine: &'a forma_render::Engine<'a>,
    plan: Option<&'a mut scopes::Plan>,
    panels: &'a mut PanelKeys,
    theme: &'a Theme,
    session: &'a crate::Session,
    locale: Option<forma_i18n::Localizer>,
}
#[derive(Default)]
struct BranchPath {
    depth: usize,
    site: Site,
    scope: Arc<Scope>,
}
type Batch<M> = HashMap<Viewer, ResolvedTree<M>>;
impl<'a, M: 'static> WorldView<'a, M> {
    /// Resolve each shared node once. No builder survives this call.
    /// # Errors
    /// Rejects duplicate viewers, invalid geometry and unsupported panel input.
    pub fn resolve(
        self,
        theme: &Theme,
        viewers: &[Viewer],
    ) -> Result<HashMap<Viewer, ResolvedTree<M>>, EngineError> {
        self.resolve_in(theme, viewers, &crate::Session::default(), None)
    }
    /// Resolve a batch of observers with equivalent appearance and viewport inputs.
    /// # Errors
    /// Returns the first invalid declaration or unsupported panel capability.
    pub fn resolve_in(
        self,
        theme: &Theme,
        viewers: &[Viewer],
        session: &crate::Session,
        locale: Option<forma_i18n::Localizer>,
    ) -> Result<HashMap<Viewer, ResolvedTree<M>>, EngineError> {
        self.resolve_scoped(
            viewers,
            ResolveContext {
                history: None,
                boundaries: 0,
                theme,
                session,
                locale,
                engine: &forma_render::Engine::default(),
                panels: &mut PanelKeys::default(),
                plan: None,
            },
        )
    }
    fn resolve_scoped(
        self,
        viewers: &[Viewer],
        mut ctx: ResolveContext<'_, M>,
    ) -> Result<Batch<M>, EngineError> {
        let mut trees = Batch::new();
        for &v in viewers {
            if trees.insert(v, ResolvedTree::empty(v)).is_some() {
                return Err(EngineError::Field("duplicate viewer".into()));
            }
        }
        for tree in trees.values_mut() {
            tree.reduced = ctx.theme.motion.reduced;
        }
        let members = ctx.plan.as_mut().map(|p| std::mem::take(&mut p.members));
        if members.is_some() || !viewers.is_empty() {
            let root = BranchPath {
                site: Site::default().child(&self.props, 0),
                ..Default::default()
            };
            self.visit(
                &mut ctx,
                members.as_deref().unwrap_or(viewers),
                &mut trees,
                (Transform3::IDENTITY, Motion::immediate()),
                &root,
            )?;
        }
        Ok(trees)
    }
    fn visit(
        self,
        ctx: &mut ResolveContext<'_, M>,
        vs: &[Viewer],
        trees: &mut Batch<M>,
        placement: (Transform3, Motion),
        path: &BranchPath,
    ) -> Result<(), EngineError> {
        let depth = path.depth;
        if depth > 256 {
            return Err(EngineError::Layout(
                "world nesting exceeds 256 levels".into(),
            ));
        }
        let mut props = self.props;
        if props.shared_element.is_some() || props.entrance.is_some() {
            props
                .presentation_motion
                .get_or_insert(ctx.theme.motion.presentation);
        }
        if !props.visible {
            return Ok(());
        }
        let local = Transform3::new(props.position, props.rotation, props.scale, props.pivot)
            .map_err(invalid)?;
        if let Some(plan) = ctx.plan.as_mut() {
            plan.record(path, vs, &props, local, placement);
        }
        let branch = matches!(self.body, Body::Branch(_));
        let mut deferred = None;
        let mut children = self.children;
        if branch || self.custom_layout.is_some() || matches!(self.body, Body::Memo(..)) {
            ctx.boundaries += 1;
        }
        let mut branches = Vec::new();
        let mut panel_size = None;
        let mut panel_identity = None;
        let visual = match self.body {
            Body::Empty => None,
            Body::Memo(key, build) => {
                if children.is_empty() && self.custom_layout.is_none() && ctx.history.is_some() {
                    deferred = Some((key, build));
                } else {
                    children.insert(0, build());
                }
                None
            }
            Body::Branch(make) => {
                branches = make(vs);
                None
            }
            Body::Item(s) => Some(Visual::Item(s)),
            Body::Block(s) => Some(Visual::Block(s)),
            Body::Panel(..) if !vs.iter().any(|v| trees.contains_key(v)) => {
                ctx.panels.get(path)?;
                None
            }
            Body::Panel(view, o) => {
                if !o.width.is_finite()
                    || o.width <= 0.
                    || !o.resolution.iter().all(|v| (1..=4096).contains(v))
                {
                    return Err(EngineError::Field("panel dimensions".into()));
                }
                let caps = if o.facing != Facing::Fixed {
                    if self.press.is_some()
                        || self.secondary.is_some()
                        || self.drop_action.is_some()
                        || props.pickable
                    {
                        return Err(EngineError::Field("interactive billboard".into()));
                    }
                    props.behavior = HitBehavior::PassThrough;
                    Capabilities::READ_ONLY_WORLD_PANEL
                } else {
                    Capabilities::WORLD_PANEL
                };
                let view = if let Some(locale) = ctx.locale {
                    view.localized(locale)
                } else {
                    *view
                };
                let identity = ctx.panels.get(path)?;
                let session = ctx.session.panel(&identity.id).unwrap_or(ctx.session);
                let mut tree = view.compose_mounted(
                    ctx.theme,
                    session.viewports(),
                    caps,
                    ctx.session.sampling,
                    identity.id.clone(),
                    Some(session.locals()),
                )?;
                panel_identity = Some(identity);
                session.prepare(&mut tree);
                let content: Resolved<Binding<M>> = tree.into();
                let [x, y] = o.resolution;
                let mut size = [x, y];
                if let Some((axis, min, max)) = o.fit {
                    let profile = forma_model::Profile::new(x as u16, y as u16);
                    let length = match ctx.engine.fit_axis(content.tree(), profile, axis, min, max)
                    {
                        Ok(n) => n,
                        Err(EngineError::Unavailable(_))
                            if ctx.engine.fonts.is_none() && ctx.session.sampling =>
                        {
                            max
                        }
                        Err(e) => return Err(e),
                    };
                    size[usize::from(axis == forma_model::ScrollAxis::Vertical)] = length.into();
                }
                let units = o.width / f64::from(x);
                let [width, height] = size.map(|d| f64::from(d) * units);
                panel_size = Some((width, size));
                props
                    .shape
                    .get_or_insert(Shape::Panel([width, height], size));

                Some(Visual::Panel(Box::new(content), o.facing))
            }
        };
        if visual.is_some() {
            props.shape.get_or_insert(Shape::Box(props.size));
        }
        if props
            .size
            .into_iter()
            .chain(props.shape.into_iter().flat_map(Shape::size))
            .any(|v| !v.is_finite() || v <= 0.)
        {
            return Err(EngineError::Field("invalid spatial dimensions".into()));
        }
        let node = Arc::new(Node {
            panel_identity,
            panel_size,
            scope: Arc::clone(&path.scope),
            props,
            local,
            visual,
            press: self.press,
            secondary: self.secondary,
            drop_action: self.drop_action,
        });
        for viewer in vs {
            let Some(tree) = trees.get_mut(viewer) else {
                continue;
            };
            tree.path.truncate(depth);
            let parent = tree.path.last().copied();
            tree.path.push(tree.nodes.len());
            tree.append(parent, &node, placement);
        }
        let boundary = ctx.boundaries;
        let mut dependency = None;
        if let Some((key, build)) = deferred {
            let frame = (
                node.props.layout.place(0, 1).map_err(invalid)?,
                node.props.layout_transition,
            );
            if ctx.replay(vs, trees, path, &key, frame) {
                return Ok(());
            }
            children.push(build());
            dependency = Some(key);
        }
        let children: Vec<_> = children.into_iter().filter(|c| c.props.visible).collect();
        let count = children.len() + usize::from(branch);
        let place = |i| {
            Ok::<_, EngineError>((
                node.props.layout.place(i, count).map_err(invalid)?,
                node.props.layout_transition,
            ))
        };
        for (i, child) in children.into_iter().enumerate() {
            let frame = place(i)?;
            let site = path.site.child(&child.props, i);
            child.visit(
                ctx,
                vs,
                trees,
                frame,
                &BranchPath {
                    depth: depth + 1,
                    site,
                    scope: Arc::clone(&path.scope),
                },
            )?;
        }
        if boundary == ctx.boundaries
            && let Some(key) = dependency
        {
            ctx.remember(vs, trees, path, &key);
        }
        for (members, key, child) in branches {
            let frame = place(count - 1)?;
            let mut scope = (*path.scope).clone();
            scope.push((path.site.clone(), key));
            let site = Site::default().child(&child.props, 0);
            child.visit(
                ctx,
                &members,
                trees,
                frame,
                &BranchPath {
                    depth: depth + 1,
                    site,
                    scope: Arc::new(scope),
                },
            )?;
        }
        for v in vs {
            if let Some(tree) = trees.get_mut(v) {
                tree.ends[tree.path[depth]] = tree.nodes.len();
            }
        }
        if let Some(layout) = self.custom_layout {
            for v in vs {
                let Some(tree) = trees.get_mut(v) else {
                    continue;
                };
                let parent = tree.path[depth];
                let mut indices = Vec::new();
                let mut child = parent + 1;
                while child < tree.nodes.len() {
                    indices.push(child);
                    child = tree.ends[child];
                }
                let children: Vec<_> = indices
                    .iter()
                    .map(|&i| {
                        let n = &tree.nodes[i].1;
                        ChildMeasure {
                            key: n.key(),
                            size: n.size(),
                            local: n.local,
                        }
                    })
                    .collect();
                let mut frames = vec![Transform3::IDENTITY; children.len()];
                layout(&children, &mut frames)?;
                for (i, frame) in indices.into_iter().zip(frames) {
                    tree.frames[i].0 = frame;
                }
            }
        }
        Ok(())
    }
}
/// Opaque capability for one published login, node set and binding table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldInput(u64);

/// A retained presentation scoped to one connection and mount.
/// A reference cannot be cloned into an independent input authority.
///
/// ```compile_fail
/// use forma_runtime::world::WorldInstance;
/// fn duplicate(instance: &WorldInstance<()>) -> WorldInstance<()> { instance.clone() }
/// ```
pub struct WorldInstance<M> {
    indices: [std::sync::OnceLock<WorldPicker>; 2],
    sample_revision: u64,
    visibility: std::sync::OnceLock<bounds::VisibilityIndex>,
    scopes: Vec<(Arc<Scope>, u64)>,
    next_scope: u64,
    entrance_until: Duration,
    capture: Option<(SpatialId, Option<ScopeKey>)>,
    released: Option<(std::ops::Range<usize>, Transform3)>,
    culled: std::collections::HashSet<SpatialId>,
    spatial: Arc<SpatialInstance>,
    logical: Arc<HashMap<SpatialId, WorldNodeId>>,
    tree: ResolvedTree<M>,
    version: WorldInput,
    viewer: Viewer,
}
impl<M> WorldInstance<M> {
    /// Empty mount for a specific login.
    fn new(viewer: Viewer) -> Self {
        Self {
            viewer,
            version: WorldInput(0),
            scopes: Vec::new(),
            next_scope: 0,
            entrance_until: Duration::ZERO,
            capture: None,
            released: None,
            culled: Default::default(),
            spatial: Arc::default(),
            logical: Arc::default(),
            indices: Default::default(),
            sample_revision: 0,
            visibility: Default::default(),
            tree: ResolvedTree::empty(viewer),
        }
    }
    fn suspend(&mut self) {
        self.indices = Default::default();
        self.visibility.take();
        self.cancel_capture();
        self.culled.clear();
        self.tree = ResolvedTree::empty(self.viewer);
    }

    // Staged instances have no usable bindings and cannot escape the mount.
    fn stage(&self) -> Self {
        Self {
            spatial: Arc::clone(&self.spatial),
            logical: Arc::clone(&self.logical),
            entrance_until: self.entrance_until,
            capture: self.capture.clone(),
            released: None,
            culled: Default::default(),
            version: self.version,
            next_scope: self.next_scope,
            scopes: self.scopes.clone(),
            viewer: self.viewer,
            indices: Default::default(),
            sample_revision: 0,
            visibility: Default::default(),
            tree: ResolvedTree::empty(self.viewer),
        }
    }

    /// Accept a new snapshot and invalidate previous bindings.
    /// # Errors
    /// Rejects invalid hierarchy or duplicate identities.
    #[cfg(test)]
    fn publish(&mut self, tree: ResolvedTree<M>, now: Duration) -> Result<WorldInput, EngineError> {
        self.publish_with(tree, now, None, None)
    }
    fn publish_with(
        &mut self,
        tree: ResolvedTree<M>,
        now: Duration,
        shared: Option<&Self>,
        clocks: Option<&scopes::Scopes>,
    ) -> Result<WorldInput, EngineError> {
        if tree.viewer != self.viewer {
            return Err(EngineError::InvalidState(
                "world snapshot belongs to another login",
            ));
        }
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let version = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .map_err(|_| EngineError::InvalidState("world version exhausted"))?;
        if let Some(other) = shared {
            self.spatial = Arc::clone(&other.spatial);
            self.logical = Arc::clone(&other.logical);
            self.scopes.clone_from(&other.scopes);
            self.next_scope = other.next_scope;
        } else {
            self.place(&tree, now, clocks)?;
        }
        self.indices = Default::default();
        self.visibility.take();
        self.capture = self.capture.take().filter(|(id, payload)| {
            self.spatial.index_of(*id).is_some_and(|i| {
                let node = &tree.nodes[i].1;
                node.props.pickable && node.props.payload == *payload
            })
        });
        self.tree = tree;
        let version = WorldInput(version);
        self.version = version;
        Ok(version)
    }
    fn place(
        &mut self,
        tree: &ResolvedTree<M>,
        now: Duration,
        clocks: Option<&scopes::Scopes>,
    ) -> Result<(), EngineError> {
        let mut scopes: Vec<(Arc<Scope>, u64)> = Vec::new();
        let mut names = Vec::with_capacity(tree.nodes.len());
        let mut next = self.next_scope;
        for (parent, node) in &tree.nodes {
            let scope = &node.scope;
            let id = if scope.is_empty() {
                0
            } else if let Some((_, id)) = scopes
                .iter()
                .find(|(s, _)| Arc::ptr_eq(s, scope) || s == scope)
            {
                *id
            } else {
                let id = if let Some((_, id)) = self.scopes.iter().find(|(s, _)| s == scope) {
                    *id
                } else {
                    next = next
                        .checked_add(1)
                        .ok_or(EngineError::InvalidState("scope exhausted"))?;
                    next
                };
                scopes.push((Arc::clone(scope), id));
                id
            };
            let boundary = parent.is_some_and(|p| tree.nodes[p].1.scope != node.scope);
            let key = if boundary {
                Some(format!("branch:{id} / {:?}", node.props.key))
            } else {
                node.props.key.as_ref().map(|k| format!("key:{k}"))
            };
            let identity = node.props.identity.as_ref().map(|k| format!("{id}:{k}"));
            names.push((key, identity));
        }
        let nodes = tree
            .nodes
            .iter()
            .zip(&names)
            .zip(&tree.frames)
            .map(|(((parent, node), (key, identity)), placement)| Placement {
                parent: *parent,
                key: key.as_deref(),
                identity: identity.as_deref(),
                local: node.local,
                pivot: node.props.pivot,
                layout: placement.0,
                layout_transition: placement.1,
                transition: node.props.transition,
                animation: node.props.animation.as_ref(),
            })
            .collect::<Vec<_>>();
        let mut spatial = self.spatial.reconciled(&nodes, now).map_err(invalid)?;
        let mut logical = HashMap::new();
        if let Some(clocks) = clocks {
            spatial = clocks.project(tree, spatial, Some(&mut logical), now)?;
        }
        self.logical = Arc::new(logical);
        if tree.reduced {
            spatial.sample_changed(Duration::MAX).map_err(invalid)?;
        }
        self.spatial = Arc::new(spatial);
        self.scopes = scopes;
        self.next_scope = next;
        Ok(())
    }
    // A predecessor belongs exclusively to the same uninterrupted login.
    fn enter(&mut self, prior: Option<&Self>, now: Duration) -> Result<(), EngineError> {
        let mut keys = std::collections::HashSet::new();
        let mut origins = Vec::new();
        let mut previous_by_key = None;
        for &i in &self.tree.entrances {
            let id = self.spatial.ids()[i];
            let node = &self.tree.nodes[i].1;
            let pose = self
                .spatial
                .pose(id)
                .ok_or(EngineError::InvalidState("expired entrance"))?;
            let key = node.props.shared_element.as_deref();
            if let Some(key) = key
                && !keys.insert(key)
            {
                return Err(EngineError::Field(format!(
                    "duplicate shared element {key}"
                )));
            }
            if self.tree.reduced
                || (key.is_none() && node.props.entrance.is_none())
                || prior.is_some_and(|old| old.spatial.pose(id).is_some())
            {
                continue;
            }
            let Some(motion) = node.props.presentation_motion.filter(|m| m.duration_ms > 0) else {
                continue;
            };
            let previous = key.and_then(|key| {
                let prior = prior?;
                let index = previous_by_key.get_or_insert_with(|| {
                    prior
                        .tree
                        .entrances
                        .iter()
                        .filter_map(|&i| {
                            let old_id = prior.spatial.ids()[i];
                            let pose = prior.spatial.pose(old_id)?;
                            let old = &prior.tree.nodes[i].1;
                            let key = old.props.shared_element.as_deref()?;
                            if prior.culled.contains(&old_id) || self.spatial.pose(old_id).is_some()
                            {
                                return None;
                            }
                            let pose = prior
                                .released
                                .as_ref()
                                .filter(|(range, _)| range.contains(&i))
                                .and_then(|(_, offset)| offset.compose(pose).ok())
                                .unwrap_or(pose);
                            Some((key, pose))
                        })
                        .collect::<HashMap<_, _>>()
                });
                index.get(key).copied()
            });
            let origin = match (previous, node.props.entrance) {
                (Some(origin), _) => origin,
                (None, Some(offset)) => pose.compose(offset).map_err(invalid)?,
                _ => continue,
            };
            origins.push((id, origin, motion));
        }
        if let Some(duration) = origins.iter().map(|(_, _, m)| m.duration_ms).max() {
            self.entrance_until = self
                .entrance_until
                .max(now.saturating_add(Duration::from_millis(duration.into())));
            Arc::make_mut(&mut self.spatial)
                .enter(&origins, now)
                .map_err(invalid)?;
        }
        Ok(())
    }

    /// Map an explicitly identified object from this presentation to its logical
    /// incarnation. Direct views with a different hierarchy may have no match.
    pub fn logical_id(&self, id: SpatialId) -> Option<WorldNodeId> {
        self.logical.get(&id).copied()
    }
    /// Whether this presentation needs another spatial sample.
    pub fn is_active(&self) -> bool {
        self.spatial.is_active()
    }
    /// Sample poses without resolving or recompiling views.
    /// # Errors
    /// Returns invalid transform errors.
    pub fn sample(&mut self, now: Duration) -> Result<Vec<SpatialId>, EngineError> {
        let dirty = Arc::make_mut(&mut self.spatial)
            .sample(now)
            .map_err(invalid)?;
        self.refit_indices(&dirty);
        Ok(dirty)
    }
    /// Pose revision within this presentation ticket. Discard it on a ticket change.
    pub fn sample_revision(&self) -> u64 {
        self.sample_revision
    }
    /// Dirty poses since a retained sample of this ticket. A missing baseline
    /// or a skipped change requires full projection.
    pub fn changes_since(&self, revision: u64) -> Option<&[SpatialId]> {
        if revision == self.sample_revision {
            return Some(&[]);
        }
        let dirty = self.spatial.changed();
        (revision.checked_add(1) == Some(self.sample_revision) && !dirty.is_empty())
            .then_some(dirty)
    }
    /// Read a live node and pose in this presentation.
    pub fn node(&self, id: SpatialId) -> Option<(Transform3, &Node<M>)> {
        let i = self.spatial.index_of(id)?;
        Some((self.spatial.pose(id)?, self.tree.nodes.get(i)?.1.as_ref()))
    }
    /// Range in the current depth-first world declaration.
    pub fn subtree_range(&self, id: SpatialId) -> Option<std::ops::Range<usize>> {
        let i = self.spatial.index_of(id)?;
        Some(i..*self.tree.ends.get(i)?)
    }
    /// Borrow the live handles in a resolved subtree, including its root.
    pub fn subtree_ids(&self, id: SpatialId) -> Option<&[SpatialId]> {
        self.spatial.ids().get(self.subtree_range(id)?)
    }
    /// Visit only embedded panels, in their declaration order.
    pub fn panels(&self) -> impl ExactSizeIterator<Item = (SpatialId, &Node<M>)> {
        self.tree
            .panels
            .iter()
            .map(|&i| (self.spatial.ids()[i], self.tree.nodes[i].1.as_ref()))
    }
    /// Visit display inputs in stable picking order.
    pub fn nodes(&self) -> impl Iterator<Item = (SpatialId, Transform3, &Node<M>)> {
        self.spatial
            .ids()
            .iter()
            .zip(&self.tree.nodes)
            .filter_map(|(&id, (_, n))| Some((id, self.spatial.pose(id)?, n.as_ref())))
    }
    /// Parent in the current parent-first `nodes` traversal. The root has no parent.
    /// Traversal indices are ephemeral and cannot authorize input.
    pub fn parent_index(&self, index: usize) -> Option<usize> {
        self.tree.nodes.get(index)?.0
    }

    /// Resolve the nearest blocking or actionable node for the current login and snapshot.
    pub fn pick(
        &self,
        viewer: Viewer,
        version: WorldInput,
        ray: Ray,
    ) -> Option<(SpatialId, Hit, &Node<M>)> {
        self.intersection(viewer, version, ray, false)
    }

    /// Inspect geometry including read-only and pass-through visuals.
    /// This query does not authorize dispatch or create a capture.
    pub fn inspect(
        &self,
        viewer: Viewer,
        version: WorldInput,
        ray: Ray,
    ) -> Option<(SpatialId, Hit, &Node<M>)> {
        self.intersection(viewer, version, ray, true)
    }

    fn intersection(
        &self,
        viewer: Viewer,
        version: WorldInput,
        ray: Ray,
        inspect: bool,
    ) -> Option<(SpatialId, Hit, &Node<M>)> {
        if viewer != self.viewer || version != self.version {
            return None;
        }
        let (i, id, hit) = self.index(inspect).lookup(ray)?;
        Some((id, hit, self.tree.nodes.get(i)?.1.as_ref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionId, PlayerId, Program};
    use std::cell::Cell;
    fn viewer(i: u64) -> Viewer {
        Viewer {
            player: PlayerId(i.into()),
            connection: ConnectionId(i),
        }
    }
    #[test]
    fn memoized_world_keys_only_allocate_replacements_for_new_values() {
        let key = memoized("score", |n: &u32| n / 10).dependency.unwrap();
        let initial = key(&10, None).unwrap();
        assert!(key(&19, Some(&initial)).is_none());
        let changed = key(&20, Some(&initial)).unwrap();
        assert!(key(&29, Some(&changed)).is_none());
        assert!(key(&10, Some(&changed)).is_some());
    }

    #[test]
    fn nested_grouping_shares_only_the_common_nodes() {
        let groups = Cell::new(0);
        let people = Cell::new(0);
        let vs = [viewer(0), viewer(1), viewer(2)];
        let mut batch = group([
            block("base"),
            variant(
                |v| v.player.0 % 2,
                |team| {
                    groups.set(groups.get() + 1);
                    item(team.to_string()).child(for_viewer(|v| {
                        people.set(people.get() + 1);
                        item("private").on_press(v.player)
                    }))
                },
            ),
        ])
        .map(|p| p.0)
        .resolve(&Theme::dark(), &vs)
        .unwrap();
        assert_eq!((groups.get(), people.get()), (2, 3));
        let shared =
            |i, j, k: usize| Arc::ptr_eq(&batch[&vs[i]].nodes[k].1, &batch[&vs[j]].nodes[k].1);
        assert!(shared(0, 1, 1));
        assert!(shared(0, 2, 3));
        assert!(!shared(0, 1, 3));
        assert!(!shared(0, 2, 5));
        let mut mount = WorldInstance::new(vs[0]);
        assert!(
            mount
                .publish(batch.remove(&vs[1]).unwrap(), Duration::ZERO)
                .is_err()
        );
        let version = mount
            .publish(batch.remove(&vs[0]).unwrap(), Duration::ZERO)
            .unwrap();
        let ray = Ray::new([0., 0., 3.], [0., 0., -1.]).unwrap();
        assert_eq!(
            mount.activate(vs[0], version, ray),
            Some(Activation::Press(0))
        );
        assert!(mount.pick(vs[1], version, ray).is_none());
    }
    #[test]
    fn program_rebind_invalidates_input() {
        let app: Program<u32, u32> = Program::new(
            || 1,
            |n, m, _| {
                n.set(m);
            },
        )
        .world("shop", |n| {
            group([
                item("diamond").on_press(*n),
                panel(View::from("label")).position([0., 2., 0.]),
            ])
        });
        app.validate().unwrap();
        let v = viewer(1);
        let mut world = WorldInstance::new(v);
        let ray = Ray::new([0., 0., 3.], [0., 0., -1.]).unwrap();
        for n in 1..=2 {
            let mut trees = app
                .surface("shop")
                .unwrap()
                .world_view(&n)
                .unwrap()
                .resolve(app.appearance(), &[v])
                .unwrap();
            let version = world
                .publish(trees.remove(&v).unwrap(), Duration::ZERO)
                .unwrap();
            assert!(world.pick(v, WorldInput(version.0 - 1), ray).is_none());
            assert_eq!(world.activate(v, version, ray), Some(Activation::Press(n)));
        }
    }
}
