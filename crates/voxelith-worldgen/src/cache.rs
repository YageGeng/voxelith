use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use typed_builder::TypedBuilder;

/// Something that a cache and its users hold on to together, or the knowledge that there is
/// nothing.
pub(crate) trait Shared: Clone {
    /// Remembers it without holding on to it.
    type Trace;

    /// Leave a trace, unless the cache is the only one that still holds it.
    fn lend(&self) -> Option<Self::Trace>;

    /// Follow a trace, as long as anybody holds what it leads to.
    fn follow(trace: &Self::Trace) -> Option<Self>;
}

impl<T> Shared for Arc<T> {
    type Trace = Weak<T>;

    /// Count the others.
    fn lend(&self) -> Option<Weak<T>> {
        (Self::strong_count(self) > 1).then(|| Self::downgrade(self))
    }

    /// Hold on to it once more.
    fn follow(trace: &Weak<T>) -> Option<Self> {
        trace.upgrade()
    }
}

impl<T> Shared for Option<Arc<T>> {
    type Trace = Weak<T>;

    /// Nobody holds on to nothing.
    fn lend(&self) -> Option<Weak<T>> {
        self.as_ref()?.lend()
    }

    /// Only something ever leaves a trace.
    fn follow(trace: &Weak<T>) -> Option<Self> {
        trace.upgrade().map(Some)
    }
}

/// Bound completed values independently from callers still computing a miss.
pub(crate) struct LruCache<K, V: Shared> {
    capacity: usize,
    state: Mutex<CacheState<K, V>>,
}

#[derive(TypedBuilder)]
struct CacheState<K, V: Shared> {
    ready: HashMap<K, (u64, V)>,
    #[builder(default)]
    pending: HashMap<K, Arc<OnceLock<V>>>,
    /// Entries that had to go while somebody still held them. As long as anybody does, nobody
    /// builds the same again.
    #[builder(default)]
    lent: HashMap<K, V::Trace>,
    #[builder(default)]
    clock: u64,
}

impl<K: Eq + Hash + Copy, V: Shared> CacheState<K, V> {
    /// Look a completed entry up, which protects it from the next evictions.
    fn find(&mut self, key: K, capacity: usize) -> Option<V> {
        self.clock += 1;
        if let Some((last, value)) = self.ready.get_mut(&key) {
            *last = self.clock;
            return Some(value.clone());
        }
        let value = V::follow(&self.lent.remove(&key)?)?;
        self.insert(key, &value, capacity);
        Some(value)
    }

    /// Complete an entry, and make room for it.
    fn insert(&mut self, key: K, value: &V, capacity: usize) {
        if capacity == 0 {
            return;
        }
        // Partition once per batch to amortize the locked scan over many misses.
        if self.ready.len() == capacity {
            let stamps = self.ready.iter().map(|(&key, &(at, _))| (key, at));
            let mut entries: Vec<_> = stamps.collect();
            let count = (capacity / 8).max(1);
            entries.select_nth_unstable_by_key(count - 1, |&(_, at)| at);
            self.lent.retain(|_, trace| V::follow(trace).is_some());
            for (oldest, _) in entries.into_iter().take(count) {
                let old = self.ready.remove(&oldest);
                if let Some(trace) = old.and_then(|(_, value)| value.lend()) {
                    self.lent.insert(oldest, trace);
                }
            }
        }
        self.clock += 1;
        self.ready.insert(key, (self.clock, value.clone()));
    }
}

