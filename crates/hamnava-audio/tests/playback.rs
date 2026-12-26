//! Streaming playback without opening physical output hardware.
#![cfg(feature = "output")]
use async_trait::async_trait;
use bytes::Bytes;
use futures_util::stream;
use hamnava_audio::{
    output::{play_stream, OutputFactory, PcmDecoder, PlaybackCancel, PreparedOutput},
    tts::PcmStream,
    TtsError,
};
use proptest::prelude::*;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::watch;
use zeroize::Zeroizing;

#[test]
fn pcm_split_bytes_and_odd_eof_are_explicit() {
    let bytes = [0, 0, 255, 127, 0, 128];
    for split in 0..=bytes.len() {
        let mut decoder = PcmDecoder::new();
        let mut samples = decoder.feed(bytes[..split].to_vec().into()).unwrap();
        samples.extend(decoder.feed(bytes[split..].to_vec().into()).unwrap());
        assert_eq!(samples, vec![0.0, 32767.0 / 32768.0, -1.0]);
        assert!(decoder.finish().is_ok());
    }
    let mut decoder = PcmDecoder::new();
    decoder.feed(vec![1].into()).unwrap();
    assert_eq!(decoder.finish(), Err(TtsError::MalformedAudio));
}

#[derive(Default)]
struct Counts {
    active: AtomicUsize,
    peak: AtomicUsize,
    samples: AtomicUsize,
    scratch: AtomicUsize,
    closed: AtomicUsize,
}
#[derive(Clone, Copy)]
enum Mode {
    Normal,
    Fail(TtsError),
    Stall,
}
struct Factory {
    counts: Arc<Counts>,
    next: Mutex<Mode>,
}
impl Factory {
    fn new() -> Self {
        Self {
            counts: Arc::new(Counts::default()),
            next: Mutex::new(Mode::Normal),
        }
    }
    fn mode(&self, mode: Mode) {
        *self.next.lock().unwrap() = mode;
    }
}
struct Lease {
    counts: Arc<Counts>,
    mode: Mode,
    started: watch::Sender<bool>,
    live: AtomicBool,
}
impl Drop for Lease {
    fn drop(&mut self) {
        if self.live.swap(false, Ordering::AcqRel) {
            self.counts.active.fetch_sub(1, Ordering::AcqRel);
            self.counts.closed.fetch_add(1, Ordering::AcqRel);
        }
    }
}
#[async_trait]
impl OutputFactory for Factory {
    async fn prepare(&self, _cancel: PlaybackCancel) -> Result<Box<dyn PreparedOutput>, TtsError> {
        let mode = *self.next.lock().unwrap();
        let active = self.counts.active.fetch_add(1, Ordering::AcqRel) + 1;
        self.counts.peak.fetch_max(active, Ordering::AcqRel);
        let (started, _) = watch::channel(false);
        Ok(Box::new(Lease {
            counts: self.counts.clone(),
            mode,
            started,
            live: AtomicBool::new(true),
        }))
    }
    async fn reap(&self, _cancel: PlaybackCancel) -> Result<(), TtsError> {
        Ok(())
    }
    async fn shutdown(&self) -> Result<(), TtsError> {
        Ok(())
    }
}
#[async_trait]
impl PreparedOutput for Lease {
    async fn push(&mut self, samples: Zeroizing<Vec<f32>>) -> Result<(), TtsError> {
        match self.mode {
            Mode::Fail(error) => return Err(error),
            Mode::Stall => return std::future::pending().await,
            Mode::Normal => {}
        }
        self.counts
            .scratch
            .fetch_max(samples.len(), Ordering::AcqRel);
        self.counts
            .samples
            .fetch_add(samples.len(), Ordering::AcqRel);
        if !samples.is_empty() {
            self.started.send_replace(true);
        }
        Ok(())
    }
    fn started(&self) -> watch::Receiver<bool> {
        self.started.subscribe()
    }
    async fn finish(&mut self) -> Result<(), TtsError> {
        Ok(())
    }
    async fn close(self: Box<Self>) -> Result<(), TtsError> {
        drop(self);
        Ok(())
    }
}
fn chunks(chunks: Vec<Result<Bytes, TtsError>>) -> PcmStream {
    Box::pin(stream::iter(chunks))
}
fn callback(count: Arc<AtomicUsize>) -> Arc<dyn Fn() + Send + Sync> {
    Arc::new(move || {
        count.fetch_add(1, Ordering::AcqRel);
    })
}

