//! Owned model references suitable for equality-based resource caches.
use std::collections::BTreeMap;

/// Model transform used by a displayed item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ItemDisplay {
    /// Untransformed model.
    #[default]
    None,
    /// Inventory icon.
    Gui,
    /// Dropped item.
    Ground,
    /// Item frame.
    Fixed,
    /// Head equipment.
    Head,
    /// First-person left hand.
    FirstPersonLeft,
    /// First-person right hand.
    FirstPersonRight,
    /// Third-person left hand.
    ThirdPersonLeft,
    /// Third-person right hand.
    ThirdPersonRight,
}
/// Native item and optional resource-pack model override.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ItemSpec {
    /// Native item identifier.
    pub id: String,
    /// Resource-pack model identifier.
    pub model: Option<String>,
    /// Display transform.
    pub display: ItemDisplay,
}
impl ItemSpec {
    /// Use the item's default resource.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            model: None,
            display: ItemDisplay::default(),
        }
    }
    /// Select a custom pack resource.
    #[must_use]
    pub fn model(mut self, name: impl Into<String>) -> Self {
        self.model = Some(name.into());
        self
    }
    /// Choose a display transform.
    #[must_use]
    pub fn display(mut self, display: ItemDisplay) -> Self {
        self.display = display;
        self
    }
}
impl<T: Into<String>> From<T> for ItemSpec {
    fn from(id: T) -> Self {
        Self::new(id)
    }
}
/// Native block identifier and canonical state properties.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BlockSpec {
    /// Native block identifier.
    pub id: String,
    /// State property values keyed by property name.
    pub states: BTreeMap<String, String>,
}
impl BlockSpec {
    /// Use the default block state.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            states: BTreeMap::new(),
        }
    }
    /// Set or replace a state property.
    #[must_use]
    pub fn state(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.states.insert(key.into(), value.into());
        self
    }
}
impl<T: Into<String>> From<T> for BlockSpec {
    fn from(id: T) -> Self {
        Self::new(id)
    }
}
