//! One thread that owns what may not leave it, such as the live controls of other
//! apps, and runs one job at a time. Here is also decided whether a job may still
//! act when its caller has stopped waiting.
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, SyncSender, TrySendError},
        Arc, Mutex,
    },
    time::Duration,
};

use tokio::sync::{oneshot, Semaphore};

use crate::PlatformError;

type Job<S> = Box<dyn FnOnce(&mut S) + Send>;

/// Why a job has no result.
#[derive(Debug)]
pub enum Failure {
    /// It did not run, or it ran and failed with this reason.
    Refused(PlatformError),
    /// The wait ended before the job acted, and now it will not.
    TimedOut,
    /// The job was acting when the wait ended. What it did is not known.
    Unfinished,
}

/// What a job knows of its caller. Whoever takes the one claim first decides:
/// the job acts, or the caller leaves and the job must not act any more.
///
/// # Examples
/// ```
/// use hamnava_platform::worker::Caller;
///
/// let caller = Caller::default();
/// assert!(!caller.gone());
/// assert!(caller.begin_action());
/// assert!(!caller.begin_action(), "one job acts once");
/// ```
#[derive(Debug, Default)]
pub struct Caller(Arc<AtomicBool>);

impl Caller {
    /// Whether the caller has left, for a job that has not begun to act.
    ///
    /// # Examples
    /// ```
    /// assert!(!hamnava_platform::worker::Caller::default().gone());
    /// ```
    #[must_use]
    pub fn gone(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    /// Call this right before the one step that changes something. False means
    /// that the caller has left: change nothing.
    ///
    /// # Examples
    /// ```
    /// assert!(hamnava_platform::worker::Caller::default().begin_action());
    /// ```
    #[must_use]
    pub fn begin_action(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }
}

/// The caller's side. Dropping its future, as a stopped run does, leaves too.
struct Waiting(Arc<AtomicBool>);

impl Waiting {
    /// Whether the job had not begun to act.
    fn leave(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.leave();
    }
}

/// Runs jobs on one thread, which starts with the first job and ends when this
/// is dropped. `S` is built, used and dropped on that thread only.
///
/// # Examples
/// ```
/// use hamnava_platform::worker::Worker;
///
/// let worker: Worker<Vec<u8>> = Worker::new("controls");
/// # let _ = worker;
/// ```
pub struct Worker<S> {
    name: &'static str,
    jobs: Mutex<Option<SyncSender<Job<S>>>>,
    /// Held from the moment a job is accepted until it has returned, so a stuck
    /// app makes later jobs fail at once instead of queueing behind it.
    free: Arc<Semaphore>,
}

impl<S> std::fmt::Debug for Worker<S> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Worker").finish_non_exhaustive()
    }
}

