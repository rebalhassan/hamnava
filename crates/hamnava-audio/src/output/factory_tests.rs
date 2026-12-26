use super::*;
use crate::output::PlaybackCancel;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Arc;
use tokio::sync::watch;

struct DelayedMetadataDriver;
impl Driver for DelayedMetadataDriver {
    fn run(
        &self,
        consumer: Consumer,
        ready: oneshot::Sender<Result<(), TtsError>>,
        started: watch::Sender<bool>,
    ) -> Result<(), TtsError> {
        let shared = consumer.shared.clone();
        let mut renderer = Renderer::new(24000, 1, consumer)?;
        let _ = ready.send(Ok(()));
        let mut published = false;
        while !shared.cancel.is_cancelled() {
            let mut frames = [0.0_f32; 240];
            renderer.render(&mut frames);
            if shared.started.load(Ordering::Acquire) && !published {
                std::thread::sleep(Duration::from_millis(50));
                started.send_replace(true);
                published = true;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
}

#[tokio::test]
async fn short_eof_waits_for_actual_start_metadata_before_finish() {
    let registry = Arc::new(Registry::default());
    let factory = CpalOutputFactory {
        registry,
        driver: Arc::new(DelayedMetadataDriver),
    };
    let mut lease = factory.prepare(PlaybackCancel::new()).await.unwrap();
    let status = lease.started();
    lease
        .push(zeroize::Zeroizing::new(vec![0.25]))
        .await
        .unwrap();
    lease.finish().await.unwrap();
    let observed = *status.borrow();
    lease.close().await.unwrap();
    assert!(observed);
}

struct BlockedDriver(Arc<AtomicBool>);
impl Driver for BlockedDriver {
    fn run(
        &self,
        _consumer: Consumer,
        ready: oneshot::Sender<Result<(), TtsError>>,
        _started: watch::Sender<bool>,
    ) -> Result<(), TtsError> {
        let _ = ready.send(Ok(()));
        while !self.0.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }
}

#[tokio::test]
async fn blocked_driver_cleanup_returns_error_without_losing_join_ownership() {
    let release = Arc::new(AtomicBool::new(false));
    let registry = Arc::new(Registry::default());
    let factory = CpalOutputFactory {
        registry: registry.clone(),
        driver: Arc::new(BlockedDriver(release.clone())),
    };
    let cancel = PlaybackCancel::new();
    let lease = factory.prepare(cancel.clone()).await.unwrap();
    let result = tokio::time::timeout(Duration::from_millis(1500), factory.reap(cancel)).await;
    let retained = registry.worker.lock().unwrap().is_some();
    // Always release/reap the synthetic blocked driver, including on the RED assertion path.
    release.store(true, Ordering::Release);
    drop(lease);
    factory.shutdown().await.unwrap();
    assert!(retained);
    assert!(matches!(result, Ok(Err(TtsError::Device))));
}

struct TestDriver {
    fail: bool,
    calls: Arc<AtomicUsize>,
}
impl Driver for TestDriver {
    fn run(
        &self,
        consumer: Consumer,
        ready: tokio::sync::oneshot::Sender<Result<(), TtsError>>,
        started: watch::Sender<bool>,
    ) -> Result<(), TtsError> {
        self.calls.fetch_add(1, Ordering::AcqRel);
        if self.fail {
            let _ = ready.send(Err(TtsError::Device));
            return Err(TtsError::Device);
        }
        let shared = consumer.shared.clone();
        let mut renderer = Renderer::new(24000, 1, consumer)?;
        let _ = ready.send(Ok(()));
        while !shared.cancel.is_cancelled() {
            let mut frames = [0.0_f32; 240];
            renderer.render(&mut frames);
            if shared.started.load(Ordering::Acquire) {
                started.send_replace(true);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Ok(())
    }
}
fn factory(fail: bool, calls: Arc<AtomicUsize>, registry: Arc<Registry>) -> CpalOutputFactory {
    CpalOutputFactory {
        registry,
        driver: Arc::new(TestDriver { fail, calls }),
    }
}

#[tokio::test]
async fn completed_cancelled_worker_is_reaped_before_retry() {
    let registry = Arc::new(Registry::default());
    let factory = factory(false, Arc::new(AtomicUsize::new(0)), registry.clone());
    let lease = factory.prepare(PlaybackCancel::new()).await.unwrap();
    drop(lease);
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let finished = registry
                .worker
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|worker| worker.handle.is_finished());
            if finished {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let retry = factory.prepare(PlaybackCancel::new()).await;
    let succeeded = retry.is_ok();
    drop(retry);
    factory.shutdown().await.unwrap();
    assert!(succeeded);
}

#[tokio::test]
async fn preparation_failure_is_joined_then_same_registry_can_prepare_again() {
    let calls = Arc::new(AtomicUsize::new(0));
    let registry = Arc::new(Registry::default());
    let bad = factory(true, calls.clone(), registry.clone());
    assert_eq!(calls.load(Ordering::Acquire), 0);
    assert_eq!(
        bad.prepare(PlaybackCancel::new()).await.err(),
        Some(TtsError::Device)
    );
    assert!(registry.worker.lock().unwrap().is_none());
    let good = factory(false, calls.clone(), registry.clone());
    let cancel = PlaybackCancel::new();
    let mut output = good.prepare(cancel.clone()).await.unwrap();
    output
        .push(zeroize::Zeroizing::new(vec![0.25; 2400]))
        .await
        .unwrap();
    output.finish().await.unwrap();
    output.close().await.unwrap();
    assert!(registry.worker.lock().unwrap().is_none());
    assert_eq!(calls.load(Ordering::Acquire), 2);
}

#[tokio::test]
async fn stale_reap_never_closes_new_worker_and_shutdown_reaps_dropped_lease() {
    let calls = Arc::new(AtomicUsize::new(0));
    let registry = Arc::new(Registry::default());
    let factory = factory(false, calls, registry.clone());
    let old = PlaybackCancel::new();
    let lease = factory.prepare(old.clone()).await.unwrap();
    lease.close().await.unwrap();
    let current = PlaybackCancel::new();
    let lease = factory.prepare(current.clone()).await.unwrap();
    factory.reap(old).await.unwrap();
    assert!(!current.is_cancelled());
    assert_eq!(
        factory.prepare(PlaybackCancel::new()).await.err(),
        Some(TtsError::Busy)
    );
    drop(lease);
    factory.shutdown().await.unwrap();
    assert!(registry.worker.lock().unwrap().is_none());
}
