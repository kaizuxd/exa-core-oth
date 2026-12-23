use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{PoisonError, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug)]
struct PendingEntry<V> {
    value: V,
    expires_at: Instant,
}

/// Потокобезопасная карта временных запросов со сроком жизни (TTL).
#[derive(Debug)]
pub struct PendingMap<K, V> {
    entries: RwLock<HashMap<K, PendingEntry<V>>>,
    auto_purge_threshold: usize,
}

impl<K, V> Default for PendingMap<K, V>
where
    K: Eq + Hash,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> PendingMap<K, V>
where
    K: Eq + Hash,
{
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: RwLock::new(HashMap::new()),
            auto_purge_threshold: 256,
        }
    }

    /// Вставляет или заменяет запрос с временем жизни `ttl`.
    /// Возвращает предыдущее неистёкшее значение, если оно было.
    pub fn insert_ttl(&self, key: K, value: V, ttl: Duration) -> Option<V> {
        let now = Instant::now();
        let mut map = self.entries.write().unwrap_or_else(PoisonError::into_inner);
        if map.len() >= self.auto_purge_threshold {
            map.retain(|_, entry| entry.expires_at > now);
        }
        let prev = map.insert(
            key,
            PendingEntry {
                value,
                expires_at: now + ttl,
            },
        )?;
        (prev.expires_at > now).then_some(prev.value)
    }

    /// Атомарно забирает значение, если оно ещё не истекло.
    pub fn take_valid(&self, key: &K) -> Option<V> {
        let now = Instant::now();
        let mut map = self.entries.write().unwrap_or_else(PoisonError::into_inner);
        let entry = map.remove(key)?;
        (entry.expires_at > now).then_some(entry.value)
    }

    /// Клонирует значение без удаления, если оно ещё не истекло.
    #[must_use]
    pub fn peek_cloned(&self, key: &K) -> Option<V>
    where
        V: Clone,
    {
        let now = Instant::now();
        let map = self.entries.read().unwrap_or_else(PoisonError::into_inner);
        let entry = map.get(key)?;
        (entry.expires_at > now).then(|| entry.value.clone())
    }

    #[must_use]
    pub fn contains_valid(&self, key: &K) -> bool {
        self.remaining(key).is_some()
    }

    #[must_use]
    pub fn remaining(&self, key: &K) -> Option<Duration> {
        let now = Instant::now();
        let map = self.entries.read().unwrap_or_else(PoisonError::into_inner);
        let entry = map.get(key)?;
        (entry.expires_at > now).then(|| entry.expires_at.saturating_duration_since(now))
    }

    pub fn remove(&self, key: &K) -> Option<V> {
        let mut map = self.entries.write().unwrap_or_else(PoisonError::into_inner);
        map.remove(key).map(|e| e.value)
    }

    pub fn purge_expired(&self) -> usize {
        let now = Instant::now();
        let mut map = self.entries.write().unwrap_or_else(PoisonError::into_inner);
        let before = map.len();
        map.retain(|_, entry| entry.expires_at > now);
        before.saturating_sub(map.len())
    }

    #[must_use]
    pub fn len(&self) -> usize {
        let map = self.entries.read().unwrap_or_else(PoisonError::into_inner);
        map.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_take_and_expire() {
        let map = PendingMap::new();
        assert!(map.insert_ttl(1u32, "trade", Duration::from_secs(30)).is_none());
        assert!(map.contains_valid(&1u32));
        assert_eq!(map.peek_cloned(&1u32), Some("trade"));
        assert_eq!(map.take_valid(&1u32), Some("trade"));
        assert!(!map.contains_valid(&1u32));

        assert!(map.insert_ttl(2u32, "expired", Duration::ZERO).is_none());
        assert_eq!(map.take_valid(&2u32), None);
    }
}