//! Semantics, event bindings and action-type conversion.

use super::Node;
use crate::{Availability, Control, Direction, Paint, Role, Shape, Shortcut, SoundCue};
use std::collections::BTreeMap;
use std::convert::Infallible;

impl Node<Infallible> {
    /// Use this passive node in a tree with any action type.
    ///
    /// # Examples
    ///
    /// ```
    /// use forma_model::Node;
    /// use std::convert::Infallible;
    ///
    /// let heading: Node<Infallible> = Node::text("title", "Settings");
    /// let page = Node::column("page")
    ///     .child(heading.into_node())
    ///     .child(Node::text("done", "Done").on_click("close"));
    /// assert_eq!(page.children[0].action, None);
    /// ```
    pub fn into_node<A>(self) -> Node<A> {
        self.map_actions(|never| match never {})
    }
}

impl<A> Node<A> {
    /// Translate all actions in this subtree, including secondary actions, shortcuts and responsive variants.
    pub fn map_actions<B>(self, mut map: impl FnMut(A) -> B) -> Node<B> {
        let Ok(view) = self.try_map_actions(|action| Ok::<_, Infallible>(map(action)));
        view
    }

    /// Translate bindings while validating them, including in responsive alternatives.
    ///
    /// # Errors
    ///
    /// Returns the first mapping error. No partially converted view is returned.
    ///
    /// # Examples
    ///
    /// ```
    /// use forma_model::Node;
    ///
    /// let item = Node::new("file").on_click("7").on_secondary("9");
    /// let item = item.try_map_actions(str::parse::<u32>).unwrap();
    /// assert_eq!((item.action, item.secondary_action), (Some(7), Some(9)));
    /// ```
    pub fn try_map_actions<B, E>(
        self,
        mut map: impl FnMut(A) -> Result<B, E>,
    ) -> Result<Node<B>, E> {
        self.try_map_with(&mut map)
    }

    fn try_map_with<B, E>(self, map: &mut impl FnMut(A) -> Result<B, E>) -> Result<Node<B>, E> {
        Ok(Node {
            key: self.key,
            role: self.role,
            theme_source: self.theme_source,
            locals: self.locals,
            design: self.design,
            skin: self.skin,
            state: self.state,
            style: self.style,
            paint: self.paint,
            draws: self.draws,
            foregrounds: self.foregrounds,
            hit: self.hit,
            cursor: self.cursor,
            drag_cursor: self.drag_cursor,
            label: self.label,
            description: self.description,
            range: self.range,
            range_track: self.range_track,
            focus: self.focus,
            animation_action: self.animation_action.map(&mut *map).transpose()?,
            drag_action: self.drag_action.map(&mut *map).transpose()?,
            scroll: match self.scroll {
                Some(scroll) => Some(Box::new(super::ScrollBinding {
                    action: scroll.action.map(&mut *map).transpose()?,
                    extent: scroll.extent,
                    behavior: scroll.behavior,
                    bar: scroll.bar,
                    bar_route: scroll.bar_route,
                    anchor: scroll.anchor,
                    commands: scroll.commands,
                    missing: scroll.missing,
                    follow: scroll.follow,
                    thumb: scroll.thumb,
                    controlled: scroll.controlled,
                    request: scroll.request,
                })),
                None => None,
            },
            action: self.action.map(&mut *map).transpose()?,
            secondary_action: self.secondary_action.map(&mut *map).transpose()?,
            shortcuts: map_shortcuts(self.shortcuts, map)?,
            page_shortcuts: map_shortcuts(self.page_shortcuts, map)?,
            layer: self.layer,
            transition: self.transition,
            hit_shape: self.hit_shape,
            tooltip: self.tooltip,
            sound: self.sound,
            children: self
                .children
                .into_iter()
                .map(|child| child.try_map_with(map))
                .collect::<Result<_, _>>()?,
            variants: self
                .variants
                .into_iter()
                .map(|(width, child)| Ok((width, child.try_map_with(map)?)))
                .collect::<Result<_, E>>()?,
        })
    }

    /// Set the semantic role independently of the input policy.
    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    /// Replace the semantic state. Use [`Self::enabled`] to change only availability.
    pub fn state(mut self, state: Control) -> Self {
        self.state = state;
        self
    }

    /// Edit individual state fields without replacing selection, availability or tone.
    pub fn with_state(mut self, edit: impl FnOnce(&mut Control)) -> Self {
        edit(&mut self.state);
        self
    }

    /// Set availability for this subtree while preserving selection and other control state.
    ///
    /// This gates input. Set availability on a widget before building it for themed styling.
    pub fn availability(self, availability: Availability) -> Self {
        self.with_state(|state| state.availability = availability)
    }

    /// Enable or disable input for this subtree. A disabled ancestor takes precedence.
    /// Disabled views block clicks by default. Use [`crate::HitBehavior::PassThrough`]
    /// for a decorative layer that should let clicks through.
    pub fn enabled(self, enabled: bool) -> Self {
        self.availability(Availability::from_enabled(enabled))
    }

