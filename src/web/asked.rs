//! Questions the dashboard asks a backend, owned by the server rather than by
//! the page that wants the answer. A question is asked once however many
//! pages want its answer at the same moment, and the answer is remembered
//! for a while, so reloading the page, or a second tab opening it, does not
//! ask the backend again. A failure (a backend that timed out or could not
//! say) is asked about again by every page that is opened. A page that is open
//! already keeps the answers it has shown, however old.
//!
//! Each replica keeps its own answers, so with N replicas a question may be
//! asked up to N times a minute.
//!
//! A key names everything the answer depends on, including when the
//! credentials were last saved, so a change to them is a new question on
//! every replica without anything being told to forget.

use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use askamastar::Changes;
use futures_util::stream;
use time::OffsetDateTime;
use tokio::sync::watch;

use crate::backend::choices::Choice;
use crate::backend::verify::Verified;

/// The questions of each kind the dashboard asks.
pub struct Questions {
    /// Whether a backend accepts the stored credentials, for the badge.
    pub(super) verdicts: Arc<Asked<Saved, Verified>>,
    /// The choices for a field that is a setting.
    pub(super) choices: Arc<Asked<(Saved, String), Choices>>,
}

/// A setting's choices, or why the backend gave none.
type Choices = Result<Vec<Choice>, String>;

/// What `sub` has stored for `mcp`, as it was saved at a moment, if anything is.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Saved {
    pub sub: String,
    pub mcp: String,
    pub at: Option<OffsetDateTime>,
}

/// How long an answer stands for a page that is opened.
const KEEP: Duration = Duration::from_secs(60);
/// How long one is remembered for the pages that are open.
const FORGET: Duration = Duration::from_secs(60 * 60);

impl Default for Questions {
    fn default() -> Self {
        let unasked = Err("the backend could not be asked".into());
        Self {
            verdicts: Asked::new(KEEP, Verified::Unknown, |v| *v != Verified::Unknown),
            choices: Asked::new(KEEP, unasked, Result::is_ok),
        }
    }
}

/// What is known of one question.
struct Known<V> {
    /// Which asking of this kind of question it was.
    asking: u64,
    answer: Answer<V>,
}

enum Answer<V> {
    /// Whoever asks holds the other end, and lets go of it once the answer is
    /// here.
    Awaited(watch::Receiver<()>),
    Here(Instant, V),
}

/// The questions of one kind.
pub(super) struct Asked<K, V> {
    known: Mutex<HashMap<K, Known<V>>>,
    /// How many times one was asked.
    askings: AtomicU64,
    /// How long an answer stands for a page that is opened.
    keep: Duration,
    /// The answer to a question that panicked as it was asked.
    broken: V,
    /// Whether an answer is definite, and so stands for a page that is opened.
    definite: fn(&V) -> bool,
}

impl<K, V> Asked<K, V>
where
    K: Clone + Eq + Hash + Send + 'static,
    V: Clone + Send + Sync + 'static,
{
    pub(super) fn new(keep: Duration, broken: V, definite: fn(&V) -> bool) -> Arc<Self> {
        Arc::new(Self {
            known: Mutex::default(),
            askings: AtomicU64::new(0),
            keep,
            broken,
            definite,
        })
    }

    fn known(&self) -> MutexGuard<'_, HashMap<K, Known<V>>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Has `key` answered by `work`, unless it is being asked or its answer
    /// stands: for a page that `opens` a definite one, for a while, and for one
    /// that is open any. The work runs on a task of its own, so nobody waits for
    /// it here and whoever leaves does not cancel it for the others.
    ///
    /// Returns which asking the answer is of. A later one is a higher number.
    pub(super) fn ask<F>(self: &Arc<Self>, key: K, opens: bool, work: impl FnOnce() -> F) -> u64
    where
        F: Future<Output = V> + Send + 'static,
    {
        let (told, landed) = watch::channel(());
        let asking = {
            let mut known = self.known();
            if let Some(Known { asking, answer }) = known.get(&key)
                && match answer {
                    Answer::Awaited(_) => true,
                    Answer::Here(at, answer) => {
                        !opens || at.elapsed() < self.keep && (self.definite)(answer)
                    }
                }
            {
                return *asking;
            }
            let asking = self.askings.fetch_add(1, Ordering::Relaxed) + 1;
            let answer = Answer::Awaited(landed);
            known.insert(key.clone(), Known { asking, answer });
            asking
        };
        let work = tokio::spawn(work());
        let asked = self.clone();
        tokio::spawn(async move {
            let answer = work.await.unwrap_or_else(|_| asked.broken.clone());
            asked.settle(key, asking, answer);
            drop(told);
        });
        asking
    }

    /// The answer to `key`, once it is here.
    pub(super) fn answer(&self, key: &K) -> Option<V> {
        match &self.known().get(key)?.answer {
            Answer::Awaited(_) => None,
            Answer::Here(_, answer) => Some(answer.clone()),
        }
    }

    /// Says so once as the answer to `key` lands, and nothing if it is here.
    pub(super) fn landing(&self, key: &K) -> Changes {
        let known = self.known();
        let Some(Answer::Awaited(landed)) = known.get(key).map(|known| &known.answer) else {
            return Changes::default();
        };
        let mut landed = landed.clone();
        stream::once(async move { drop(landed.changed().await) }).into()
    }

    fn settle(&self, key: K, asking: u64, answer: V) {
        let mut known = self.known();
        known.retain(|_, known| match &known.answer {
            Answer::Awaited(_) => true,
            Answer::Here(at, _) => at.elapsed() < FORGET,
        });
        let answer = Answer::Here(Instant::now(), answer);
        known.insert(key, Known { asking, answer });
    }
}

#[cfg(test)]
mod tests;
