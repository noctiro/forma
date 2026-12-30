//! Runtime screen presentation, independent of layout and glyph caches.
use crate::{SurfaceSpec, Viewer};
use forma_model::{PostEffectId, ThemePreferences};
use forma_post::PostEffect;

/// Ordered client effects. A given resource is applied at most once.
#[derive(Default, Clone, Debug, Eq, PartialEq)]
pub struct PostEffects(smallvec::SmallVec<[PostEffectId; 2]>);

impl FromIterator<PostEffectId> for PostEffects {
    fn from_iter<T: IntoIterator<Item = PostEffectId>>(iter: T) -> Self {
        let mut effects = Self::default();
        for id in iter {
            if !effects.0.contains(&id) {
                effects.0.push(id);
            }
        }
        effects
    }
}

impl PostEffects {
    /// Execution order, starting with the effect that reads the scene.
    pub fn as_slice(&self) -> &[PostEffectId] {
        &self.0
    }
}

/// Per-connection inputs for choosing a screen's visual effects.
#[derive(Clone, Copy)]
pub struct ScreenContext<'a> {
    /// The current player and login.
    pub viewer: Viewer,
    /// The same preferences used to resolve the view.
    pub preferences: &'a ThemePreferences,
    /// Effective constraints after applying the selected theme and host settings.
    pub accessibility: forma_model::Accessibility,
}

/// A selected resource. Ordering callbacks may permute the active slice.
pub struct ActiveEffect<'a>(&'a PostEffectId);
impl ActiveEffect<'_> {
    /// Registered effect identifier.
    pub fn id(&self) -> &PostEffectId {
        self.0
    }
}
type Predicate<S> = dyn Fn(crate::Read<'_, S>, ScreenContext<'_>) -> bool + Send + Sync;
type Order<S> =
    dyn Fn(crate::Read<'_, S>, ScreenContext<'_>, &mut [ActiveEffect<'_>]) + Send + Sync;
pub(crate) struct EffectSelection<S> {
    pub(crate) layers: Vec<(PostEffect, Option<Box<Predicate<S>>>)>,
    order: Option<Box<Order<S>>>,
}
impl<S> EffectSelection<S> {
    pub(crate) fn resolve(&self, state: crate::Read<'_, S>, ctx: ScreenContext<'_>) -> PostEffects {
        let mut active = smallvec::SmallVec::<[ActiveEffect; 2]>::new();
        for (effect, test) in &self.layers {
            if test.as_ref().is_none_or(|f| f(state, ctx))
                && !active.iter().any(|a| a.id() == effect.id())
            {
                active.push(ActiveEffect(effect.id()));
            }
        }
        if let Some(order) = &self.order {
            order(state, ctx, &mut active)
        }
        PostEffects(active.into_iter().map(|a| a.0.clone()).collect())
    }
}

/// Options available only to foreground screens. A plain screen name uses no effects.
#[must_use]
pub struct ScreenSpec<S> {
    pub(crate) surface: SurfaceSpec,
    pub(crate) effects: Option<Box<EffectSelection<S>>>,
}

impl<S, T: Into<SurfaceSpec>> From<T> for ScreenSpec<S> {
    fn from(surface: T) -> Self {
        Self::new(surface)
    }
}

impl<S> ScreenSpec<S> {
    /// Attach presentation options to a name or memoized surface.
    pub fn new(surface: impl Into<SurfaceSpec>) -> Self {
        Self {
            surface: surface.into(),
            effects: None,
        }
    }

    fn selection(&mut self) -> &mut EffectSelection<S> {
        self.effects.get_or_insert_with(|| {
            Box::new(EffectSelection {
                layers: Vec::new(),
                order: None,
            })
        })
    }
    /// Append always active effects in declaration order.
    pub fn post_effects(mut self, effects: impl IntoIterator<Item = PostEffect>) -> Self {
        self.selection()
            .layers
            .extend(effects.into_iter().map(|e| (e, None)));
        self
    }
    /// Register an effect and evaluate its visibility for each presentation.
    pub fn post_effect_if(
        mut self,
        effect: PostEffect,
        test: impl Fn(crate::Read<'_, S>, ScreenContext<'_>) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.selection().layers.push((effect, Some(Box::new(test))));
        self
    }
    /// Reorder the visible, deduplicated effects before presentation.
    pub fn order_post_effects(
        mut self,
        order: impl Fn(crate::Read<'_, S>, ScreenContext<'_>, &mut [ActiveEffect<'_>])
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.selection().order = Some(Box::new(order));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionId, PlayerId, Program};

    #[test]
    fn screen_policy_combines_theme_player_and_host_without_changing_preferences() {
        use forma_model::{Accessibility, MotionSettings, Theme};
        let app: Program<(), ()> = Program::new(|| (), |_, _, _| ()).theme_preset(
            "still",
            Theme::dark().with_motion(MotionSettings::immediate()),
        );
        let viewer = Viewer {
            player: PlayerId(1),
            connection: ConnectionId(4),
        };
        let prefs = ThemePreferences::preset("still");
        let ctx = ScreenContext {
            viewer,
            preferences: &prefs,
            accessibility: app
                .resolve_theme(&prefs)
                .accessible(&Accessibility {
                    high_contrast: true,
                    ..Default::default()
                })
                .accessibility(),
        };
        assert!(ctx.accessibility.reduced_motion && ctx.accessibility.high_contrast);
        assert_eq!(ctx.preferences.accessibility, Accessibility::default());
        let mut missing = ThemePreferences::preset("missing");
        missing.accessibility.reduced_motion = true;
        assert!(app.resolve_theme(&missing).accessibility().reduced_motion);
        assert!(
            !app.resolve_theme(&ThemePreferences::default())
                .accessibility()
                .reduced_motion
        );
    }

    #[test]
    fn per_viewer_selection_is_independent_of_the_memoized_view() {
        const A: PostEffectId = PostEffectId::new("test:a");
        const B: PostEffectId = PostEffectId::new("test:b");
        let spec = ScreenSpec::new(SurfaceSpec::memoized("menu"))
            .post_effects([
                PostEffect::external("test:a"),
                PostEffect::external("test:b"),
                PostEffect::external("test:a"),
            ])
            .order_post_effects(|_, ctx, items| {
                if ctx.viewer.player.0 != 1 {
                    items.reverse()
                }
            });
        let app: Program<(), ()> =
            Program::new(|| (), |_, _, _| ()).screen(spec, |_| unreachable!());
        let screen = app.surface("menu").unwrap();
        assert!(screen.is_memoized());
        let effects = |v| {
            screen.post_effects(
                &(),
                ScreenContext {
                    viewer: Viewer {
                        player: PlayerId(v),
                        connection: ConnectionId(1),
                    },
                    preferences: &ThemePreferences::default(),
                    accessibility: app.appearance().accessibility(),
                },
            )
        };
        assert_eq!(effects(1).as_slice(), [A, B]);
        assert_eq!(effects(2).as_slice(), [B, A]);
    }
}
