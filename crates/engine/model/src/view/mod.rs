//! Borrowed component declarations. Resolution consumes the declaration and owns all frame data.
mod bars;
mod input;
mod local;
pub use local::{DesignIndex, Local, LocalChange, LocalDeclaration, LocalState};
mod properties;
mod resolved;
use crate::{Availability, Control, EngineError, Node, Theme};
pub use input::{
    Binding, DragEvent, DragPhase, Input, NodeId, Response, ScrollInput, ScrollPosition,
    ScrollRequest, ScrollSource, SessionId, Shortcut,
};
pub use resolved::{Bindings, Resolved};
use std::{
    any::{Any, TypeId},
    convert::Infallible,
    sync::Arc,
};

use crate::Viewports;
/// A passive component cannot emit application messages.
pub type Visual<'a> = View<'a, Infallible>;

// Modifiers live on the resolution stack for one component. Children start
// a fresh chain, even when the parent and child read the same style type.
struct StyleEdit<'a> {
    target: TypeId,
    apply: &'a dyn Fn(&mut dyn Any),
    next: Option<&'a StyleEdit<'a>>,
}

/// Values inherited by a component while it is being resolved.
#[derive(Clone)]
pub struct Context<'a> {
    /// Fully qualified path of the current component.
    pub id: NodeId,
    /// Input and drawing features allowed at this point in the tree.
    pub capabilities: crate::Capabilities,
    /// Nearest inherited theme, including any local overrides.
    pub theme: &'a Theme,
    /// Locale and logical direction inherited by this component.
    pub i18n: crate::Localizer,
    style_edits: Option<&'a StyleEdit<'a>>,
    /// Effective selection, tone and availability.
    pub control: Control,
    /// Whether this component uses primary emphasis.
    pub primary: bool,
    /// Follow behavior of this viewport.
    pub follow: crate::ScrollFollow,
    /// Requested width before layout allocates pixels.
    pub width: crate::Size,
    /// Requested height before layout allocates pixels.
    pub height: crate::Size,
    /// Scroll positions retained by this mount.
    pub viewports: &'a Viewports,
    locals: Option<&'a LocalState>,
    design: DesignIndex,
    declarations: &'a std::cell::RefCell<LocalDeclaration>,
    position: Option<&'a ScrollPosition>,
    sampling: bool,
    has_bars: &'a std::cell::Cell<bool>,
    /// Inherited foreground, resolved against the theme where the text is drawn.
    pub foreground: crate::ColorValue,
    /// Explicit background modifier on this component, available to state styles.
    pub background_override: Option<&'a crate::Background>,
    pub(crate) explicit_foreground: bool,
    /// Typography used by unstyled text in this scope.
    pub text_role: crate::TextStyle,
    pub(crate) explicit_text_role: bool,
    font_override: Option<&'a crate::Font>,
    pub(crate) typography_override: Option<&'a crate::Typography>,
    pub(crate) label_skin: Option<Arc<crate::theme::LabelSkin>>,
}
impl Context<'_> {
    /// Read the theme style or its default, then apply this view's [edits](View::customize).
    pub fn style<T: Clone + Default + 'static>(&self) -> std::borrow::Cow<'_, T> {
        let mut style = self.theme.style::<T>(self.control, self.primary);
        let mut edits = self.style_edits;
        while let Some(edit) = edits {
            if edit.target == TypeId::of::<T>() {
                (edit.apply)(style.to_mut());
            }
            edits = edit.next;
        }
        style
    }
    /// Choose a component's default role without overriding the caller's text style or font.
    #[must_use]
    pub fn with_default_text_style(mut self, role: crate::TextStyle) -> Self {
        if !self.explicit_text_role {
            self.text_role = role;
        }
        self
    }
    /// Resolve the nearest role, typography and family overrides.
    pub fn typography(&self) -> crate::Typography {
        let mut t = self
            .typography_override
            .cloned()
            .unwrap_or_else(|| self.theme.typography(self.text_role));
        if let Some(font) = self.font_override {
            t.font.clone_from(font);
        }
        t
    }
    /// Resolve a label with this scope's language, typography and preparation mode.
    pub fn label_node<'a, M>(&self, value: impl Into<crate::Label<'a>>) -> Node<Binding<M>> {
        self.text_node(
            value
                .into()
                .resolve(self.i18n, &self.typography().font, self.sampling),
        )
    }
    /// Construct text while retaining which spans may be recolored by interaction.
    pub fn text_node<M>(&self, mut text: crate::RichText) -> Node<Binding<M>> {
        let mut node = Node::new(self.id.as_str())
            .state(self.control)
            .typography(self.typography())
            .role(crate::Role::Label);
        let foreground = self.foreground.resolve(self.theme);
        let mut inherited = Vec::new();
        for (i, run) in text.runs.iter_mut().enumerate() {
            if let crate::TextRun::Span(span) = run
                && span.color.is_none()
            {
                span.color = Some(foreground);
                if self.label_skin.is_some() {
                    inherited.push(i);
                }
            }
        }
        if !inherited.is_empty()
            && let Some(skin) = &self.label_skin
        {
            node.skin = Some(Arc::new(
                skin.resolve(self.theme, inherited.into_boxed_slice()),
            ));
        }
        node.paint(crate::Paint::Text(text))
    }

    /// Current viewport position, including an application-controlled override.
    pub fn scroll_position(&self) -> Option<&ScrollPosition> {
        self.position.or_else(|| self.viewports.get(&self.id))
    }

    /// Whether the application supplied the current position.
    pub fn is_controlled(&self) -> bool {
        self.position.is_some() && !self.sampling
    }
    /// Construct a leaf using the current scope, state and typography.
    pub fn node<M>(&self) -> Node<Binding<M>> {
        Node::new(self.id.as_str())
            .state(self.control)
            .typography(self.typography())
    }
    /// Resolve a child in this context.
    ///
    /// # Errors
    ///
    /// Returns declaration errors from the child.
    pub fn child<M: 'static>(
        &self,
        index: usize,
        child: View<'_, M>,
    ) -> Result<Node<Binding<M>>, EngineError> {
        child.resolve_at(self, index, self.capabilities)
    }
}
enum TextSetting {
    Role(crate::TextStyle),
    Explicit(Box<crate::Typography>),
}

