//! A tiny least-recently-used holder, for the few whole worlds the picker can afford to keep.

/// Up to `capacity` values by key, the most recently put first.
pub(crate) struct Lru<K, V> {
    capacity: usize,
    entries: Vec<(K, V)>,
}

impl<K: PartialEq, V> Lru<K, V> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: Vec::new(),
        }
    }

    /// Holds `value` under `key`, first in line; returns whatever that
    /// pushed out - the old value under `key`, or the least recent one - for
    /// the caller to dispose of.
    pub(crate) fn put(&mut self, key: K, value: V) -> Option<V> {
        let old = self
            .entries
            .iter()
            .position(|(k, _)| *k == key)
            .map(|i| self.entries.remove(i).1);
        self.entries.insert(0, (key, value));
        let evicted = (self.entries.len() > self.capacity)
            .then(|| self.entries.pop().map(|(_, v)| v))
            .flatten();
        old.or(evicted)
    }

    pub(crate) fn contains(&self, key: &K) -> bool {
        self.entries.iter().any(|(k, _)| k == key)
    }

    /// Takes the value under `key` out.
    pub(crate) fn take(&mut self, key: &K) -> Option<V> {
        let index = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(index).1)
    }

    /// Takes every value out.
    pub(crate) fn drain(&mut self) -> Vec<V> {
        self.entries.drain(..).map(|(_, v)| v).collect()
    }
}
