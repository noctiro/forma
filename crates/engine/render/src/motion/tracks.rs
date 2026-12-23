use super::{Interpolate, Motion, MotionProperty as P, Pose, Rgb};
use forma_model::{Affine2, Background, EngineError, Layer, Node, Paint, Rect, Rgba};
use forma_model::{Appearance, MotionSpec, Size, TextRun};
use std::sync::Arc;
use std::{collections::BTreeMap, time::Duration};

#[derive(Clone, PartialEq)]
struct Properties {
    size: [forma_model::Size; 2],
    matrix: Affine2,
    opacity: u8,
    color: Option<u32>,
    appearance: Appearance,
    spans: Option<Arc<[Option<u32>]>>,
    text_identity: Option<u64>,
}
fn pose(matrix: Affine2) -> Option<Pose> {
    let [a, b, c, d, x, y] = matrix.coefficients();
    let sx = a.hypot(b);
    if sx < 1e-10 || (a * c + b * d).abs() > 1e-8 {
        return None;
    }
    Some(Pose {
        position: [x, y],
        scale: [sx, (a * d - b * c) / sx],
        radians: b.atan2(a),
    })
}
fn matrix(from: Affine2, to: Affine2, t: f64) -> Result<Affine2, EngineError> {
    if from == to || t == 1. {
        return Ok(to);
    }
    if t == 0. {
        return Ok(from);
    }
    if let (Some(a), Some(b)) = (pose(from), pose(to)) {
        return a.mix(b, t).transform();
    }
    let a = from.coefficients();
    let b = to.coefficients();
    Affine2::try_from(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t))
}
impl Properties {
    fn new<A>(view: &Node<A>, layer: Layer) -> Self {
        let spans = match &view.paint {
            Some(Paint::Text(text)) => Some(
                text.runs
                    .iter()
                    .map(|run| match run {
                        TextRun::Span(s) => s.color,
                        TextRun::Image(_) => None,
                    })
                    .collect(),
            ),
            _ => None,
        };
        Self {
            size: [view.style.width, view.style.height],
            matrix: layer.transform,
            opacity: layer.opacity,
            color: if spans.is_none() {
                view.paint.as_ref().and_then(Paint::color)
            } else {
                None
            },
            text_identity: if let Some(Paint::Text(text)) = &view.paint {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut hash = DefaultHasher::new();
                for run in &text.runs {
                    match run {
                        TextRun::Span(span) => (
                            &span.text,
                            &span.font,
                            span.size,
                            span.weight,
                            span.bold,
                            span.italic,
                            span.underline,
                            span.strikethrough,
                        )
                            .hash(&mut hash),
                        TextRun::Image(image) => image.hash(&mut hash),
                    }
                }
                Some(hash.finish())
            } else {
                None
            },
            appearance: view.style.appearance.clone(),
            spans,
        }
    }
    fn copy_property(&mut self, other: &Self, p: P) {
        match p {
            P::Value => (),
            P::Size => self.size = other.size,
            P::Opacity => self.opacity = other.opacity,
            P::Transform => self.matrix = other.matrix,
            P::Color => {
                self.text_identity = other.text_identity;
                self.color = other.color;
                self.spans.clone_from(&other.spans);
            }
            P::Background => self
                .appearance
                .background
                .clone_from(&other.appearance.background),
            P::Corners => self.appearance.corners = other.appearance.corners,
            P::Border => self.appearance.border = other.appearance.border,
            P::Shadow => self.appearance.shadow = other.appearance.shadow,
        }
    }
    fn changed(&self, other: &Self, p: P) -> bool {
        match p {
            P::Value => false,
            P::Size => self
                .size
                .into_iter()
                .zip(other.size)
                .any(|(a, b)| a != b && length_pair(a, b).is_some()),
            P::Opacity => self.opacity != other.opacity,
            P::Transform => self.matrix != other.matrix,
            P::Color => {
                self.text_identity == other.text_identity
                    && (self.color.zip(other.color).is_some_and(|(a, b)| a != b)
                        || self.spans != other.spans)
            }
            P::Background => {
                use forma_model::Gradient::{Linear, Radial};
                match (&self.appearance.background, &other.appearance.background) {
                    (Some(Background::Solid(a)), Some(Background::Solid(b))) => a != b,
                    (
                        Some(Background::Gradient(Linear { stops: a, .. })),
                        Some(Background::Gradient(Linear { stops: b, .. })),
                    )
                    | (
                        Some(Background::Gradient(Radial { stops: a, .. })),
                        Some(Background::Gradient(Radial { stops: b, .. })),
                    ) => a.len() == b.len() && a != b,
                    _ => false,
                }
            }
            P::Corners => self.appearance.corners != other.appearance.corners,
            P::Border => self
                .appearance
                .border
                .zip(other.appearance.border)
                .is_some_and(|(a, b)| a != b),
            P::Shadow => self
                .appearance
                .shadow
                .zip(other.appearance.shadow)
                .is_some_and(|(a, b)| a != b),
        }
    }
}
fn length_pair(a: Size, b: Size) -> Option<(u16, u16)> {
    let relative = |s| match s {
        Size::Percent(p) if p <= 100 => Some(u16::from(p) * 100),
        Size::BasisPoints(p) => Some(p.min(10000)),
        _ => None,
    };
    match (a, b) {
        (Size::Px(a), Size::Px(b)) => Some((a, b)),
        _ => Some((relative(a)?, relative(b)?)),
    }
}
const PROPS: [P; 8] = [
    P::Transform,
    P::Opacity,
    P::Color,
    P::Background,
    P::Corners,
    P::Border,
    P::Shadow,
    P::Size,
];
fn rgba(a: Rgba, b: Rgba, t: f64) -> Rgba {
    Rgba::rgba(
        Rgb(a.rgb_bits()).mix(Rgb(b.rgb_bits()), t).0,
        i32::from(a.alpha())
            .mix(i32::from(b.alpha()), t)
            .clamp(0, 255) as u8,
    )
}
fn channel(a: Option<u32>, b: Option<u32>, t: f64) -> Option<u32> {
    match (a, b) {
        (Some(x), Some(y)) => Some(Rgb(x).mix(Rgb(y), t).0),
        _ => b,
    }
}
// Velocity is measured in presentation units per second. Scale the analytic
// oscillator's time axis to the authored duration in both directions.
fn spring_sample(
    timing: forma_model::Motion,
    elapsed: f64,
    from: f64,
    to: f64,
    v: f64,
) -> Option<(f64, f64)> {
    let forma_model::Easing::Spring(s) = timing.easing else {
        return None;
    };
    let ms = f64::from(timing.duration_ms);
    if elapsed >= ms {
        return None;
    }
    let speed = s.seconds() * 1000. / ms;
    let (value, velocity) = s.advance(from, to, v / speed, elapsed * speed / 1000.);
    Some((value, velocity * speed))
}
// A travel sheet rises before the bulk of the movement, holds briefly, then
// settles. Retargeting carries the sampled fraction without restarting at rest.
fn travel_weight(motion: Motion, start: Duration, now: Duration, initial: f64) -> f64 {
    if motion.duration_ms == 0 {
        return 0.;
    }
    let t = now.saturating_sub(start).as_secs_f64() * 1000. / f64::from(motion.duration_ms);
    let smooth = |p: f64| {
        let p = p.clamp(0., 1.);
        p * p * (3. - 2. * p)
    };
    initial.mix(1., smooth(t / 0.35)) * (1. - smooth((t - 0.5) / 0.5))
}

