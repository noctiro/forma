//! Compile resources and verify registered views against a decoded index.
use super::{EntryKind, Workbench, drawing::Draw};
use forma_assets::GlyphIndex;
pub use forma_discovery::Coverage;
use forma_discovery::Sample;
use forma_model::EngineError;

#[derive(Clone)]
struct Scenario<'a>(&'a EntryKind, std::borrow::Cow<'a, super::Snapshot>);
impl forma_discovery::Scenario for Scenario<'_> {
    type Action = super::WorkbenchAction;
    fn resolve(&self) -> Result<Sample<Self::Action>, EngineError> {
        let Self(kind, state) = self;
        Ok(match kind {
            EntryKind::Screen(view) | EntryKind::Hud(view) => {
                Sample::Canvas(view(Draw::Sample(state))?.view)
            }
            EntryKind::World(view) => {
                let (size, view) = view(Draw::Sample(state))?
                    .into_iter()
                    .next()
                    .ok_or(EngineError::InvalidState("model-only scene has no canvas"))?;
                Sample::WorldPanel(size, view)
            }
            EntryKind::NativeDialog(spec) => Sample::NativeDialog(Box::new(spec(state)?)),
            EntryKind::NativeForm(form, _) => Sample::NativeForm(form(state)?),
        })
    }
    fn resolve_all(&self) -> Result<Vec<Sample<Self::Action>>, EngineError> {
        let Self(EntryKind::World(view), state) = self else {
            return self.resolve().map(|s| vec![s]);
        };
        Ok(view(Draw::Sample(state))?
            .into_iter()
            .map(|(size, view)| Sample::WorldPanel(size, view))
            .collect())
    }
    fn local(
        &self,
        change: forma_model::LocalChange,
    ) -> Result<Vec<Sample<Self::Action>>, EngineError> {
        let mut open = self.clone();
        std::sync::Arc::make_mut(&mut open.1.to_mut().session)
            .apply::<()>(forma_model::Response::Local(change, None));
        open.resolve_all()
    }
    fn scroll(&mut self, key: forma_model::NodeId, offset: u64) {
        std::sync::Arc::make_mut(&mut self.1.to_mut().session)
            .set_position(key, forma_model::ScrollPosition::new([0, offset]));
    }
}
impl Workbench {
    fn validate_entries(&self) -> Result<(), EngineError> {
        let mut seen_ids = std::collections::BTreeSet::new();
        for entry in &self.registry.entries {
            if !seen_ids.insert(entry.meta.id.as_str()) {
                return Err(EngineError::Field(format!(
                    "duplicate workbench entry id '{}'",
                    entry.meta.id
                )));
            }
        }
        Ok(())
    }

    /// Compile the registered views, samples, fonts and images into one atlas.
    ///
    /// # Errors
    ///
    /// Reports duplicate entries, invalid declarations, resource failures and rendering errors.
    #[cfg(feature = "build")]
    pub fn build_atlas(&self) -> Result<forma_assets::Atlas, EngineError> {
        self.build_atlas_with(Coverage::Quick)
    }
    /// Compile registered scenarios with the requested lazy document coverage.
    ///
    /// # Errors
    /// Reports invalid declarations, missing resources and drawing budget failures.
    #[cfg(feature = "build")]
    pub fn build_atlas_with(&self, coverage: Coverage) -> Result<forma_assets::Atlas, EngineError> {
        self.build_shared_atlas(&[], coverage)
    }

    /// Compile multiple plugins into one pack while retaining separate entry namespaces.
    /// All participants must use the same locale and font configuration. Resource
    /// names are pack-wide. Validate each workbench against the resulting index.
    ///
    /// # Errors
    /// Reports conflicting pack settings, layouts, resources or invalid samples.
    #[cfg(feature = "build")]
    pub fn build_shared_atlas(
        &self,
        others: &[&Self],
        coverage: Coverage,
    ) -> Result<forma_assets::Atlas, EngineError> {
        let sources: Vec<&dyn forma_discovery::pack::Source> = std::iter::once(self)
            .chain(others.iter().copied())
            .map(|app| app as &dyn forma_discovery::pack::Source)
            .collect();
        forma_discovery::pack::build(&sources, coverage)
    }
}

