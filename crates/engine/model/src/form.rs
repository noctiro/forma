//! Native dialog field declarations, validation and submitted values.

use crate::{EngineError, Fx};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Native Minecraft Java dialog input field descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum FormField {
    /// A bounded text input.
    Text {
        /// Unique field name used by [`FormValues::text`].
        key: String,
        /// Caption shown next to the input.
        label: String,
        /// Text shown on opening the form.
        initial: String,
        /// Maximum length in UTF-16 code units, from 1 to 1,024.
        max_length: u16,
        /// Whether line breaks and tabs are accepted.
        multiline: bool,
    },
    /// A boolean switch.
    Toggle {
        /// Unique field name used by [`FormValues::bool`].
        key: String,
        /// Caption shown next to the switch.
        label: String,
        /// Switch state when the form opens.
        initial: bool,
    },
    /// A numeric slider with discrete steps.
    Range {
        /// Unique field name used by [`FormValues::number`].
        key: String,
        /// Caption shown next to the slider.
        label: String,
        /// Inclusive lower bound.
        min: Fx,
        /// Inclusive upper bound.
        max: Fx,
        /// Positive increment measured from `min`.
        step: Fx,
        /// Starting slider value.
        initial: Fx,
    },
    /// A single selection from ordered labels.
    Choice {
        /// Unique field name used by [`FormValues::choice`].
        key: String,
        /// Caption shown next to the selector.
        label: String,
        /// Labels in selection order.
        options: Vec<String>,
        /// Zero-based index selected on opening.
        initial: usize,
    },
}

impl FormField {
    /// Borrow the name under which this field is submitted.
    pub fn key(&self) -> &str {
        match self {
            Self::Text { key, .. }
            | Self::Toggle { key, .. }
            | Self::Range { key, .. }
            | Self::Choice { key, .. } => key,
        }
    }

    fn accepts(&self, value: &FormValue) -> bool {
        match (self, value) {
            (
                Self::Text {
                    max_length,
                    multiline,
                    ..
                },
                FormValue::Text(text),
            ) => {
                (1..=1024).contains(max_length)
                    && text.encode_utf16().count() <= usize::from(*max_length)
                    && text
                        .chars()
                        .all(|ch| !ch.is_control() || (*multiline && matches!(ch, '\n' | '\t')))
            }
            (Self::Toggle { .. }, FormValue::Bool(_)) => true,
            (Self::Range { min, max, step, .. }, FormValue::Number(value)) => {
                let min = min.to_f32();
                let max = max.to_f32();
                let step = step.to_f32();
                let offset = (*value - min) / step;
                (min..=max).contains(value)
                    && (*value == max || (offset - offset.round()).abs() <= 1e-4)
            }
            (Self::Choice { options, .. }, FormValue::Choice(index)) => *index < options.len(),
            _ => false,
        }
    }
}

/// A native Minecraft dialog with typed input fields.
///
/// Give each field a unique key of 1 to 64 ASCII letters, digits or underscores.
/// Call [`Self::validate`] before presentation and [`Self::validate_values`]
/// before reading a submission. Text limits count UTF-16 code units.
///
/// # Examples
///
/// ```
/// use forma_model::{EngineError, NativeForm, FormValue, FormValues};
///
/// let form = NativeForm::new("Profile")
///     .text("name", "Name", "", 24)
///     .toggle("visible", "Show profile", true);
/// form.validate()?;
///
/// let values = FormValues([
///     ("name".into(), FormValue::Text("Alex".into())),
///     ("visible".into(), FormValue::Bool(false)),
/// ].into());
/// form.validate_values(&values)?;
/// assert_eq!(values.text("name")?, "Alex");
/// assert!(!values.bool("visible")?);
/// # Ok::<(), EngineError>(())
/// ```
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeForm {
    /// Heading displayed above the fields.
    pub title: String,
    /// Caption of the button that submits the values.
    pub submit_label: String,
    /// Caption of the button that dismisses the form.
    pub cancel_label: String,
    /// Width in logical pixels, from 1 to 1,024.
    pub width: u16,
    /// One to 32 fields in display order.
    pub fields: Vec<FormField>,
}

