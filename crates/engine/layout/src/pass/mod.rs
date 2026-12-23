mod children;
mod compose;
mod hit;
mod occlusion;
mod overlay;
pub(crate) mod paint;
mod stacking;

use crate::{
    Engine,
    arrange::{LIMIT, Solver},
};
pub use compose::{compose, recompose, transform_sources};
use forma_model::{
    ActionId, Availability, EngineError, Node, Overflow, Profile, Rect, Role, Shortcut, Style,
    ZLayer,
};
use forma_projection::{BoxInfo, LayoutSnapshot, PaintKind, Projection};
use hit::Input;
pub use hit::{active_modal, reproject_hits, resolve_hits};
use overlay::Deferred;
pub use overlay::tooltip_key;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

impl Engine<'_> {
    /// Resolve a single intrinsic axis without projecting any drawing or hits.
    /// # Errors
    /// Returns invalid constraints and text or custom measurement errors.
    pub fn fit_axis(
        &self,
        root: &Node,
        profile: Profile,
        axis: forma_model::ScrollAxis,
        min: u16,
        max: u16,
    ) -> Result<u16, EngineError> {
        Self::validate_profile(profile)?;
        if min == 0 || min > max || max > 4096 {
            return Err(EngineError::Layout("invalid panel limits".into()));
        }
        let mut solver = Solver::new(self);
        let length = match axis {
            forma_model::ScrollAxis::Both => {
                return Err(EngineError::Layout("fit one axis at a time".into()));
            }
            forma_model::ScrollAxis::Horizontal => solver.content_width(root, false)?,
            forma_model::ScrollAxis::Vertical => {
                solver.resolved_height(root, max.into(), profile.width.into())?
            }
        };
        Ok(length.clamp(min.into(), max.into()) as u16)
    }
    /// Measure and place a tree, then project drawing, semantics and input regions.
    ///
    /// # Errors
    ///
    /// Rejects dimensions outside 1 to 4,096 pixels and reports invalid layout,
    /// missing resources and hit-testing failures.
    pub fn project(&self, view: &Node, profile: Profile) -> Result<Projection, EngineError> {
        self.project_tree(view, profile, false)
    }

    /// Project a screen with hidden tooltip layers for its resolved controls.
    ///
    /// # Errors
    ///
    /// Propagates layout, drawing, and hit-testing errors from [`Self::project`].
    /// An oversized tooltip returns [`EngineError::Unavailable`].
    pub fn project_with_tooltips(
        &self,
        view: &Node,
        profile: Profile,
    ) -> Result<Projection, EngineError> {
        self.project_tree(view, profile, true)
    }

    fn validate_profile(profile: Profile) -> Result<(), EngineError> {
        if profile.width == 0
            || profile.height == 0
            || profile.width > 4096
            || profile.height > 4096
        {
            return Err(EngineError::Layout(
                "canvas must be 1..=4096 per axis".into(),
            ));
        }
        Ok(())
    }

    /// Measure destination slots before motion sampling. Reuse the layout solver
    /// and deferred placements without projecting paint alternatives or hit maps.
    ///
    /// # Errors
    /// Propagates invalid dimensions, placement or measurement failures.
    pub fn responsive_widths(
        &self,
        view: &Node,
        profile: Profile,
    ) -> Result<std::collections::BTreeMap<String, i32>, EngineError> {
        Self::validate_profile(profile)?;
        let mut result = Self::empty(profile);
        let mut pass = Pass::new(self, &mut result);
        pass.measure_only = true;
        pass.visit(view, profile.bounds(), profile.bounds(), Context::root())?;
        pass.place_deferred()?;
        Ok(result.responsive)
    }

    fn project_tree(
        &self,
        view: &Node,
        profile: Profile,
        tooltips: bool,
    ) -> Result<Projection, EngineError> {
        Self::validate_profile(profile)?;
        view.check_images(self.pixels)?;
        let mut result = Self::empty(profile);
        let tips;
        let mut pass = Pass::new(self, &mut result);
        pass.visit(view, profile.bounds(), profile.bounds(), Context::root())?;
        pass.place_deferred()?;
        if tooltips {
            // Only resolved, laid-out owners can anchor a tooltip.
            tips = pass
                .inputs
                .iter()
                .filter_map(|input| input.view.tooltip.as_deref().map(|tip| (input.view, tip)))
                .map(|(owner, tip)| {
                    overlay::tooltip(owner, tip, &mut pass.solver, profile.bounds())
                        .map(|node| (&owner.key, node))
                })
                .collect::<Result<Vec<_>, _>>()?;
            pass.deferred.extend(tips.iter().filter_map(|(_, child)| {
                Deferred::anchored(child, profile.bounds(), Context::root().child())
            }));
            pass.place_deferred()?;
            for (owner, tip) in &tips {
                overlay::collect_motion(owner, &tip.children[0], pass.result)?;
            }
        }
        pass.collect_inputs()?;
        stacking::sort(pass.result, &pass.starts);
        result.layer_states = compose(&result.layers)?;
        transform_sources(&mut result.sources, &result.layer_states);
        hit::resolve_initial(&mut result)?;
        Ok(result)
    }

    /// Repaint a retained surface and its interaction variants in the measured box.
    ///
    /// # Errors
    /// Requires an editable surface without inline content.
    pub fn record_surface(
        &self,
        profile: Profile,
        node: &forma_projection::SceneNode,
        appearance: forma_model::Appearance,
    ) -> Result<
        (
            Vec<forma_projection::Primitive>,
            Option<forma_projection::StatePaint>,
        ),
        EngineError,
    > {
        let style = node
            .style
            .as_deref()
            .filter(|_| !node.has_content)
            .ok_or(EngineError::InvalidState("not a retained surface"))?;
        let mut view = Node::new(node.key.as_str()).styled(style.clone());
        view.style.appearance = appearance;
        let mut result = Self::empty(profile);
        let mut pass = Pass::new(self, &mut result);
        let bounds = node.bounds;
        pass.background(node.node, bounds, bounds, node.fixed, &view.style)?;
        let mut states = node
            .skin
            .as_ref()
            .map(|skin| {
                pass.state_paint(
                    node.node,
                    &view,
                    skin,
                    [bounds, bounds, node.fixed, node.origin, node.content],
                )
            })
            .transpose()?;
        for item in result.display_list.iter_mut().chain(
            states
                .iter_mut()
                .flat_map(|s| &mut s.alternatives)
                .flat_map(|(items, _)| items),
        ) {
            item.options.anchor = style.viewport_anchor;
        }
        Ok((result.display_list, states))
    }

    /// Project local drawing commands and return the primitives and first text label.
    ///
    /// # Errors
    ///
    /// Reports invalid drawing geometry or unavailable text and image resources.
    pub fn record(
        &self,
        profile: Profile,
        bounds: Rect,
        clip: Rect,
        style: &Style,
        list: &forma_model::DisplayList,
    ) -> Result<(Vec<forma_projection::Primitive>, Option<String>), EngineError> {
        for source in list.0.iter().flat_map(|d| d.paint.image_sources()) {
            source.check(self.pixels)?;
        }
        let mut result = Self::empty(profile);
        let mut pass = Pass::new(self, &mut result);
        pass.local_draws(0, "patch", style, &list.0, bounds, clip)?;
        Ok((
            result.display_list,
            result.layout.lines.into_iter().next().map(|line| line.text),
        ))
    }

    fn empty(profile: Profile) -> Projection {
        Projection {
            responsive: Default::default(),
            tooltip_motion: Default::default(),
            layers: Vec::new(),
            layer_states: Vec::new(),
            parents: Vec::new(),
            scroll_regions: Vec::new(),
            modals: Vec::new(),
            layout: LayoutSnapshot {
                profile,
                boxes: Vec::new(),
                lines: Vec::new(),
            },
            spans: Vec::new(),
            display_list: Vec::new(),
            preload: Vec::new(),
            targets: Vec::new(),
            cursors: Vec::new(),
            sources: Vec::new(),
            routes: Vec::new(),
            semantics: Vec::new(),
            modal: None,
        }
    }
}