fn travel_image(appearance: &Appearance) -> bool {
    matches!(&appearance.background, Some(Background::Image(image)) if image.source().pixels().is_some_and(forma_model::PixelImage::follows_travel))
}

struct Active {
    travel_start: f64,
    velocity: [f64; 3],
    from: Properties,
    starts: [Duration; PROPS.len()],
}
#[derive(Clone, Copy, Default)]
struct ClipClock {
    since: Duration,
    offset: Duration,
    sequence: u64,
    paused: bool,
    cancelled: bool,
    notified: bool,
}
impl ClipClock {
    fn elapsed(self, now: Duration) -> Duration {
        if self.paused {
            self.offset
        } else {
            self.offset.saturating_add(now.saturating_sub(self.since))
        }
    }
    fn apply(&mut self, now: Duration, spec: &MotionSpec) {
        use forma_model::AnimationCommand as Cmd;
        let Some(clip) = &spec.animation else { return };
        for &(seq, op) in &spec.requests {
            if seq <= self.sequence {
                continue;
            }
            self.sequence = seq;
            self.offset = self.elapsed(now);
            self.since = now;
            match op {
                Cmd::Pause => self.paused = true,
                Cmd::Resume => self.paused = false,
                Cmd::Replay => {
                    self.notified = false;
                    self.offset = Duration::ZERO;
                    self.cancelled = false;
                    self.paused = false;
                }
                Cmd::Seek(t) => {
                    self.offset = t.min(clip.length());
                    self.cancelled = false;
                }
                Cmd::Cancel => self.cancelled = true,
                Cmd::Finish => {
                    self.paused = true;
                    self.cancelled = clip.length() == Duration::MAX;
                    self.offset = clip.length();
                }
            }
        }
    }
}
#[derive(Clone, Copy)]
struct LayoutState {
    travel_start: f64,
    target: Rect,
    initial: Affine2,
    start: Duration,
    motion: forma_model::Motion,
    pivot: Option<[i32; 2]>,
}
impl LayoutState {
    fn playing(self, now: Duration) -> bool {
        self.initial != Affine2::IDENTITY
            && now.saturating_sub(self.start)
                < Duration::from_millis(self.motion.duration_ms.into())
    }
    fn transform(self, now: Duration) -> Result<Affine2, EngineError> {
        if !self.playing(now) {
            return Ok(Affine2::IDENTITY);
        }
        let t = self.motion.easing.apply(
            now.saturating_sub(self.start).as_secs_f64() * 1000.
                / f64::from(self.motion.duration_ms),
        );
        matrix(self.initial, Affine2::IDENTITY, t)
    }
    fn displayed(self, now: Duration) -> Result<[[f64; 2]; 2], EngineError> {
        let matrix = Layer {
            pivot: self.pivot,
            transform: self.transform(now)?,
            ..Default::default()
        }
        .matrix(self.target)?;
        // Layout only scales and translates. Rounding to integer bounds here
        // would grow the box on each interruption at a fractional position.
        let rect = self.target;
        let [sx, _, _, sy, ..] = matrix.coefficients();
        Ok([
            matrix.map([rect.left.into(), rect.top.into()]),
            [sx * f64::from(rect.width), sy * f64::from(rect.height)],
        ])
    }
}
#[derive(Clone)]
struct ValueTrack {
    start: Duration,
    from: f64,
    value: forma_model::Progress,
    timing: Motion,
}
impl ValueTrack {
    fn duration(&self) -> Duration {
        if self.value.timed() {
            self.value.remaining()
        } else {
            Duration::from_millis(self.timing.duration_ms.into())
        }
    }
    fn sample(&self, now: Duration) -> f64 {
        let elapsed = now.saturating_sub(self.start);
        if self.value.timed() {
            return self.value.sample(elapsed);
        }
        let to = self.value.sample(Duration::ZERO);
        if elapsed >= self.duration() {
            return to;
        }
        self.from
            .mix(
                to,
                self.timing
                    .easing
                    .apply(elapsed.as_secs_f64() / self.duration().as_secs_f64()),
            )
            .clamp(0., 1.)
    }
}
#[derive(Clone)]
struct Track {
    value: Option<Arc<ValueTrack>>,
    spec: Arc<MotionSpec>,
    to: Properties,
    // Only an active transition owns previous values.
    prior: Option<Arc<Active>>,
    end: Duration,
    clock: ClipClock,
    layout: Option<Arc<LayoutState>>,
    pivot: Option<[i32; 2]>,
    visible: bool,
    presence_start: Option<Duration>,
    interrupted: Option<Arc<(Affine2, u8)>>,
    reduced: bool,
}
impl Track {
    fn presence(&self) -> Option<(Duration, &forma_model::Animation)> {
        let clip = if self.visible {
            &self.spec.enter
        } else {
            &self.spec.exit
        };
        self.presence_start.zip(clip.as_deref())
    }
    fn next_change(&self, now: Duration) -> Option<Duration> {
        if self.visible
            && let Some(v) = &self.value
            && now < v.start.saturating_add(v.duration())
        {
            return Some(if self.reduced {
                Duration::from_secs(1).min(v.start.saturating_add(v.duration()).saturating_sub(now))
            } else {
                Duration::ZERO
            });
        }
        if self.reduced {
            return None;
        }
        let presence = self
            .presence()
            .and_then(|(start, a)| a.next_change(now.saturating_sub(start)));
        if !self.visible {
            return presence;
        }
        if self.layout.as_deref().is_some_and(|l| l.playing(now)) || now < self.end {
            return Some(Duration::ZERO);
        }
        let clip = self
            .spec
            .animation
            .as_ref()
            .filter(|_| !self.clock.paused && !self.clock.cancelled)
            .and_then(|a| a.next_change(self.clock.elapsed(now)));
        presence.into_iter().chain(clip).min()
    }
    fn playing(&self, now: Duration) -> bool {
        self.next_change(now).is_some()
    }
    fn translation_weight(&self, now: Duration) -> f64 {
        let Some(active) = &self.prior else { return 0. };
        if active.from.matrix.coefficients()[4..] == self.to.matrix.coefficients()[4..] {
            return 0.;
        }
        travel_weight(
            self.spec.timing(P::Transform),
            active.starts[0],
            now,
            active.travel_start,
        )
    }

