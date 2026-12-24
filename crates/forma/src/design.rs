//! Install a family of components, its default appearance and pack resources together.
//! The only runtime choice is the surface builder for an observer's preset.
use forma_model::{EngineError, Theme, ThemeId};
use forma_runtime::{Program, ResourceHook};
use std::{any::TypeId, convert::Infallible};

pub use crate::theme::{liquid_glass, material};
pub use forma_widgets::{
    design::{Button, ChoiceKey, Design, Picker, RowKey, Standard, Ui},
    switch::Switch,
};
pub use liquid_glass::LiquidGlass;
pub use material::Material;

/// The standard Forma controls with any theme.
pub fn standard(theme: Theme) -> DesignSystem<Standard> {
    DesignSystem::new(theme)
}

/// An installable design. A color or motion variant retains the same implementation.
#[must_use]
pub struct DesignSystem<D> {
    theme: Theme,
    resources: Vec<ResourceHook>,
    ui: Ui<D>,
}
impl<D: Design> Clone for DesignSystem<D> {
    fn clone(&self) -> Self {
        Self {
            theme: self.theme.clone(),
            resources: self.resources.clone(),
            ui: self.ui,
        }
    }
}
impl<D: Design> DesignSystem<D> {
    /// Start a system with the given appearance and no extra assets.
    pub fn new(theme: Theme) -> Self {
        Self {
            theme,
            resources: Vec::new(),
            ui: Ui::default(),
        }
    }
    /// Reuse all appearance rules and assets while overriding controls.
    pub fn derive<T: Design<Base = D>>(self) -> DesignSystem<T> {
        DesignSystem {
            theme: self.theme,
            resources: self.resources,
            ui: Ui::default(),
        }
    }
    /// Edit the default theme without changing the component family.
    pub fn theme_with(mut self, edit: impl FnOnce(Theme) -> Theme) -> Self {
        self.theme = edit(self.theme);
        self
    }
    /// Register a pack-time asset declaration.
    pub fn resources(mut self, register: ResourceHook) -> Self {
        self.resources.push(register);
        self
    }
    /// Borrow the theme for standalone drawings or tests.
    pub fn theme(&self) -> &Theme {
        &self.theme
    }
    /// Select the typed components for standalone composition.
    pub fn ui(&self) -> Ui<D> {
        self.ui
    }
}

/// Declare the same surfaces for every installed design. Keep model setup,
/// effects, preferences and native forms on the outer program.
pub trait Views<S, M, E = Infallible> {
    /// Register the view functions. Capture the copyable UI by value.
    fn register<D: Design>(&self, app: Program<S, M, E>, ui: Ui<D>) -> Program<S, M, E>;
}

/// Design-aware registration for [`Program`].
pub trait ProgramDesign<S, M, E>: Sized {
    /// Install a single system and declare its surfaces.
    #[must_use]
    fn design<D: Design>(
        self,
        system: DesignSystem<D>,
        register: impl FnOnce(Self, Ui<D>) -> Self,
    ) -> Self;
    /// Bind the default implementations, then add named presets with [`Designs::preset`].
    fn views<D: Design, V: Views<S, M, E>>(
        self,
        views: V,
        default: DesignSystem<D>,
    ) -> Designs<S, M, E, V>;
}

impl<S: 'static, M: 'static, E> ProgramDesign<S, M, E> for Program<S, M, E> {
    fn design<D: Design>(
        self,
        system: DesignSystem<D>,
        register: impl FnOnce(Self, Ui<D>) -> Self,
    ) -> Self {
        register(
            self.theme(system.theme).resources(system.resources),
            system.ui,
        )
    }
    fn views<D: Design, V: Views<S, M, E>>(
        self,
        views: V,
        default: DesignSystem<D>,
    ) -> Designs<S, M, E, V> {
        let first = self.surfaces().len();
        let app = self.design(default, |app, ui| views.register(app, ui));
        Designs {
            app: Ok(app),
            views,
            first,
            implementations: vec![TypeId::of::<D>()],
        }
    }
}

/// Temporary program builder. Type identities are only compared during installation.
#[must_use]
pub struct Designs<S, M, E, V> {
    app: Result<Program<S, M, E>, EngineError>,
    views: V,
    first: usize,
    implementations: Vec<TypeId>,
}

impl<S: 'static, M: 'static, E, V: Views<S, M, E>> Designs<S, M, E, V> {
    /// Add a design or a color variant. Variants share their view functions.
    pub fn preset<D: Design>(mut self, id: impl Into<ThemeId>, system: DesignSystem<D>) -> Self {
        self.app = self.app.and_then(|mut app| {
            let design = TypeId::of::<D>();
            let index =
                if let Some(index) = self.implementations.iter().position(|ty| *ty == design) {
                    index
                } else {
                    app = app.bind_design(self.first, |app| self.views.register(app, system.ui))?;
                    self.implementations.push(design);
                    self.implementations.len() - 1
                };
            Ok(app
                .resources(system.resources)
                .design_preset(id.into(), index, system.theme))
        });
        self
    }
    /// Finish binding all designs.
    /// # Errors
    /// Rejects inconsistent declarations, duplicate names or invalid program metadata.
    pub fn build(self) -> Result<Program<S, M, E>, EngineError> {
        let app = self.app?;
        app.validate()?;
        Ok(app)
    }
}
