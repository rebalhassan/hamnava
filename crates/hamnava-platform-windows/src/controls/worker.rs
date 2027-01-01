//! One thread that owns every live control, and runs one job at a time.
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, SyncSender, TrySendError},
        Arc, Mutex,
    },
    time::Duration,
};

use hamnava_platform::PlatformError;
use tokio::sync::{oneshot, Semaphore};

type Job<S> = Box<dyn FnOnce(&mut S) + Send>;

/// Why a job has no result.
#[derive(Debug)]
pub(super) enum Failure {
    /// It did not run, or it ran and failed with this reason.
    Refused(PlatformError),
    /// It had started when the wait ended. What it did is not known.
    Unfinished,
}

/// Whoever claims the job first decides: the worker runs it, or the caller
/// takes it back. Dropping the caller's future takes it back too.
struct Claim(Arc<AtomicBool>);

impl Claim {
    fn take(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.take();
    }
}

/// Runs jobs on one thread, which starts with the first job and ends when this
/// is dropped. `S` is built, used and dropped on that thread only.
pub(super) struct Worker<S> {
    jobs: Mutex<Option<SyncSender<Job<S>>>>,
    /// Held from the moment a job is accepted until it has returned, so a stuck
    /// app makes later jobs fail at once instead of queueing behind it.
    free: Arc<Semaphore>,
}

impl<S: Default + 'static> Worker<S> {
    pub(super) fn new() -> Self {
        Self {
            jobs: Mutex::new(None),
            free: Arc::new(Semaphore::new(1)),
        }
    }

    /// Runs `job` and waits at most `wait` for its result. The job is told
    /// through its second argument whether the caller has stopped waiting.
    pub(super) async fn run<T: Send + 'static>(
        &self,
        wait: Duration,
        job: impl FnOnce(&mut S, &dyn Fn() -> bool) -> Result<T, PlatformError> + Send + 'static,
    ) -> Result<T, Failure> {
        let permit = Arc::clone(&self.free)
            .try_acquire_owned()
            .map_err(|_| Failure::Refused(busy()))?;
        let (reply, answer) = oneshot::channel();
        let claim = Claim(Arc::new(AtomicBool::new(false)));
        let claimed = Arc::clone(&claim.0);
        self.submit(Box::new(move |state| {
            if claimed.swap(true, Ordering::AcqRel) {
                return;
            }
            let result = job(state, &|| reply.is_closed());
            // Free before replying: the caller's next job must not look busy.
            drop(permit);
            let _ = reply.send(result);
        }))
        .map_err(Failure::Refused)?;
        match tokio::time::timeout(wait, answer).await {
            Ok(Ok(result)) => result.map_err(Failure::Refused),
            _ if claim.take() => Err(Failure::Refused(PlatformError::Unavailable(
                "the controls reader did not start in time; nothing was done".into(),
            ))),
            _ => Err(Failure::Unfinished),
        }
    }

    fn submit(&self, job: Job<S>) -> Result<(), PlatformError> {
        let mut jobs = self.jobs.lock().map_err(|_| stopped())?;
        let job = match jobs.as_ref() {
            Some(sender) => match sender.try_send(job) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Full(_)) => return Err(busy()),
                // A crashed job ended the thread: start a new one.
                Err(TrySendError::Disconnected(job)) => job,
            },
            None => job,
        };
        let (sender, receiver) = sync_channel::<Job<S>>(1);
        // Not joined on drop: a stuck app could hold that up. The closed channel
        // ends the thread, and UI Automation's own deadlines bound its last call.
        std::thread::Builder::new()
            .name("hamnava-controls".into())
            .spawn(move || {
                let mut state = S::default();
                while let Ok(job) = receiver.recv() {
                    job(&mut state);
                }
            })?;
        sender.try_send(job).map_err(|_| stopped())?;
        *jobs = Some(sender);
        drop(jobs);
        Ok(())
    }
}

fn busy() -> PlatformError {
    PlatformError::Unavailable("controls are busy".into())
}

fn stopped() -> PlatformError {
    PlatformError::Unavailable("the controls reader stopped".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::AtomicUsize, mpsc};

    const LONG: Duration = Duration::from_secs(5);

    fn worker() -> Worker<()> {
        Worker::new()
    }

    #[tokio::test]
    async fn jobs_run_one_after_another_on_one_thread() {
        let worker: Worker<Vec<std::thread::ThreadId>> = Worker::new();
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
        assert!(matches!(slow, Err(Failure::Unfinished)));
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

    #[tokio::test]
    async fn a_job_can_see_that_nobody_waits_any_more() {
        let worker = worker();
        let (report, seen) = mpsc::channel();
        let result = worker
            .run(Duration::from_millis(30), move |(), given_up| {
                let before = given_up();
                while !given_up() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let _ = report.send(before);
                Ok(())
            })
            .await;
        assert!(matches!(result, Err(Failure::Unfinished)));
        assert!(!seen.recv_timeout(LONG).unwrap());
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
        assert!(matches!(crashed, Err(Failure::Unfinished)));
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
        let worker: Worker<Flag> = Worker::new();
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