    fn base(&self, now: Duration, layer_only: bool) -> Result<Properties, EngineError> {
        let mut out = if layer_only {
            Properties {
                size: self.to.size,
                matrix: self.to.matrix,
                opacity: self.to.opacity,
                spans: None,
                text_identity: None,
                color: None,
                appearance: Appearance::default(),
            }
        } else {
            self.to.clone()
        };
        let Some(active) = self.prior.as_deref().filter(|_| now < self.end) else {
            return Ok(out);
        };
        let from = &active.from;
        for (p, start) in PROPS.into_iter().zip(active.starts) {
            if layer_only && !matches!(p, P::Transform | P::Opacity) {
                continue;
            }
            let elapsed = now.saturating_sub(start).as_secs_f64() * 1000.;
            if !from.changed(&out, p) {
                continue;
            }
            let m = self.spec.timing(p);
            if elapsed >= f64::from(m.duration_ms) {
                continue;
            }
            let t = m.easing.apply(elapsed / f64::from(m.duration_ms));
            let a = &from.appearance;
            let b = &mut out.appearance;
            let mix = |x: u16, y: u16| i32::from(x).mix(i32::from(y), t).clamp(0, 65535) as u16;
            match p {
                P::Value => (),
                P::Size => {
                    for (a, b) in from.size.into_iter().zip(&mut out.size) {
                        if let Some((start, end)) = length_pair(a, *b) {
                            let v = mix(start, end);
                            *b = if matches!(a, Size::Px(_)) {
                                Size::Px(v)
                            } else {
                                Size::BasisPoints(v.min(10000))
                            };
                        }
                    }
                }
                P::Transform => {
                    let mut a = matrix(from.matrix, out.matrix, t)?.coefficients();
                    for axis in 0..2 {
                        if let Some((v, _)) = spring_sample(
                            m,
                            elapsed,
                            from.matrix.coefficients()[4 + axis],
                            out.matrix.coefficients()[4 + axis],
                            active.velocity[axis],
                        ) {
                            a[4 + axis] = v;
                        }
                    }
                    out.matrix = Affine2::try_from(a)?;
                }
                P::Opacity => {
                    out.opacity = spring_sample(
                        m,
                        elapsed,
                        from.opacity.into(),
                        out.opacity.into(),
                        active.velocity[2],
                    )
                    .map_or_else(
                        || mix(from.opacity.into(), out.opacity.into()).min(255) as u8,
                        |(v, _)| v.round() as u8,
                    )
                }
                P::Color => {
                    out.color = channel(from.color, out.color, t);
                    if let (Some(x), Some(y)) = (&from.spans, &mut out.spans)
                        && x.len() == y.len()
                    {
                        for (a, b) in x.iter().zip(Arc::make_mut(y)) {
                            *b = channel(*a, *b, t)
                        }
                    }
                }
                P::Background => match (&a.background, &mut b.background) {
                    (Some(Background::Solid(x)), Some(Background::Solid(y))) => {
                        *y = rgba(*x, *y, t)
                    }
                    (Some(Background::Gradient(x)), Some(Background::Gradient(y))) => {
                        use forma_model::Gradient::*;
                        if let (Linear { stops: x, .. }, Linear { stops: y, .. })
                        | (Radial { stops: x, .. }, Radial { stops: y, .. }) = (x, y)
                            && x.len() == y.len()
                        {
                            for (l, r) in x.iter().zip(y) {
                                r.offset = i32::from(l.offset)
                                    .mix(i32::from(r.offset), t.clamp(0., 1.))
                                    as u16;
                                r.color = rgba(Rgba(l.color), Rgba(r.color), t).0
                            }
                        }
                    }
                    _ => {}
                },
                P::Corners => {
                    let x = a.corners;
                    let y = &mut b.corners;
                    y.top_left = mix(x.top_left, y.top_left);
                    y.top_right = mix(x.top_right, y.top_right);
                    y.bottom_left = mix(x.bottom_left, y.bottom_left);
                    y.bottom_right = mix(x.bottom_right, y.bottom_right);
                }
                P::Border => {
                    if let (Some(x), Some(y)) = (a.border, &mut b.border) {
                        y.width = mix(x.width, y.width);
                        y.color = rgba(x.color, y.color, t)
                    }
                }
                P::Shadow => {
                    if let (Some(x), Some(y)) = (a.shadow, &mut b.shadow) {
                        y.color = rgba(x.color, y.color, t);
                        for (i, v) in y.offset.iter_mut().enumerate() {
                            *v = i32::from(x.offset[i])
                                .mix(i32::from(*v), t)
                                .clamp(-32768, 32767) as i16
                        }
                    }
                }
            }
        }
        Ok(out)
    }
    fn sample(&self, now: Duration, layer_only: bool) -> Result<Properties, EngineError> {
        let mut out = self.base(now, layer_only)?;
        if !self.reduced {
            let mut layer = Layer {
                transform: out.matrix,
                opacity: out.opacity,
                ..Default::default()
            };
            if let Some((start, clip)) = self.presence() {
                let elapsed = now.saturating_sub(start);
                if elapsed < clip.length() {
                    clip.sample(elapsed, &mut layer)?;
                }
            }
            if let Some(clip) = &self.spec.animation
                && self.visible
                && !self.clock.cancelled
            {
                let elapsed = self.clock.elapsed(now);
                if self.clock.paused || elapsed < clip.length() {
                    clip.sample(elapsed, &mut layer)?;
                }
            }
            if let Some(initial) = &self.interrupted
                && let Some((start, clip)) = self.presence()
            {
                let elapsed = now.saturating_sub(start);
                if elapsed < clip.length() {
                    let t = elapsed.as_secs_f64() / clip.length().as_secs_f64();
                    let mut first = Layer {
                        transform: out.matrix,
                        opacity: out.opacity,
                        ..Default::default()
                    };
                    clip.sample(Duration::ZERO, &mut first)?;
                    let adjust = |a: f64, b: f64, c: f64| a + (b - c) * (1. - t);
                    let a = layer.transform.coefficients();
                    let b = initial.0.coefficients();
                    let c = first.transform.coefficients();
                    layer.transform =
                        Affine2::try_from(std::array::from_fn(|i| adjust(a[i], b[i], c[i])))?;
                    layer.opacity = adjust(
                        layer.opacity.into(),
                        initial.1.into(),
                        first.opacity.into(),
                    )
                    .round() as u8;
                }
            }
            if let Some(layout) = &self.layout {
                layer.transform = layer.transform.then(layout.transform(now)?)?;
            }
            if !layer_only && travel_image(&self.to.appearance) {
                let weight = if let Some(layout) = &self.layout
                    && layout.playing(now)
                {
                    travel_weight(layout.motion, layout.start, now, layout.travel_start)
                } else {
                    self.translation_weight(now)
                };
                if let Some(Background::Image(image)) = &mut out.appearance.background {
                    image.sample_travel(weight);
                }
            }
            out.matrix = layer.transform;
            out.opacity = layer.opacity;
        }
        Ok(out)
    }
}

