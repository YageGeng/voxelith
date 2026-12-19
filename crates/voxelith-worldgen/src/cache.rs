use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex, OnceLock};

/// Bound completed values independently from callers still computing a miss.
pub(crate) struct LruCache<K, V> {
    capacity: usize,
    state: Mutex<CacheState<K, V>>,
}

struct CacheState<K, V> {
    ready: HashMap<K, (u64, Arc<V>)>,
    pending: HashMap<K, Arc<OnceLock<Arc<V>>>>,
    clock: u64,
}

impl<K: Eq + Hash + Copy, V> LruCache<K, V> {
    /// Reserve space for the configured number of completed entries.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            state: Mutex::new(CacheState {
                ready: HashMap::with_capacity(capacity),
                pending: HashMap::new(),
                clock: 0,
            }),
        }
    }

    /// Share a single build per key without holding the map lock during generation.
    pub fn get_or_build(&self, key: K, build: impl FnOnce() -> V) -> Arc<V> {
        let slot = {
            let mut state = self.state.lock().expect("cache state poisoned");
            state.clock += 1;
            let now = state.clock;
            if let Some((last, value)) = state.ready.get_mut(&key) {
                *last = now;
                return Arc::clone(value);
            }
            Arc::clone(state.pending.entry(key).or_default())
        };

        Arc::clone(slot.get_or_init(|| {
            let value = Arc::new(build());
            let mut state = self.state.lock().expect("cache state poisoned");
            // Publish atomically with removal from pending. Other misses cannot
            // evict a pending slot or cause waiters to start a second build.
            state.pending.remove(&key);
            if self.capacity > 0 {
                // Partition once per batch to amortize the locked scan over many misses.
                if state.ready.len() == self.capacity {
                    let mut entries: Vec<_> = state
                        .ready
                        .iter()
                        .map(|(&key, &(stamp, _))| (key, stamp))
                        .collect();
                    let count = (self.capacity / 8).max(1);
                    entries.select_nth_unstable_by_key(
                        count - 1,
                        |&(_, stamp)| stamp,
                    );
                    for (oldest, _) in entries.into_iter().take(count) {
                        state.ready.remove(&oldest);
                    }
                }
                state.clock += 1;
                let now = state.clock;
                state.ready.insert(key, (now, Arc::clone(&value)));
            }
            value
        }))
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
        let cache = LruCache::new(2);
        let a = cache.get_or_build('a', || 1);
        let b = cache.get_or_build('b', || 2);
        assert!(Arc::ptr_eq(&a, &cache.get_or_build('a', || 3)));
        cache.get_or_build('c', || 4);
        assert!(Arc::ptr_eq(&a, &cache.get_or_build('a', || 5)));
        assert_eq!(*cache.get_or_build('b', || 6), 6);
        assert_eq!(*b, 2);
    }

    /// A full batch removes the two coldest entries and leaves room for another miss.
    #[test]
    fn batch_eviction_respects_recent_hits() {
        let cache = LruCache::new(16);
        for i in 0..16 {
            cache.get_or_build(i, || i);
        }
        cache.get_or_build(0, || panic!("hot key was lost"));
        cache.get_or_build(16, || 16);
        let state = cache.state.lock().unwrap();
        assert_eq!(state.ready.len(), 15);
        assert!(state.ready.contains_key(&0));
        assert!(!state.ready.contains_key(&1));
        assert!(!state.ready.contains_key(&2));
    }

    /// Synchronize eight callers on a cold key and compare their shared allocation.
    #[test]
    fn single_flight_builds_once() {
        let cache = LruCache::new(2);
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
        let cache = LruCache::new(1);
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