impl<K: Eq + Hash + Copy, V: Shared> LruCache<K, V> {
    /// Reserve space for the configured number of completed entries.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            state: Mutex::new(
                CacheState::builder()
                    .ready(HashMap::with_capacity(capacity))
                    .build(),
            ),
        }
    }

    /// Read an entry that somebody has completed, and leave everything else alone.
    pub fn ready(&self, key: K) -> Option<V> {
        let mut state = self.state.lock().expect("cache state poisoned");
        state.find(key, self.capacity)
    }

    /// Share a single build per key without holding the map lock during generation.
    pub fn get_or_build<T: Into<V>>(
        &self,
        key: K,
        build: impl FnOnce() -> T,
    ) -> V {
        let slot = {
            let mut state = self.state.lock().expect("cache state poisoned");
            if let Some(value) = state.find(key, self.capacity) {
                return value;
            }
            Arc::clone(state.pending.entry(key).or_default())
        };

        slot.get_or_init(|| {
            let value = build().into();
            let mut state = self.state.lock().expect("cache state poisoned");
            // Publish atomically with removal from pending. Other misses cannot
            // evict a pending slot or cause waiters to start a second build.
            state.pending.remove(&key);
            state.insert(key, &value, self.capacity);
            value
        })
        .clone()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use super::*;

    /// A hit must protect the previously oldest key on the next insertion.
    #[test]
    fn lru_evicts_least_recently_used() {
        let cache = LruCache::<_, Arc<_>>::new(2);
        let a = cache.get_or_build('a', || 1);
        assert_eq!(*cache.get_or_build('b', || 2), 2);
        assert!(Arc::ptr_eq(&a, &cache.get_or_build('a', || 3)));
        cache.get_or_build('c', || 4);
        assert!(Arc::ptr_eq(&a, &cache.get_or_build('a', || 5)));
        assert_eq!(*cache.get_or_build('b', || 6), 6);
    }

    /// Nobody builds or waits for a value that is only read if it is there, but it stays longer.
    #[test]
    fn ready_values_need_no_build() {
        let cache = LruCache::<_, Arc<_>>::new(2);
        assert!(cache.ready('a').is_none());
        cache.get_or_build('a', || {
            assert!(cache.ready('a').is_none());
            1
        });
        cache.get_or_build('b', || 2);
        assert_eq!(cache.ready('a').as_deref(), Some(&1));
        cache.get_or_build('c', || 3);
        assert!(cache.ready('a').is_some() && cache.ready('b').is_none());
    }

    /// A full batch removes the two coldest entries and leaves room for another miss.
    #[test]
    fn batch_eviction_respects_recent_hits() {
        let cache = LruCache::<_, Arc<_>>::new(16);
        for i in 0..16 {
            cache.get_or_build(i, || i);
        }
        assert!(cache.ready(0).is_some(), "hot key was lost");
        cache.get_or_build(16, || 16);
        let state = cache.state.lock().unwrap();
        assert_eq!(state.ready.len(), 15);
        assert!(state.ready.contains_key(&0));
        assert!(!state.ready.contains_key(&1));
        assert!(!state.ready.contains_key(&2));
    }

    /// An entry that somebody still uses comes back instead of a second one, however long ago
    /// it was, and nobody remembers it after its last user.
    #[test]
    fn lent_values_come_back() {
        let cache = LruCache::<_, Arc<_>>::new(1);
        let a = cache.get_or_build('a', || 1);
        cache.get_or_build('b', || 2);
        cache.get_or_build('c', || 3);
        assert!(Arc::ptr_eq(&a, &cache.get_or_build('a', || 4)));
        cache.get_or_build('b', || 5);
        assert!(cache.ready('a').is_some_and(|it| Arc::ptr_eq(&a, &it)));
        cache.get_or_build('b', || 6);
        drop(a);
        assert_eq!(*cache.get_or_build('a', || 7), 7);
        assert!(cache.state.lock().unwrap().lent.is_empty());
    }

    /// Nothing is worth remembering as well, but nobody holds on to it.
    #[test]
    fn nothing_leaves_no_trace() {
        let cache = LruCache::<_, Option<Arc<i32>>>::new(1);
        let some = cache.get_or_build('a', || Some(Arc::new(1)));
        assert_eq!(cache.get_or_build('b', || None), None);
        assert_eq!(cache.ready('b'), Some(None));
        // Whoever holds what was in the entry gets the same again.
        let again = cache.get_or_build('a', || None);
        assert!(Arc::ptr_eq(&some.unwrap(), &again.unwrap()));
        assert!(cache.ready('b').is_none());
        assert!(cache.state.lock().unwrap().lent.is_empty());
    }

    /// Synchronize eight callers on a cold key and compare their shared allocation.
    #[test]
    fn single_flight_builds_once() {
        let cache = LruCache::<_, Arc<_>>::new(2);
        let start = Barrier::new(8);
        let builds = AtomicUsize::new(0);
        thread::scope(|scope| {
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        cache.get_or_build(0, || {
                            builds.fetch_add(1, Ordering::SeqCst)
                        })
                    })
                })
                .collect();
            let values: Vec<_> =
                handles.into_iter().map(|h| h.join().unwrap()).collect();
            assert!(values.array_windows().all(|[a, b]| Arc::ptr_eq(a, b)));
        });
        assert_eq!(builds.load(Ordering::SeqCst), 1);
    }

    /// Filling a capacity-one cache on another thread must leave the first flight intact.
    #[test]
    fn pending_build_survives_eviction() {
        let cache = LruCache::<_, Arc<_>>::new(1);
        let started = Barrier::new(2);
        let release = Barrier::new(2);
        thread::scope(|scope| {
            let handle = scope.spawn(|| {
                cache.get_or_build('a', || {
                    started.wait();
                    release.wait();
                    1
                })
            });
            started.wait();
            cache.get_or_build('b', || 2);
            cache.get_or_build('c', || 3);
            let pending =
                cache.state.lock().unwrap().pending.contains_key(&'a');
            release.wait();
            assert!(pending);
            let a = handle.join().unwrap();
            assert!(Arc::ptr_eq(&a, &cache.get_or_build('a', || 4)));
        });
    }
}