/// Actual responsive widths from layout. Static trees allocate no map entries.
#[derive(Default, Clone)]
pub struct MotionLayout {
    widths: BTreeMap<String, i32>,
}
impl MotionLayout {
    /// Whether a declaration needs measurement before establishing tracks.
    pub fn required<A>(node: &Node<A>) -> bool {
        !node.variants.is_empty() || node.children.iter().any(Self::required)
    }
    /// Capture the responsive decisions of the destination layout.
    /// # Errors
    /// Propagates invalid layout or missing text resources.
    pub fn measure(
        engine: &forma_layout::Engine<'_>,
        node: &Node,
        profile: forma_model::Profile,
    ) -> Result<Self, EngineError> {
        if !Self::required(node) {
            return Ok(Self::default());
        }
        Ok(Self {
            widths: engine.responsive_widths(node, profile)?,
        })
    }
    fn width<A>(&self, node: &Node<A>) -> i32 {
        self.widths.get(&node.key).copied().unwrap_or_default()
    }
}
/// Time-dependent paints in the active declaration. Rates are deduplicated once.
#[derive(Clone, Default)]
pub struct MotionPlan {
    rates: Vec<forma_model::Playback>,
    effect: bool,
}
impl MotionPlan {
    /// Gather only active sprite sheets and client-side materials.
    pub fn new<A>(root: &Node<A>, scope: &MotionLayout) -> Self {
        let mut plan = Self::default();
        plan.visit(root, scope);
        plan.rates.sort_unstable();
        plan.rates.dedup();
        plan
    }
    fn visit<A>(&mut self, root: &Node<A>, scope: &MotionLayout) {
        let node = root.resolve(scope.width(root));
        if root.layer.is_some_and(|l| !l.visible) || node.layer.is_some_and(|l| !l.visible) {
            return;
        }
        self.rates
            .extend(node.image_sources().filter_map(|s| s.animation()));
        for draw in node.local_draws() {
            self.effect |= draw.effect.animated();
        }
        for child in &node.children {
            self.visit(child, scope);
        }
    }
    /// Client materials need local redraws only in software preview.
    pub fn client_motion(&self) -> bool {
        self.effect
    }
    /// Time to the first nanosecond belonging to a different sprite frame.
    pub fn next_image(&self, now: Duration) -> Option<Duration> {
        self.rates.iter().map(|rate| rate.sample(now).1).min()
    }
}

type Passive = Node<std::convert::Infallible>;
#[derive(Clone)]
struct Snapshot {
    content: Arc<Passive>,
    clip: Arc<forma_model::Animation>,
    bounds: Option<Rect>,
}
#[derive(Clone)]
struct Outgoing {
    snapshot: Snapshot,
    start: Duration,
}

// Retain drawing data only. Neither action values nor hover content cross a removal.
fn passive<A>(node: &Node<A>) -> Passive {
    let mut result = Node::new(&node.key);
    result.style = node.style.clone();
    result.paint = node.paint.clone();
    result.draws = node.draws.clone();
    result.foregrounds = node.foregrounds.clone();
    result.layer = node.layer;
    result.hit_shape = node.hit_shape.clone();
    result.children = node.children.iter().map(passive).collect();
    result.variants = node
        .variants
        .iter()
        .map(|(w, v)| (*w, passive(v)))
        .collect();
    result
}

/// Transition state local to one mount. Keys are shared by ordinary siblings.
/// Each selected responsive alternative has an independent key space.
#[derive(Clone, Default)]
pub struct Tracks {
    // A replacement branch can reuse a layer key without declaring a
    // transition of its own. Only layout knows which key is active.
    responsive: bool,
    listeners: bool,
    has_exit_spec: bool,
    has_layout_spec: bool,
    snapshots: BTreeMap<String, Snapshot>,
    outgoing: Vec<Outgoing>,
    layers: BTreeMap<String, Track>,
    branches: BTreeMap<String, Branch>,
}