#[derive(Clone, Copy)]
struct Context {
    anchor: forma_model::Anchor,
    parent: Option<usize>,
    retained: Option<usize>,
    shortcuts: [Option<ActionId>; Shortcut::ALL.len()],
    pub layer: i32,
    pub depth: u16,
    availability: Availability,
    inherited_disabled: bool,
    draw_only: bool,
    group: Option<usize>,
    pub scope: Option<usize>,
}

impl Context {
    pub fn root() -> Self {
        Self {
            anchor: Default::default(),
            parent: None,
            retained: None,
            shortcuts: [None; Shortcut::ALL.len()],
            layer: (ZLayer::Content as i32) << 24,
            depth: 0,
            availability: Availability::Ready,
            inherited_disabled: false,
            draw_only: false,
            scope: None,
            group: None,
        }
    }

    pub fn enter(mut self, view: &Node, index: usize) -> Self {
        if view.style.viewport_anchor != forma_model::Anchor::Center {
            self.anchor = view.style.viewport_anchor;
        }
        if view.role == Role::Modal {
            self.shortcuts = [None; Shortcut::ALL.len()];
            self.scope = Some(index);
            self.group = None;
            self.layer = (view.style.z_layer.unwrap_or(ZLayer::Modal) as i32) << 24;
        } else if let Some(layer) = view.style.z_layer {
            self.layer = (layer as i32) << 24;
        }
        if view.focus.group {
            self.group = Some(index);
        }
        self.layer += i32::from(view.style.layer);
        if self.availability == Availability::Ready {
            self.availability = view.state.availability;
        }
        for (&key, &action) in &view.shortcuts {
            self.shortcuts[key as usize] = Some(action);
        }
        self
    }