impl<S: Default + 'static> Worker<S> {
    /// Starts nothing yet: the thread comes with the first job. `name` says in the
    /// plural what the jobs are for, in the thread's name and in "... are busy".
    ///
    /// # Examples
    /// ```
    /// let worker = hamnava_platform::worker::Worker::<()>::new("controls");
    /// # let _ = worker;
    /// ```
    #[must_use]
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            jobs: Mutex::new(None),
            free: Arc::new(Semaphore::new(1)),
        }
    }

    /// Runs `job` and waits at most `wait` for its result. A job that changes
    /// something asks its [`Caller`] right before it does.
    ///
    /// # Errors
    /// Returns a [`Failure`] that tells a job that did nothing from one whose
    /// result is not known.
    ///
    /// # Examples
    /// ```
    /// # #[tokio::main]
    /// # async fn main() {
    /// use std::time::Duration;
    /// use hamnava_platform::worker::Worker;
    ///
    /// let worker: Worker<u32> = Worker::new("controls");
    /// let count = worker.run(Duration::from_secs(5), |count, _| {
    ///     *count += 1;
    ///     Ok(*count)
    /// });
    /// assert_eq!(count.await.unwrap(), 1);
    /// # }
    /// ```
    pub async fn run<T: Send + 'static>(
        &self,
        wait: Duration,
        job: impl FnOnce(&mut S, &Caller) -> Result<T, PlatformError> + Send + 'static,
    ) -> Result<T, Failure> {
        let permit = Arc::clone(&self.free)
            .try_acquire_owned()
            .map_err(|_| Failure::Refused(self.busy()))?;
        let (reply, answer) = oneshot::channel();
        let caller = Caller::default();
        let waiting = Waiting(Arc::clone(&caller.0));
        self.submit(Box::new(move |state| {
            if caller.gone() {
                return;
            }
            let result = job(state, &caller);
            // Free before replying: the caller's next job must not look busy.
            drop(permit);
            let _ = reply.send(result);
        }))
        .map_err(Failure::Refused)?;
        match tokio::time::timeout(wait, answer).await {
            Ok(Ok(result)) => result.map_err(Failure::Refused),
            _ if waiting.leave() => Err(Failure::TimedOut),
            _ => Err(Failure::Unfinished),
        }
    }

    fn submit(&self, job: Job<S>) -> Result<(), PlatformError> {
        let mut jobs = self.jobs.lock().map_err(|_| self.stopped())?;
        let job = match jobs.as_ref() {
            Some(sender) => match sender.try_send(job) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Full(_)) => return Err(self.busy()),
                // A crashed job ended the thread: start a new one.
                Err(TrySendError::Disconnected(job)) => job,
            },
            None => job,
        };
        let (sender, receiver) = sync_channel::<Job<S>>(1);
        // Not joined on drop: a stuck app could hold that up. The closed channel
        // ends the thread, and the system's own time limits bound its last call.
        std::thread::Builder::new()
            .name(format!("hamnava-{}", self.name.replace(' ', "-")))
            .spawn(move || {
                let mut state = S::default();
                while let Ok(job) = receiver.recv() {
                    job(&mut state);
                }
            })?;
        sender.try_send(job).map_err(|_| self.stopped())?;
        *jobs = Some(sender);
        drop(jobs);
        Ok(())
    }

    fn busy(&self) -> PlatformError {
        PlatformError::Unavailable(format!("{} are busy", self.name))
    }

    fn stopped(&self) -> PlatformError {
        PlatformError::Unavailable(format!("the thread for the {} stopped", self.name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::AtomicUsize, mpsc};

    const LONG: Duration = Duration::from_secs(5);

    fn worker() -> Worker<()> {
        Worker::new("controls")
    }

    #[tokio::test]
    async fn jobs_run_one_after_another_on_one_thread() {
        let worker: Worker<Vec<std::thread::ThreadId>> = Worker::new("controls");
        for expected in 1..=20 {
            let ids = worker
                .run(LONG, |ids, _| {
                    ids.push(std::thread::current().id());
                    Ok(ids.clone())
                })
                .await
                .unwrap();
            assert_eq!(ids.len(), expected);
            assert!(ids.iter().all(|id| id == &ids[0]));
        }
    }

    #[tokio::test]
    async fn a_busy_worker_refuses_a_second_job() {
        let worker = worker();
        let (release, held) = mpsc::channel::<()>();
        let slow = worker
            .run(Duration::from_millis(50), move |(), _| {
                let _ = held.recv();
                Ok(())
            })
            .await;
        // The caller stopped waiting, but the app still has not answered.
        assert!(matches!(slow, Err(Failure::TimedOut)));
        let Err(Failure::Refused(busy)) = worker.run(LONG, |(), _| Ok(())).await else {
            panic!("a stuck job has to keep others away");
        };
        assert!(busy.to_string().contains("controls are busy"));
        let ran = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&ran);
        let second = worker
            .run(LONG, move |(), _| {
                count.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .await;
        assert!(
            matches!(second, Err(Failure::Refused(PlatformError::Unavailable(reason))) if reason == "controls are busy")
        );
        release.send(()).unwrap();
        while matches!(
            worker.run(LONG, |(), _| Ok(())).await,
            Err(Failure::Refused(_))
        ) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(ran.load(Ordering::SeqCst), 0, "a refused job never runs");
    }

    /// A job that looks things up until its caller has gone, then tries to act.
    /// Reports whether it was allowed to.
    fn slow_lookup(
        report: mpsc::Sender<bool>,
    ) -> impl FnOnce(&mut (), &Caller) -> Result<(), PlatformError> + Send {
        move |(), caller| {
            while !caller.gone() {
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = report.send(caller.begin_action());
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_wait_that_ends_before_the_action_prevents_it() {
        let worker = worker();
        let (report, acted) = mpsc::channel();
        let result = worker
            .run(Duration::from_millis(30), slow_lookup(report))
            .await;
        assert!(matches!(result, Err(Failure::TimedOut)));
        assert!(!acted.recv_timeout(LONG).unwrap());
    }

    #[tokio::test]
    async fn a_wait_that_ends_after_the_action_began_is_unfinished() {
        let worker = worker();
        let (release, held) = mpsc::channel::<()>();
        let result = worker
            .run(Duration::from_millis(200), move |(), caller| {
                assert!(caller.begin_action());
                let _ = held.recv();
                Ok(())
            })
            .await;
        assert!(matches!(result, Err(Failure::Unfinished)));
        release.send(()).unwrap();
    }

    #[tokio::test]
    async fn a_dropped_caller_prevents_the_action() {
        let worker = worker();
        let (report, acted) = mpsc::channel();
        {
            let run = worker.run(LONG, slow_lookup(report));
            // A stopped run drops the future while the job looks things up.
            assert!(tokio::time::timeout(Duration::from_millis(30), run)
                .await
                .is_err());
        }
        assert!(!acted.recv_timeout(LONG).unwrap());
    }

    #[tokio::test]
    async fn an_action_in_time_is_allowed_once() {
        let allowed = worker()
            .run(LONG, |(), caller| {
                Ok([caller.begin_action(), caller.begin_action()])
            })
            .await
            .unwrap();
        assert_eq!(allowed, [true, false]);
    }

    #[tokio::test]
    async fn a_failed_job_keeps_its_reason_and_a_crashed_one_is_replaced() {
        let worker = worker();
        let failed: Result<(), _> = worker
            .run(LONG, |(), _| Err(PlatformError::Unavailable("gone".into())))
            .await;
        assert!(
            matches!(failed, Err(Failure::Refused(PlatformError::Unavailable(r))) if r == "gone")
        );
        let crashed: Result<(), _> = worker.run(LONG, |(), _| panic!("test crash")).await;
        assert!(matches!(crashed, Err(Failure::TimedOut)));
        while worker.run(LONG, |(), _| Ok(())).await.is_err() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    #[tokio::test]
    async fn dropping_the_source_ends_the_thread() {
        static ENDED: AtomicBool = AtomicBool::new(false);
        #[derive(Default)]
        struct Flag;
        impl Drop for Flag {
            fn drop(&mut self) {
                ENDED.store(true, Ordering::SeqCst);
            }
        }
        let worker: Worker<Flag> = Worker::new("controls");
        worker.run(LONG, |_, _| Ok(())).await.unwrap();
        assert!(!ENDED.load(Ordering::SeqCst));
        drop(worker);
        for _ in 0..500 {
            if ENDED.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the thread still runs");
    }
}
