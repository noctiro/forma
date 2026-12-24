//! Statically composed controls. A page receives the most-derived design even
//! inside inherited implementations, so child controls see all overrides.
use crate::switch::Switch;
use forma_model::{
    Axis, Binding, Label, NodeId, Position, Progress, ScrollAxis, Side, Size, View, VirtualList,
    Visual,
};
use std::{fmt::Display, marker::PhantomData, ops::RangeInclusive};

/// Forma's standard component implementations.
#[derive(Clone, Copy, Debug, Default)]
pub struct Standard;

/// A zero-sized, copyable selector. It holds no application or session data.
pub struct Ui<D = Standard>(PhantomData<fn() -> D>);
impl<D> Copy for Ui<D> {}
impl<D> Clone for Ui<D> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<D> Default for Ui<D> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

/// Stable application keys retained by choice bindings.
pub trait ChoiceKey: Display + Clone + PartialEq + Send + Sync + 'static {}
impl<K: Display + Clone + PartialEq + Send + Sync + 'static> ChoiceKey for K {}

/// Stable keys for a lazy row window.
pub trait RowKey: Display + Eq + std::hash::Hash + Send + Sync + 'static {}
impl<K: Display + Eq + std::hash::Hash + Send + Sync + 'static> RowKey for K {}

/// The application's single selection. Labels can be used both in the trigger
/// and in its popup without cloning a view or invoking the change callback.
pub struct Picker<'a, K, M> {
    /// Lazy, keyed and localized options.
    pub items: Box<dyn Iterator<Item = (K, Label<'a>)> + 'a>,
    /// Current application value.
    pub active: K,
    /// Emit a proposal only when the interaction accepts it.
    pub change: Box<dyn Fn(K) -> M + Send + Sync>,
}

impl<'a, K: ChoiceKey, M> Picker<'a, K, M> {
    /// Construct a selection independently of its presentation.
    pub fn new<L: Into<Label<'a>> + 'a>(
        items: impl IntoIterator<Item = (K, L)> + 'a,
        active: K,
        change: impl Fn(K) -> M + Send + Sync + 'static,
    ) -> Self {
        Self {
            items: Box::new(items.into_iter().map(|(key, label)| (key, label.into()))),
            active,
            change: Box::new(change),
        }
    }
}

/// The activation is available before the design creates the control tree.
pub struct Button<'a, M> {
    /// Arbitrary borrowed content.
    pub content: View<'a, M>,
    /// A fixed message or a repeatable input handler.
    pub activate: Binding<M>,
}

impl<D: Design> Ui<D> {
    /// Build a button with a fixed application message.
    pub fn button<'a, M: Clone + Send + Sync + 'static>(
        self,
        content: impl Into<View<'a, M>>,
        message: M,
    ) -> View<'a, M> {
        self.button_with(content, Binding::constant(message))
    }

    /// Build a button with a custom or session-local activation.
    pub fn button_with<'a, M: 'static>(
        self,
        content: impl Into<View<'a, M>>,
        activate: Binding<M>,
    ) -> View<'a, M> {
        D::button(
            self,
            Button {
                content: content.into(),
                activate,
            },
        )
    }

    /// Build an accessible icon action.
    pub fn icon_button<'a, M: Clone + Send + Sync + 'static>(
        self,
        content: View<'a, M>,
        name: impl Into<Label<'a>>,
        message: M,
    ) -> View<'a, M> {
        self.icon_button_with(content, name, Binding::constant(message))
    }

    /// Build a named icon action with a custom or session-local activation.
    pub fn icon_button_with<'a, M: 'static>(
        self,
        content: View<'a, M>,
        name: impl Into<Label<'a>>,
        activate: Binding<M>,
    ) -> View<'a, M> {
        D::icon_button(self, Button { content, activate }, name.into())
    }

    /// Propose a boolean value on activation.
    pub fn switch<'a, M: 'static>(
        self,
        label: impl Into<View<'a, M>>,
        checked: bool,
        change: impl Fn(bool) -> M + Send + Sync + 'static,
    ) -> View<'a, M> {
        D::switch(self, Switch::new(label, checked, change))
    }

    /// Present a single keyed selection using this design.
    pub fn picker<'a, K: ChoiceKey, L: Into<Label<'a>> + 'a, M: 'static>(
        self,
        items: impl IntoIterator<Item = (K, L)> + 'a,
        active: K,
        change: impl Fn(K) -> M + Send + Sync + 'static,
    ) -> View<'a, M> {
        D::picker(self, Picker::new(items, active, change))
    }
}

