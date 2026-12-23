//! State changes swap fragments, never hit shapes, actions or layout.
use super::{Fragment, FramePatch, RenderPlan};
use crate::motion::{Interpolate, Rgb};
use forma_assets::GlyphIndex;
use forma_font_compiler::RecipeRecorder;
use forma_model::{EngineError, Motion, Rect};
use forma_projection::{DrawOp, Primitive};
use forma_projection::{SmolStr, StatePaint};
use std::time::Duration;
use std::{collections::BTreeMap, sync::Arc};

pub(super) type Active = [Option<SmolStr>; 3];
#[derive(Debug, Clone)]
pub(super) enum Alternative {
    Tint(u32),
    Paint(Box<Fragment>),
}
#[derive(Debug, Clone)]
struct Part {
    key: SmolStr,
    timing: Motion,
    sprites: Box<[(u8, Arc<Sheet>)]>,
    base: Fragment,
    index: usize,
    slots: [u8; 8],
    variants: Box<[(Alternative, u8)]>,
}
impl Part {
    fn timing_for(&self, mask: usize) -> Motion {
        if mask & 4 != 0 {
            self.timing.duration_ms(self.timing.duration_ms.min(50))
        } else {
            self.timing
        }
    }

    // Collapse interrupted transitions to a bounded mixture of semantic states.
    // Each sample resolves against the current palette and geometry.
    fn blend(&self, weights: [f64; 8], target: usize) -> Option<(Fragment, u8)> {
        let mut sample: Option<(Fragment, f64)> = None;
        let mut total = 0.;
        for (mask, weight) in weights.into_iter().enumerate() {
            if weight <= 0. {
                continue;
            }
            let (mut next, alpha) = self.paint(self.slots[mask]);
            let mut alpha = f64::from(alpha);
            total += weight;
            if let Some((prev, opacity)) = sample {
                if !compatible(&prev, &next) {
                    return None;
                }
                let p = weight / total;
                if prev.recipe != next.recipe {
                    let mut stamps = next.recipe.0.clone();
                    for (a, b) in prev.recipe.0.iter().zip(&mut stamps) {
                        b.color = Rgb(a.color).mix(Rgb(b.color), p).0;
                    }
                    next.recipe = Arc::new(forma_font_compiler::GlyphRecipe(stamps));
                    next.vectors = None;
                }
                alpha = opacity.mix(alpha, p);
            }
            sample = Some((next, alpha));
        }
        let (fragment, alpha) = sample?;
        compatible(&fragment, self.geometry(target))
            .then_some((fragment, alpha.round().clamp(0., 255.) as u8))
    }

    // A tint changes only RGB. Geometry checks never need to copy its stamps.
    fn geometry(&self, mask: usize) -> &Fragment {
        match self.slots[mask]
            .checked_sub(1)
            .map(|i| &self.variants[usize::from(i)].0)
        {
            Some(Alternative::Paint(fragment)) => fragment,
            _ => &self.base,
        }
    }

    fn paint(&self, slot: u8) -> (Fragment, u8) {
        let mut alt = self.base.clone();
        let mut alpha = 255;
        if let Some(slot) = slot.checked_sub(1) {
            let (paint, value) = &self.variants[usize::from(slot)];
            alpha = *value;
            match paint {
                Alternative::Paint(fragment) => alt.clone_from(fragment),
                Alternative::Tint(rgb) => {
                    let mut stamps = alt.recipe.0.clone();
                    for stamp in &mut stamps {
                        stamp.color = *rgb;
                    }
                    alt.recipe = Arc::new(forma_font_compiler::GlyphRecipe(stamps));
                    alt.vectors = None;
                }
            }
        }
        (alt, alpha)
    }
}
#[derive(Debug, Clone, Default)]
pub(super) struct States {
    owners: Option<Arc<BTreeMap<SmolStr, Vec<Part>>>>,
    active: Option<Box<Active>>,
    repainted: BTreeMap<usize, Arc<Part>>,
    opacity: BTreeMap<usize, u8>,
    tips: Option<Arc<BTreeMap<SmolStr, Tip>>>,
    playback: Option<Box<Playback>>,
}
impl States {
    // Keep the compiled owner map shared. Only layers whose base colors
    // actually changed need a replacement in this frame.
    pub(super) fn repaint(
        &mut self,
        index: usize,
        state: &StatePaint,
        base: Fragment,
        variants: Vec<(Alternative, u8)>,
    ) -> Result<Fragment, EngineError> {
        let original = self
            .owners
            .as_ref()
            .and_then(|owners| owners.get(state.owner.as_str()))
            .and_then(|parts| parts.iter().find(|p| p.index == index))
            .ok_or(EngineError::InvalidState("missing surface feedback"))?;
        let part = Arc::new(Part {
            key: original.key.clone(),
            timing: state.transition,
            sprites: Box::default(),
            base,
            index,
            slots: state.slots,
            variants: variants.into_boxed_slice(),
        });
        let paint = if let Some(play) = self.playback.as_deref()
            && let Some(fade) = play.fades.get(&index)
        {
            part.blend(fade.weights(play.sampled).0, fade.target)
                .unwrap_or_else(|| part.paint(part.slots[fade.target]))
                .0
        } else {
            let active = self.active.as_deref().map_or(0, |a| mask(a, &state.owner));
            part.paint(part.slots[active]).0
        };
        self.repainted.insert(index, part);
        Ok(paint)
    }