impl NativeForm {
    /// Start an empty, 240-pixel-wide form with standard submit and cancel labels.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            submit_label: "Submit".into(),
            cancel_label: "Cancel".into(),
            width: 240,
            fields: Vec::new(),
        }
    }

    /// Validate the dialog declaration before presenting it.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Field`] for an invalid width, field count, key,
    /// numeric range or initial value.
    pub fn validate(&self) -> Result<(), EngineError> {
        if self.fields.is_empty() || self.fields.len() > 32 || !(1..=1024).contains(&self.width) {
            return Err(EngineError::Field(
                "invalid form dimensions or field count".into(),
            ));
        }

        let mut keys = BTreeSet::new();
        for field in &self.fields {
            let key = field.key();
            if key.is_empty()
                || key.len() > 64
                || !key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                || !keys.insert(key)
            {
                return Err(EngineError::Field(format!(
                    "invalid or duplicate form key {key:?}"
                )));
            }

            let initial = match field {
                FormField::Text { initial, .. } => FormValue::Text(initial.clone()),
                FormField::Toggle { initial, .. } => FormValue::Bool(*initial),
                FormField::Range {
                    min,
                    max,
                    step,
                    initial,
                    ..
                } => {
                    if min.0 >= max.0 || step.0 <= 0 {
                        return Err(EngineError::Field(format!("invalid range for {key}")));
                    }
                    FormValue::Number(initial.to_f32())
                }
                FormField::Choice { initial, .. } => FormValue::Choice(*initial),
            };
            if !field.accepts(&initial) {
                return Err(EngineError::Field(format!(
                    "invalid initial value for {key}"
                )));
            }
        }

        Ok(())
    }

    /// Validates a complete, typed response against the declared fields.
    ///
    /// # Errors
    ///
    /// Returns a field error for missing, extra, or invalid values.
    pub fn validate_values(&self, values: &FormValues) -> Result<(), EngineError> {
        if values.0.len() != self.fields.len() {
            return Err(EngineError::Field("incomplete form response".into()));
        }
        for field in &self.fields {
            let key = field.key();
            if !values.0.get(key).is_some_and(|value| field.accepts(value)) {
                return Err(EngineError::Field(format!("invalid value for {key}")));
            }
        }
        Ok(())
    }

    /// Change the submit button caption.
    pub fn submit_label(mut self, label: impl Into<String>) -> Self {
        self.submit_label = label.into();
        self
    }

    /// Change the cancel button caption.
    pub fn cancel_label(mut self, label: impl Into<String>) -> Self {
        self.cancel_label = label.into();
        self
    }

    /// Set the form width in logical pixels.
    pub const fn width(mut self, width: u16) -> Self {
        self.width = width;
        self
    }

    /// Append a single-line field limited to `max_length` UTF-16 code units.
    pub fn text(
        mut self,
        key: impl Into<String>,
        label: impl Into<String>,
        initial: impl Into<String>,
        max_length: u16,
    ) -> Self {
        self.fields.push(FormField::Text {
            key: key.into(),
            label: label.into(),
            initial: initial.into(),
            max_length,
            multiline: false,
        });
        self
    }

    /// Append a text field that also accepts line breaks and tabs.
    pub fn multiline_text(
        mut self,
        key: impl Into<String>,
        label: impl Into<String>,
        initial: impl Into<String>,
        max_length: u16,
    ) -> Self {
        self.fields.push(FormField::Text {
            key: key.into(),
            label: label.into(),
            initial: initial.into(),
            max_length,
            multiline: true,
        });
        self
    }

    /// Append a boolean field with the given initial state.
    pub fn toggle(
        mut self,
        key: impl Into<String>,
        label: impl Into<String>,
        initial: bool,
    ) -> Self {
        self.fields.push(FormField::Toggle {
            key: key.into(),
            label: label.into(),
            initial,
        });
        self
    }

    /// Append a slider whose steps start at `min` and include `max` as an endpoint.
    pub fn range(
        mut self,
        key: impl Into<String>,
        label: impl Into<String>,
        min: f32,
        max: f32,
        step: f32,
        initial: f32,
    ) -> Self {
        self.fields.push(FormField::Range {
            key: key.into(),
            label: label.into(),
            min: Fx::from_f32(min),
            max: Fx::from_f32(max),
            step: Fx::from_f32(step),
            initial: Fx::from_f32(initial),
        });
        self
    }

    /// Append ordered options, clamping the initial index to the last available option.
    pub fn choice<I, S>(
        mut self,
        key: impl Into<String>,
        label: impl Into<String>,
        options: I,
        initial: usize,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let options: Vec<String> = options.into_iter().map(Into::into).collect();
        let initial = initial.min(options.len().saturating_sub(1));
        self.fields.push(FormField::Choice {
            key: key.into(),
            label: label.into(),
            options,
            initial,
        });
        self
    }
}

/// Typed field value submitted from a [`NativeForm`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FormValue {
    /// Text submitted from a single-line or multiline input.
    Text(String),
    /// State of a toggle.
    Bool(bool),
    /// Value selected on a numeric slider.
    Number(f32),
    /// Zero-based index of the selected option.
    Choice(usize),
}

/// Submitted [`NativeForm`] payload keyed by field identifier.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FormValues(pub BTreeMap<String, FormValue>);

impl FormValues {
    /// Borrow the submitted text without copying it.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Field`] for a missing key or a non-text value.
    pub fn text(&self, key: &str) -> Result<&str, EngineError> {
        match self.0.get(key) {
            Some(FormValue::Text(value)) => Ok(value.as_str()),
            _ => Err(EngineError::Field(format!("missing text field {key}"))),
        }
    }

    /// Read a submitted toggle.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Field`] for a missing key or a non-boolean value.
    pub fn bool(&self, key: &str) -> Result<bool, EngineError> {
        match self.0.get(key) {
            Some(FormValue::Bool(value)) => Ok(*value),
            _ => Err(EngineError::Field(format!("missing boolean field {key}"))),
        }
    }

    /// Read a submitted slider value.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Field`] for a missing key or a non-numeric value.
    pub fn number(&self, key: &str) -> Result<f32, EngineError> {
        match self.0.get(key) {
            Some(FormValue::Number(value)) => Ok(*value),
            _ => Err(EngineError::Field(format!("missing numeric field {key}"))),
        }
    }

    /// Read the zero-based index of the selected option.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Field`] for a missing key or a non-choice value.
    pub fn choice(&self, key: &str) -> Result<usize, EngineError> {
        match self.0.get(key) {
            Some(FormValue::Choice(value)) => Ok(*value),
            _ => Err(EngineError::Field(format!("missing choice field {key}"))),
        }
    }
}
