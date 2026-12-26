use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    thread::{self, JoinHandle, Thread},
    time::Duration,
};

use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, Sample, SizedSample,
};
use tokio::sync::mpsc::Sender;
use zeroize::Zeroize;

use crate::{resample::Converter, AudioError, MAX_SAMPLES};

const FRAME_SAMPLES: usize = 320;
const QUEUE_BLOCKS: usize = 128;

/// A one-session stop token that can be issued before the microphone opens.
#[derive(Clone, Default)]
pub struct CaptureStop(Arc<StopState>);

#[derive(Default)]
struct StopState {
    requested: AtomicBool,
    owner: OnceLock<Thread>,
}

impl CaptureStop {
    /// Creates a fresh stop token for one capture.
    ///
    /// # Examples
    /// ```
    /// let _stop = hamnava_audio::CaptureStop::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Requests microphone shutdown without waiting for capture or inference.
    ///
    /// # Examples
    /// ```
    /// let stop = hamnava_audio::CaptureStop::new();
    /// stop.request();
    /// ```
    pub fn request(&self) {
        self.0.requested.store(true, Ordering::Release);
        if let Some(owner) = self.0.owner.get() {
            owner.unpark();
        }
    }

    pub(crate) fn is_requested(&self) -> bool {
        self.0.requested.load(Ordering::Acquire)
    }
}

/// One contiguous microphone block; its application-owned samples are wiped on drop.
pub struct PcmBlock {
    start_sample: usize,
    samples: [f32; FRAME_SAMPLES],
    len: usize,
}

impl PcmBlock {
    const fn new(start_sample: usize) -> Self {
        Self {
            start_sample,
            samples: [0.0; FRAME_SAMPLES],
            len: 0,
        }
    }

    /// Returns the absolute index of the first 16 kHz sample.
    ///
    /// # Examples
    /// ```
    /// # fn example(block: &hamnava_audio::PcmBlock) {
    /// let _index = block.start_sample();
    /// # }
    /// ```
    #[must_use]
    pub const fn start_sample(&self) -> usize {
        self.start_sample
    }

    /// Returns only the valid portion of the block.
    ///
    /// # Examples
    /// ```
    /// # fn example(block: &hamnava_audio::PcmBlock) {
    /// let _sample_count = block.samples().len();
    /// # }
    /// ```
    #[must_use]
    pub fn samples(&self) -> &[f32] {
        self.samples.get(..self.len).unwrap_or_default()
    }
}

impl Drop for PcmBlock {
    fn drop(&mut self) {
        self.samples.zeroize();
    }
}

/// Ordered audio or the clean end of one microphone session.
#[allow(clippy::large_enum_variant)] // Inline samples avoid allocation in the capture callback.
pub enum PcmEvent {
    /// One frame, possibly short at the end of capture.
    Block(PcmBlock),
    /// Capture closed cleanly and every accepted sample was published.
    Sealed {
        /// Exclusive absolute end offset of accepted microphone audio.
        end_sample: usize,
    },
}

/// Blocking receiver for a bounded microphone stream; use from a native worker.
pub struct PcmReceiver {
    frames: mpsc::Receiver<PcmBlock>,
    outcome: mpsc::Receiver<Result<usize, AudioError>>,
}

impl PcmReceiver {
    /// Drains queued audio before reporting exactly one terminal outcome.
    ///
    /// # Errors
    /// Returns a device, overflow, cancellation or worker error when the stream did not seal.
    ///
    /// # Examples
    /// ```no_run
    /// # fn example(receiver: &mut hamnava_audio::PcmReceiver) -> Result<(), hamnava_audio::AudioError> {
    /// let _event = receiver.receive()?;
    /// # Ok(()) }
    /// ```
    #[allow(clippy::needless_pass_by_ref_mut)] // Keep a single, exclusive stream consumer.
    pub fn receive(&mut self) -> Result<PcmEvent, AudioError> {
        if let Ok(block) = self.frames.recv() {
            return Ok(PcmEvent::Block(block));
        }
        let end_sample = self.outcome.recv().map_err(|_| AudioError::Worker)??;
        Ok(PcmEvent::Sealed { end_sample })
    }
}