    pub(super) fn insert(
        &mut self,
        state: &StatePaint,
        key: &str,
        index: usize,
        base: Fragment,
        variants: Vec<(Alternative, u8)>,
        clip: Rect,
    ) {
        Arc::make_mut(self.owners.get_or_insert_with(Arc::default))
            .entry(state.owner.as_str().into())
            .or_default()
            .push(Part {
                key: key.into(),
                timing: state.transition,
                sprites: state
                    .alternatives
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (items, _))| {
                        Sheet::new(items, clip).map(|sheet| ((i + 1) as u8, sheet))
                    })
                    .collect(),
                base,
                index,
                slots: state.slots,
                variants: variants.into_boxed_slice(),
            });
    }
}

#[derive(Clone, Debug)]
pub(super) struct Update {
    active: Active,
    tip: Option<SmolStr>,
    now: Duration,
    resume: Option<Box<Resume>>,
}

// A rebuild can renumber every fragment. Only associate clocks through control
// identity and stable part keys, and always paint with the new frame's geometry.
#[derive(Clone, Debug, Default)]
struct Resume {
    active: Active,
    fades: BTreeMap<usize, Arc<Fade>>,
    sheets: BTreeMap<usize, Duration>,
    tip: Option<(SmolStr, Duration)>,
}
fn mask(active: &Active, key: &str) -> usize {
    active.iter().enumerate().fold(0, |v, (bit, k)| {
        v | usize::from(k.as_deref() == Some(key)) << bit
    })
}
#[derive(Clone, Debug, Default)]
struct Tip {
    clips: Vec<(String, Arc<forma_model::Animation>, forma_model::Layer)>,
    images: Vec<(usize, Arc<Sheet>)>,
}
#[derive(Debug)]
struct Sheet {
    items: Box<[Primitive]>,
    images: Vec<(usize, Arc<forma_model::PixelImage>)>,
    clip: Rect,
}
impl Sheet {
    fn new(items: &[Primitive], clip: Rect) -> Option<Arc<Self>> {
        let mut images = Vec::new();
        for (i, item) in items.iter().enumerate() {
            if let DrawOp::Image {
                animation: Some(src),
                ..
            } = &item.op
                && src.animation().is_some()
            {
                images.push((i, Arc::clone(src)));
            }
        }
        (!images.is_empty()).then(|| {
            Arc::new(Self {
                items: items.into(),
                images,
                clip,
            })
        })
    }
    fn sample(
        &self,
        elapsed: Duration,
        recorder: &mut RecipeRecorder<'_, '_>,
        layer: usize,
    ) -> Result<(Fragment, Duration), EngineError> {
        let mut items = self.items.to_vec();
        let mut delay = Duration::MAX;
        for (i, sheet) in &self.images {
            let Some((at, next)) = sheet.sample_at(elapsed) else {
                continue;
            };
            if let DrawOp::Image { source, .. } = &mut items[*i].op {
                *source = sheet
                    .frames()
                    .and_then(|mut f| f.nth(at))
                    .ok_or(EngineError::InvalidState("invalid image frame"))?;
            }
            delay = delay.min(next);
        }
        Ok((
            recorder.alternative(|r| Fragment::record(r, layer, &items, self.clip))?,
            delay,
        ))
    }
}
#[derive(Clone, Debug)]
struct Fade {
    owner: SmolStr,
    part: SmolStr,
    from: [f64; 8],
    target: usize,
    start: Duration,
    timing: Motion,
}

