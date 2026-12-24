//! Controlled components for composing [`forma_model::View`] trees.
//!
//! A control receives the current value and emits a message with the proposed
//! value. Resolve the composed tree once per frame with the inherited theme.
//!
//! # Choose a component
//!
//! | Intent | Functions |
//! | --- | --- |
//! | Arrange children | [`row`], [`column`](fn@column), [`stack`], [`grid`], [`flow`], [`split_pane`] |
//! | Space or separate children | [`spacer`], [`divider`] |
//! | Group content | [`card`], [`panel`], [`modal`], [`accordion`] |
//! | Trigger an action | [`button`](fn@button), [`icon_button`] |
//! | Edit a value | [`switch()`], [`checkbox`], [`toggle_button`], [`slider`], [`stepper`] |
//! | Choose an option | [`picker()`], [`tabs`], [`radio_group`], [`segmented_control`], [`select`] |
//! | Give custom views behavior | [`toggleable`], [`choice_group`], [`slider_with`] |
//! | Offer floating actions | [`menu`], [`popover`], [`context_menu`] |
//! | Browse data | [`list`], [`table`], [`tree`], [`virtual_list`] |
//! | Scroll a document | [`scroll_view`], [`scroll_bar`], [`scroll_indicator`] |
//! | Show feedback | [`alert`], [`badge`], [`toast`], [`tooltip`], [`loading`] |
//! | Display progress | [`progress_bar`], [`progress_ring`] |
//! | Draw content | [`text`], [`image`], [`canvas`], [`static_layer`] |
//! | Show game assets | [`avatar`], [`image`], [`item_slot`], [`item_grid`] |
//!
//! See [`styles`] for typed overrides such as [`styles::SwitchStyle::track_size`].
//!
//! # Examples
//!
//! ```
//! use forma_model::{Theme, View};
//! use forma_widgets::{card, column, switch, text};
//!
//! fn preferences(muted: &bool) -> View<'_, bool> {
//!     card(column([text("Audio").title(), switch("Mute music", *muted, |v| v)]))
//! }
//! let panel = preferences(&false).resolve(&Theme::dark())?;
//! assert_eq!(panel.tree().children.len(), 1);
//! # Ok::<(), forma_model::EngineError>(())
//! ```

mod collections;
mod containers;
mod content;
mod controls;
pub mod design;
mod feedback;
mod minecraft;
mod progress;
mod selection;
pub mod switch;
/// Composable single-choice presentations.
pub mod picker {
    pub use crate::selection::{
        choice, inline_picker as inline, menu_picker as menu, segmented_picker as segmented,
    };
}
pub mod styles;
mod virtual_list;

pub use collections::{
    accordion, context_menu, list, menu, popover, select, split_pane, table, tree,
};
pub use containers::{
    card, column, dialog, divider, flow, grid, modal, panel, row, scroll_bar, scroll_indicator,
    scroll_view, spacer, stack,
};
pub use content::{canvas, image, static_layer, text};
pub use controls::{
    ToggleRole, button, checkbox, icon_button, slider, slider_with, stepper, switch, toggle_button,
    toggleable,
};
pub use feedback::{alert, badge, loading, toast, tooltip};
pub use minecraft::{avatar, item_grid, item_slot, slot, stack_count};
pub use progress::{progress_bar, progress_ring};
pub use selection::{
    ChoiceRole, choice_group, choice_list, menu_item, picker, radio_group, segmented_control, tabs,
};
pub use virtual_list::virtual_list;

#[cfg(test)]
mod tests;