type Resolve<'a, M> = dyn FnOnce(&Context<'_>) -> Result<Node<Binding<M>>, EngineError> + 'a;

/// A component that can borrow data for `'a` and emit messages of type `M`.
///
/// Construct a fresh view for each model snapshot. [`Self::resolve`] consumes
/// the declaration and returns an owned [`Resolved`] tree and its bindings.
/// A label can borrow from the model. Event callbacks capture owned values
/// because a host can retain them after the view function returns.
///
/// Use [`Self::map`] to translate child messages, [`Self::key`] to preserve
/// identity across reordering and [`Self::compose`] to read inherited context.
/// [`Visual`] is the passive form of this type.
#[must_use]
pub struct View<'a, M> {
    key: Option<String>,
    control: Control,
    loading: bool,
    primary: bool,
    follow: crate::ScrollFollow,
    theme: Option<Box<dyn FnOnce(Theme) -> Theme + 'a>>,
    replace_theme: bool,
    foreground: Option<crate::ColorValue>,
    font: Option<Box<crate::Font>>,
    text_setting: Option<TextSetting>,
    width: crate::Size,
    height: crate::Size,
    resolve: Box<Resolve<'a, M>>,
}

impl<'a, M: 'static> View<'a, M> {
    /// Embed an owned drawing recipe. Its local keys are qualified at the insertion point.
    /// Prefer `compose` for components that borrow model data or inspect their context.
    pub fn from_node(node: Node<M>) -> Self
    where
        M: Clone + Send + Sync,
    {
        let key = node.key.clone();
        let control = node.state;
        let mut view = Self::compose(move |ctx| {
            let mut node = node;
            let root = node.key.clone();
            node.rewrite_keys(&|key| {
                *key = if *key == root {
                    ctx.id.to_string()
                } else {
                    ctx.id.keyed(key).into_string()
                };
            });
            Ok(node.map_actions(Binding::constant).state(ctx.control))
        })
        .key(key);
        view.control = control;
        view
    }

    /// Define a component that needs the inherited theme or scope.
    pub fn compose(
        build: impl FnOnce(&Context<'_>) -> Result<Node<Binding<M>>, EngineError> + 'a,
    ) -> Self {
        Self {
            key: None,
            control: Control::default(),
            loading: false,
            primary: false,
            follow: Default::default(),
            width: crate::Size::Auto,
            height: crate::Size::Auto,
            theme: None,
            replace_theme: false,
            foreground: None,
            font: None,
            text_setting: None,
            resolve: Box::new(build),
        }
    }
    /// Resolve this tree for a fresh session.
    ///
    /// # Errors
    ///
    /// Reports invalid keys or failed component declarations.
    pub fn resolve(self, theme: &Theme) -> Result<Resolved<Binding<M>>, EngineError> {
        self.resolve_in(theme, &Viewports::new())
    }
    /// Resolve using retained viewport state.
    ///
    /// # Errors
    ///
    /// Propagates key, layout and component errors.
    pub fn resolve_in(
        self,
        theme: &Theme,
        viewports: &Viewports,
    ) -> Result<Resolved<Binding<M>>, EngineError> {
        self.resolve_for(theme, viewports, crate::Capabilities::SCREEN)
    }

    /// Resolve with the exact capabilities of a target surface.
    ///
    /// # Errors
    ///
    /// Rejects unsupported behavior before the host receives a partial tree.
    pub fn resolve_for(
        self,
        theme: &Theme,
        viewports: &Viewports,
        capabilities: crate::Capabilities,
    ) -> Result<Resolved<Binding<M>>, EngineError> {
        self.compose_for(theme, viewports, capabilities)
            .map(Into::into)
    }

    /// Compose a subtree for a host that still needs to add layers or transform bindings.
    /// Compile the completed tree once, after composing all mounted surfaces.
    ///
    /// # Errors
    ///
    /// Propagates component and key errors and rejects input or paint outside the supplied
    /// capabilities.
    pub fn compose_for(
        self,
        theme: &Theme,
        viewports: &Viewports,
        capabilities: crate::Capabilities,
    ) -> Result<Node<Binding<M>>, EngineError> {
        self.compose_scoped(theme, viewports, capabilities, false, NodeId::default())
    }
    /// Resolve a build-time viewport sample, including controlled documents.
    ///
    /// # Errors
    /// Propagates invalid declarations and capabilities.
    pub fn compose_sample(
        self,
        theme: &Theme,
        viewports: &Viewports,
        capabilities: crate::Capabilities,
    ) -> Result<Node<Binding<M>>, EngineError> {
        self.compose_scoped(theme, viewports, capabilities, true, NodeId::default())
    }
    /// Compose beneath a host-owned namespace before resolving viewport and binding keys.
    /// # Errors
    /// Propagates invalid declarations and unsupported capabilities.
    pub fn compose_scoped(
        self,
        theme: &Theme,
        viewports: &Viewports,
        capabilities: crate::Capabilities,
        sampling: bool,
        namespace: NodeId,
    ) -> Result<Node<Binding<M>>, EngineError> {
        self.compose_mounted(theme, viewports, capabilities, sampling, namespace, None)
    }

    /// Compose with the viewport positions and optional control drafts of a mounted surface.
    /// # Errors
    /// Propagates invalid declarations and unsupported capabilities.
    pub fn compose_mounted(
        self,
        theme: &Theme,
        viewports: &Viewports,
        capabilities: crate::Capabilities,
        sampling: bool,
        namespace: NodeId,
        locals: Option<&LocalState>,
    ) -> Result<Node<Binding<M>>, EngineError> {
        let declarations = std::cell::RefCell::new(LocalDeclaration::default());
        let design = *theme.style::<DesignIndex>(Control::default(), false);
        let has_bars = std::cell::Cell::new(false);
        let mut tree = self.resolve_at(
            &Context {
                capabilities,
                id: namespace,
                theme,
                i18n: Default::default(),
                style_edits: None,
                viewports,
                locals,
                design,
                declarations: &declarations,
                position: None,
                sampling,
                has_bars: &has_bars,
                control: Control::default(),
                primary: false,
                follow: Default::default(),
                width: crate::Size::Auto,
                height: crate::Size::Auto,
                background_override: None,
                foreground: crate::Color::Text.into(),
                explicit_foreground: false,
                text_role: crate::TextStyle::Body,
                explicit_text_role: false,
                font_override: None,
                typography_override: None,
                label_skin: None,
            },
            0,
            capabilities,
        )?;
        let declarations = declarations.into_inner();
        if declarations != LocalDeclaration::default() {
            tree.locals = Some(Arc::new(declarations));
        }
        tree.design = design;
        if has_bars.get() {
            bars::link(&mut tree, capabilities)?;
        }
        capabilities.validate(&tree)?;
        if theme.motion.reduced {
            tree.reduce_motion();
        }
        Ok(tree)
    }
    fn resolve_at(
        self,
        parent: &Context<'_>,
        slot: usize,
        capabilities: crate::Capabilities,
    ) -> Result<Node<Binding<M>>, EngineError> {
        let id = match &self.key {
            Some(key) if key.is_empty() => {
                return Err(EngineError::Layout(format!(
                    "empty key under {}",
                    parent.id
                )));
            }
            Some(key) => parent.id.keyed(key),
            None => parent.id.slot(slot),
        };
        self.resolve_with_id(parent, id, capabilities, false)
    }
    fn resolve_with_id(
        self,
        parent: &Context<'_>,
        id: NodeId,
        capabilities: crate::Capabilities,
        same_owner: bool,
    ) -> Result<Node<Binding<M>>, EngineError> {
        let mut control = self.control;
        if self.loading {
            control.availability = Availability::Loading;
        }
        if parent.control.availability != Availability::Ready {
            control.availability = parent.control.availability;
        }
        let local = self
            .theme
            .map(|apply| apply(parent.theme.clone()).accessible(&parent.theme.accessibility()));
        let theme = local.as_ref().unwrap_or(parent.theme);
        let foreground = self.foreground.unwrap_or_else(|| {
            if self.replace_theme {
                crate::Color::Text.into()
            } else {
                parent.foreground
            }
        });
        if same_owner {
            control.selected |= parent.control.selected;
            control.checked |= parent.control.checked;
            control.expanded |= parent.control.expanded;
            if control.tone == crate::Tone::Neutral {
                control.tone = parent.control.tone;
            }
        }
        let ctx = Context {
            capabilities,
            id,
            theme,
            i18n: parent.i18n,
            style_edits: if same_owner { parent.style_edits } else { None },
            control,
            primary: self.primary || (same_owner && parent.primary),
            follow: self.follow,
            width: if same_owner && self.width == crate::Size::Auto {
                parent.width
            } else {
                self.width
            },
            height: if same_owner && self.height == crate::Size::Auto {
                parent.height
            } else {
                self.height
            },
            viewports: parent.viewports,
            locals: parent.locals,
            design: parent.design,
            declarations: parent.declarations,
            position: None,
            sampling: parent.sampling,
            has_bars: parent.has_bars,
            foreground,
            background_override: None,
            explicit_foreground: self.foreground.is_some(),
            explicit_text_role: self.text_setting.is_some()
                || (!self.replace_theme && parent.explicit_text_role),
            font_override: self.font.as_deref().or(
                if self.replace_theme || matches!(self.text_setting, Some(TextSetting::Explicit(_)))
                {
                    None
                } else {
                    parent.font_override
                },
            ),
            typography_override: match &self.text_setting {
                Some(TextSetting::Explicit(t)) => Some(t),
                None if !self.replace_theme => parent.typography_override,
                _ => None,
            },
            text_role: match &self.text_setting {
                Some(TextSetting::Role(role)) => *role,
                _ if self.replace_theme => crate::TextStyle::Body,
                _ => parent.text_role,
            },
            label_skin: if self.replace_theme || self.foreground.is_some() {
                None
            } else {
                parent.label_skin.clone()
            },
        };
        let mut node = (self.resolve)(&ctx)?;
        // Custom roots may be built without Context::node. They must still
        // respect the availability of the enclosing control or container.
        if !ctx.control.interactive() {
            node.state.availability = ctx.control.availability;
        }
        if matches!(node.style.overflow, crate::Overflow::Scroll(_))
            && node
                .scroll
                .as_ref()
                .is_none_or(|s| s.extent.is_none() && !s.controlled)
            && let Some(position) = ctx.viewports.get(&ctx.id)
        {
            node.style.scroll = position.local();
        }
        if matches!(node.style.overflow, crate::Overflow::Scroll(_))
            && !node
                .scroll
                .as_ref()
                .is_some_and(|s| s.controlled && !ctx.sampling)
        {
            let follow = ctx.follow == crate::ScrollFollow::End;
            let ops = ctx.viewports.commands.get(&ctx.id);
            if follow || ops.is_some() {
                let scroll = node.scroll_mut();
                scroll.follow = follow;
                if scroll.extent.is_none() {
                    if follow && ctx.viewports.at_end.contains(&ctx.id) {
                        scroll
                            .commands
                            .push(crate::ScrollOp::To(crate::ScrollTarget::End));
                    }
                    if let Some(ops) = ops {
                        scroll.commands.extend(ops.iter().map(|(_, op)| op.clone()));
                    }
                }
            }
        }
        if matches!(node.style.overflow, crate::Overflow::Scroll(_))
            && theme.motion.scroll != crate::ScrollBehavior::Immediate
        {
            node.scroll_mut()
                .behavior
                .get_or_insert(theme.motion.scroll);
        }
        if self.text_setting.is_some() {
            node.style.typography = ctx.typography();
        } else if let Some(font) = self.font.as_deref() {
            node.style.typography.font.clone_from(font);
        }
        node.key = ctx.id.into_string();
        node.theme_source = if local.is_some() {
            crate::ThemeSource::Local
        } else if parent.id.as_str().is_empty() {
            crate::ThemeSource::Root
        } else {
            crate::ThemeSource::Inherited
        };
        if self.width != crate::Size::Auto {
            node.style.width = self.width;
        }
        if self.height != crate::Size::Auto {
            node.style.height = self.height;
        }
        if local.is_some() && theme.motion.reduced && !parent.theme.motion.reduced {
            capabilities.validate(&node)?;
            node.reduce_motion();
        }
        if node.sound.is_none() && (node.action.is_some() || node.secondary_action.is_some()) {
            node.sound.clone_from(&theme.feedback.click_sound);
        }
        Ok(node)
    }
    /// Make this scrollable container or virtual list application-controlled.
    /// Return the proposed position from the next declaration to accept a request.
    pub fn controlled_scroll(
        mut self,
        position: ScrollPosition,
        on_request: impl Fn(ScrollRequest) -> M + Send + Sync + 'static,
    ) -> Self {
        let resolve = self.resolve;
        self.resolve = Box::new(move |ctx| {
            let position = if ctx.sampling {
                ctx.scroll_position().cloned().unwrap_or(position)
            } else {
                position
            };
            let mut node = resolve(&Context {
                position: Some(&position),
                id: ctx.id.clone(),
                ..ctx.clone()
            })?;
            if !matches!(node.style.overflow, crate::Overflow::Scroll(_)) {
                return Err(EngineError::Layout(format!(
                    "{}: controlled_scroll requires a scrollable view",
                    ctx.id
                )));
            }
            let viewport = ctx.id.clone();
            if node.scroll.as_ref().is_none_or(|s| s.extent.is_none()) {
                node.style.scroll = position.local();
            }
            let scroll = node.scroll_mut();
            scroll.controlled = true;
            if ctx.control.interactive() {
                let document = scroll.action.take();
                scroll.action = Some(Binding::with_viewports(move |event, _, session| {
                    let (scroll, source) = match event {
                        Input::ScrollTo {
                            current,
                            target,
                            source,
                        } => {
                            let delta = std::array::from_fn(|i| {
                                (i128::from(target[i]) - i128::from(current[i]))
                                    .clamp(i32::MIN.into(), i32::MAX.into())
                                    as i32
                            });
                            (
                                &ScrollInput {
                                    offset: *current,
                                    delta,
                                },
                                *source,
                            )
                        }
                        Input::Scroll(scroll) => (scroll, ScrollSource::Scroll),
                        Input::Reveal { scroll, .. } => (scroll, ScrollSource::Reveal),
                        _ => return Response::Ignored,
                    };
                    let current = if scroll.offset == position.offset {
                        position.clone()
                    } else {
                        ScrollPosition::new(scroll.offset)
                    };
                    let delta = scroll.delta;
                    let (proposed, focus) = match document.as_ref().map(|d| d.dispatch(event)) {
                        Some(Response::Scroll {
                            position, focus, ..
                        }) => (position, focus),
                        None => (
                            if let Input::ScrollTo { target, .. } = event {
                                ScrollPosition::new(*target)
                            } else {
                                current.shifted(delta)
                            },
                            None,
                        ),
                        _ => return Response::Ignored,
                    };
                    Response::Message(on_request(ScrollRequest {
                        session,
                        viewport: viewport.clone(),
                        current,
                        proposed,
                        delta,
                        source,
                        focus,
                    }))
                }));
            }
            Ok(node)
        });
        self
    }

    /// Supply a stable local key. Ancestors qualify it automatically.
    ///
    /// Choose a nonempty key unique among siblings. Unkeyed children use a
    /// positional slot, so a reorder can move focus to a different item.
    /// [`NodeId::child`] encodes the same path for explicit focus requests.
    pub fn key(mut self, key: impl std::fmt::Display) -> Self {
        self.key = Some(key.to_string());
        self
    }
    /// Override the inherited theme for this subtree.
    pub fn theme(mut self, theme: Theme) -> Self {
        self.theme = Some(Box::new(move |_| theme));
        self.replace_theme = true;
        self
    }
    /// Derive a theme from the nearest ancestor, without resetting inherited content.
    pub fn theme_with(mut self, edit: impl FnOnce(Theme) -> Theme + 'a) -> Self {
        let old = self.theme.take();
        self.theme = Some(Box::new(move |parent| {
            edit(match old {
                Some(f) => f(parent),
                None => parent,
            })
        }));
        self
    }
    /// Edit a typed widget style for this component alone.
    ///
    /// Each matching [`Context::style`] request starts with the effective theme
    /// value and runs the edits in declaration order. Other types, children and
    /// sibling views are unaffected. Use [`Self::theme_with`] for a subtree.
    pub fn customize<T: Clone + Default + 'static>(mut self, edit: impl Fn(&mut T) + 'a) -> Self {
        let resolve = self.resolve;
        self.resolve = Box::new(move |ctx| {
            let used = std::cell::Cell::new(false);
            let apply = |value: &mut dyn Any| {
                if let Some(style) = value.downcast_mut::<T>() {
                    used.set(true);
                    edit(style);
                }
            };
            let edits = StyleEdit {
                target: TypeId::of::<T>(),
                apply: &apply,
                next: ctx.style_edits,
            };
            let node = resolve(&Context {
                style_edits: Some(&edits),
                ..ctx.clone()
            })?;
            if !used.get() {
                return Err(EngineError::UnusedStyle {
                    node: ctx.id.to_string(),
                    style: std::any::type_name::<T>(),
                });
            }
            Ok(node)
        });
        self
    }
    /// Translate component messages without touching input or scrolling.
    pub fn map<N: 'static>(self, map: impl Fn(M) -> N + Send + Sync + 'static) -> View<'a, N> {
        let map: Arc<dyn Fn(M) -> N + Send + Sync> = Arc::new(map);
        View {
            key: self.key,
            control: self.control,
            loading: self.loading,
            primary: self.primary,
            follow: self.follow,
            width: self.width,
            height: self.height,
            theme: self.theme,
            replace_theme: self.replace_theme,
            foreground: self.foreground,
            font: self.font,
            text_setting: self.text_setting,
            resolve: Box::new(move |ctx| {
                Ok((self.resolve)(ctx)?.map_actions(|binding| binding.map(Arc::clone(&map))))
            }),
        }
    }
    /// Post-process this component after theme defaults have been applied.
    pub fn modify(self, edit: impl FnOnce(Node<Binding<M>>) -> Node<Binding<M>> + 'a) -> Self {
        self.try_modify_with(move |_, node| Ok(edit(node)))
    }
    /// Adapt the existing root in its own resolution scope. The edit can inspect
    /// capabilities, control state and direction without introducing a parent.
    /// Errors propagate when the view is resolved.
    pub fn try_modify_with(
        mut self,
        edit: impl FnOnce(&Context<'_>, Node<Binding<M>>) -> Result<Node<Binding<M>>, EngineError> + 'a,
    ) -> Self {
        let resolve = self.resolve;
        self.resolve = Box::new(move |ctx| edit(ctx, resolve(ctx)?));
        self
    }
    /// Replace the entire view at a minimum allocated width, keeping this slot's identity.
    /// Each alternative owns its content and bindings. For shared behavior, place
    /// the responsive content inside a single interactive parent.
    pub fn at_width(mut self, width: u16, alternative: Self) -> Self {
        let base = self.resolve;
        self.resolve = Box::new(move |ctx| {
            let node = base(ctx)?;
            let variant =
                alternative.resolve_with_id(ctx, ctx.id.clone(), ctx.capabilities, false)?;
            Ok(node.at_width(width, variant))
        });
        self
    }
    /// Opt into omitting a decorative hint on surfaces without hover.
    /// Any interactive content remains subject to normal capability checks.
    pub fn optional_tooltip(self, tip: Visual<'a>) -> Self {
        self.with_hint(tip, true)
    }
    /// Attach a passive hover popup in its own scope.
    pub fn tooltip(self, tip: Visual<'a>) -> Self {
        self.with_hint(tip, false)
    }
    fn with_hint(mut self, tip: Visual<'a>, optional: bool) -> Self {
        let base = self.resolve;
        self.resolve = Box::new(move |ctx| {
            let node = base(ctx)?;
            if optional && !ctx.capabilities.tooltip {
                return Ok(node);
            }
            let tip = tip
                .resolve_at(ctx, 0, ctx.capabilities.for_tooltip())?
                .try_map_actions(|_| Err(EngineError::InvalidState("tooltip must be passive")))?;
            Ok(node.tooltip(tip))
        });
        self
    }
}
impl<'a> Visual<'a> {
    /// Include a passive subtree in any application.
    pub fn into_view<M: 'static>(self) -> View<'a, M> {
        self.map(|never| match never {})
    }
}