impl Fade {
    fn weights(&self, now: Duration) -> ([f64; 8], bool) {
        let t = now.saturating_sub(self.start).as_secs_f64() * 1000.
            / f64::from(self.timing.duration_ms);
        let p = if t >= 1. {
            1.
        } else {
            self.timing.easing.apply(t).clamp(0., 1.)
        };
        let mut weights = self.from.map(|weight| weight * (1. - p));
        weights[self.target] += p;
        (weights, t >= 1.)
    }
}

fn compatible(a: &Fragment, b: &Fragment) -> bool {
    Arc::ptr_eq(&a.recipe, &b.recipe)
        || a.recipe.0.len() == b.recipe.0.len()
            && a.recipe.0.iter().zip(&b.recipe.0).all(|(a, b)| {
                a.left == b.left
                    && a.top == b.top
                    && a.kind == b.kind
                    && a.font == b.font
                    && a.style == b.style
                    && a.advance == b.advance
            })
}
#[derive(Clone, Debug, Default)]
struct Playback {
    tip: Option<(SmolStr, Duration)>,
    fades: BTreeMap<usize, Arc<Fade>>,
    sheets: BTreeMap<usize, (Arc<Sheet>, Duration)>,
    next: Option<Duration>,
    sampled: Duration,
}
impl States {
    pub(super) fn bind_tip(
        &mut self,
        owner: &str,
        key: &str,
        motion: &forma_projection::TooltipMotion,
        index: usize,
        items: &[Primitive],
        clip: Rect,
    ) {
        let tips = Arc::make_mut(self.tips.get_or_insert_with(Arc::default));
        let tip = tips.entry(owner.into()).or_default();
        if let Some((anim, layer)) = &motion.clip
            && !tip.clips.iter().any(|(k, _, _)| k == key)
        {
            tip.clips.push((key.into(), Arc::clone(anim), *layer));
        }
        if let Some(sheet) = Sheet::new(items, clip) {
            tip.images.push((index, sheet));
        }
    }
}
impl RenderPlan {
    pub(crate) fn has_state(&self, key: &str) -> bool {
        self.states
            .owners
            .as_ref()
            .is_some_and(|m| m.contains_key(key))
    }
    pub(crate) fn next_feedback(&self) -> Option<Duration> {
        self.states.playback.as_ref()?.next
    }
    pub(crate) fn state_patch(
        &self,
        keys: [Option<&str>; 3],
        tip: Option<&str>,
        now: Duration,
    ) -> FramePatch {
        let mut patch = FramePatch::default();
        let next = keys.map(|key| key.filter(|key| self.has_state(key)));
        let tip = tip.filter(|key| {
            self.states
                .tips
                .as_ref()
                .is_some_and(|tips| tips.contains_key(*key))
        });
        let active = self.states.active.as_deref().unwrap_or(&[None, None, None]);
        let play = self.states.playback.as_deref();
        if active.each_ref().map(Option::as_deref) != next
            || play.and_then(|p| p.tip.as_ref().map(|t| t.0.as_str())) != tip
            || play.is_some_and(|p| {
                p.next
                    .is_some_and(|d| now > p.sampled && now.saturating_sub(p.sampled) >= d)
            })
        {
            patch.1 = Some(Box::new(Update {
                active: next.map(|key| key.map(SmolStr::new)),
                tip: tip.map(SmolStr::new),
                now,
                resume: None,
            }));
        }
        patch
    }
    pub(crate) fn last_sample(&self) -> Duration {
        self.states
            .playback
            .as_ref()
            .map_or(Duration::ZERO, |p| p.sampled)
    }

