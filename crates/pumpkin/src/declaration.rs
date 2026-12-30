//! Numeric, immutable layout input. User actions stay in the owning plugin.
use forma_model::{EngineError, ImageSource, Layout, Node, Paint, Resolved};
use forma_render::HudPlacement;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    ops::Deref,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Presentation {
    pub motion: forma_model::MotionSettings,
    pub cursor: forma_model::CursorStyle,
    pub accessibility: forma_model::Accessibility,
}

pub(crate) struct Declaration {
    pub indexed: Resolved<usize>,
    pub presentation: Option<Presentation>,
    pub fingerprint: u64,
    pub transitions: bool,
    pub shared: bool,
    images: Option<Box<Images>>,
    pub custom: bool,
}
impl Deref for Declaration {
    type Target = Node;
    fn deref(&self) -> &Node {
        self.indexed.tree()
    }
}
// Only animated sheets need a time-dependent variant. Keep the last sampled
// tree weakly so players on the same sprite frames can share it.
struct Images {
    rates: Vec<forma_model::Playback>,
    last: Mutex<Option<(Duration, Weak<Declaration>)>>,
}
impl Images {
    fn equivalent(&self, a: Duration, b: Duration) -> bool {
        self.rates
            .iter()
            .all(|rate| rate.sample(a).0 == rate.sample(b).0)
    }
}
#[derive(Default)]
struct Metadata {
    hasher: DefaultHasher,
    custom: bool,
    transitions: bool,
    rates: Vec<forma_model::Playback>,
}
impl Metadata {
    fn inspect<A>(&mut self, node: &Node<A>) {
        // A bucket selector, never a proof of equality. Avoid scanning large
        // bitmaps and vector paths just to reject a candidate.
        node.key.hash(&mut self.hasher);
        node.skin.as_ref().map(|s| &s.owner).hash(&mut self.hasher);
        node.label.hash(&mut self.hasher);
        node.children.len().hash(&mut self.hasher);
        if let Some(forma_model::Background::Solid(color)) = &node.style.appearance.background {
            color.hash(&mut self.hasher);
        }
        if let Some(layer) = node.layer {
            layer.opacity.hash(&mut self.hasher);
            layer.visible.hash(&mut self.hasher);
        }
        for paint in node
            .paint
            .iter()
            .chain(node.draws.iter().chain(&node.foregrounds).map(|d| &d.paint))
        {
            match paint {
                Paint::Text(text) => text.hash(&mut self.hasher),
                Paint::StaticLayer(layer) => layer.hash(&mut self.hasher),
                Paint::Image(spec) => {
                    spec.source().hash(&mut self.hasher);
                }
                _ => {}
            }
        }
        self.rates
            .extend(node.image_sources().filter_map(ImageSource::animation));
        self.custom |= matches!(node.style.layout, Layout::Custom(_));
        self.transitions |= node.transition.is_some() && node.layer.is_some();
        for child in &node.children {
            self.inspect(child);
        }
        for (_, child) in &node.variants {
            self.inspect(child);
        }
        if let Some(tooltip) = &node.tooltip {
            let rates = self.rates.len();
            let transitions = self.transitions;
            self.inspect(tooltip);
            self.rates.truncate(rates);
            self.transitions = transitions;
        }
    }
}
impl Declaration {
    pub fn new(indexed: Resolved<usize>) -> Self {
        let mut meta = Metadata::default();
        meta.inspect(indexed.tree());
        meta.rates.sort_unstable();
        meta.rates.dedup();
        Self {
            indexed,
            presentation: None,
            shared: false,
            custom: meta.custom,
            transitions: meta.transitions,
            fingerprint: meta.hasher.finish(),
            images: (!meta.rates.is_empty()).then(|| {
                Box::new(Images {
                    rates: meta.rates,
                    last: Mutex::default(),
                })
            }),
        }
    }
    pub fn has_images(&self) -> bool {
        self.images.is_some()
    }
    pub fn sample_frame(
        self: &Arc<Self>,
        tracks: Option<&forma_render::motion::Tracks>,
        elapsed: Duration,
        image_time: Duration,
    ) -> Result<Arc<Self>, forma_model::EngineError> {
        if let Some(tracks) = tracks.filter(|t| t.playing(elapsed) || t.retains_sample()) {
            let mut sampled = self.indexed.clone();
            tracks.sample(sampled.tree_mut(), elapsed)?;
            if self.has_images() {
                sampled.tree_mut().sample_images(image_time);
            }
            Ok(self.sampled(sampled))
        } else {
            Ok(self.sample(image_time))
        }
    }
    fn sampled(&self, indexed: Resolved<usize>) -> Arc<Self> {
        let mut sampled = Self::new(indexed);
        sampled.presentation = self.presentation;
        Arc::new(sampled)
    }
    pub fn sample(self: &Arc<Self>, time: Duration) -> Arc<Self> {
        let Some(images) = &self.images else {
            return Arc::clone(self);
        };
        if let Some((last, weak)) = &*crate::lock(&images.last)
            && images.equivalent(*last, time)
            && let Some(view) = weak.upgrade()
        {
            return view;
        }
        let mut indexed = self.indexed.clone();
        indexed.tree_mut().sample_images(time);
        let sampled = self.sampled(indexed);
        *crate::lock(&images.last) = Some((time, Arc::downgrade(&sampled)));
        sampled
    }
    pub fn same(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
            || (self.fingerprint == other.fingerprint && self.indexed == other.indexed)
    }
}

