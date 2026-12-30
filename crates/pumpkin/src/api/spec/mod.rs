//! Bind declared content to the runtime and prepare presentation surfaces.

mod page;
pub use page::{FormAction, NativeDialogPage, NativeFormPage, Page, ScreenPage};

use super::EventContext;
use crate::{
    Content, DuringScreen, Error, FormDialog, Key,
    declaration::{BoundView, Declaration},
    schedule::{Inbox, Subscription},
    world::{Audience, Facing, Options, Point},
};
use forma_model::{Profile, RenderBudget};
use forma_render::{Anchor, HudPlacement};
use pumpkin::world::World;
use std::{any::Any, convert::Infallible, sync::Arc};

pub(super) type Handler<A> =
    Arc<dyn Fn(&EventContext<'_>, super::Dispatch<'_, A>) -> Result<(), Error> + Send + Sync>;
pub(super) trait Actions: Send + Sync {
    fn values(&self) -> &dyn Any;
    fn same(&self, other: &dyn Actions) -> bool;
    fn invoke(&self, context: &EventContext<'_>, index: usize) -> Result<(), Error>;
    fn scroll(&self, context: &EventContext<'_>, wheel: &super::WheelUpdate) -> Result<(), Error>;
}
struct Bound<A> {
    values: Arc<Vec<A>>,
    callback: Handler<A>,
}
impl<A: PartialEq + Send + Sync + 'static> Actions for Bound<A> {
    fn values(&self) -> &dyn Any {
        self.values.as_ref()
    }
    fn same(&self, other: &dyn Actions) -> bool {
        other
            .values()
            .downcast_ref::<Vec<A>>()
            .is_some_and(|v| std::ptr::eq(v, self.values.as_ref()) || v == self.values.as_ref())
    }
    fn invoke(&self, ctx: &EventContext<'_>, index: usize) -> Result<(), Error> {
        (self.callback)(
            ctx,
            super::Dispatch::Action(self.values.get(index).ok_or(Error::Expired)?),
        )
    }
    fn scroll(&self, ctx: &EventContext<'_>, wheel: &super::WheelUpdate) -> Result<(), Error> {
        (self.callback)(ctx, super::Dispatch::Wheel(&self.values, wheel))
    }
}
pub(super) struct Document {
    /// None uses page defaults. A program can explicitly publish an empty list.
    pub post_effects: Option<forma_runtime::PostEffects>,
    pub publication: Option<crate::declaration::Publication>,
    pub view: Arc<Declaration>,
    pub actions: Option<Arc<dyn Actions>>,
}
pub(super) type Reader = Arc<dyn ReadDocument>;

// The reader stays alive across the unlocked build and the mount version
// check, so an observation can borrow its listeners for the entire read.
pub(super) trait ReadDocument: Send + Sync {
    fn read(&self) -> (Result<Document, Error>, crate::state::Observation<'_>);
}

impl<F: Fn() -> Result<Document, Error> + Send + Sync> ReadDocument for F {
    fn read(&self) -> (Result<Document, Error>, crate::state::Observation<'_>) {
        (self(), Default::default())
    }
}

struct Tracked<A> {
    binding: crate::Binding<A>,
    placement: Option<HudPlacement>,
    handler: Option<Handler<A>>,
}

impl<A: PartialEq + Send + Sync + 'static> ReadDocument for Tracked<A> {
    fn read(&self) -> (Result<Document, Error>, crate::state::Observation<'_>) {
        let (view, observed) = self.binding.observe(self.placement);
        let doc = view
            .map_err(Error::from)
            .and_then(|v| bind(v, &self.handler));
        (doc, observed)
    }
}

pub(super) struct Feed {
    pub initial: Document,
    pub reader: Option<Reader>,
    pub subscription: Option<Subscription>,
}
pub(super) fn bind<A: PartialEq + Send + Sync + 'static>(
    bound: BoundView<A>,
    handler: &Option<Handler<A>>,
) -> Result<Document, Error> {
    let BoundView {
        dependencies: _,
        view,
        values,
        post_effects,
        publication,
    } = bound;
    let actions = match (values, handler) {
        (Some(values), Some(callback)) => Some(Arc::new(Bound {
            values,
            callback: Arc::clone(callback),
        }) as Arc<dyn Actions>),
        (Some(_), None) => {
            return Err(Error::InvalidInput(
                "interactive content requires on_action",
            ));
        }
        (None, _) => None,
    };
    Ok(Document {
        view,
        actions,
        post_effects,
        publication,
    })
}
pub(super) fn feed<A: PartialEq + Send + Sync + 'static>(
    content: Content<A>,
    handler: Option<Handler<A>>,
    placement: Option<HudPlacement>,
    key: Key,
    inbox: &Arc<Inbox>,
) -> Result<Feed, Error> {
    match content {
        Content::Static(view) => Ok(Feed {
            initial: bind(BoundView::new(*view, placement)?, &handler)?,
            reader: None,
            subscription: None,
        }),
        Content::Bound(binding) => {
            let (view, observed) = binding.observe(placement);
            let initial = bind(view?, &handler)?;
            let subscription = observed.subscribe(key, inbox);
            let reader: Reader = if binding.tracks_fields() {
                Arc::new(Tracked {
                    binding,
                    placement,
                    handler,
                })
            } else {
                Arc::new(move || bind((binding.read)(placement)?, &handler))
            };
            Ok(Feed {
                initial,
                reader: Some(reader),
                subscription,
            })
        }
    }
}