// Only one branch can be active per owner. A breakpoint survives reordering.
#[derive(Clone)]
struct Branch {
    breakpoint: u16,
    tracks: Tracks,
}

impl Tracks {
    /// Start changed properties using the default HUD layout.
    /// For other surface constraints use [Self::retarget_in].
    ///
    /// # Errors
    ///
    /// Propagates errors while sampling the previous transforms at the new start time.
    pub fn retarget<A: Clone>(
        &self,
        view: &Node<A>,
        now: Duration,
        reduced: bool,
    ) -> Result<Self, EngineError> {
        let layout = if MotionLayout::required(view) {
            let indexed = forma_model::Resolved::from(view.clone());
            MotionLayout::measure(
                &forma_layout::Engine::default(),
                indexed.tree(),
                forma_model::Profile::new(forma_model::CANVAS_WIDTH, forma_model::CANVAS_HEIGHT),
            )?
        } else {
            MotionLayout::default()
        };
        self.retarget_in(view, now, reduced, &layout)
    }

    /// Bind tracks to the measured destination layout.
    /// # Errors
    /// Returns an error for invalid interpolated transforms.
    pub fn retarget_in<A>(
        &self,
        view: &Node<A>,
        now: Duration,
        reduced: bool,
        scope: &MotionLayout,
    ) -> Result<Self, EngineError> {
        let mut next = Self::default();
        next.collect(self, view, now, reduced, scope)?;
        if !reduced {
            next.capture(self, view, now)?;
        }
        Ok(next)
    }

    /// Stage terminal events on a candidate state. Commit it only with the matching frame.
    pub fn collect_events<A>(
        &mut self,
        view: &Node<A>,
        now: Duration,
        mut emit: impl FnMut(&A, forma_model::AnimationOutcome),
    ) {
        if !self.listeners && self.branches.is_empty() {
            return;
        }
        self.visit_events(view, now, &mut emit);
    }
    fn visit_events<A>(
        &mut self,
        view: &Node<A>,
        now: Duration,
        emit: &mut impl FnMut(&A, forma_model::AnimationOutcome),
    ) {
        if let Some(action) = &view.animation_action
            && let Some(t) = self.layers.get_mut(&view.key)
            && !t.clock.notified
            && t.visible
            && let Some(clip) = &t.spec.animation
        {
            let cancelled = t.clock.cancelled;
            if cancelled
                || (clip.length() != Duration::MAX
                    && (t.reduced || t.clock.elapsed(now) >= clip.length()))
            {
                t.clock.notified = true;
                emit(
                    action,
                    if cancelled {
                        forma_model::AnimationOutcome::Cancelled
                    } else {
                        forma_model::AnimationOutcome::Finished
                    },
                );
            }
        }
        if !self.branches.contains_key(&view.key) {
            for child in &view.children {
                self.visit_events(child, now, emit);
            }
        }
        if let Some(branch) = self.branches.get_mut(&view.key)
            && let Some((_, selected)) = view
                .variants
                .iter()
                .rev()
                .find(|v| v.0 == branch.breakpoint)
        {
            branch.tracks.visit_events(selected, now, emit);
        }
    }

    /// Whether a replacement without motion declarations can still start an exit.
    pub fn has_exits(&self) -> bool {
        !self.snapshots.is_empty()
            || !self.outgoing.is_empty()
            || self.branches.values().any(|b| b.tracks.has_exits())
    }

