//! Answers asked of the proxy off the UI thread. On the proxy transport the plugins run in the
//! proxy, so what a surface draws has to be asked for over the pipe: [`Asked::get`] returns what
//! was last answered, at once, and queues the question when that answer is missing or old.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The most keys kept; past it the answers start over.
const MAX_KEYS: usize = 10_000;

/// What is known about each key asked for.
pub struct Asked<K, V> {
    /// Per key: the answer, if there is one, and when it was last asked.
    known: Mutex<HashMap<K, (Option<V>, Instant)>>,
    ask: Mutex<Sender<K>>,
    /// How old an answer gets before it is asked again.
    stale: Duration,
    /// How soon a key with no answer is asked about again.
    retry: Duration,
}

impl<K: Copy + Eq + Hash, V: Copy> Asked<K, V> {
    /// The store and the questions it will send.
    pub fn new(stale: Duration, retry: Duration) -> (Asked<K, V>, Receiver<K>) {
        let (ask, asked) = channel();
        let store = Asked {
            known: Mutex::new(HashMap::new()),
            ask: Mutex::new(ask),
            stale,
            retry,
        };
        (store, asked)
    }

    /// The last answer for `key`; asks again when there is none or it is old.
    pub fn get(&self, key: K, now: Instant) -> Option<V> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let (answer, due) = match known.get(&key) {
            Some(&(answer, asked)) => {
                let wait = if answer.is_some() {
                    self.stale
                } else {
                    self.retry
                };
                (answer, now.saturating_duration_since(asked) >= wait)
            }
            None => (None, true),
        };
        if due {
            if known.len() >= MAX_KEYS {
                known.clear();
            }
            known.insert(key, (answer, now));
            let ask = self.ask.lock().unwrap_or_else(PoisonError::into_inner);
            // A closed channel only means nobody answers.
            let _ = ask.send(key);
        }
        answer
    }

    /// Keeps an answer; `None` forgets the last one.
    pub fn answer(&self, key: K, answer: Option<V>) {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let asked = known.get(&key).map_or_else(Instant::now, |&(_, at)| at);
        known.insert(key, (answer, asked));
    }
}

/// Starts a thread named `name` that answers each question with `fetch`; its `None` (the proxy
/// could not be reached) keeps the last answer.
pub fn spawn<K, V>(
    name: &str,
    stale: Duration,
    retry: Duration,
    fetch: impl Fn(K) -> Option<Option<V>> + Send + 'static,
) -> std::io::Result<Arc<Asked<K, V>>>
where
    K: Copy + Eq + Hash + Send + 'static,
    V: Copy + Send + 'static,
{
    let (store, asked) = Asked::new(stale, retry);
    let store = Arc::new(store);
    let answers = store.clone();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            for key in asked {
                if let Some(answer) = fetch(key) {
                    answers.answer(key, answer);
                }
            }
        })?;
    Ok(store)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STALE: Duration = Duration::from_secs(60);
    const RETRY: Duration = Duration::from_secs(5);

    #[test]
    fn it_asks_once_per_wait_and_keeps_the_answer() {
        let (store, asked) = Asked::<u64, u64>::new(STALE, RETRY);
        let start = Instant::now();
        assert_eq!(store.get(1, start), None);
        assert_eq!(store.get(1, start), None);
        assert_eq!(store.get(1, start + RETRY), None);
        assert_eq!(asked.try_iter().count(), 2);
        store.answer(1, Some(7));
        assert_eq!(store.get(1, start + RETRY), Some(7));
        assert_eq!(asked.try_iter().count(), 0);
        assert_eq!(store.get(1, start + RETRY + STALE), Some(7));
        assert_eq!(asked.try_iter().count(), 1);
        store.answer(1, None);
        assert_eq!(store.get(1, start + RETRY + STALE), None);
    }
}
