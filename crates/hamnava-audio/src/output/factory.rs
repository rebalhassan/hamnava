use super::{
    device::Renderer,
    queue::{Consumer, PcmQueue, Producer, QueueError},
    OutputFactory, PlaybackCancel, PreparedOutput,
};
use crate::TtsError;
use async_trait::async_trait;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
    sync::{atomic::Ordering, Arc, Mutex, OnceLock},
    thread::JoinHandle,
    time::Duration,
};
use tokio::sync::{oneshot, watch};
use zeroize::Zeroizing;

/// Lazy default-device output with process-owned native join handles.
///
/// Leases stop on Drop; explicit reap/shutdown finishes ownership cleanup.
/// A blocked device is never replaced by overlapping output.
pub struct CpalOutputFactory {
    registry: Arc<Registry>,
    driver: Arc<dyn Driver>,
}
impl CpalOutputFactory {
    /// Creates a lazy factory without opening hardware or spawning a worker.
    /// # Examples
    /// ```
    /// let _factory=hamnava_audio::output::CpalOutputFactory::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        static REGISTRY: OnceLock<Arc<Registry>> = OnceLock::new();
        Self {
            registry: REGISTRY
                .get_or_init(|| Arc::new(Registry::default()))
                .clone(),
            driver: Arc::new(DefaultDeviceDriver),
        }
    }
}
impl Default for CpalOutputFactory {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Default)]
struct Registry {
    worker: Mutex<Option<Worker>>,
}
struct Worker {
    cancel: PlaybackCancel,
    handle: JoinHandle<Result<(), TtsError>>,
}
trait Driver: Send + Sync {
    fn run(
        &self,
        consumer: Consumer,
        ready: oneshot::Sender<Result<(), TtsError>>,
        started: watch::Sender<bool>,
    ) -> Result<(), TtsError>;
}
struct DefaultDeviceDriver;
impl Driver for DefaultDeviceDriver {
    fn run(
        &self,
        consumer: Consumer,
        ready: oneshot::Sender<Result<(), TtsError>>,
        started: watch::Sender<bool>,
    ) -> Result<(), TtsError> {
        let shared = consumer.shared.clone();
        let prepared = (|| {
            let device = cpal::default_host()
                .default_output_device()
                .ok_or(TtsError::Device)?;
            let supported = device
                .default_output_config()
                .map_err(|_| TtsError::Device)?;
            let config: cpal::StreamConfig = supported.clone().into();
            let renderer = Renderer::new(config.sample_rate.0, config.channels, consumer)?;
            let stream = match supported.sample_format() {
                cpal::SampleFormat::F32 => build_output::<f32>(&device, &config, renderer),
                cpal::SampleFormat::I16 => build_output::<i16>(&device, &config, renderer),
                cpal::SampleFormat::U16 => build_output::<u16>(&device, &config, renderer),
                _ => Err(TtsError::Device),
            }?;
            stream.play().map_err(|_| TtsError::Device)?;
            Ok::<_, TtsError>(stream)
        })();
        let stream = match prepared {
            Ok(stream) => stream,
            Err(error) => {
                let _ = ready.send(Err(error));
                return Err(error);
            }
        };
        let _ = ready.send(Ok(()));
        let mut announced = false;
        while !shared.cancel.is_cancelled() && !shared.fault.load(Ordering::Acquire) {
            if !announced && shared.started.load(Ordering::Acquire) {
                started.send_replace(true);
                announced = true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if !announced && shared.started.load(Ordering::Acquire) {
            started.send_replace(true);
        }
        drop(stream);
        shared.wipe();
        if shared.fault.load(Ordering::Acquire) {
            Err(TtsError::Device)
        } else {
            Ok(())
        }
    }
}
fn build_output<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut renderer: Renderer,
) -> Result<cpal::Stream, TtsError>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let shared = renderer.consumer.shared.clone();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| renderer.render(data),
            move |_| {
                shared.fault.store(true, Ordering::Release);
            },
            None,
        )
        .map_err(|_| TtsError::Device)
}

