use crate::arrange::LIMIT;
use forma_model::{EngineError, Node, Rect, Typography};
use forma_projection::{Constraint, Paragraph, TextCatalog, TextKey};
use std::{collections::BTreeMap, sync::Arc};

/// Intrinsic size and optional text alignment reference for a custom layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measure {
    /// Measured width in logical pixels.
    pub width: i32,
    /// Measured height in logical pixels.
    pub height: i32,
    /// Distance from the top to the baseline, within the measured height.
    pub baseline: Option<i32>,
}

impl Measure {
    pub(super) fn validate(self, id: &str) -> Result<Self, EngineError> {
        if (0..=LIMIT).contains(&self.width)
            && (0..=LIMIT).contains(&self.height)
            && self
                .baseline
                .is_none_or(|baseline| (0..=self.height).contains(&baseline))
        {
            Ok(self)
        } else {
            Err(EngineError::Layout(format!(
                "{id}: invalid intrinsic dimensions or baseline"
            )))
        }
    }
}

/// A host-registered strategy for measuring and positioning in-flow children.
pub trait CustomLayout {
    /// Measure the children at an optional width. The default requires explicit dimensions.
    ///
    /// # Errors
    ///
    /// Return [`EngineError::Layout`] if no valid intrinsic size can be computed.
    fn measure(&self, _width: Option<i32>, _children: &[&Node]) -> Result<Measure, EngineError> {
        Err(EngineError::Layout(
            "custom layout needs measure or explicit dimensions".into(),
        ))
    }

    /// Return one rectangle per child in declaration order within the supplied coordinate space.
    ///
    /// # Errors
    ///
    /// Return [`EngineError::Layout`] if the children cannot be arranged.
    fn arrange(&self, bounds: Rect, children: &[&Node]) -> Result<Vec<Rect>, EngineError>;
}

/// Source of shaped paragraphs for resource preparation or runtime lookup.
pub trait TextProvider {
    /// Whether this provider prepares new text assets. Catalog lookups default to `false`.
    fn prepares_assets(&self) -> bool {
        false
    }
    /// Prepare or look up a paragraph for this text, typography and width constraint.
    ///
    /// # Errors
    ///
    /// Reports shaping failures or text missing from a packaged catalog.
    fn paragraph(
        &self,
        text: &str,
        style: &Typography,
        constraint: Constraint,
    ) -> Result<Arc<Paragraph>, EngineError>;
}
impl TextProvider for TextCatalog {
    fn paragraph(
        &self,
        text: &str,
        style: &Typography,
        constraint: Constraint,
    ) -> Result<Arc<Paragraph>, EngineError> {
        let key = TextKey(text.to_owned(), style.clone(), constraint);
        if let Some(exact) = self.get(&key) {
            return Ok(Arc::clone(exact));
        }
        // A complete line is independent of the available width. Keep its packaged
        // glyph ID and only change the origin. Reflow and ellipsis need exact samples.
        if let Constraint::Wrap(width) = constraint
            && width > 0
            && style.align != forma_model::TextAlign::Justify
        {
            let mut first = key.clone();
            first.2 = Constraint::Wrap(1);
            let mut last = key;
            last.2 = Constraint::Wrap(i32::MAX);
            for (_, paragraph) in self.range(first..=last).rev() {
                let [line] = paragraph.lines.as_slice() else {
                    continue;
                };
                if line.truncated || line.text != text || line.bounds.width > width {
                    continue;
                }
                let space = width - line.bounds.width;
                let rtl = style
                    .direction
                    .map_or(line.rtl, forma_model::LayoutDirection::is_rtl);
                let left = match style.align {
                    forma_model::TextAlign::Center => space / 2,
                    forma_model::TextAlign::End if !rtl => space,
                    forma_model::TextAlign::Start if rtl => space,
                    _ => 0,
                };
                if line.bounds.left == left {
                    return Ok(Arc::clone(paragraph));
                }
                let mut aligned = Arc::clone(paragraph);
                Arc::make_mut(&mut aligned).lines[0].bounds.left = left;
                return Ok(aligned);
            }
        }
        Err(EngineError::MissingGlyph(format!(
            "unpackaged text {text:?} ({constraint:?}, {}px)",
            style.size
        )))
    }
}

/// Layout engine borrowing text, static drawings and custom layout implementations.
#[derive(Clone, Default)]
pub struct Engine<'registry> {
    /// Registered pixel resources, if bound.
    pub pixels: Option<&'registry dyn forma_model::PixelCatalog>,
    /// Read-only metrics selected by the active resource pack.
    pub native_fonts: forma_projection::native_metrics::NativeFonts,
    /// Precomputed decoration available to this projection.
    pub layers: Option<&'registry forma_projection::StaticLayers>,
    /// Named strategies selected by [`forma_model::Layout::Custom`].
    pub custom: BTreeMap<String, &'registry dyn CustomLayout>,
    /// Provider used when the engine needs prepared text.
    pub fonts: Option<&'registry dyn TextProvider>,
}

impl<'registry> Engine<'registry> {
    /// Use the supplied text provider with an empty custom layout registry.
    pub fn new(fonts: &'registry dyn TextProvider) -> Self {
        Self {
            fonts: Some(fonts),
            ..Self::default()
        }
    }
    /// Bind the registered resources for validation before culling.
    pub fn with_pixels(mut self, pixels: &'registry dyn forma_model::PixelCatalog) -> Self {
        self.pixels = Some(pixels);
        self
    }
    /// Borrow packaged decorations for a projection without coupling layout to the atlas.
    pub fn with_resources<'a>(
        &'a self,
        layers: &'a forma_projection::StaticLayers,
        native_fonts: &forma_projection::native_metrics::NativeFonts,
    ) -> Engine<'a> {
        Engine {
            custom: self.custom.clone(),
            fonts: self.fonts,
            layers: Some(layers),
            pixels: self.pixels,
            native_fonts: native_fonts.clone(),
        }
    }

    pub(super) fn text(&self) -> Result<&dyn TextProvider, EngineError> {
        self.fonts.ok_or(EngineError::Unavailable(
            "text requires a font book or packaged catalog",
        ))
    }
}