// One signature per component keeps the application method, inheritance
// forwarding and standard implementation in sync.
macro_rules! controls {
    (
        $( $name: ident $( [$key: ident : $bound: ident] )? ($ui: ident $(, $arg: ident : $ty: ty)* ) => $body: expr; )*
    ) => {
        /// A complete design. Choose a base and override only the controls you need.
        /// Delegate to the base with the original UI to preserve nested overrides.
        /// Keep values controlled and respect inherited availability and host capabilities.
        pub trait Design: Sized + 'static {
            /// Existing implementations to inherit, usually [`Standard`].
            type Base: Design;

            /// Compose a primary action.
            fn button<'a, M: 'static>(ui: Ui<impl Design>, button: Button<'a, M>) -> View<'a, M> {
                Self::Base::button(ui, button)
            }
            /// Compose a named icon action.
            fn icon_button<'a, M: 'static>(ui: Ui<impl Design>, button: Button<'a, M>, name: Label<'a>) -> View<'a, M> {
                Self::Base::icon_button(ui, button, name)
            }
            /// Compose a boolean switch.
            fn switch<'a, M: 'static>(ui: Ui<impl Design>, control: Switch<'a, M>) -> View<'a, M> {
                Self::Base::switch(ui, control)
            }
            /// Compose a keyed selection.
            fn picker<'a, K: ChoiceKey, M: 'static>(ui: Ui<impl Design>, picker: Picker<'a, K, M>) -> View<'a, M> {
                Self::Base::picker(ui, picker)
            }
            /// Compose passive hover content.
            fn tooltip<'a>(ui: Ui<impl Design>, content: Visual<'a>) -> Visual<'a> {
                Self::Base::tooltip(ui, content)
            }
            $(
                #[doc = concat!("Compose the `", stringify!($name), "` control.")]
                fn $name<'a, $($key: $bound,)? M: 'static>(ui: Ui<impl Design>, $($arg: $ty),*) -> View<'a, M> {
                    Self::Base::$name(ui, $($arg),*)
                }
            )*
        }
        impl Design for Standard {
            type Base = Self;
            fn button<'a, M: 'static>(_: Ui<impl Design>, button: Button<'a, M>) -> View<'a, M> {
                crate::button(button.content).modify(move |n| n.on_click(button.activate))
            }
            fn icon_button<'a, M: 'static>(_: Ui<impl Design>, button: Button<'a, M>, name: Label<'a>) -> View<'a, M> {
                crate::icon_button(button.content, name).modify(move |n| n.on_click(button.activate))
            }
            fn switch<'a, M: 'static>(_: Ui<impl Design>, control: Switch<'a, M>) -> View<'a, M> {
                crate::switch::click(control, crate::switch::indicator)
            }
            fn picker<'a, K: ChoiceKey, M: 'static>(ui: Ui<impl Design>, picker: Picker<'a, K, M>) -> View<'a, M> {
                crate::picker::inline(ui, picker)
            }
            fn tooltip<'a>(_: Ui<impl Design>, content: Visual<'a>) -> Visual<'a> { crate::tooltip(content) }
            $(
                fn $name<'a, $($key: $bound,)? M: 'static>($ui: Ui<impl Design>, $($arg: $ty),*) -> View<'a, M> {
                    $body
                }
            )*
        }
        impl<D: Design> Ui<D> {
            /// Build passive hover content.
            pub fn tooltip<'a>(self, content: impl Into<Visual<'a>>) -> Visual<'a> {
                D::tooltip(self, content.into())
            }
            $(
                #[doc = concat!("Build a [`", stringify!($name), "`](crate::", stringify!($name), ") using this design.")]
                pub fn $name<'a, $($key: $bound,)? M: 'static>(self, $($arg: $ty),*) -> View<'a, M> {
                    D::$name(self, $($arg),*)
                }
            )*
        }
    };
}