pub(super) type FormBuilder = Arc<dyn Fn() -> Result<forma_model::NativeForm, Error> + Send + Sync>;

pub(super) enum FormSource {
    Ready(FormDialog<usize>),
    Pending(FormBuilder),
}

pub(super) enum Surface {
    Screen {
        paging_keys: bool,
        post_effects: forma_runtime::PostEffects,
        pointer: forma_model::PointerSettings,
        cursor_style: forma_model::CursorStyle,
        motion: Arc<forma_model::MotionSettings>,
        budget: RenderBudget,
    },
    NativeDialog {
        profile: Profile,
        mode: forma_model::NativeDialogMode,
    },
    NativeForm(FormSource),
    Hud {
        placement: HudPlacement,
        order: i16,
        mode: DuringScreen,
        budget: RenderBudget,
    },
    World {
        options: Options,
        profile: Profile,
    },
}
/// A passive HUD layer configured before [`crate::Forma::show_hud`].
#[must_use]
pub struct Hud {
    pub(crate) viewer: Option<Arc<std::sync::OnceLock<forma_runtime::Viewer>>>,
    content: Content<Infallible>,
    placement: HudPlacement,
    order: i16,
    mode: DuringScreen,
    budget: RenderBudget,
}
impl Hud {
    /// Create a HUD that hides while a screen is open.
    pub fn new(content: impl Into<Content<Infallible>>) -> Self {
        Self {
            content: content.into(),
            viewer: None,
            placement: HudPlacement::default(),
            order: 0,
            mode: DuringScreen::Hide,
            budget: RenderBudget::default(),
        }
    }
    /// Replace the complete viewport placement.
    pub fn placement(mut self, placement: HudPlacement) -> Self {
        self.placement = placement;
        self
    }
    /// Choose the point on the viewport to align with.
    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.placement.anchor = anchor;
        self
    }
    /// Inset the HUD from its anchored edge in logical pixels.
    pub fn margin(mut self, margin: u16) -> Self {
        self.placement.margin = margin;
        self
    }
    /// Shift the anchored position by signed logical pixels.
    pub fn offset(mut self, x: i16, y: i16) -> Self {
        self.placement.offset = [x, y];
        self
    }
    /// Set composition order relative to other HUD layers.
    pub fn order(mut self, order: i16) -> Self {
        self.order = order;
        self
    }
    /// Choose whether a screen hides this layer.
    pub fn during_screen(mut self, mode: DuringScreen) -> Self {
        self.mode = mode;
        self
    }
    /// Limit glyphs and component bytes for the hud.
    pub fn budget(mut self, budget: RenderBudget) -> Self {
        self.budget = budget;
        self
    }
    pub(super) fn prepare(self, key: Key, inbox: &Arc<Inbox>) -> Result<(Surface, Feed), Error> {
        let surface = Surface::Hud {
            placement: self.placement,
            order: self.order,
            mode: self.mode,
            budget: self.budget,
        };
        Ok((
            surface,
            feed(self.content, None, Some(self.placement), key, inbox)?,
        ))
    }
}