/// Joins the microphone owner on drop; never move into a UI or hotkey callback.
pub struct StreamingCapture {
    stop: CaptureStop,
    owner: Option<JoinHandle<()>>,
}

impl StreamingCapture {
    /// Starts asynchronous default-device capture with an independently held stop token.
    ///
    /// Device startup errors are reported through the receiver.
    ///
    /// # Errors
    /// Returns an error if the capture thread cannot be spawned.
    ///
    /// # Examples
    /// ```no_run
    /// use hamnava_audio::{CaptureStop, StreamingCapture};
    /// let (levels, _meter) = tokio::sync::mpsc::channel(1);
    /// let stop = CaptureStop::new();
    /// let (_capture, _audio) = StreamingCapture::start(levels, stop.clone())?;
    /// stop.request();
    /// # Ok::<(), hamnava_audio::AudioError>(())
    /// ```
    pub fn start(
        levels: Sender<f32>,
        stop: CaptureStop,
    ) -> Result<(Self, PcmReceiver), AudioError> {
        let (publisher, receiver, outcome) = channel(QUEUE_BLOCKS);
        let native_stop = stop.clone();
        let owner = thread::Builder::new()
            .name("hamnava-dictation-mic".into())
            .spawn(move || {
                let result = record(&native_stop, levels, publisher);
                let _ = outcome.send(result);
            })?;
        Ok((
            Self {
                stop,
                owner: Some(owner),
            },
            receiver,
        ))
    }
}

impl Drop for StreamingCapture {
    fn drop(&mut self) {
        self.stop.request();
        if let Some(owner) = self.owner.take() {
            let _ = owner.join();
        }
    }
}

struct Publisher {
    sender: mpsc::SyncSender<PcmBlock>,
    frame: PcmBlock,
    samples: usize,
    overrun: bool,
}

fn channel(
    capacity: usize,
) -> (
    Publisher,
    PcmReceiver,
    mpsc::SyncSender<Result<usize, AudioError>>,
) {
    let (sender, frames) = mpsc::sync_channel(capacity);
    let (terminal, outcome) = mpsc::sync_channel(1);
    (
        Publisher {
            sender,
            frame: PcmBlock::new(0),
            samples: 0,
            overrun: false,
        },
        PcmReceiver { frames, outcome },
        terminal,
    )
}

impl Publisher {
    fn push(&mut self, value: f32) -> Result<(), AudioError> {
        if self.overrun {
            return Err(AudioError::CaptureOverrun);
        }
        if self.samples >= MAX_SAMPLES {
            return Ok(());
        }
        let slot = self
            .frame
            .samples
            .get_mut(self.frame.len)
            .ok_or(AudioError::Worker)?;
        *slot = value;
        self.frame.len = self.frame.len.saturating_add(1);
        self.samples = self.samples.saturating_add(1);
        if self.frame.len == FRAME_SAMPLES {
            self.publish()?;
        }
        Ok(())
    }

    fn publish(&mut self) -> Result<(), AudioError> {
        let block = std::mem::replace(&mut self.frame, PcmBlock::new(self.samples));
        self.sender.try_send(block).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => {
                self.overrun = true;
                AudioError::CaptureOverrun
            }
            mpsc::TrySendError::Disconnected(_) => AudioError::Cancelled,
        })
    }

    fn finish(mut self) -> Result<usize, AudioError> {
        if self.overrun {
            return Err(AudioError::CaptureOverrun);
        }
        if self.frame.len != 0 {
            self.publish()?;
        }
        Ok(self.samples)
    }
}

struct Input {
    publisher: Option<Publisher>,
    converter: Converter,
    failed: Option<AudioError>,
}