    fn capture<A>(&mut self, old: &Self, root: &Node<A>, now: Duration) -> Result<(), EngineError> {
        if !old.has_exits() && !self.has_exit_spec {
            return Ok(());
        }
        let mut present = std::collections::HashSet::new();
        let mut stack = vec![(root, false)];
        while let Some((node, covered)) = stack.pop() {
            present.insert(node.key.as_str());
            let mut covered = covered || node.layer.is_some_and(|l| !l.visible);
            if !covered
                && let Some(track) = self.layers.get(&node.key)
                && let Some(clip) = &track.spec.exit
            {
                self.snapshots.insert(
                    node.key.clone(),
                    Snapshot {
                        content: Arc::new(passive(node)),
                        clip: Arc::clone(clip),
                        bounds: None,
                    },
                );
                covered = true;
            }
            if !self.branches.contains_key(&node.key) {
                stack.extend(node.children.iter().map(|child| (child, covered)));
            }
        }
        for (key, snapshot) in &old.snapshots {
            if !present.contains(key.as_str()) && snapshot.bounds.is_some() {
                let mut snapshot = snapshot.clone();
                let node = Arc::make_mut(&mut snapshot.content);
                old.sample_node(node, now)?;
                self.outgoing.push(Outgoing {
                    snapshot,
                    start: now,
                });
            }
        }
        if self.outgoing.is_empty() {
            self.outgoing.extend(
                old.outgoing
                    .iter()
                    .filter(|old| {
                        !present.contains(old.snapshot.content.key.as_str())
                            && now.saturating_sub(old.start) < old.snapshot.clip.length()
                    })
                    .cloned(),
            );
        }
        Ok(())
    }
    fn collect<A>(
        &mut self,
        old: &Self,
        node: &Node<A>,
        now: Duration,
        reduced: bool,
        scope: &MotionLayout,
    ) -> Result<(), EngineError> {
        if node.transition.is_none() && node.children.is_empty() && node.variants.is_empty() {
            return Ok(());
        }
        let width = scope.width(node);
        let selected_index = node.variant_index(width);
        let base = selected_index.is_none();
        let selected_layer = selected_index.and_then(|i| node.variants[i].1.resolve(width).layer);
        if selected_layer.is_none()
            && let (Some(spec), Some(layer)) = (&node.transition, node.layer)
        {
            let reduced = reduced || spec.reduced;
            self.listeners |= node.animation_action.is_some();
            self.has_exit_spec |= spec.exit.is_some();
            self.has_layout_spec |= !reduced && spec.layout.is_some();
            let to = Properties::new(node, layer);
            let prev = old.layers.get(&node.key);
            let track = if let Some(prev) = prev
                && prev.to == to
                && prev.spec == *spec
                && prev.pivot == layer.pivot
                && prev.visible == layer.visible
                && prev.reduced == reduced
            {
                let mut track = prev.clone();
                if now >= track.end {
                    track.prior = None
                }
                track
            } else {
                let from = prev
                    .filter(|_| !reduced)
                    .map(|p| p.base(now, false))
                    .transpose()?;
                let mut end = now;
                let prior = from.and_then(|mut from| {
                    let mut starts = [now; PROPS.len()];
                    let mut velocity = [0.; 3];
                    if let Some(previous) = prev
                        && let Some(active) = &previous.prior
                    {
                        for (axis, value) in velocity.iter_mut().enumerate() {
                            let (p, i, a, b) = if axis < 2 {
                                (
                                    P::Transform,
                                    0,
                                    active.from.matrix.coefficients()[4 + axis],
                                    previous.to.matrix.coefficients()[4 + axis],
                                )
                            } else {
                                (
                                    P::Opacity,
                                    1,
                                    f64::from(active.from.opacity),
                                    f64::from(previous.to.opacity),
                                )
                            };
                            let dt = now.saturating_sub(active.starts[i]).as_secs_f64() * 1000.;
                            *value = if !previous.to.changed(&to, p)
                                && previous.spec.timing(p) == spec.timing(p)
                            {
                                active.velocity[axis]
                            } else {
                                spring_sample(
                                    previous.spec.timing(p),
                                    dt,
                                    a,
                                    b,
                                    active.velocity[axis],
                                )
                                .map_or(0., |(_, v)| v)
                            };
                        }
                    }
                    for (i, (p, start)) in PROPS.into_iter().zip(&mut starts).enumerate() {
                        let timing = spec.timing(p);
                        if let Some(prev) = prev
                            && let Some(active) = &prev.prior
                            && !prev.to.changed(&to, p)
                            && prev.spec.timing(p) == timing
                        {
                            *start = active.starts[i];
                            from.copy_property(&active.from, p);
                        }
                        if from.changed(&to, p) {
                            end =
                                end.max(start.saturating_add(Duration::from_millis(
                                    timing.duration_ms.into(),
                                )));
                        }
                    }
                    (end > now).then(|| {
                        let travel_start = prev.map_or(0., |old| {
                            if let Some(active) = &old.prior
                                && starts[0] == active.starts[0]
                            {
                                active.travel_start
                            } else {
                                old.translation_weight(now)
                            }
                        });
                        Arc::new(Active {
                            travel_start,
                            from,
                            starts,
                            velocity,
                        })
                    })
                });
                let mut clock = prev
                    .filter(|p| {
                        p.reduced == reduced
                            && p.visible
                            && layer.visible
                            && p.spec.animation == spec.animation
                    })
                    .map_or_else(
                        || ClipClock {
                            since: now,
                            ..Default::default()
                        },
                        |p| p.clock,
                    );
                clock.apply(now, spec);
                let presence_start = if reduced {
                    None
                } else if let Some(prev) = prev.filter(|p| p.visible == layer.visible && !p.reduced)
                {
                    prev.presence_start
                } else if layer.visible || prev.is_some_and(|p| p.visible) {
                    Some(now)
                } else {
                    None
                };
                let interrupted = match prev {
                    Some(p)
                        if !reduced
                            && !p.reduced
                            && p.visible != layer.visible
                            && p.presence().is_some_and(|(start, clip)| {
                                now.saturating_sub(start) < clip.length()
                            }) =>
                    {
                        let sample = p.sample(now, true)?;
                        Some(Arc::new((sample.matrix, sample.opacity)))
                    }
                    Some(p) if !reduced && p.visible == layer.visible => p.interrupted.clone(),
                    _ => None,
                };
                let value = spec.value.as_ref().map(|v| {
                    let previous = prev.and_then(|p| p.value.as_ref());
                    if let Some(last) = previous
                        && last.value == v.progress
                        && (v.progress.timed()
                            || now >= last.start.saturating_add(last.duration())
                            || (!reduced && spec.timing(P::Value) == last.timing))
                    {
                        return Arc::clone(last);
                    }
                    let timing = if reduced || previous.is_none_or(|p| p.value.timed()) {
                        Motion::immediate()
                    } else {
                        spec.timing(P::Value)
                    };
                    Arc::new(ValueTrack {
                        start: if v.progress.timed() {
                            v.progress.anchor().unwrap_or(now)
                        } else {
                            now
                        },
                        from: previous.map_or(0., |p| p.sample(now)),
                        value: v.progress,
                        timing,
                    })
                });
                Track {
                    value,
                    interrupted,
                    spec: Arc::clone(spec),
                    to,
                    prior,
                    end,
                    clock,
                    layout: prev
                        .filter(|_| !reduced && spec.layout.is_some())
                        .and_then(|p| p.layout.clone()),
                    pivot: layer.pivot,
                    presence_start,
                    visible: layer.visible,
                    reduced,
                }
            };
            let mut track = track;
            if !reduced && let Some(shared) = &spec.shared_element {
                if self
                    .layers
                    .values()
                    .any(|t| t.spec.shared_element.as_ref() == Some(shared))
                {
                    return Err(EngineError::Field(format!(
                        "duplicate shared element {shared}"
                    )));
                }
                track.layout = old
                    .layers
                    .values()
                    .find(|t| t.spec.shared_element.as_ref() == Some(shared))
                    .and_then(|t| t.layout.clone());
            }
            self.layers.insert(node.key.clone(), track);
        }

        if node.layer.is_some_and(|l| !l.visible) || selected_layer.is_some_and(|l| !l.visible) {
            return Ok(());
        }
        if base {
            for child in &node.children {
                self.collect(old, child, now, reduced, scope)?;
            }
        }
        if node.variants.is_empty() {
            return Ok(());
        }

        // Each branch starts a key space, including for its ordinary descendants.
        // Use the breakpoint itself so reordering declarations preserves motion.
        self.responsive |= !node.variants.is_empty();
        if let Some(i) = selected_index {
            let (breakpoint, selected) = &node.variants[i];
            let empty = Self::default();
            let prior = old
                .branches
                .get(&node.key)
                .filter(|b| b.breakpoint == *breakpoint)
                .map_or(&empty, |b| &b.tracks);
            let mut tracks = Self::default();
            tracks.collect(prior, selected, now, reduced, scope)?;
            if !reduced {
                tracks.capture(prior, selected, now)?;
            }
            self.has_layout_spec |= tracks.needs_layout();
            self.branches.insert(
                node.key.clone(),
                Branch {
                    breakpoint: *breakpoint,
                    tracks,
                },
            );
        }
        Ok(())
    }