    /// Set the hit-test shape independently of the visual style.
    pub fn hit_shape(mut self, shape: Shape) -> Self {
        self.hit_shape = Some(shape);
        self
    }

    /// Resolve the input outline after styling and motion sampling.
    pub fn resolved_hit_shape(&self) -> Shape {
        self.hit_shape
            .clone()
            .unwrap_or_else(|| self.style.appearance.corners.into())
    }

    /// Set all four unmodified arrow keys as fallback actions for the active page or modal.
    pub fn on_page_direction(mut self, mut bind: impl FnMut(Direction) -> A) -> Self {
        self.page_shortcuts
            .extend(Direction::ALL.map(|key| (Shortcut::from(key), bind(key))));
        self
    }

    /// Set one page fallback without changing other shortcuts or focused bindings.
    pub fn on_page_shortcut(mut self, key: impl Into<Shortcut>, action: A) -> Self {
        self.page_shortcuts.insert(key.into(), action);
        self
    }

    /// Set all four unmodified arrow keys for focused controls in this subtree.
    pub fn on_direction(mut self, mut bind: impl FnMut(Direction) -> A) -> Self {
        self.shortcuts
            .extend(Direction::ALL.map(|key| (Shortcut::from(key), bind(key))));
        self
    }

    /// Set one shortcut for focused controls in this subtree.
    ///
    /// Unbound keys inherit the nearest ancestor binding, then fall back to the
    /// active page or modal. [`Self::on_direction`] sets the four unmodified arrows.
    ///
    /// # Examples
    ///
    /// ```
    /// use forma_model::{Direction, Node};
    ///
    /// let volume = Node::new("volume").on_click("mute")
    ///     .on_shortcut(Direction::Left, "quieter")
    ///     .on_shortcut(Direction::Right, "louder");
    /// assert!(!volume.shortcuts.contains_key(&Direction::Up.into()));
    /// ```
    pub fn on_shortcut(mut self, key: impl Into<Shortcut>, action: A) -> Self {
        self.shortcuts.insert(key.into(), action);
        self
    }

    /// Set the hover cursor without adding an action.
    pub fn cursor(mut self, cursor: impl Into<crate::Cursor>) -> Self {
        self.cursor = cursor.into();
        self
    }

    /// Set the cursor while a drag is captured by this node.
    pub fn drag_cursor(mut self, cursor: impl Into<crate::Cursor>) -> Self {
        self.drag_cursor = cursor.into();
        self
    }

    /// Choose how this view covers targets behind it. Children keep their own hit policies.
    /// Views with primary or secondary actions use [`crate::HitBehavior::Auto`].
    pub fn hit(mut self, behavior: crate::HitBehavior) -> Self {
        self.hit = behavior;
        self
    }

    /// Resolve the explicit name or the plain text painted by this view.
    /// Child content and fallback keys are outside this view's own label.
    #[must_use]
    pub fn semantic_label(&self) -> Option<String> {
        self.label.clone().or_else(|| match &self.paint {
            Some(Paint::Text(text)) => Some(text.plain_text()),
            _ => None,
        })
    }

    /// Set the semantic label without changing the stable key or visible content.
    pub fn named(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Add supporting text for the semantic inspector without changing the visible label.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Bind a primary action to this view, including the space occupied by passive children.
    pub fn on_click(mut self, action: A) -> Self {
        self.action = Some(action);
        self
    }

    /// Capture a drag independently of click or keyboard activation.
    pub fn on_drag(mut self, action: A) -> Self {
        self.drag_action = Some(action);
        self
    }

    /// Bind a secondary action on a screen or world panel.
    pub fn on_secondary(mut self, action: A) -> Self {
        self.secondary_action = Some(action);
        self
    }

    /// Attach a passive hover view on a screen.
    pub fn tooltip(mut self, tooltip: Node<Infallible>) -> Self {
        self.tooltip = Some(Box::new(tooltip.into_node()));
        self
    }

    /// Set the sound cue for an accepted click.
    pub fn sound(mut self, sound: SoundCue) -> Self {
        self.sound = Some(sound);
        self
    }
}

fn map_shortcuts<A, B, E>(
    bindings: BTreeMap<Shortcut, A>,
    map: &mut impl FnMut(A) -> Result<B, E>,
) -> Result<BTreeMap<Shortcut, B>, E> {
    // These keys are already unique and ordered. Insert directly to avoid
    // collecting pairs in a temporary sort buffer for every control.
    let mut mapped = BTreeMap::new();
    for (key, action) in bindings {
        mapped.insert(key, map(action)?);
    }
    Ok(mapped)
}

impl<A> Node<A> {
    /// Handle a clip's terminal outcome without creating a pointer target.
    pub fn on_animation(mut self, action: A) -> Self {
        self.animation_action = Some(action);
        self
    }
}