#[cfg(feature = "build")]
impl forma_discovery::pack::Source for Workbench {
    fn settings(&self) -> Result<forma_discovery::pack::Settings<'_>, EngineError> {
        self.validate_entries()?;
        Ok(forma_discovery::pack::Settings {
            locale: &self.registry.locale,
            fonts: &self.registry.fonts,
            native_fonts: &self.registry.native_fonts,
            layouts: &self.registry.layouts,
        })
    }
    fn register_resources(
        &self,
        catalog: &mut forma_render::catalog::Catalog,
    ) -> Result<(), EngineError> {
        let atlas = catalog.assets();
        for (name, mask) in &self.registry.sprites {
            atlas.register_mask(name.clone(), mask.clone())?;
        }
        for (name, image) in &self.registry.images {
            atlas.register_image(name.clone(), image.clone())?;
        }
        for hook in &self.registry.atlas_hooks {
            hook(atlas)?;
        }
        let mut support = self.registry.vector_support;
        if support.any() {
            let existing = atlas.index().vector_support;
            support.hud |= existing.hud;
            support.world |= existing.world;
            support.dialog |= existing.dialog;
            atlas.enable_vectors(support)?;
        }
        Ok(())
    }

    #[cfg(feature = "build")]
    fn compile_samples(
        &self,
        catalog: &mut forma_render::catalog::Catalog,
        coverage: Coverage,
    ) -> Result<(), EngineError> {
        for (target, draw, theme) in &self.registry.layers {
            target.validate()?;
            let root = draw()
                .compose_for(
                    theme,
                    &forma_model::Viewports::default(),
                    forma_model::Capabilities::STATIC_LAYER,
                )?
                .try_map_actions(|_| {
                    Err(EngineError::InvalidState("static layer contains input"))
                })?;
            catalog.static_layer(target, root)?;
        }
        let mut views = catalog.views();
        self.visit_samples(coverage, |sample| sample.compile(&mut views))?;
        for hook in &self.registry.precompile_hooks {
            views.collect(|engine, atlas| hook(engine, atlas))?;
        }
        Ok(())
    }
}
impl Workbench {
    fn visit_samples(
        &self,
        coverage: Coverage,
        mut visit: impl FnMut(Sample<super::WorkbenchAction>) -> Result<(), EngineError>,
    ) -> Result<(), EngineError> {
        let mut visit_viewers = |entry: &super::WorkbenchEntry, state: &super::Snapshot| {
            let kind = &entry.kind;
            // A layout may omit a viewport present in a different theme or locale.
            let viewports = state.session.viewports();
            let mut missing: Vec<_> = viewports.keys().chain(viewports.commands.keys()).collect();
            let mut sample_locale = |state: &super::Snapshot| -> Result<(), EngineError> {
                forma_discovery::discover(
                    &Scenario(kind, std::borrow::Cow::Borrowed(state)),
                    coverage,
                    &mut missing,
                    &mut visit,
                )?;
                if !matches!(kind, EntryKind::NativeForm(..))
                    && entry
                        .appearance
                        .as_ref()
                        .and_then(|resolve| resolve(state))
                        .is_none_or(|theme| !theme.motion.reduced)
                {
                    let mut reduced = state.clone();
                    reduced.environment.reduced_motion = true;
                    reduced.resolved.take();
                    forma_discovery::discover(
                        &Scenario(kind, std::borrow::Cow::Owned(reduced)),
                        coverage,
                        &mut missing,
                        &mut visit,
                    )?;
                }
                if !matches!(kind, EntryKind::NativeForm(..)) && entry.appearance.is_some() {
                    let active = state.preferences.get();
                    let reduced = active.cloned().map(|mut prefs| {
                        prefs.accessibility.reduced_motion = true;
                        prefs
                    });
                    for (name, theme) in &self.registry.theme_samples {
                        if Some(theme) == active || Some(theme) == reduced.as_ref() {
                            continue;
                        }
                        let mut variant = state.clone();
                        variant.resolved.take();
                        variant.sample_preferences = Some(theme.clone());
                        forma_discovery::discover(
                            &Scenario(kind, std::borrow::Cow::Owned(variant)),
                            coverage,
                            &mut missing,
                            &mut visit,
                        )
                        .map_err(|e| {
                            EngineError::Field(format!("{} theme {name}: {e}", entry.meta.id))
                        })?;
                    }
                }
                Ok(())
            };
            let mut sample_viewer = |state: &super::Snapshot| -> Result<(), EngineError> {
                let mut sample = state.clone();
                sample.configure_observer(&self.registry);
                std::sync::Arc::make_mut(&mut sample.session).discover_locals();
                if let Some(catalog) = self.registry.catalog {
                    if sample.session.viewports().is_empty()
                        && sample.session.viewports().commands.is_empty()
                    {
                        sample.session = std::sync::Arc::new(forma_runtime::Session::sample());
                    }
                    for locale in catalog.locales() {
                        sample.client_locale = locale.tag().to_owned();
                        sample_locale(&sample).map_err(|e| {
                            EngineError::Field(format!("{} [{}]: {e}", entry.meta.id, locale.tag()))
                        })?;
                    }
                    Ok(())
                } else {
                    sample_locale(&sample)
                }
            };
            sample_viewer(state)?;
            if entry.personal || matches!(kind, EntryKind::World(..)) {
                for slot in 1..self.players {
                    let mut personal = state.clone();
                    personal.set_viewer(forma_runtime::Viewer {
                        player: forma_runtime::PlayerId(slot as u128 + 1),
                        connection: forma_runtime::ConnectionId(slot as u64 + 1),
                    });
                    sample_viewer(&personal)?;
                }
            }
            if let Some(key) = missing.first() {
                return Err(EngineError::Layout(format!(
                    "unknown sampled viewport {key}"
                )));
            }
            Ok::<(), EngineError>(())
        };
        for (sample, state) in std::iter::once(&self.initial)
            .chain(&self.registry.samples)
            .enumerate()
        {
            for entry in &self.registry.entries {
                visit_viewers(entry, state).map_err(|error| match error {
                    EngineError::MissingGlyph(key) => EngineError::MissingGlyph(format!(
                        "{} sample {sample}: {key}",
                        entry.meta.id
                    )),
                    other => other,
                })?;
            }
        }
        for (id, state) in &self.registry.viewport_samples {
            let entry = self
                .registry
                .entries
                .iter()
                .find(|e| e.meta.id == *id)
                .ok_or(EngineError::InvalidState("unknown viewport sample"))?;
            visit_viewers(entry, state)?;
        }
        Ok(())
    }