    fn is_empty(&self) -> bool {
        self.layers.is_empty() && self.branches.is_empty() && self.outgoing.is_empty()
    }

    /// Whether the host needs to bind layout boxes after measuring a new declaration.
    pub fn needs_layout(&self) -> bool {
        !self.snapshots.is_empty() || self.has_layout_spec
    }
    // Only active width alternatives contribute to the owning layout. Index
    // their opted-in layers once instead of scanning all boxes per branch.
    fn branch_layouts<'a>(
        branches: &'a mut BTreeMap<String, Branch>,
        layers: &mut std::collections::HashMap<&'a str, &'a mut Track>,
        snapshots: &mut std::collections::HashMap<&'a str, &'a mut Snapshot>,
    ) {
        for branch in branches.values_mut() {
            if !branch.tracks.needs_layout() {
                continue;
            }
            Self::branch_layouts(&mut branch.tracks.branches, layers, snapshots);
            for (key, snap) in &mut branch.tracks.snapshots {
                snapshots.insert(key, snap);
            }
            for (key, track) in &mut branch.tracks.layers {
                if track.spec.layout.is_some() && !track.reduced {
                    layers.insert(key, track);
                }
            }
        }
    }
    /// Resolve opt-in geometry transitions from untransformed published layout boxes.
    /// # Errors
    /// Rejects unrepresentable geometry before the patch is published.
    pub fn bind_layout(
        &mut self,
        boxes: &[forma_projection::BoxInfo],
        now: Duration,
    ) -> Result<crate::FramePatch, EngineError> {
        let mut patch = crate::FramePatch::default();
        if !self.needs_layout() {
            return Ok(patch);
        }
        let mut variants = std::collections::HashMap::new();
        let mut snapshots = std::collections::HashMap::new();
        Self::branch_layouts(&mut self.branches, &mut variants, &mut snapshots);
        for area in boxes {
            if let Some(snapshot) = snapshots
                .remove(area.key.as_str())
                .or_else(|| self.snapshots.get_mut(&area.key))
            {
                snapshot.bounds = Some(area.bounds);
            }
            let Some(track) = variants
                .remove(area.key.as_str())
                .or_else(|| self.layers.get_mut(&area.key))
            else {
                continue;
            };
            let Some(motion) = track.spec.layout else {
                continue;
            };
            let target = area.bounds;
            if track.reduced || !track.visible || target.width <= 0 || target.height <= 0 {
                track.layout = None;
                continue;
            }
            if track.layout.as_deref().is_some_and(|old| {
                old.target == target
                    && old.pivot == track.pivot
                    && (old.motion == motion || !old.playing(now))
            }) {
                continue;
            }
            let mut initial = Affine2::IDENTITY;
            if let Some(previous) = &track.layout
                && motion.duration_ms != 0
            {
                let [origin, size] = previous.displayed(now)?;
                let axis = |axis: usize, new: i32, extent: i32| {
                    let scale = size[axis] / f64::from(extent);
                    let pivot = track
                        .pivot
                        .map_or_else(|| f64::from(extent) / 2., |v| f64::from(v[axis]));
                    (scale, origin[axis] - f64::from(new) + (scale - 1.) * pivot)
                };
                let (sx, x) = axis(0, target.left, target.width);
                let (sy, y) = axis(1, target.top, target.height);
                initial = Affine2::try_from([sx, 0., 0., sy, x, y])?;
            }
            let changed = track.layout.is_some();
            let travel_start = track
                .layout
                .as_deref()
                .filter(|old| old.playing(now))
                .map_or(0., |old| {
                    travel_weight(old.motion, old.start, now, old.travel_start)
                });
            track.layout = Some(Arc::new(LayoutState {
                travel_start,
                target,
                initial,
                start: now,
                motion,
                pivot: track.pivot,
            }));
            if changed {
                patch = patch.transform(&area.key, track.sample(now, true)?.matrix);
            }
        }
        Ok(patch)
    }
    /// Release completed interpolation sources after a successful frame publication.
    /// Target values remain available for the next retarget.
    pub fn settle(&mut self, now: Duration) {
        self.outgoing
            .retain(|o| now.saturating_sub(o.start) < o.snapshot.clip.length());
        for track in self.layers.values_mut() {
            if now >= track.end {
                track.prior = None;
            }
            if track
                .presence()
                .is_some_and(|(start, clip)| now.saturating_sub(start) >= clip.length())
            {
                track.presence_start = None;
                track.interrupted = None;
            }
        }
        for branch in self.branches.values_mut() {
            branch.tracks.settle(now);
        }
    }

    /// Paused clips and clocks retain their last sample even after scheduling stops.
    pub fn retains_sample(&self) -> bool {
        self.layers.values().any(|t| {
            t.visible
                && (t.value.as_ref().is_some_and(|v| v.value.timed())
                    || (!t.reduced && t.clock.paused && !t.clock.cancelled))
        }) || self.branches.values().any(|b| b.tracks.retains_sample())
    }

    pub(crate) fn segment(&self, key: &str, now: Duration) -> Option<(f64, f64, u8)> {
        if !self.branches.is_empty()
            || !self.outgoing.is_empty()
            || self.layers.iter().any(|(k, t)| k != key && t.playing(now))
        {
            return None;
        }
        let track = self.layers.get(key)?;
        if track.reduced
            || track.spec.animation.is_some()
            || track.presence().is_some()
            || track.layout.is_some()
            || now < track.end
        {
            return None;
        }
        let v = track.value.as_ref()?;
        if !v.value.timed() || now < v.start {
            return None;
        }
        let remaining = v.duration().saturating_sub(now.saturating_sub(v.start));
        let ticks = (remaining.as_millis() / 50).min(16) as u8;
        if ticks < 2 {
            return None;
        }
        Some((
            v.sample(now),
            v.sample(now + Duration::from_millis(50 * u64::from(ticks))),
            ticks,
        ))
    }

    /// Earliest visual change across active branches and outgoing drawings.
    pub fn next_change(&self, now: Duration) -> Option<Duration> {
        self.outgoing
            .iter()
            .filter_map(|o| o.snapshot.clip.next_change(now.saturating_sub(o.start)))
            .chain(self.layers.values().filter_map(|t| t.next_change(now)))
            .chain(
                self.branches
                    .values()
                    .filter_map(|b| b.tracks.next_change(now)),
            )
            .min()
    }
    /// Whether any transition still needs frames at this time.
    pub fn playing(&self, now: Duration) -> bool {
        self.next_change(now).is_some()
    }

    /// Sample retained transforms, opacity, solid surfaces and value paint without traversing the
    /// declaration. Branches have separate key spaces and require full sampling.
    ///
    /// # Errors
    ///
    /// Returns an error if an interpolated transform cannot be represented.
    pub fn patch(&self, now: Duration) -> Result<Option<crate::FramePatch>, EngineError> {
        if self.responsive || !self.branches.is_empty() || !self.outgoing.is_empty() {
            return Ok(None);
        }
        let mut patch = crate::FramePatch::default();
        for (key, track) in &self.layers {
            if !track.visible {
                if track.spec.exit.is_some() {
                    return Ok(None);
                }
                continue;
            }
            if let (Some(v), Some(p)) = (&track.value, &track.spec.value) {
                let Some(paint) = p.paint else {
                    return Ok(None);
                };
                patch = patch.redraw(key, paint.record(v.sample(now)));
            }
            if track.prior.is_none()
                && track.layout.is_none()
                && track.spec.enter.is_none()
                && track.spec.animation.is_none()
            {
                continue;
            }
            if track.prior.as_ref().is_some_and(|v| {
                v.from.size != track.to.size
                    || v.from.color != track.to.color
                    || v.from.spans != track.to.spans
            }) {
                return Ok(None);
            }
            let travel = travel_image(&track.to.appearance);
            let repaint = track
                .prior
                .as_ref()
                .filter(|v| v.from.appearance != track.to.appearance);
            let sampled = track.sample(now, !travel && repaint.is_none())?;
            if travel {
                patch.travel_frame(key, sampled.appearance);
            } else if let Some(active) = repaint
                && !patch.surface(key, &active.from.appearance, &sampled.appearance)
            {
                return Ok(None);
            }
            patch = patch
                .transform(key, sampled.matrix)
                .opacity(key, sampled.opacity);
        }
        Ok(Some(patch))
    }

    /// Apply the interpolated properties to a fresh declaration.
    ///
    /// # Errors
    ///
    /// Reports an invalid transform on any sampled layer or variant.
    pub fn sample<A>(&self, view: &mut Node<A>, now: Duration) -> Result<(), EngineError> {
        self.sample_node(view, now)?;
        for outgoing in &self.outgoing {
            let snapshot = &outgoing.snapshot;
            let elapsed = now.saturating_sub(outgoing.start);
            if elapsed >= snapshot.clip.length() {
                continue;
            }
            let Some(rect) = snapshot.bounds else {
                continue;
            };
            let (Ok(left), Ok(top), Ok(w), Ok(h)) = (
                i16::try_from(rect.left - i32::from(view.style.padding.left)),
                i16::try_from(rect.top - i32::from(view.style.padding.top)),
                u16::try_from(rect.width),
                u16::try_from(rect.height),
            ) else {
                continue;
            };
            let mut node = (*snapshot.content)
                .clone()
                .into_node()
                .scoped("__forma_exit")
                .size(w, h)
                .position(forma_model::Position::Fixed(left, top));
            node.style.margin = Default::default();
            let layer = node.layer.get_or_insert_default();
            layer.draw_only = true;
            snapshot.clip.sample(elapsed, layer)?;
            view.children.push(node);
        }
        Ok(())
    }

    fn sample_node<A>(&self, view: &mut Node<A>, now: Duration) -> Result<(), EngineError> {
        if self.is_empty() {
            return Ok(());
        }
        if let Some(track) = self.layers.get(&view.key)
            && let Some(layer) = &mut view.layer
        {
            if !track.visible && track.playing(now) {
                layer.visible = true;
                layer.draw_only = true;
                view.state.availability = forma_model::Availability::Disabled;
            }
            let value = track.sample(now, false)?;
            [view.style.width, view.style.height] = value.size;
            if let (Some(v), Some(p)) = (&track.value, &track.spec.value) {
                if let Some(paint) = p.paint {
                    view.draws = paint.record(v.sample(now)).0;
                } else {
                    view.style.width = Size::BasisPoints((v.sample(now) * 10000.).round() as u16);
                }
            }
            layer.transform = value.matrix;
            layer.opacity = value.opacity;
            view.style.appearance = value.appearance;
            if let (Some(Paint::Text(text)), Some(colors)) = (&mut view.paint, value.spans) {
                for (run, color) in text.runs.iter_mut().zip(colors.iter()) {
                    if let TextRun::Span(span) = run {
                        span.color = *color
                    }
                }
            }
            if let (Some(paint), Some(color)) = (&mut view.paint, value.color) {
                paint.tint(color);
            }
        }
        if !self.branches.contains_key(&view.key) {
            for child in &mut view.children {
                self.sample_node(child, now)?;
            }
        }
        if let Some(branch) = self.branches.get(&view.key)
            && let Some((_, selected)) = view
                .variants
                .iter_mut()
                .rev()
                .find(|v| v.0 == branch.breakpoint)
        {
            branch.tracks.sample(selected, now)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
