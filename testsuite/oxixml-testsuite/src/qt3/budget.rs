//! A per-case wall-clock budget, originally built for the QT3 drivers and now shared by
//! [`crate::xslt30`] too — a catalogue this size needs the same guarantee regardless of which
//! engine is under test, and *why* is the same reason in both places: see below.
//!
//! The catalogue contains queries this workspace's engines do not terminate on. Before the
//! catalogue-root (`shared`) environments were merged in, the drivers never reached them and the
//! full run finished in minutes; with those environments available the XQuery driver stopped
//! finishing at all. A driver that hangs measures nothing, so every case now runs on a worker
//! thread under [`CASE_BUDGET`] and a case that overruns is recorded as a **failure** whose
//! message starts with [`TIMEOUT_MARKER`] — never as a skip, and never silently: a case this
//! engine cannot finish is a conformance failure, and it has to be visible in the failure dump so
//! that it can be root-caused. XSLT30's own catalogue has no case known to hang the same way, but
//! it inherits the same bound for a different reason: run through `oxixml_testsuite::all_suites`/
//! `oxixml-conformance-report`, it runs *after* QT3, and a QT3 case that timed out leaves its
//! worker thread abandoned and running (see below) for the rest of the process — competing for
//! CPU with everything that follows, XSLT30 included. A per-case budget is what turns "the
//! combined run's total wall time depends on how much of that contention there happens to be"
//! into "bounded, regardless".
//!
//! When a case overruns, its worker is *abandoned*: there is no safe way to cancel a running
//! computation in Rust, so the thread is left where it is, the runner drops its handles to it and
//! a fresh worker takes over. An abandoned worker keeps one query's working set alive until the
//! process exits, which is why the budget is generous but finite and why the runner is shared
//! across a whole driver run rather than re-created per case.

use std::sync::mpsc;
use std::time::Duration;

use crate::assertions::Verdict;

/// The environment variable that overrides [`CASE_BUDGET`], in whole seconds.
///
/// Triage only: shortening the budget turns "slow" into "timed out" and changes what the run
/// measures, so a reported conformance number must always come from a run that leaves it unset.
pub(crate) const CASE_BUDGET_VAR: &str = "OXIXML_QT3_CASE_BUDGET_SECS";

/// How long one test case may run before its driver gives up on it.
///
/// Long enough that no case which merely *is* slow (the suite has several that build large
/// intermediate sequences) is mistaken for one that does not terminate, short enough that a
/// handful of non-terminating cases cannot dominate a full-catalogue run.
pub(crate) const CASE_BUDGET: Duration = Duration::from_secs(30);

/// The prefix every timed-out case's failure message carries, so that a failure dump can be
/// filtered down to exactly the cases that ran out of time.
pub(crate) const TIMEOUT_MARKER: &str = "TIMEOUT";

/// The environment variable that turns on per-test-set progress lines on standard error, shared
/// by every driver that calls [`progress`] — the QT3 pair and `xslt30` alike, so one variable
/// gives visibility into a whole `all_suites()`/`oxixml-conformance-report` run.
///
/// A full-catalogue run takes minutes; without progress there is no way to tell a long run from a
/// stuck one, which is exactly the distinction this crate's own history has needed.
pub(crate) const PROGRESS_VAR: &str = "OXIXML_QT3_PROGRESS";

/// Writes one progress line to standard error, when [`PROGRESS_VAR`] is set. `driver` is the
/// full bracketed label a caller wants (e.g. `"qt3-xpath"`, `"xslt30"`), not just an engine name,
/// so each driver controls its own line's shape.
pub(crate) fn progress(driver: &str, test_set: &str) {
    if std::env::var_os(PROGRESS_VAR).is_some() {
        eprintln!("[{driver}] {test_set}");
    }
}

/// The stack a worker thread gets: the catalogue is full of deeply nested/recursive expressions
/// built specifically to stress a recursive-descent implementation, and a stack overflow aborts
/// the *process*, so this has to be sized for the worst case the catalogue contains rather than
/// for the average one. Matched to what the per-crate QT3 harness in `oxixml-xquery` uses, which
/// is known to survive the whole catalogue.
const WORKER_STACK: usize = 512 * 1024 * 1024;

/// The budget in force for this process.
pub(crate) fn case_budget() -> Duration {
    match std::env::var(CASE_BUDGET_VAR) {
        Ok(text) => match text.trim().parse::<u64>() {
            Ok(seconds) if seconds > 0 => Duration::from_secs(seconds),
            _ => CASE_BUDGET,
        },
        Err(_) => CASE_BUDGET,
    }
}

/// What running one case produced: `None` when the driver could not reproduce the case's
/// environment (a skip), otherwise the assertion checker's verdict.
pub(crate) type CaseOutcome = Option<Verdict>;

/// A unit of work handed to the worker thread.
type Job = Box<dyn FnOnce() -> CaseOutcome + Send + 'static>;