impl<'a, M: 'static> From<&'a str> for View<'a, M> {
    fn from(text: &'a str) -> Self {
        Self::compose(move |ctx| Ok(ctx.text_node(text.into())))
    }
}
impl<'a, M: 'static> From<String> for View<'a, M> {
    fn from(text: String) -> Self {
        Self::compose(move |ctx| Ok(ctx.text_node(text.into())))
    }
}

impl<'a, M: 'static> From<forma_i18n::Key> for View<'a, M> {
    fn from(key: forma_i18n::Key) -> Self {
        Self::compose(move |ctx| Ok(ctx.label_node(key)))
    }
}
impl<'a, M: 'static> From<forma_i18n::Message<'a>> for View<'a, M> {
    fn from(m: forma_i18n::Message<'a>) -> Self {
        Self::compose(move |ctx| Ok(ctx.label_node(m)))
    }
}
impl<M> Node<M> {
    /// Resolve inherited directions for low-level drawing recipes, variants and hints.
    pub fn inherit_direction(&mut self, parent: crate::LayoutDirection) {
        let direction = *self.style.direction.get_or_insert(parent);
        self.style.typography.direction.get_or_insert(direction);
        for child in &mut self.children {
            child.inherit_direction(direction)
        }
        for (_, child) in &mut self.variants {
            child.inherit_direction(direction)
        }
        if let Some(tip) = &mut self.tooltip {
            tip.inherit_direction(direction)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tone;

    #[test]
    fn owned_root_state_supplies_defaults_and_accepts_view_overrides() {
        let state = Control {
            availability: Availability::Disabled,
            checked: true,
            tone: Tone::Warning,
            ..Control::default()
        };
        let node = Node::<()>::new("art").state(state);
        let imported = View::from_node(node.clone())
            .resolve(&Theme::dark())
            .unwrap();
        assert_eq!(imported.tree().state, state);
        let edited = View::from_node(node)
            .enabled(true)
            .checked(false)
            .selected(true)
            .resolve(&Theme::dark())
            .unwrap();
        assert_eq!(
            edited.tree().state,
            Control {
                selected: true,
                tone: Tone::Warning,
                ..Control::default()
            }
        );
    }

    #[test]
    fn custom_root_cannot_bypass_ancestor_availability() {
        let artwork = View::<()>::compose(|_| Ok(Node::new("art"))).enabled(true);
        let view = View::compose(|ctx| Ok(ctx.node().child(ctx.child(0, artwork)?)))
            .loading(true)
            .resolve(&Theme::dark())
            .unwrap();
        assert_eq!(
            view.tree().children[0].state.availability,
            Availability::Loading
        );
    }
}