impl Registry {
    async fn reap(&self, cancel: PlaybackCancel) -> Result<(), TtsError> {
        let began = tokio::time::Instant::now();
        loop {
            let finished = {
                let mut worker = self.worker.lock().map_err(|_| TtsError::Worker)?;
                let Some(current) = worker.as_ref() else {
                    return Ok(());
                };
                if !Arc::ptr_eq(&current.cancel.0, &cancel.0) {
                    return Ok(());
                }
                current.cancel.cancel();
                if current.handle.is_finished() {
                    worker.take()
                } else {
                    None
                }
            };
            if let Some(worker) = finished {
                // Already finished: this join cannot wait for a native callback/driver.
                return worker.handle.join().map_err(|_| TtsError::Worker)?;
            }
            if began.elapsed() >= Duration::from_secs(1) {
                return Err(TtsError::Device);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

#[async_trait]
impl OutputFactory for CpalOutputFactory {
    async fn prepare(&self, cancel: PlaybackCancel) -> Result<Box<dyn PreparedOutput>, TtsError> {
        if cancel.is_cancelled() {
            return Err(TtsError::Cancelled);
        }
        // An acknowledged late stop must not leave a phantom busy slot on manual retry.
        let retired = {
            let mut worker = self.registry.worker.lock().map_err(|_| TtsError::Worker)?;
            let retired = if worker
                .as_ref()
                .is_some_and(|worker| worker.handle.is_finished())
            {
                worker.take()
            } else {
                None
            };
            drop(worker);
            retired
        };
        if let Some(retired) = retired {
            let _ = retired.handle.join();
        }
        let (producer, started, ready) = {
            let mut worker = self.registry.worker.lock().map_err(|_| TtsError::Worker)?;
            if let Some(current) = worker.as_ref() {
                return Err(if current.cancel.is_cancelled() {
                    TtsError::Device
                } else {
                    TtsError::Busy
                });
            }
            let (producer, consumer) = PcmQueue::new(48_000, cancel.clone())?.split();
            let (started_tx, started) = watch::channel(false);
            let (ready_tx, ready) = oneshot::channel();
            let driver = self.driver.clone();
            let handle = std::thread::Builder::new()
                .name("hamnava-speech-output".into())
                .spawn(move || driver.run(consumer, ready_tx, started_tx))
                .map_err(|_| TtsError::Worker)?;
            *worker = Some(Worker {
                cancel: cancel.clone(),
                handle,
            });
            drop(worker);
            (producer, started, ready)
        };
        let result = tokio::select! {biased; ()=cancel.cancelled()=>Err(TtsError::Cancelled),result=ready=>result.unwrap_or(Err(TtsError::Worker))};
        if let Err(error) = result {
            let _ = self.registry.reap(cancel).await;
            return Err(error);
        }
        Ok(Box::new(NativeLease {
            producer,
            started,
            registry: self.registry.clone(),
            cancel,
        }))
    }
    async fn reap(&self, cancel: PlaybackCancel) -> Result<(), TtsError> {
        self.registry.reap(cancel).await
    }
    async fn shutdown(&self) -> Result<(), TtsError> {
        let cancel = {
            self.registry
                .worker
                .lock()
                .map_err(|_| TtsError::Worker)?
                .as_ref()
                .map(|worker| worker.cancel.clone())
        };
        if let Some(cancel) = cancel {
            self.registry.reap(cancel).await
        } else {
            Ok(())
        }
    }
}
struct NativeLease {
    producer: Producer,
    started: watch::Receiver<bool>,
    registry: Arc<Registry>,
    cancel: PlaybackCancel,
}
impl NativeLease {
    fn check(&self) -> Result<(), TtsError> {
        if self.producer.shared.fault.load(Ordering::Acquire) {
            return Err(TtsError::Device);
        }
        if self.cancel.is_cancelled() {
            return Err(TtsError::Cancelled);
        }
        let worker = self.registry.worker.lock().map_err(|_| TtsError::Worker)?;
        if worker.as_ref().map_or(true, |worker| {
            !Arc::ptr_eq(&worker.cancel.0, &self.cancel.0) || worker.handle.is_finished()
        }) {
            return Err(TtsError::Worker);
        }
        drop(worker);
        Ok(())
    }
    async fn wait(&self) -> Result<(), TtsError> {
        tokio::select! {biased; ()=self.cancel.cancelled()=>self.check(),()=tokio::time::sleep(Duration::from_millis(5))=>self.check()}
    }
}
#[async_trait]
impl PreparedOutput for NativeLease {
    async fn push(&mut self, samples: Zeroizing<Vec<f32>>) -> Result<(), TtsError> {
        if samples.len() > 4800 {
            return Err(TtsError::Limit);
        }
        for sample in samples.iter().copied() {
            if !sample.is_finite() || !(-1.0..=1.0).contains(&sample) {
                return Err(TtsError::MalformedAudio);
            }
            loop {
                self.check()?;
                match self.producer.try_push(sample) {
                    Ok(()) => break,
                    Err(QueueError::Closed) => return Err(TtsError::Cancelled),
                    Err(QueueError::Full) => self.wait().await?,
                }
            }
        }
        Ok(())
    }
    fn started(&self) -> watch::Receiver<bool> {
        self.started.clone()
    }
    async fn finish(&mut self) -> Result<(), TtsError> {
        self.producer.close();
        loop {
            self.check()?;
            if self.producer.shared.drained.load(Ordering::Acquire) {
                if !self.producer.shared.started.load(Ordering::Acquire) {
                    return Err(TtsError::MalformedAudio);
                }
                // The non-realtime publisher must report even a clip shorter than one worker tick.
                if *self.started.borrow() {
                    return Ok(());
                }
            }
            self.wait().await?;
        }
    }
    async fn close(self: Box<Self>) -> Result<(), TtsError> {
        self.cancel.cancel();
        self.producer.wipe();
        self.registry.reap(self.cancel.clone()).await
    }
}
impl Drop for NativeLease {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.producer.wipe();
    }
}

#[cfg(test)]
#[path = "factory_tests.rs"]
mod tests;