/// A typed spatial hierarchy mounted on a running server.
#[must_use]
pub struct WorldPlacement {
    pub(super) source: super::scene::Build,
    pub(super) profile: Profile,
    pub(super) options: Options,
}
impl WorldPlacement {
    /// Create a static declaration. For changing data use a ProgramHost.
    /// # Errors
    /// Reports invalid program declarations.
    pub fn view<M: Send + 'static>(
        world: &Arc<World>,
        build: impl Fn() -> forma_runtime::WorldView<'static, M> + Send + Sync + 'static,
        action: impl Fn(&EventContext<'_>, M) -> Result<(), Error> + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let program = forma_runtime::Program::<(), M, M>::new(
            || (),
            |_, message, _| forma_runtime::Command::External(message),
        )
        .world("world", |_| forma_runtime::world::group([]));
        crate::ProgramHost::new(program, action)?.world_with("world", world, Some(Box::new(build)))
    }

    /// Choose the tint of the focus corners and semantic badge.
    pub fn cursor_palette(mut self, palette: forma_model::CursorPalette) -> Self {
        self.options.cursor_palette = palette;
        self
    }

    pub(crate) fn spatial(world: &Arc<World>, source: super::scene::Build) -> Self {
        let position = Point::new(0., 0., 0.);
        Self {
            source,
            profile: Profile::new(480, 240),
            options: Options {
                gate: None,
                sessions: Default::default(),
                login: None,
                roll: 0.,
                opacity: 255,
                interpolation: 0,
                world: Arc::downgrade(world),
                position,
                width: 1.0,
                yaw: 0.,
                pitch: 0.,
                facing: Facing::Fixed,
                distance: 48.,
                audience: Audience::All,
                operators: Audience::All,
                interactive: false,
                motion: forma_render::motion::MotionPolicy::Economy,
                cursor_palette: Default::default(),
                reach: None,
                shown: true,
            },
        }
    }
    /// Set the panel's glyph and component size limits.
    pub fn budget(mut self, budget: RenderBudget) -> Self {
        self.profile.budget = budget;
        self
    }
    /// Add a world mount origin to the declared local panel offset.
    pub fn position(mut self, [x, y, z]: [f64; 3]) -> Self {
        self.options.position += Point::new(x, y, z);
        self
    }
    /// Set blocks per local scene unit.
    pub fn scale(mut self, width: f64) -> Self {
        self.options.width = width;
        self
    }
    /// Set yaw and pitch in degrees for the panel.
    pub fn rotation(mut self, yaw: f32, pitch: f32) -> Self {
        self.options.yaw = yaw;
        self.options.pitch = pitch;
        self
    }
    /// Set the viewing radius in blocks.
    pub fn view_distance(mut self, distance: f64) -> Self {
        self.options.distance = distance;
        self
    }
    /// Restricts visibility. By default all players with the pack can see the panel.
    pub fn audience(mut self, audience: Audience) -> Self {
        self.options.audience = audience;
        self
    }
    /// Restricts which viewers can activate controls on a fixed panel.
    pub fn operators(mut self, operators: Audience) -> Self {
        self.options.operators = operators;
        self
    }
    /// Optional cap in blocks. By default each player's entity interaction range applies.
    pub fn interaction_distance(mut self, reach: f64) -> Self {
        self.options.reach = Some(reach);
        self
    }
}