/// Runs QT3 cases on a worker thread, one at a time, under [`case_budget`].
pub(crate) struct CaseRunner {
    jobs: mpsc::Sender<Job>,
    results: mpsc::Receiver<CaseOutcome>,
    budget: Duration,
}

impl CaseRunner {
    /// Starts a runner with a fresh worker, enforcing [`case_budget`].
    pub(crate) fn new() -> Self {
        Self::with_budget(case_budget())
    }

    /// Starts a runner with an explicit budget (the tests use this; drivers use [`Self::new`]).
    pub(crate) fn with_budget(budget: Duration) -> Self {
        let (jobs, results) = Self::spawn_worker();
        Self {
            jobs,
            results,
            budget,
        }
    }

    fn spawn_worker() -> (mpsc::Sender<Job>, mpsc::Receiver<CaseOutcome>) {
        let (jobs, incoming) = mpsc::channel::<Job>();
        let (outgoing, results) = mpsc::channel::<CaseOutcome>();
        // A failure to spawn leaves `incoming`/`outgoing` dropped, so the very first `run` sees a
        // closed channel and reports the case as timed out rather than panicking the driver.
        drop(
            std::thread::Builder::new()
                .stack_size(WORKER_STACK)
                .spawn(move || {
                    while let Ok(job) = incoming.recv() {
                        if outgoing.send(job()).is_err() {
                            break;
                        }
                    }
                }),
        );
        (jobs, results)
    }

    /// Replaces the abandoned worker with a fresh one.
    fn restart(&mut self) {
        let (jobs, results) = Self::spawn_worker();
        self.jobs = jobs;
        self.results = results;
    }

    /// The budget this runner enforces, for the message a caller writes on a timeout.
    pub(crate) const fn budget(&self) -> Duration {
        self.budget
    }

    /// Runs `job` to completion, or answers `None` when it did not finish within the budget.
    ///
    /// On a timeout the worker is abandoned (it is still inside the query) and a fresh one takes
    /// over, so the very next case is unaffected.
    pub(crate) fn run(&mut self, job: Job) -> Option<CaseOutcome> {
        if self.jobs.send(job).is_err() {
            self.restart();
            return None;
        }
        match self.results.recv_timeout(self.budget) {
            Ok(outcome) => Some(outcome),
            Err(_) => {
                self.restart();
                None
            }
        }
    }
}

/// The failure message recorded for a case that ran out of time.
///
/// `detail` is the case's query/expression text, truncated so that one pathological case cannot
/// bloat a whole failure dump.
pub(crate) fn timeout_message(budget: Duration, detail: &str) -> String {
    const MAX_DETAIL: usize = 4000;
    let flattened: String = detail.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown = match flattened.char_indices().nth(MAX_DETAIL) {
        Some((end, _)) => format!("{}…", &flattened[..end]),
        None => flattened,
    };
    format!(
        "{TIMEOUT_MARKER}: did not finish within {}s — {shown}",
        budget.as_secs()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_that_finishes_returns_its_outcome() {
        let mut runner = CaseRunner::new();
        let outcome = runner
            .run(Box::new(|| Some(Verdict::Pass)))
            .expect("the job finished");
        assert_eq!(outcome, Some(Verdict::Pass));
    }

    #[test]
    fn a_job_that_overruns_is_abandoned_and_the_next_one_still_runs() {
        let mut runner = CaseRunner::with_budget(Duration::from_millis(200));
        let timed_out = runner.run(Box::new(|| {
            std::thread::sleep(Duration::from_secs(30));
            Some(Verdict::Pass)
        }));
        assert!(timed_out.is_none(), "the job must overrun its budget");
        let next = runner
            .run(Box::new(|| Some(Verdict::Fail("next".to_owned()))))
            .expect("a fresh worker took over");
        assert_eq!(next, Some(Verdict::Fail("next".to_owned())));
    }

    #[test]
    fn a_timeout_message_is_marked_and_bounded() {
        let message = timeout_message(Duration::from_secs(30), "for $x in 1 to 10\n  return $x");
        assert!(message.starts_with(TIMEOUT_MARKER));
        assert!(message.contains("30s"));
        assert!(
            message.contains("for $x in 1 to 10 return $x"),
            "the query text is flattened onto one line: {message}"
        );

        let long = "x".repeat(10_000);
        let bounded = timeout_message(Duration::from_secs(30), &long);
        assert!(bounded.len() < 4_200, "one case cannot bloat a dump");
        assert!(bounded.ends_with('…'));
    }

    #[test]
    fn the_default_budget_is_used_when_the_override_is_absent_or_junk() {
        if std::env::var_os(CASE_BUDGET_VAR).is_some() {
            return; // A triage run set it; the default is not what is in force.
        }
        assert_eq!(case_budget(), CASE_BUDGET);
    }
}