controls! {
    card(_ui, content: View<'a, M>) => crate::card(content);
    panel(_ui, content: View<'a, M>) => crate::panel(content);
    divider(_ui) => crate::divider();
    checkbox(_ui,
        label: impl Into<View<'a, M>>,
        checked: bool,
        change: impl Fn(bool) -> M + Send + Sync + 'static
    )
        => crate::checkbox(label, checked, change);
    toggle_button(ui,
        label: impl Into<View<'a, M>>,
        checked: bool,
        change: impl Fn(bool) -> M + Send + Sync + 'static
    )
        => crate::controls::design_toggle(ui, label.into(), checked, change);
    slider(_ui,
        range: RangeInclusive<u32>,
        value: u32,
        change: impl Fn(u32) -> M + Send + Sync + 'static
    )
        => crate::slider(range, value, change);
    stepper(ui,
        range: RangeInclusive<u32>,
        value: u32,
        change: impl Fn(u32) -> M + Send + Sync + 'static
    )
        => crate::controls::design_stepper(ui, range, value, change);
    choice_list[K: ChoiceKey](_ui,
        items: impl IntoIterator<Item = (K, View<'a, M>)> + 'a,
        active: K,
        change: impl Fn(K) -> M + Send + Sync + 'static
    )
        => crate::choice_list(items, active, change);
    radio_group[K: ChoiceKey](_ui,
        items: impl IntoIterator<Item = (K, View<'a, M>)> + 'a,
        active: K,
        change: impl Fn(K) -> M + Send + Sync + 'static
    )
        => crate::radio_group(items, active, change);
    tabs[K: ChoiceKey](_ui,
        items: impl IntoIterator<Item = (K, View<'a, M>)> + 'a,
        active: K,
        change: impl Fn(K) -> M + Send + Sync + 'static
    )
        => crate::tabs(items, active, change);
    segmented_control[K: ChoiceKey](_ui,
        items: impl IntoIterator<Item = (K, View<'a, M>)> + 'a,
        active: K,
        change: impl Fn(K) -> M + Send + Sync + 'static
    )
        => crate::segmented_control(items, active, change);
    select(_ui, trigger: View<'a, M>, popup: Option<View<'a, M>>) => crate::select(trigger, popup);
    menu_item(_ui, content: impl Into<View<'a, M>>) => crate::menu_item(content);
    menu(_ui, items: impl IntoIterator<Item = View<'a, M>> + 'a) => crate::menu(items);
    popover(_ui, anchor: &NodeId, side: Side, content: View<'a, M>)
        => crate::popover(anchor, side, content);
    context_menu(ui, point: [i16;2], items: impl IntoIterator<Item = View<'a, M>> + 'a)
        => ui.menu(items).position(Position::Fixed(point[0], point[1]));
    dialog(ui,
        title: impl Into<View<'a, M>>,
        message: impl Into<View<'a, M>>,
        actions: impl IntoIterator<Item = View<'a, M>> + 'a
    ) => crate::containers::design_dialog(ui, title.into(), message.into(), actions);
    modal(_ui, body: View<'a, M>) => crate::modal(body);
    list(_ui, items: impl IntoIterator<Item = View<'a, M>> + 'a) => crate::list(items);
    table(_ui,
        tracks: impl IntoIterator<Item = Size>,
        cells: impl IntoIterator<Item = View<'a, M>> + 'a
    )
        => crate::table(tracks, cells);
    virtual_list[K: RowKey](_ui, rows: &'a VirtualList<K>, row: impl Fn(&K) -> View<'a, M> + 'a)
        => crate::virtual_list(rows, row);
    tree(ui, branches: impl IntoIterator<Item = View<'a, M>> + 'a)
        => crate::collections::design_tree(ui, branches);
    split_pane(_ui, first: View<'a, M>, second: View<'a, M>, left_percent: u8)
        => crate::split_pane(first, second, left_percent);
    accordion(ui,
        header: impl Into<View<'a, M>>,
        expanded: bool,
        content: View<'a, M>,
        change: impl Fn(bool) -> M + Send + Sync + 'static
    )
        => crate::collections::design_accordion(ui, header.into(), expanded, content, change);
    scroll_view(_ui, axis: ScrollAxis, body: View<'a, M>) => crate::scroll_view(axis, body);
    scroll_bar(_ui, viewport: &NodeId, axis: Axis) => crate::scroll_bar(viewport, axis);
    scroll_indicator(_ui, viewport: &NodeId, axis: Axis) => crate::scroll_indicator(viewport, axis);
    progress_bar(_ui, value: Progress) => crate::progress_bar(value);
    progress_ring(_ui, value: Progress) => crate::progress_ring(value);
    alert(_ui, content: View<'a, M>) => crate::alert(content);
    badge(_ui, content: impl Into<View<'a, M>>) => crate::badge(content);
    toast(_ui, content: impl Into<View<'a, M>>) => crate::toast(content);
    loading(_ui, label: impl Into<Label<'a>> + 'a) => crate::loading(label);
}