    pub(crate) fn resume_feedback(&self, previous: &Self, patch: &mut FramePatch, now: Duration) {
        if self.states.active.is_some() || self.states.playback.is_some() {
            return;
        }
        let old = &previous.states;
        if old.active.is_none() && old.playback.is_none() {
            return;
        }
        let mut resume = Resume {
            active: old.active.as_deref().cloned().unwrap_or_default(),
            ..Resume::default()
        };
        if let Some(play) = old.playback.as_deref() {
            resume.tip.clone_from(&play.tip);
            if let Some(after) = &self.states.owners {
                for fade in play.fades.values() {
                    if let Some(part) = after
                        .get(&fade.owner)
                        .and_then(|parts| parts.iter().find(|part| part.key == fade.part))
                        && part.timing_for(fade.target) == fade.timing
                    {
                        resume.fades.insert(part.index, Arc::clone(fade));
                    }
                }
                if !play.sheets.is_empty()
                    && let Some(before) = &old.owners
                {
                    for owner in resume.active.iter().flatten() {
                        let (Some(old), Some(new)) = (before.get(owner), after.get(owner)) else {
                            continue;
                        };
                        for part in old {
                            if let Some((sheet, start)) = play.sheets.get(&part.index)
                                && let Some(current) = new.iter().find(|p| p.key == part.key)
                                && current
                                    .sprites
                                    .iter()
                                    .any(|(_, s)| s.images == sheet.images)
                            {
                                resume.sheets.insert(current.index, *start);
                            }
                        }
                    }
                }
            }
        }
        if patch.1.is_some()
            || !resume.fades.is_empty()
            || resume.active.iter().any(Option::is_some)
        {
            let update = patch.1.get_or_insert_with(|| {
                Box::new(Update {
                    active: Active::default(),
                    tip: None,
                    now,
                    resume: None,
                })
            });
            update.resume = Some(Box::new(resume));
        }
    }

    fn set_part(&mut self, i: usize, part: Fragment, alpha: u8) -> Result<bool, EngineError> {
        let layer = part
            .layer
            .ok_or(EngineError::InvalidState("missing state layer"))?;
        // A newly started or retargeted fade can change the clock without
        // changing a pixel. Keep the fragment page and the compiled stream shared.
        let repaint = self.fragments[i] != part;
        if repaint {
            self.stamps = self.stamps - self.fragments[i].stamps() + part.stamps();
            self.fragments[i] = part;
        }
        if self.states.opacity.get(&layer).copied().unwrap_or(255) == alpha {
            return Ok(repaint);
        }
        if alpha == 255 {
            self.states.opacity.remove(&layer);
        } else {
            self.states.opacity.insert(layer, alpha);
        }
        Ok(true)
    }
    pub(super) fn apply_states(
        &mut self,
        index: &GlyphIndex,
        update: Update,
        patch: &mut FramePatch,
    ) -> Result<bool, EngineError> {
        let Update {
            active: next,
            tip,
            now,
            mut resume,
        } = update;
        let mut play = self.states.playback.take().map(|p| *p).unwrap_or_default();
        let changed = self.retarget_controls(&mut play, &next, now, resume.as_deref_mut())?;
        let previous_tip = resume.and_then(|r| r.tip);
        let tip_delay = self.update_tip(&mut play, tip, previous_tip, now, patch)?;
        let (feedback_delay, painted) = self.sample_feedback(index, &mut play, now)?;
        let delay = tip_delay.min(feedback_delay);
        play.sampled = now;
        play.next = (delay != Duration::MAX).then_some(delay);
        if play.next.is_some() || play.tip.is_some() {
            self.states.playback = Some(Box::new(play));
        }
        // The frame budget counts emitted glyphs after compositing.
        self.profile.check_budget(
            "recipe stamps",
            self.stamps,
            forma_font_compiler::MAX_RECIPE_STAMPS,
        )?;
        Ok(changed || painted)
    }

