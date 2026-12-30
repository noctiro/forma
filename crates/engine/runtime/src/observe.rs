//! A field index belongs to a model type, never to a process-wide registry.
use std::{cell::RefCell, ops::Deref, sync::Arc};

/// Fields read by one declaration. Empty means independent of the model.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Dependencies(Bits);

/// Fields modified by one accepted transaction.
#[derive(Clone, Debug, Default)]
pub struct ChangeSet(Bits);

#[derive(Clone, Debug, Eq, PartialEq)]
enum Bits {
    All,
    Inline(u64),
    Wide(Arc<Vec<u64>>),
}
impl Default for Bits {
    fn default() -> Self {
        Self::Inline(0)
    }
}
impl Bits {
    fn words(&self) -> &[u64] {
        match self {
            Self::Inline(word) => std::slice::from_ref(word),
            Self::Wide(words) => words,
            Self::All => &[],
        }
    }
    fn empty(&self) -> bool {
        matches!(self, Self::Inline(0))
    }
    fn mark(&mut self, index: usize) {
        let word = index / 64;
        let mask = 1 << (index % 64);
        match self {
            Self::All => {}
            Self::Inline(bits) if word == 0 => *bits |= mask,
            Self::Inline(bits) => {
                let mut words = vec![0; word + 1];
                words[0] = *bits;
                words[word] = mask;
                *self = Self::Wide(Arc::new(words));
            }
            Self::Wide(words) => {
                let words = Arc::make_mut(words);
                if words.len() <= word {
                    words.resize(word + 1, 0);
                }
                words[word] |= mask;
            }
        }
    }
    fn union(&mut self, other: &Self) {
        match (&mut *self, other) {
            (Self::All, _) | (_, Self::Inline(0)) => {}
            (_, Self::All) => *self = Self::All,
            (Self::Inline(a), Self::Inline(b)) => *a |= b,
            (Self::Inline(a), Self::Wide(b)) => {
                if *a & !b[0] == 0 {
                    *self = other.clone();
                } else {
                    let mut words = b.as_ref().clone();
                    words[0] |= *a;
                    *self = Self::Wide(Arc::new(words));
                }
            }
            (Self::Wide(words), other) => {
                let masks = other.words();
                if words.len() >= masks.len()
                    && words
                        .iter()
                        .zip(masks)
                        .all(|(word, mask)| mask & !word == 0)
                {
                    return;
                }
                let words = Arc::make_mut(words);
                if words.len() < masks.len() {
                    words.resize(masks.len(), 0);
                }
                for (word, mask) in words.iter_mut().zip(masks) {
                    *word |= mask;
                }
            }
        }
    }
}
impl Dependencies {
    /// Conservative subscription for an untracked or not-yet-built view.
    pub const fn all() -> Self {
        Self(Bits::All)
    }
    /// Whether this declaration read no model data.
    pub fn is_empty(&self) -> bool {
        self.0.empty()
    }
    /// Include independent inputs such as viewer preferences and post effects.
    pub fn include(&mut self, other: &Self) {
        self.0.union(&other.0);
    }
    /// Whether a publication can affect this declaration.
    pub fn intersects(&self, changes: &ChangeSet) -> bool {
        match (&self.0, &changes.0) {
            (Bits::Inline(a), Bits::Inline(b)) => a & b != 0,
            (Bits::All, b) | (b, Bits::All) => !b.empty(),
            (a, b) => a.words().iter().zip(b.words()).any(|(a, b)| a & b != 0),
        }
    }
}
impl ChangeSet {
    pub(crate) const fn new() -> Self {
        Self(Bits::Inline(0))
    }
    pub(crate) fn contains(&self, index: usize) -> bool {
        self.0
            .words()
            .get(index / 64)
            .is_some_and(|word| word & (1 << (index % 64)) != 0)
    }
    pub(crate) fn all() -> Self {
        Self(Bits::All)
    }
    pub(crate) fn is_all(&self) -> bool {
        matches!(self.0, Bits::All)
    }
    pub(crate) fn mark(&mut self, index: usize) {
        self.0.mark(index);
    }
    pub(crate) fn restore(&mut self, index: usize) {
        let word = index / 64;
        let clear = !(1 << (index % 64));
        match &mut self.0 {
            Bits::Inline(bits) if word == 0 => *bits &= clear,
            Bits::Wide(words) => {
                let words = Arc::make_mut(words);
                if let Some(bits) = words.get_mut(word) {
                    *bits &= clear;
                }
                while words.len() > 1 && words.last() == Some(&0) {
                    words.pop();
                }
                if words.len() == 1 {
                    self.0 = Bits::Inline(words[0]);
                }
            }
            _ => {}
        }
    }
    pub(crate) fn empty(&self) -> bool {
        self.0.empty()
    }
    pub(crate) fn include(&mut self, other: &Self) {
        self.0.union(&other.0);
    }
}

/// A typed field descriptor. The derive generates one constant per field.
pub struct Field<S, T> {
    pub(crate) index: usize,
    pub(crate) read: fn(&S) -> &T,
    pub(crate) write: fn(&mut S) -> &mut T,
}
impl<S, T> Copy for Field<S, T> {}
impl<S, T> Clone for Field<S, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<S, T> Field<S, T> {
    #[doc(hidden)]
    pub const fn new(index: usize, read: fn(&S) -> &T, write: fn(&mut S) -> &mut T) -> Self {
        Self { index, read, write }
    }
}

