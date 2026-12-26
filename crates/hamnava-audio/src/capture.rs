pub mod streaming;

use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use tokio::sync::mpsc::Sender;

use crate::{resample::Converter, AudioError, SensitivePcm, MAX_SAMPLES};

/// Owns a default-device recording thread; dropping it stops and wipes capture.
pub struct Capture {
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<State>>,
    finished: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<SensitivePcm, AudioError>>>,
}

impl Capture {
    /// Starts default-device capture without loading STT models.
    ///
    /// # Errors
    /// Returns an error for unavailable devices, denied permissions or unsupported formats.
    ///
    /// # Examples
    /// ```no_run
    /// let (tx, _rx) = tokio::sync::mpsc::channel(1);
    /// let capture = hamnava_audio::Capture::start(tx)?;
    /// let _audio = capture.stop()?;
    /// # Ok::<(), hamnava_audio::AudioError>(())
    /// ```
    pub fn start(level_tx: Sender<f32>) -> Result<Self, AudioError> {
        let stop = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let worker_finished = finished.clone();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("hamnava-microphone".into())
            .spawn(move || {
                let result = record(&worker_stop, level_tx, &ready_tx);
                worker_finished.store(true, Ordering::Release);
                result
            })?;
        let Ok(state) = ready_rx.recv_timeout(Duration::from_secs(3)) else {
            stop.store(true, Ordering::Release);
            let _ = thread.join();
            return Err(AudioError::Microphone);
        };
        Ok(Self {
            stop,
            state,
            finished,
            thread: Some(thread),
        })
    }

    /// Reports capture's safety-cap/device termination.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    /// Copies the 16 kHz mono samples recorded so far from index `from` on.
    ///
    /// Empty when `from` is at or past the end, or once recording has finished.
    ///
    /// # Errors
    /// Returns a worker failure when the microphone callback panicked.
    ///
    /// # Examples
    /// ```no_run
    /// let (tx, _rx) = tokio::sync::mpsc::channel(1);
    /// let capture = hamnava_audio::Capture::start(tx)?;
    /// let first = capture.tail(0)?;
    /// let _next = capture.tail(first.samples().len())?;
    /// # Ok::<(), hamnava_audio::AudioError>(())
    /// ```
    pub fn tail(&self, from: usize) -> Result<SensitivePcm, AudioError> {
        copy_tail(&self.state, from)
    }

    /// Stops the microphone and returns bounded mono PCM.
    ///
    /// # Errors
    /// Returns a sanitized device or worker failure.
    ///
    /// # Examples
    /// See [`Self::start`].
    pub fn stop(mut self) -> Result<SensitivePcm, AudioError> {
        self.stop.store(true, Ordering::Release);
        self.join()
    }

    fn join(&mut self) -> Result<SensitivePcm, AudioError> {
        let thread = self.thread.take().ok_or(AudioError::Worker)?;
        thread.join().map_err(|_| AudioError::Worker)?
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if self.thread.is_some() {
            let _ = self.join();
        }
    }
}

struct State {
    pcm: SensitivePcm,
    converter: Converter,
    last_level: Instant,
}

/// Copies samples from index `from` into a buffer of exactly that many samples.
fn copy_tail(state: &Mutex<State>, from: usize) -> Result<SensitivePcm, AudioError> {
    let lock = || state.lock().map_err(|_| AudioError::Worker);
    let recorded = lock()?.pcm.samples().len();
    // Allocated between the locks: the microphone callback wants the lock too.
    let mut tail = SensitivePcm::new(recorded.saturating_sub(from));
    let guard = lock()?;
    tail.push(guard.pcm.samples().get(from..).unwrap_or_default());
    drop(guard);
    Ok(tail)
}