#[tokio::test(start_paused = true)]
async fn cancel_before_wait_is_observed() {
    let cancel = PlaybackCancel::new();
    cancel.cancel();
    tokio::time::timeout(Duration::from_millis(100), cancel.cancelled())
        .await
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn cancel_pending_or_backpressured_feed_within_100ms() {
    for mode in [Mode::Normal, Mode::Stall] {
        let factory = Factory::new();
        factory.mode(mode);
        let cancel = PlaybackCancel::new();
        let output = factory.prepare(cancel.clone()).await.unwrap();
        let source: PcmStream = if matches!(mode, Mode::Stall) {
            chunks(vec![Ok(Bytes::from_static(&[0, 0]))])
        } else {
            Box::pin(stream::pending())
        };
        let signal = Arc::new(AtomicUsize::new(0));
        let job = tokio::spawn(play_stream(
            source,
            output,
            cancel.clone(),
            callback(signal),
        ));
        tokio::task::yield_now().await;
        let began = tokio::time::Instant::now();
        cancel.cancel();
        assert_eq!(
            tokio::time::timeout(Duration::from_millis(100), job)
                .await
                .unwrap()
                .unwrap(),
            Err(TtsError::Cancelled)
        );
        assert!(began.elapsed() <= Duration::from_millis(100));
        assert_eq!(factory.counts.active.load(Ordering::Acquire), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn sample_and_wall_caps_cancel() {
    let factory = Factory::new();
    let cancel = PlaybackCancel::new();
    let output = factory.prepare(cancel.clone()).await.unwrap();
    let result = play_stream(
        Box::pin(stream::pending()),
        output,
        cancel,
        callback(Arc::new(AtomicUsize::new(0))),
    )
    .await;
    assert_eq!(result, Err(TtsError::Timeout));
    static BLOCK: [u8; 9600] = [0; 9600];
    let source = Box::pin(stream::iter(
        // One 9600-byte block is 0.2 s of audio: send exactly the cap, then one sample more.
        (0..hamnava_audio::output::MAX_SPEECH_SECS * 5)
            .map(|_| Ok(Bytes::from_static(&BLOCK)))
            .chain(std::iter::once(Ok(Bytes::from_static(&[0, 0])))),
    ));
    let cancel = PlaybackCancel::new();
    let output = factory.prepare(cancel.clone()).await.unwrap();
    assert_eq!(
        play_stream(
            source,
            output,
            cancel,
            callback(Arc::new(AtomicUsize::new(0)))
        )
        .await,
        Err(TtsError::Limit)
    );
    let cap = hamnava_audio::output::MAX_SPEECH_SECS as usize * 24_000;
    assert!(factory.counts.samples.load(Ordering::Acquire) <= cap);
    assert_eq!(factory.counts.active.load(Ordering::Acquire), 0);
}

#[tokio::test(start_paused = true)]
async fn device_error_releases_resources_then_next_play_succeeds() {
    let factory = Factory::new();
    for error in [
        TtsError::Device,
        TtsError::Network,
        TtsError::MalformedAudio,
        TtsError::Worker,
    ] {
        factory.mode(Mode::Fail(error));
        let cancel = PlaybackCancel::new();
        let output = factory.prepare(cancel.clone()).await.unwrap();
        let result = play_stream(
            chunks(vec![Ok(Bytes::from_static(&[1, 0]))]),
            output,
            cancel,
            callback(Arc::new(AtomicUsize::new(0))),
        )
        .await;
        assert_eq!(result, Err(error));
        assert_eq!(factory.counts.active.load(Ordering::Acquire), 0);
        factory.mode(Mode::Normal);
        let cancel = PlaybackCancel::new();
        let output = factory.prepare(cancel.clone()).await.unwrap();
        let started = Arc::new(AtomicUsize::new(0));
        assert_eq!(
            play_stream(
                chunks(vec![Ok(Bytes::from_static(&[1, 0]))]),
                output,
                cancel,
                callback(started.clone())
            )
            .await,
            Ok(())
        );
        assert_eq!(started.load(Ordering::Acquire), 1);
        assert_eq!(factory.counts.active.load(Ordering::Acquire), 0);
    }
    assert_eq!(factory.counts.peak.load(Ordering::Acquire), 1);
}

#[tokio::test(start_paused = true)]
async fn empty_odd_and_network_failed_audio_never_sticks_or_falsely_starts() {
    let factory = Factory::new();
    for (source, error) in [
        (vec![], TtsError::MalformedAudio),
        (vec![Ok(Bytes::from_static(&[1]))], TtsError::MalformedAudio),
        (vec![Err(TtsError::Network)], TtsError::Network),
    ] {
        let cancel = PlaybackCancel::new();
        let output = factory.prepare(cancel.clone()).await.unwrap();
        let started = Arc::new(AtomicUsize::new(0));
        assert_eq!(
            play_stream(chunks(source), output, cancel, callback(started.clone())).await,
            Err(error)
        );
        assert_eq!(started.load(Ordering::Acquire), 0);
        assert_eq!(factory.counts.active.load(Ordering::Acquire), 0);
    }
}

#[tokio::test]
async fn decoder_scratch_stays_bounded_for_large_network_chunks() {
    let factory = Factory::new();
    let cancel = PlaybackCancel::new();
    let output = factory.prepare(cancel.clone()).await.unwrap();
    assert_eq!(
        play_stream(
            chunks(vec![Ok(Bytes::from(vec![0; 192_000]))]),
            output,
            cancel,
            callback(Arc::new(AtomicUsize::new(0)))
        )
        .await,
        Ok(())
    );
    assert_eq!(factory.counts.samples.load(Ordering::Acquire), 96_000);
    assert!(factory.counts.scratch.load(Ordering::Acquire) <= 4800);
}

proptest! {
    #[test]
    fn arbitrary_valid_pcm_partitions_preserve_samples(values in proptest::collection::vec(any::<i16>(),0..200),split in 0usize..400) {
        let wire:Vec<_>=values.iter().flat_map(|value|value.to_le_bytes()).collect();
        let split=split.min(wire.len());let mut decoder=PcmDecoder::new();
        let mut actual=decoder.feed(wire[..split].to_vec().into()).unwrap();actual.extend(decoder.feed(wire[split..].to_vec().into()).unwrap());
        let expected:Vec<_>=values.into_iter().map(|value|f32::from(value)/32768.0).collect();
        prop_assert_eq!(actual,expected);prop_assert!(decoder.finish().is_ok());
    }
}