    pub fn child(self) -> Self {
        Self {
            depth: self.depth + 1,
            ..self
        }
    }
}

struct Pass<'pass, 'tree, 'registry> {
    solver: Solver<'pass, 'registry>,
    measure_only: bool,
    result: &'pass mut Projection,
    keys: HashMap<&'tree str, Option<usize>>,
    viewports: HashMap<&'tree str, usize>,
    deferred: VecDeque<Deferred<'tree>>,
    inputs: Vec<Input<'tree>>,
    starts: Vec<usize>,
}

impl<'pass, 'tree, 'registry> Pass<'pass, 'tree, 'registry> {
    fn new(engine: &'pass Engine<'registry>, result: &'pass mut Projection) -> Self {
        Self {
            solver: Solver::new(engine),
            measure_only: false,
            result,
            keys: HashMap::new(),
            viewports: HashMap::new(),
            deferred: VecDeque::new(),
            inputs: Vec::new(),
            starts: Vec::new(),
        }
    }
    fn local_draws(
        &mut self,
        node: usize,
        key: &str,
        style: &Style,
        draws: &[forma_model::Draw],
        origin: Rect,
        clip: Rect,
    ) -> Result<(), EngineError> {
        self.draw_scope(
            node,
            key,
            style,
            draws,
            origin,
            clip,
            None,
            forma_model::PaintOptions::DEFAULT,
        )
    }
    #[expect(
        clippy::too_many_arguments,
        reason = "pass the local paint context without cloning the style"
    )]
    fn draw_scope(
        &mut self,
        node: usize,
        key: &str,
        style: &Style,
        draws: &[forma_model::Draw],
        origin: Rect,
        clip: Rect,
        scope: Option<&Arc<forma_projection::PaintScope>>,
        inherited: forma_model::PaintOptions,
    ) -> Result<(), EngineError> {
        for draw in draws {
            if let forma_model::Paint::Image(spec) = &draw.paint {
                spec.validate()?;
            }
            let local = if matches!(draw.paint, forma_model::Paint::Value(_)) {
                Rect {
                    width: origin.width,
                    height: origin.height,
                    ..draw.bounds
                }
            } else {
                draw.bounds
            };
            if !(0..=LIMIT).contains(&local.width) || !(0..=LIMIT).contains(&local.height) {
                return Err(EngineError::Layout(format!("{key}: invalid draw size")));
            }
            let rect = Rect {
                left: origin.left.saturating_add(local.left),
                top: origin.top.saturating_add(local.top),
                ..local
            };
            let viewport = match draw.clip {
                None => clip,
                Some(local) => {
                    let Some(visible) = clip.intersect(Rect {
                        left: origin.left.saturating_add(local.left),
                        top: origin.top.saturating_add(local.top),
                        ..local
                    }) else {
                        continue;
                    };
                    visible
                }
            };
            let options = forma_model::PaintOptions {
                fit: draw.viewport_fit.unwrap_or(inherited.fit),
                anchor: style.viewport_anchor,
                effect: forma_model::Effect {
                    color: draw.effect.color.or(inherited.effect.color),
                    opacity: draw.effect.opacity.or(inherited.effect.opacity),
                },
            };
            if let forma_model::Paint::Group(effect, children) = &draw.paint {
                let bounds = if matches!(effect, forma_model::GroupEffect::Opacity(_)) {
                    viewport
                } else {
                    rect
                };
                let group = Arc::new(forma_projection::PaintScope {
                    parent: scope.cloned(),
                    effect: effect.clone(),
                    bounds,
                    clip: viewport,
                });
                let start = self.result.display_list.len();
                let preload = self.result.preload.len();
                self.draw_scope(
                    node,
                    key,
                    style,
                    children,
                    rect,
                    bounds,
                    Some(&group),
                    options,
                )?;
                if preload == self.result.preload.len() {
                    paint::bake_group(&mut self.result.display_list, start, &group)?;
                }
                continue;
            }
            if let Some(visible) = rect.intersect(viewport) {
                let typography = draw.typography.as_ref().unwrap_or(&style.typography);
                let start = self.result.display_list.len();
                let preload = self.result.preload.len();
                self.paint(node, typography, style.justify, &draw.paint, rect, visible)?;
                for item in self.result.display_list[start..]
                    .iter_mut()
                    .chain(&mut self.result.preload[preload..])
                {
                    item.scope = scope.cloned();
                    item.options = options;
                    if draw.clip.is_some()
                        && item.bounds.intersect(viewport) == item.bounds.intersect(item.clip)
                    {
                        // Reuse the parent material across moving artwork only when
                        // doing so preserves the fitted image's visible pixels.
                        item.local_clip = true;
                        item.clip = viewport;
                    }
                }
            }
        }
        Ok(())
    }

    fn visit(
        &mut self,
        source: &'tree Node,
        mut bounds: Rect,
        parent_clip: Rect,
        context: Context,
    ) -> Result<(), EngineError> {
        let mut view = source;
        while !view.variants.is_empty() {
            self.result
                .responsive
                .insert(view.key.clone(), bounds.width);
            let Some(i) = view.variant_index(bounds.width) else {
                break;
            };
            view = &view.variants[i].1;
        }
        let mut visual = view.layer.or(source.layer);
        if source.layer.is_some_and(|layer| !layer.visible) {
            visual.get_or_insert_default().visible = false;
        }
        let retained = view
            .draws
            .iter()
            .chain(&view.foregrounds)
            .any(|d| matches!(d.paint, forma_model::Paint::Group(..)))
            || view.skin.is_some()
            || visual.is_some()
            || context.retained.is_some()
            || matches!(view.style.overflow, Overflow::Scroll(_));
        let layer = retained.then_some(self.result.layers.len());
        if let (Some(layer), Some(thumb)) =
            (layer, view.scroll.as_ref().and_then(|s| s.thumb.as_ref()))
        {
            self.link_thumb(&mut bounds, layer, thumb);
        }
        let clip = if retained {
            Some(bounds)
        } else {
            bounds.intersect(parent_clip)
        };
        let node = self.result.layout.boxes.len();
        if context.depth > 128
            || view.children.len() > 16384
            || self.keys.insert(&view.key, clip.map(|_| node)).is_some()
        {
            return Err(EngineError::Layout(view.key.clone()));
        }
        let clip = match clip {
            Some(clip) => clip,
            None if view.role == Role::Modal => {
                return Err(EngineError::Unreachable(view.key.clone()));
            }
            None => return Ok(()),
        };
        let style = &view.style;
        let mut context = context;
        context.inherited_disabled = context.availability != Availability::Ready;
        if context.availability == Availability::Ready {
            context.availability = source.state.availability;
        }
        let mut context = context.enter(view, node);
        context.draw_only |=
            visual.is_some_and(|v| v.draw_only) || source.layer.is_some_and(|v| v.draw_only);
        self.result.parents.push(context.parent);
        context.parent = Some(node);
        self.starts.push(self.result.spans.len());
        let area = BoxInfo {
            parent: self.result.parents[node],
            key: view.key.clone(),
            bounds,
            clip,
            layer: context.layer,
            declared: [source.style.width, style.height],
            constraints: style.constraints.clone(),
            layout: style.layout.clone(),
            theme: view.theme_source,
            padding: style.padding,
            margin: style.margin,
        };
        if !self.measure_only && !context.draw_only {
            self.register_input(view, node, layer, context, source.focus)?;
        }
        self.result.layout.boxes.push(area);
        let start = self.result.display_list.len();
        if !self.measure_only {
            self.background(node, bounds, clip, parent_clip, style)?;
        }
        let content = style.content_rect(bounds);
        let inner_clip = content.intersect(clip).unwrap_or_default();
        let children = if !view.children.is_empty() && inner_clip.width > 0 {
            Some(self.layout_children(view, content, inner_clip, layer, context)?)
        } else {
            None
        };
        let offset = children
            .as_ref()
            .and_then(|layout| layout.scroll.as_ref())
            .map_or_else(
                || style.scroll.map(|value| value.clamp(-LIMIT, LIMIT)),
                |region| {
                    if region.rtl {
                        [-region.offset[0], region.offset[1]]
                    } else {
                        region.offset
                    }
                },
            );
        let origin = Rect {
            left: content.left - offset[0],
            top: content.top - offset[1],
            ..content
        };
        if !self.measure_only
            && let Some(paint) = &view.paint
            && let Some(visible) = origin.intersect(inner_clip)
        {
            self.paint(
                node,
                &style.typography,
                style.justify,
                paint,
                origin,
                visible,
            )?;
        }
        if retained {
            let parent = context.retained;
            context.retained = layer;
            self.result.layers.push(forma_projection::SceneNode {
                key: self.result.layout.boxes[node].key.as_str().into(),
                group: None,
                node,
                parent,
                bounds,
                origin,
                content: inner_clip,
                clip_children: style.overflow != Overflow::Visible,
                can_move: visual.is_some()
                    || matches!(style.overflow, Overflow::Scroll(_))
                    || parent.is_some_and(|i| self.result.layers[i].can_move),
                // Paint-only retention must not allocate a HUD material per variable-width parent.
                fixed: parent.map_or_else(
                    || {
                        if view.skin.is_some()
                            && visual.is_none()
                            && style.overflow != Overflow::Visible
                            && bounds.intersect(parent_clip) == Some(bounds)
                        {
                            self.result.layout.profile.bounds()
                        } else {
                            parent_clip
                        }
                    },
                    |index| self.result.layers[index].fixed,
                ),
                layer: visual.unwrap_or_default(),
                has_content: view.paint.is_some(),
                skin: visual.and_then(|_| view.skin.clone()),
                style: visual.filter(|_| !self.measure_only).map(|_| {
                    Arc::new(Style {
                        viewport_anchor: context.anchor,
                        ..style.clone()
                    })
                }),
                label: if self.measure_only {
                    None
                } else {
                    hit::semantic_label(view)
                },
                anchor: None,
            });
        }
        if !self.measure_only {
            let fixed = context
                .retained
                .map_or(PaintKind::Static, PaintKind::Retained);
            if let Some(skin) = &view.skin {
                let mut states = self.state_paint(
                    node,
                    view,
                    skin,
                    [bounds, clip, parent_clip, origin, inner_clip],
                )?;
                for (items, _) in &mut states.alternatives {
                    for item in items {
                        item.options.anchor = context.anchor;
                    }
                }
                let before = self.result.spans.len();
                self.finish_span(node, fixed, context.anchor);
                if self.result.spans.len() == before {
                    let preload = self.result.preload.len();
                    self.result.spans.push(forma_projection::PaintSpan {
                        node,
                        kind: fixed,
                        items: start..start,
                        preload: preload..preload,
                        states: None,
                    });
                }
                self.result.spans[before].states = Some(Box::new(states));
            }
            let body = match (context.retained, visual) {
                (Some(layer), Some(_)) => {
                    self.finish_span(node, fixed, context.anchor);
                    PaintKind::Editable(layer)
                }
                _ => fixed,
            };
            self.local_draws(node, &view.key, style, &view.draws, origin, inner_clip)?;
            self.finish_span(node, body, context.anchor);
        }
        if inner_clip.width == 0 {
            return Ok(());
        }
        if let Some(children) = children {
            let children_clip = if style.overflow == Overflow::Visible {
                parent_clip
            } else {
                inner_clip
            };
            self.visit_children(view, children, children_clip, context, offset)?;
        }
        if self.measure_only {
            return Ok(());
        }
        let fixed = context
            .retained
            .map_or(PaintKind::Static, PaintKind::Retained);
        self.local_draws(
            node,
            &view.key,
            style,
            &view.foregrounds,
            origin,
            inner_clip,
        )?;
        self.finish_span(node, fixed, context.anchor);
        Ok(())
    }
}