    /// Replay every registered workbench entry against a decoded `GlyphIndex` and return
    /// the largest drawing JSON size in bytes and coarsest sampling step.
    ///
    /// # Errors
    ///
    /// Reports duplicate entries, invalid samples, missing glyphs or exceeded rendering
    /// budgets.
    pub fn validate(&self, index: &GlyphIndex) -> Result<(usize, u8), EngineError> {
        self.validate_with(index, Coverage::Quick)
    }
    /// Replay the atlas windows and return the largest JSON size and coarsest sampling step.
    ///
    /// # Errors
    /// Reports invalid declarations, missing glyphs and drawing budget failures.
    pub fn validate_with(
        &self,
        index: &GlyphIndex,
        coverage: Coverage,
    ) -> Result<(usize, u8), EngineError> {
        self.validate_entries()?;
        let engine = self.registry.engine(index.text());
        let mut replay = forma_discovery::Replay::default();
        self.visit_samples(coverage, |sample| replay.render(&engine, index, sample))?;
        Ok(replay.budget())
    }

    /// Build the complete preview, including initially inactive screen effects.
    /// # Errors
    /// Returns atlas, effect compilation or encoding errors.
    #[cfg(all(feature = "build", not(target_arch = "wasm32")))]
    pub fn build_bundle(&self) -> Result<crate::PreviewBundle, crate::PreviewError> {
        if self.registry.entries.is_empty() {
            return Err(EngineError::InvalidState("preview has no entries").into());
        }
        let atlas = self.build_atlas()?;
        let post = forma_post::compile(self.post_resources())
            .map_err(|e| EngineError::Field(e.to_string()))?;
        Ok(crate::PreviewBundle::from_atlas(&atlas)?.with_post(post.into_preview()))
    }

    /// Compile resources and create a session ready for its first render.
    ///
    /// # Errors
    ///
    /// Rejects an empty workbench and propagates atlas or bundle preparation errors.
    ///
    /// # Examples
    ///
    /// ```
    /// use forma_model::{Node, Rect};
    /// use forma_preview::Workbench;
    ///
    /// let mut session = Workbench::new("Status")
    ///     .hud("status", "Status", Default::default(), |_| Node::new("root"))
    ///     .into_session()?;
    /// session.render()?;
    /// let region = Rect::new(0, 0, 128, 72);
    /// let mut rgba = session.pixels(0, 0, 128, 72)?;
    /// session.advance(16)?;
    /// session.render()?;
    /// session.pixels_into(region, &mut rgba)?;
    /// assert_eq!(rgba.len(), 128 * 72 * 3 * 3 * 4);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[cfg(all(feature = "build", not(target_arch = "wasm32")))]
    pub fn into_session(self) -> Result<crate::PreviewSession<Self>, crate::PreviewError> {
        let bundle = self.build_bundle()?;
        Ok(crate::PreviewSession::with_app(self, bundle))
    }

    /// Compile the workbench and run its local server on the requested port.
    ///
    /// # Errors
    ///
    /// Reports session preparation, browser build and server startup failures.
    #[cfg(all(feature = "build", feature = "server", not(target_arch = "wasm32")))]
    pub fn serve(self, port: u16) -> Result<(), crate::PreviewError> {
        let session = self.into_session()?;
        crate::serve(session, crate::ServerConfig { port })
    }
}