/// Local to one synchronous composition, including its deferred children.
#[derive(Default)]
pub struct Tracker(RefCell<Dependencies>);
impl Tracker {
    /// Attach a snapshot for the lifetime of this composition.
    pub fn read<'a, S>(&'a self, value: &'a S) -> Read<'a, S> {
        Read {
            value,
            tracker: Some(self),
        }
    }
    /// Finish tracking after resolving the entire declaration.
    pub fn finish(self) -> Dependencies {
        self.0.into_inner()
    }
}

/// A borrowed model. Generated getters record individual fields.
/// Dereferencing or calling [`Self::model`] observes the entire model.
pub struct Read<'a, S> {
    value: &'a S,
    tracker: Option<&'a Tracker>,
}
impl<S> Copy for Read<'_, S> {}
impl<S> Clone for Read<'_, S> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<'a, S> From<&'a S> for Read<'a, S> {
    fn from(value: &'a S) -> Self {
        Self {
            value,
            tracker: None,
        }
    }
}
impl<'a, S> Read<'a, S> {
    /// Borrow one field without copying it.
    pub fn field<T>(self, field: Field<S, T>) -> &'a T {
        if let Some(tracker) = self.tracker {
            tracker.0.borrow_mut().0.mark(field.index);
        }
        (field.read)(self.value)
    }
    /// Borrow an indivisible value, observing every change.
    pub fn model(self) -> &'a S {
        if let Some(tracker) = self.tracker {
            *tracker.0.borrow_mut() = Dependencies::all();
        }
        self.value
    }
}
impl<S> Deref for Read<'_, S> {
    type Target = S;
    fn deref(&self) -> &S {
        self.model()
    }
}

/// A single observable value, useful when a model has no independent fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Atom<T>(pub T);
impl<T> Atom<T> {
    /// Borrow the wrapped value.
    pub const fn get(&self) -> &T {
        &self.0
    }
}
impl<'a, T> Read<'a, Atom<T>> {
    /// Observe the whole atom and borrow its value for the lifetime of the
    /// snapshot, including any deferred children in the returned declaration.
    pub fn get(self) -> &'a T {
        self.model().get()
    }
}
impl<T> From<T> for Atom<T> {
    fn from(value: T) -> Self {
        Self(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_derives_resolve_runtime_types_without_an_external_crate_import() {
        #[derive(crate::Observable)]
        struct Model {
            score: u8,
            clock: u8,
        }
        let model = Model {
            score: 42,
            clock: 0,
        };
        let tracker = Tracker::default();
        assert_eq!(*tracker.read(&model).score(), 42);
        let fields = tracker.finish();
        let mut change = ChangeSet::default();
        change.mark(Model::CLOCK.index);
        assert!(!fields.intersects(&change));
        change.mark(Model::SCORE.index);
        assert!(fields.intersects(&change));
    }

    #[test]
    fn combining_inline_and_wide_masks_preserves_shared_sources_and_exact_membership() {
        let samples: &[&[usize]] = &[
            &[],
            &[0, 3, 63],
            &[0, 64],
            &[64, 65, 127],
            &[9, 128, 255, 256],
        ];
        for &left in samples {
            for &right in samples {
                let fields = |indices: &[usize]| {
                    let mut bits = Bits::default();
                    for &i in indices {
                        bits.mark(i);
                    }
                    bits
                };
                let a = Dependencies(fields(left));
                let b = Dependencies(fields(right));
                let mut union = a.clone();
                union.include(&b);
                union.include(&b);
                let mut changes = ChangeSet(union.0.clone());
                for index in (0..=256).rev() {
                    let mask = ChangeSet(fields(&[index]));
                    let member = left.contains(&index) || right.contains(&index);
                    assert_eq!(union.intersects(&mask), member);
                    assert_eq!(changes.contains(index), member);
                    changes.restore(index);
                    assert!(!changes.contains(index));
                }
                assert!(changes.empty());
                assert_eq!(a.0, fields(left));
                assert_eq!(b.0, fields(right));
                assert_eq!(union.0, fields(&[left, right].concat()));
                union.include(&Dependencies::all());
                assert_eq!(union, Dependencies::all());
            }
        }
    }

    #[test]
    fn wide_masks_union_without_aliasing_and_shrink_after_restore() {
        let mut low = Dependencies::default();
        low.0.mark(63);
        let mut high = Dependencies::default();
        high.0.mark(130);
        let mut changes = ChangeSet::default();
        changes.mark(64);
        assert!(!high.intersects(&changes));
        changes.mark(130);
        assert!(high.intersects(&changes));
        assert!(!low.intersects(&changes));
        low.include(&high);
        assert!(low.intersects(&changes));
        changes.restore(130);
        assert!(!low.intersects(&changes));
        changes.restore(64);
        assert!(changes.empty());
        assert!(!Dependencies::all().intersects(&changes));
        assert!(!Dependencies::default().intersects(&ChangeSet::all()));
    }
}
