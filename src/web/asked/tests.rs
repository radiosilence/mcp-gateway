use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

const LONG: Duration = Duration::from_secs(60);

/// A question whose answer is `0` when the backend could not say.
fn asked(keep: Duration) -> Arc<Asked<&'static str, u32>> {
    Asked::new(keep, 0, |v| *v != 0)
}

/// The answer to `key`, once it has landed.
async fn landed(asked: &Asked<&'static str, u32>, key: &'static str) -> u32 {
    let awaited = match asked.known().get(key).map(|known| &known.answer) {
        Some(Answer::Awaited(landed)) => Some(landed.clone()),
        _ => None,
    };
    if let Some(mut landed) = awaited {
        drop(landed.changed().await);
    }
    asked.answer(&key).unwrap()
}

#[tokio::test]
async fn a_question_in_flight_is_asked_once_and_its_answer_remembered() {
    let asked = asked(LONG);
    let times = Arc::new(AtomicUsize::new(0));
    let ask = || {
        let times = times.clone();
        asked.ask("k", true, || async move {
            times.fetch_add(1, Ordering::SeqCst);
            7
        });
    };
    ask();
    ask();
    assert_eq!(asked.answer(&"k"), None, "in flight");
    assert_eq!(landed(&asked, "k").await, 7);
    ask();
    assert_eq!(asked.answer(&"k"), Some(7));
    assert_eq!(times.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_lapsed_answer_is_asked_again_by_a_page_that_opens_alone() {
    let asked = asked(Duration::from_millis(10));
    asked.ask("k", true, || async { 1 });
    assert_eq!(landed(&asked, "k").await, 1);
    tokio::time::sleep(Duration::from_millis(12)).await;
    asked.ask("k", false, || async { 2 });
    assert_eq!(asked.answer(&"k"), Some(1));
    asked.ask("k", true, || async { 2 });
    assert_eq!(landed(&asked, "k").await, 2);
}

#[tokio::test]
async fn a_question_that_panicked_is_a_failure() {
    let asked = asked(LONG);
    asked.ask("k", true, || async { panic!("the backend client broke") });
    assert_eq!(landed(&asked, "k").await, 0);
}

/// Else a page that is open would ask for as long as the backend fails.
#[tokio::test]
async fn a_failure_stands_for_a_page_that_is_open_and_not_for_one_that_opens() {
    let asked = asked(LONG);
    asked.ask("k", true, || async { 0 });
    assert_eq!(landed(&asked, "k").await, 0);
    asked.ask("k", false, || async { 5 });
    assert_eq!(asked.answer(&"k"), Some(0));
    asked.ask("k", true, || async { 5 });
    assert_eq!(landed(&asked, "k").await, 5);
}