fn record(
    stop: &AtomicBool,
    levels: Sender<f32>,
    ready: &mpsc::SyncSender<Arc<Mutex<State>>>,
) -> Result<SensitivePcm, AudioError> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or(AudioError::Microphone)?;
    let supported = device
        .default_input_config()
        .map_err(|_| AudioError::Microphone)?;
    let config: cpal::StreamConfig = supported.clone().into();
    let converter = Converter::new(config.sample_rate.0, usize::from(config.channels))
        .ok_or(AudioError::Format)?;
    let state = Arc::new(Mutex::new(State {
        pcm: SensitivePcm::new(MAX_SAMPLES),
        converter,
        last_level: Instant::now(),
    }));
    let failed = Arc::new(AtomicBool::new(false));
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => {
            build::<f32>(&device, &config, state.clone(), failed.clone(), levels)
        }
        cpal::SampleFormat::I16 => {
            build::<i16>(&device, &config, state.clone(), failed.clone(), levels)
        }
        cpal::SampleFormat::U16 => {
            build::<u16>(&device, &config, state.clone(), failed.clone(), levels)
        }
        _ => return Err(AudioError::Format),
    }?;
    stream.play().map_err(|_| AudioError::Microphone)?;
    let _ = ready.send(state.clone());
    let began = Instant::now();
    while !stop.load(Ordering::Acquire)
        && !failed.load(Ordering::Acquire)
        && began.elapsed() < Duration::from_secs(60)
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(stream);
    if failed.load(Ordering::Acquire) {
        return Err(AudioError::Disconnected);
    }
    let mut guard = state.lock().map_err(|_| AudioError::Worker)?;
    Ok(std::mem::replace(&mut guard.pcm, SensitivePcm::new(0)))
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    state: Arc<Mutex<State>>,
    failed: Arc<AtomicBool>,
    levels: Sender<f32>,
) -> Result<cpal::Stream, AudioError>
where
    T: Sample + SizedSample,
    f32: FromSample<T>,
{
    // Callbacks that found the state locked by a reader, as interleaved device samples.
    let mut missed = SensitivePcm::new(MISSED_SAMPLES);
    device
        .build_input_stream(
            config,
            move |data: &[T], _| ingest(&state, &mut missed, data, &levels),
            move |_| {
                failed.store(true, Ordering::Release);
            },
            None,
        )
        .map_err(|_| AudioError::Microphone)
}

/// Interleaved samples one callback may contribute.
const CALLBACK_SAMPLES: usize = 8192;
/// Room for several callbacks in a row; a reader holds the lock for far less than one.
const MISSED_SAMPLES: usize = CALLBACK_SAMPLES * 4;

/// Converts one callback's samples, or keeps them for the next one while a reader has the lock.
fn ingest<T>(state: &Mutex<State>, missed: &mut SensitivePcm, data: &[T], levels: &Sender<f32>)
where
    T: Sample,
    f32: FromSample<T>,
{
    let samples = data
        .iter()
        .take(CALLBACK_SAMPLES)
        .map(|sample| -> f32 { sample.to_sample() })
        .map(|value| {
            if value.is_finite() {
                value.clamp(-1.0, 1.0)
            } else {
                0.0
            }
        });
    // Never block the real-time callback; all storage was allocated before play.
    let Ok(mut state) = state.try_lock() else {
        for sample in samples {
            missed.push(&[sample]);
        }
        return;
    };
    let State {
        pcm,
        converter,
        last_level,
    } = &mut *state;
    if !missed.samples().is_empty() {
        for sample in missed.samples() {
            converter.sample(*sample, pcm);
        }
        missed.clear();
    }
    let mut squared = 0.0f32;
    let mut count = 0u16;
    for sample in samples {
        converter.sample(sample, pcm);
        squared = f32::mul_add(sample, sample, squared);
        count = count.saturating_add(1);
    }
    if count > 0 && last_level.elapsed() >= Duration::from_millis(34) {
        let _ = levels.try_send((squared / f32::from(count)).sqrt().clamp(0.0, 1.0));
        *last_level = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Arc<Mutex<State>> {
        Arc::new(Mutex::new(State {
            pcm: SensitivePcm::new(100),
            converter: Converter::new(crate::SAMPLE_RATE, 1).unwrap(),
            last_level: Instant::now(),
        }))
    }

    #[test]
    fn a_tail_holds_exactly_the_samples_it_copies() {
        let state = state();
        state.lock().unwrap().pcm.push(&[0.1, 0.2, 0.3]);
        let mut tail = copy_tail(&state, 1).unwrap();
        assert_eq!(tail.samples(), &[0.2, 0.3]);
        // Taken every 34 ms, so it must not reserve room for a whole recording.
        assert_eq!(tail.push(&[0.4]), 0);
        for past in [3, 4, usize::MAX] {
            let mut tail = copy_tail(&state, past).unwrap();
            assert_eq!(tail.push(&[0.4]), 0);
        }
        assert_eq!(state.lock().unwrap().pcm.samples(), &[0.1, 0.2, 0.3]);
    }

    #[test]
    fn audio_arriving_during_a_read_is_kept_in_order() {
        let state = state();
        let mut missed = SensitivePcm::new(MISSED_SAMPLES);
        let (levels, _receiver) = tokio::sync::mpsc::channel(1);
        ingest(&state, &mut missed, &[0.1f32, 0.2], &levels);
        let reader = state.lock().unwrap();
        ingest(&state, &mut missed, &[0.3f32], &levels);
        ingest(&state, &mut missed, &[0.4f32, f32::NAN], &levels);
        drop(reader);
        ingest(&state, &mut missed, &[0.5f32], &levels);
        assert_eq!(
            state.lock().unwrap().pcm.samples(),
            &[0.1, 0.2, 0.3, 0.4, 0.0, 0.5]
        );
        assert_eq!(missed.samples(), [] as [f32; 0]);
    }
}