    fn retarget_controls(
        &mut self,
        play: &mut Playback,
        next: &Active,
        now: Duration,
        mut resume: Option<&mut Resume>,
    ) -> Result<bool, EngineError> {
        let owners = self.states.owners.clone();
        let old_active = self.states.active.take();
        let previous = resume.as_deref().map(|r| r.active.clone());
        let old = previous
            .as_ref()
            .or(old_active.as_deref())
            .unwrap_or(&[None, None, None]);
        let mut changed = false;
        for (index, key) in old.iter().chain(next).enumerate() {
            let Some(key) = key else { continue };
            if old
                .iter()
                .chain(next)
                .take(index)
                .any(|other| other.as_ref() == Some(key))
            {
                continue;
            }
            let (before, after) = (mask(old, key), mask(next, key));
            if before == after && resume.is_none() {
                continue;
            }
            let Some(parts) = owners.as_ref().and_then(|o| o.get(key)) else {
                continue;
            };
            for part in parts {
                let painted = self.states.repainted.get(&part.index).cloned();
                let part = painted.as_deref().unwrap_or(part);
                if part.slots[before] == part.slots[after] && resume.is_none() {
                    continue;
                }
                let i = part.index;
                let prior = play
                    .fades
                    .remove(&i)
                    .or_else(|| resume.as_deref_mut()?.fades.remove(&i));
                play.sheets.remove(&i);
                if let Some((_, sheet)) = part
                    .sprites
                    .iter()
                    .find(|(slot, _)| *slot == part.slots[after])
                {
                    let start = resume
                        .as_deref()
                        .filter(|_| before == after)
                        .and_then(|r| r.sheets.get(&i).copied())
                        .unwrap_or(now);
                    play.sheets.insert(i, (Arc::clone(sheet), start));
                    let (alt, alpha) = part.paint(part.slots[after]);
                    changed |= self.set_part(i, alt, alpha)?;
                } else if let Some(fade) = prior.as_ref().filter(|f| f.target == after) {
                    play.fades.insert(i, Arc::clone(fade));
                } else if part.timing.duration_ms > 0
                    && part.slots[before] != part.slots[after]
                    && compatible(part.geometry(before), part.geometry(after))
                {
                    let from = prior.map_or_else(
                        || {
                            let mut weights = [0.; 8];
                            weights[before] = 1.;
                            weights
                        },
                        |fade| fade.weights(now).0,
                    );
                    play.fades.insert(
                        i,
                        Arc::new(Fade {
                            owner: key.clone(),
                            part: part.key.clone(),
                            from,
                            target: after,
                            start: now,
                            timing: part.timing_for(after),
                        }),
                    );
                } else {
                    let (alt, alpha) = part.paint(part.slots[after]);
                    changed |= self.set_part(i, alt, alpha)?;
                }
            }
        }
        if let Some(r) = resume {
            // An interrupted release can still be running after all input left.
            play.fades.append(&mut r.fades);
        }
        if old_active.as_deref() == Some(next) {
            self.states.active = old_active;
        } else if next.iter().any(Option::is_some) {
            self.states.active = Some(Box::new(next.clone()));
        }
        Ok(changed)
    }

    fn update_tip(
        &self,
        play: &mut Playback,
        tip: Option<SmolStr>,
        previous_tip: Option<(SmolStr, Duration)>,
        now: Duration,
        patch: &mut FramePatch,
    ) -> Result<Duration, EngineError> {
        let mut delay = Duration::MAX;
        if play.tip.as_ref().map(|p| &p.0) != tip.as_ref() {
            if let Some((key, _)) = play.tip.take()
                && let Some(old) = self.states.tips.as_ref().and_then(|t| t.get(&key))
            {
                for (i, _) in &old.images {
                    play.sheets.remove(i);
                }
            }
            if let Some(key) = tip
                && let Some(active) = self.states.tips.as_ref().and_then(|t| t.get(&key))
            {
                let start = previous_tip
                    .filter(|(owner, _)| owner == &key)
                    .map_or(now, |(_, start)| start);
                for (i, sheet) in &active.images {
                    play.sheets.insert(*i, (Arc::clone(sheet), start));
                }
                play.tip = Some((key, start));
            }
        }
        if let Some((key, start)) = &play.tip
            && let Some(active) = self.states.tips.as_ref().and_then(|t| t.get(key))
        {
            let elapsed = now.saturating_sub(*start);
            for (path, clip, initial) in &active.clips {
                if !self.bindings.contains_key(path) {
                    continue;
                }
                let mut pose = *initial;
                if let Some(d) = clip.next_change(elapsed) {
                    delay = delay.min(d);
                    clip.sample(elapsed, &mut pose)?;
                }
                *patch = std::mem::take(patch)
                    .transform(path, pose.transform)
                    .opacity(path, pose.opacity);
            }
        }
        Ok(delay)
    }

    fn sample_feedback(
        &mut self,
        index: &GlyphIndex,
        play: &mut Playback,
        now: Duration,
    ) -> Result<(Duration, bool), EngineError> {
        let mut delay = Duration::MAX;
        let mut painted = false;
        let mut done = Vec::new();
        for (i, fade) in &play.fades {
            let part = self
                .states
                .owners
                .as_ref()
                .and_then(|owners| owners.get(&fade.owner))
                .and_then(|parts| parts.iter().find(|p| p.index == *i))
                .ok_or(EngineError::InvalidState("missing feedback part"))?;
            let part = self.states.repainted.get(i).map_or(part, Arc::as_ref);
            let (weights, finished) = fade.weights(now);
            let sample = part.blend(weights, fade.target);
            let finished = finished || sample.is_none();
            let (fragment, alpha) = sample.unwrap_or_else(|| part.paint(part.slots[fade.target]));
            painted |= self.set_part(*i, fragment, alpha)?;
            if finished {
                done.push(*i);
            } else {
                delay = Duration::ZERO;
            }
        }
        for i in done {
            play.fades.remove(&i);
        }
        if !play.sheets.is_empty() {
            let mut recorder = RecipeRecorder::replacing(index, self.profile, 0);
            for (&i, (sheet, start)) in &play.sheets {
                let layer = self.fragments[i]
                    .layer
                    .ok_or(EngineError::InvalidState("missing sprite layer"))?;
                let (part, d) = sheet.sample(now.saturating_sub(*start), &mut recorder, layer)?;
                delay = delay.min(d);
                painted |= self.set_part(
                    i,
                    part,
                    self.states.opacity.get(&layer).copied().unwrap_or(255),
                )?;
            }
        }
        Ok((delay, painted))
    }