/// Acknowledgement belongs to the host declaration, never the shared drawing.
#[derive(Clone)]
pub(crate) struct Publication {
    pub session: Arc<Mutex<Arc<forma_runtime::Session>>>,
    pub sample: forma_runtime::SessionSample,
}

/// One binding pass for an entire declaration, independent of the mount handler.
pub(crate) struct BoundView<A> {
    pub dependencies: forma_runtime::Dependencies,
    pub view: Arc<Declaration>,
    /// Passive declarations have no action table to allocate or retain.
    pub values: Option<Arc<Vec<A>>>,
    /// None uses page defaults. A program can explicitly publish an empty list.
    pub post_effects: Option<forma_runtime::PostEffects>,
    pub publication: Option<crate::declaration::Publication>,
}
impl<A> Clone for BoundView<A> {
    fn clone(&self) -> Self {
        Self {
            view: Arc::clone(&self.view),
            values: self.values.clone(),
            dependencies: self.dependencies.clone(),
            post_effects: self.post_effects.clone(),
            publication: self.publication.clone(),
        }
    }
}
impl<A> BoundView<A> {
    pub fn themed(
        root: Node<A>,
        placement: Option<HudPlacement>,
        theme: &forma_model::Theme,
    ) -> Result<Self, EngineError> {
        Self::bind(root, placement, |view| {
            view.presentation = Some(Presentation {
                motion: theme.motion,
                cursor: theme.cursor,
                accessibility: theme.accessibility(),
            });
        })
    }
    pub fn new(root: Node<A>, placement: Option<HudPlacement>) -> Result<Self, EngineError> {
        Self::bind(root, placement, |_| {})
    }
    fn bind(
        root: Node<A>,
        placement: Option<HudPlacement>,
        configure: impl FnOnce(&mut Declaration),
    ) -> Result<Self, EngineError> {
        let root = match placement {
            Some(layout) => layout.place(root)?,
            None => root,
        };
        let (indexed, values) = Resolved::from(root).into_indexed();
        let values = values.into_vec();
        let mut view = Declaration::new(indexed);
        configure(&mut view);
        Ok(Self {
            view: Arc::new(view),
            values: (!values.is_empty()).then(|| Arc::new(values)),
            dependencies: forma_runtime::Dependencies::all(),
            post_effects: Default::default(),
            publication: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forma_model::{ImageFit, ImageRef, ImageSpec};

    #[test]
    fn shared_animation_uses_actual_frame_numbers() {
        let sprite = Node::<usize>::image(
            "sheet",
            ImageSpec::new(
                forma_model::PixelSheet::new(ImageRef::new("test:frames", 32, 8), 4, 1)
                    .play(10)
                    .unwrap(),
            )
            .fit(ImageFit::Fill),
        );
        let root = Arc::new(Declaration::new(sprite.into()));
        let first = root.sample(Duration::ZERO);
        assert!(Arc::ptr_eq(&first, &root.sample(Duration::from_millis(99))));
        assert!(Arc::ptr_eq(
            &first,
            &root.sample(Duration::from_millis(400))
        ));
        let next = root.sample(Duration::from_millis(100));
        assert!(!first.same(&next));
        assert!(matches!(
            root.paint,
            Some(Paint::Image(ref image)) if image.source().pixels().is_some()
        ));
    }
}