fn record(
    stop: &CaptureStop,
    levels: Sender<f32>,
    publisher: Publisher,
) -> Result<usize, AudioError> {
    stop.0
        .owner
        .set(thread::current())
        .map_err(|_| AudioError::Worker)?;
    if stop.is_requested() {
        return Err(AudioError::Cancelled);
    }
    let device = cpal::default_host()
        .default_input_device()
        .ok_or(AudioError::Microphone)?;
    let supported = device
        .default_input_config()
        .map_err(|_| AudioError::Microphone)?;
    let config: cpal::StreamConfig = supported.clone().into();
    let converter = Converter::new(config.sample_rate.0, usize::from(config.channels))
        .ok_or(AudioError::Format)?;
    let input = Arc::new(Mutex::new(Input {
        publisher: Some(publisher),
        converter,
        failed: None,
    }));
    let disconnected = Arc::new(AtomicBool::new(false));
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => {
            input_stream::<f32>(&device, &config, &input, stop, levels, &disconnected)
        }
        cpal::SampleFormat::I16 => {
            input_stream::<i16>(&device, &config, &input, stop, levels, &disconnected)
        }
        cpal::SampleFormat::U16 => {
            input_stream::<u16>(&device, &config, &input, stop, levels, &disconnected)
        }
        _ => return Err(AudioError::Format),
    }?;
    if stop.is_requested() {
        return Err(AudioError::Cancelled);
    }
    stream.play().map_err(|_| AudioError::Microphone)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while !stop.is_requested() {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        thread::park_timeout(remaining);
    }
    drop(stream);
    if disconnected.load(Ordering::Acquire) {
        return Err(AudioError::Disconnected);
    }
    let mut input = input.lock().map_err(|_| AudioError::Worker)?;
    if let Some(error) = input.failed.take() {
        return Err(error);
    }
    input.publisher.take().ok_or(AudioError::Worker)?.finish()
}

fn input_stream<T: Sample + SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    input: &Arc<Mutex<Input>>,
    stop: &CaptureStop,
    levels: Sender<f32>,
    disconnected: &Arc<AtomicBool>,
) -> Result<cpal::Stream, AudioError>
where
    f32: FromSample<T>,
{
    let input = Arc::clone(input);
    let callback_stop = stop.clone();
    let error_stop = stop.clone();
    let disconnected = Arc::clone(disconnected);
    let lost_callback = Arc::clone(&disconnected);
    let mut meter_at = std::time::Instant::now();
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                if callback_stop.is_requested() {
                    return;
                }
                // The owner only locks after dropping the device stream. Never wait in CPAL.
                let Ok(mut input) = input.try_lock() else {
                    lost_callback.store(true, Ordering::Release);
                    callback_stop.request();
                    return;
                };
                let Input {
                    publisher,
                    converter,
                    failed,
                } = &mut *input;
                let Some(publisher) = publisher else {
                    return;
                };
                let mut peak = 0.0_f32;
                for sample in data {
                    let value: f32 = sample.to_sample();
                    if value.is_finite() {
                        peak = peak.max(value.abs().min(1.0));
                    }
                    converter.sample_with(value, |pcm| {
                        if failed.is_none() {
                            *failed = publisher.push(pcm).err();
                        }
                    });
                    if failed.is_some() || publisher.samples == MAX_SAMPLES {
                        callback_stop.request();
                        break;
                    }
                }
                if meter_at.elapsed() >= Duration::from_millis(34) {
                    let _ = levels.try_send(peak);
                    meter_at = std::time::Instant::now();
                }
            },
            move |_| {
                disconnected.store(true, Ordering::Release);
                error_stop.request();
            },
            None,
        )
        .map_err(|_| AudioError::Microphone)
}

#[cfg(all(test, feature = "cohere"))]
pub fn test_stream(samples: &[f32]) -> PcmReceiver {
    let (mut publisher, receiver, done) = channel(QUEUE_BLOCKS);
    for sample in samples {
        publisher.push(*sample).unwrap();
    }
    done.send(publisher.finish()).unwrap();
    receiver
}

#[cfg(test)]
mod tests;
