//! Merge independent providers into one atlas without merging their surface identities.
use super::Coverage;
use forma_model::EngineError;
use forma_render::{CustomLayout, catalog::Catalog};

/// Shared pack settings and named layout implementations.
pub struct Settings<'a> {
    /// Default language for baked text.
    pub locale: &'a str,
    /// Ordered font data.
    pub fonts: &'a [Vec<u8>],
    /// Native font configuration.
    pub native_fonts: &'a forma_assets::NativeFonts,
    /// Layouts used during compilation.
    pub layouts: &'a std::collections::BTreeMap<&'static str, &'static (dyn CustomLayout + Sync)>,
}

/// Provider of a plugin's independent declarations and resources.
pub trait Source {
    /// Validate local identities and return pack requirements.
    /// # Errors
    /// Reports duplicate entries or invalid plugin settings.
    fn settings(&self) -> Result<Settings<'_>, EngineError>;
    /// Register resources before any participant resolves views.
    /// # Errors
    /// Reports invalid or duplicate resources.
    fn register_resources(&self, catalog: &mut Catalog) -> Result<(), EngineError>;
    /// Resolve and compile scenarios against the combined catalog.
    /// # Errors
    /// Propagates resolution and compilation failures.
    fn compile_samples(&self, catalog: &mut Catalog, coverage: Coverage)
    -> Result<(), EngineError>;
}

/// Check pack-wide configuration, register all assets, then compile views.
/// # Errors
/// Rejects empty inputs, conflicting layouts or fonts, and failed provider passes.
pub fn build(
    sources: &[&dyn Source],
    coverage: Coverage,
) -> Result<forma_assets::Atlas, EngineError> {
    let (first, rest) = sources
        .split_first()
        .ok_or(EngineError::InvalidState("empty pack"))?;
    let base = first.settings()?;
    let mut catalog =
        Catalog::with_native_fonts(base.locale, base.fonts.to_vec(), base.native_fonts.clone())?;
    let mut layouts = std::collections::BTreeMap::new();
    let mut register = |settings: &Settings<'_>| -> Result<(), EngineError> {
        for (&name, &layout) in settings.layouts {
            if layouts
                .insert(name, layout)
                .is_some_and(|old| !std::ptr::eq(old, layout))
            {
                return Err(EngineError::Field(format!(
                    "conflicting shared layout '{name}'"
                )));
            }
            catalog.layout(name, layout);
        }

        Ok(())
    };
    register(&base)?;
    for source in rest {
        let other = source.settings()?;
        if base.locale != other.locale
            || base.fonts != other.fonts
            || base.native_fonts.encode()? != other.native_fonts.encode()?
        {
            return Err(EngineError::Field(
                "shared pack locale or font mismatch".into(),
            ));
        }
        register(&other)?;
    }
    for source in sources {
        source.register_resources(&mut catalog)?;
    }
    for source in sources {
        source.compile_samples(&mut catalog, coverage)?;
    }
    catalog.finish()
}