    // Apply opacity only to a drawing snapshot. Even alpha zero must not move the input target.
    pub(crate) fn visual_opacity(&self) -> Result<Option<Self>, EngineError> {
        if self.states.opacity.is_empty() && !self.fragments.iter().any(|p| p.drawing.is_some()) {
            return Ok(None);
        }
        let mut visual = self.clone();
        let mut dirty = vec![false; self.nodes.len()];
        for (id, alpha) in std::mem::take(&mut visual.states.opacity) {
            let pose = &mut visual.layer_states[id].pose;
            pose.opacity = ((u16::from(pose.opacity) * u16::from(alpha) + 127) / 255) as u8;
            dirty[id] = true;
        }
        forma_layout::recompose(&visual.nodes, &mut visual.layer_states, &mut dirty)?;
        visual.expand_drawings()?;
        Ok(Some(visual))
    }

    // Compile local scopes into a transient composition snapshot. Bindings, layout,
    // interaction clocks and the retained fragment indices stay on the original plan.
    fn expand_drawings(&mut self) -> Result<(), EngineError> {
        if !self.fragments.iter().any(|p| p.drawing.is_some()) {
            return Ok(());
        }
        let mut nodes = self.nodes.to_vec();
        let mut fragments = Vec::new();
        for part in self.fragments.iter() {
            let Some(parts) = &part.drawing else {
                fragments.push(part.clone());
                continue;
            };
            let owner = part
                .layer
                .ok_or(EngineError::InvalidState("missing drawing owner"))?;
            let mut scopes = BTreeMap::new();
            for (scope, run) in parts.iter() {
                let mut parent = owner;
                let mut chain = Vec::new();
                let mut cursor = scope.as_ref();
                while let Some(s) = cursor {
                    if let Some(&id) = scopes.get(&Arc::as_ptr(s)) {
                        parent = id;
                        break;
                    }
                    chain.push(s);
                    cursor = s.parent.as_ref();
                }
                for s in chain.into_iter().rev() {
                    let mut node = nodes[owner].clone();
                    node.parent = Some(parent);
                    node.group = Some(s.effect.clone());
                    node.anchor = None;
                    node.style = None;
                    node.label = None;
                    node.bounds = s.bounds;
                    node.origin = s.bounds;
                    node.content = s.bounds;
                    node.fixed = s.clip;
                    node.clip_children = true;
                    node.layer = forma_model::Layer {
                        pivot: Some([0, 0]),
                        draw_only: true,
                        ..Default::default()
                    };
                    match &s.effect {
                        forma_model::GroupEffect::Opacity(alpha) => node.layer.opacity = *alpha,
                        forma_model::GroupEffect::Transform(transform) => {
                            node.layer.transform = *transform
                        }
                        forma_model::GroupEffect::Clip(..) => {}
                    }
                    parent = nodes.len();
                    scopes.insert(Arc::as_ptr(s), parent);
                    nodes.push(node);
                }
                let mut run = run.clone();
                run.layer = Some(parent);
                fragments.push(run);
            }
        }
        let mut states: Vec<_> = self.layer_states.iter().cloned().collect();
        let mut dirty = vec![false; states.len()];
        for node in &nodes[states.len()..] {
            let mut state = states[node
                .parent
                .ok_or(EngineError::InvalidState("missing drawing parent"))?]
            .clone();
            state.pose = node.layer;
            state.scroll = [0, 0];
            states.push(state);
            dirty.push(true);
        }
        self.nodes = nodes.into();
        self.fragments = fragments.into();
        self.layer_states = states.into();
        forma_layout::recompose(&self.nodes, &mut self.layer_states, &mut dirty)
    }
}
