//! Questions the dashboard asks a backend, owned by the server rather than by
//! the page that wants the answer. A question is asked once however many
//! pages want its answer at the same moment, and the answer is remembered
//! for a while, so reloading the page, or a second tab opening it, does not
//! ask the backend again. A failure (a backend that timed out or could not
//! say) is remembered only for the pages that are open: one that is opened
//! asks again.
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

const KEEP: Duration = Duration::from_secs(60);

impl Default for Questions {
    fn default() -> Self {
        let unasked = Err("the backend could not be asked".into());
        Self {
            verdicts: Asked::new(KEEP, Verified::Unknown, |v| *v != Verified::Unknown),
            choices: Asked::new(KEEP, unasked, Result::is_ok),
        }
    }
}

/// What is known of one question: in flight, or answered at a moment.
enum Known<V> {
    /// Whoever asks holds the other end, and lets go of it once the answer is
    /// here.
    Asking(watch::Receiver<()>),
    Answered(Instant, V),
}

/// The questions of one kind.
pub(super) struct Asked<K, V> {
    known: Mutex<HashMap<K, Known<V>>>,
    /// How long an answer stands before the question is asked again.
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
            keep,
            broken,
            definite,
        })
    }

    fn known(&self) -> MutexGuard<'_, HashMap<K, Known<V>>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Has `key` answered by `work`, unless it is being asked or its answer
    /// stands. A failure stands too, unless this is for a page that `opens`.
    /// The work runs on a task of its own, so nobody waits for it here and
    /// whoever leaves does not cancel it for the others.
    pub(super) fn ask<F>(self: &Arc<Self>, key: K, opens: bool, work: impl FnOnce() -> F)
    where
        F: Future<Output = V> + Send + 'static,
    {
        let (asking, landed) = watch::channel(());
        {
            let mut known = self.known();
            let stands = known.get(&key).is_some_and(|known| match known {
                Known::Asking(_) => true,
                Known::Answered(at, answer) => {
                    at.elapsed() < self.keep && (!opens || (self.definite)(answer))
                }
            });
            if stands {
                return;
            }
            known.insert(key.clone(), Known::Asking(landed));
        }
        let work = tokio::spawn(work());
        let asked = self.clone();
        tokio::spawn(async move {
            let answer = work.await.unwrap_or_else(|_| asked.broken.clone());
            asked.settle(key, answer);
            drop(asking);
        });
    }

    /// The answer to `key`, once it is here.
    pub(super) fn answer(&self, key: &K) -> Option<V> {
        match self.known().get(key)? {
            Known::Asking(_) => None,
            Known::Answered(_, answer) => Some(answer.clone()),
        }
    }

    /// Says so once as the answer to `key` lands, and nothing if it is here.
    pub(super) fn landing(&self, key: &K) -> Changes {
        let mut landed = match self.known().get(key) {
            Some(Known::Asking(landed)) => landed.clone(),
            _ => return Changes::default(),
        };
        stream::once(async move { drop(landed.changed().await) }).into()
    }

    fn settle(&self, key: K, answer: V) {
        let mut known = self.known();
        known.retain(|_, known| match known {
            Known::Asking(_) => true,
            // A page that found it standing is yet to read it.
            Known::Answered(at, _) => at.elapsed() < self.keep * 2,
        });
        known.insert(key, Known::Answered(Instant::now(), answer));
    }
}

#[cfg(test)]
mod tests;
