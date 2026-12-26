use super::queue::Consumer;
use crate::TtsError;
use std::sync::atomic::Ordering;
use zeroize::Zeroize;

/// Source samples buffered before speech starts (100 ms).
const PREFILL: usize = 2_400;
/// Most source samples buffered after running dry (1 s, half the queue).
const MAX_REFILL: usize = 24_000;

pub(super) struct Renderer {
    pub(super) consumer: Consumer,
    channels: usize,
    step: f64,
    phase: f64,
    left: Option<f32>,
    right: Option<f32>,
    began: bool,
    /// Buffered samples to wait for before playing again; doubles each time audio runs dry,
    /// so a source slower than speech pauses now and then instead of stuttering.
    refill: usize,
    /// Source time spent waiting with audio in hand; `None` until audio first ran dry.
    waited: Option<f64>,
}

impl Renderer {
    pub(super) fn new(rate: u32, channels: u16, consumer: Consumer) -> Result<Self, TtsError> {
        if !(8000..=192_000).contains(&rate) || !(1..=32).contains(&channels) {
            return Err(TtsError::Device);
        }
        Ok(Self {
            consumer,
            channels: usize::from(channels),
            step: 24_000.0 / f64::from(rate),
            phase: 0.0,
            left: None,
            right: None,
            began: false,
            refill: PREFILL,
            waited: None,
        })
    }
    pub(super) fn render<T>(&mut self, data: &mut [T])
    where
        T: cpal::Sample + cpal::FromSample<f32>,
    {
        for frame in data.chunks_mut(self.channels) {
            let sample = self.sample();
            for destination in frame {
                *destination = T::from_sample(sample);
            }
        }
    }
    // Interpolation of finite f32 source values stays in their range; this cast only rounds precision.
    #[allow(clippy::cast_possible_truncation)]
    fn sample(&mut self) -> f32 {
        if self.consumer.shared.cancel.is_cancelled() {
            self.left.zeroize();
            self.right.zeroize();
            return 0.0;
        }
        if !self.began {
            if self.consumer.len() < self.refill && !self.consumer.eof() && !self.waited_enough() {
                return 0.0;
            }
            self.began = true;
        }
        if self.left.is_none() {
            self.left = self.consumer.pop();
        }
        if self.right.is_none() {
            self.right = self.consumer.pop();
        }
        let Some(left) = self.left else {
            if self.consumer.eof() {
                self.consumer.shared.drained.store(true, Ordering::Release);
            } else {
                self.ran_dry();
            }
            return 0.0;
        };
        if self.right.is_none() && !self.consumer.eof() {
            self.ran_dry();
            return 0.0;
        }
        let right = self.right.unwrap_or(left);
        let sample =
            (f64::from(right) - f64::from(left)).mul_add(self.phase, f64::from(left)) as f32;
        self.consumer.shared.started.store(true, Ordering::Release);
        self.phase += self.step;
        // Supported rates bound this loop to at most three source advances per output frame.
        for _ in 0..3 {
            if self.phase < 1.0 {
                break;
            }
            self.phase -= 1.0;
            self.left = self.right.take();
            self.right = self.consumer.pop();
        }
        sample
    }
    fn ran_dry(&mut self) {
        self.began = false;
        if self.waited.replace(0.0).is_some() {
            self.refill = self.refill.saturating_mul(2).min(MAX_REFILL);
        }
    }
    /// Whether audio in hand has waited as long as a full buffer lasts: the end of a sentence
    /// can be all there is until the next one is written.
    fn waited_enough(&mut self) -> bool {
        let Some(waited) = &mut self.waited else {
            return false;
        };
        if self.consumer.len() == 0 {
            return false;
        }
        *waited += self.step;
        // At most `MAX_REFILL`, far inside f64's exact range.
        #[allow(clippy::cast_precision_loss)]
        let limit = self.refill as f64;
        *waited >= limit
    }
}
impl Drop for Renderer {
    fn drop(&mut self) {
        self.left.zeroize();
        self.right.zeroize();
        self.phase.zeroize();
    }
}

#[cfg(test)]
// Exact binary-fraction fixtures intentionally check silence and phase/sample identity.
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;
    use crate::output::{queue::PcmQueue, PlaybackCancel};
    use std::sync::atomic::Ordering;

    #[test]
    fn prefill_short_eof_and_underrun() {
        let (mut producer, consumer) = PcmQueue::new(48000, PlaybackCancel::new()).unwrap().split();
        for _ in 0..2399 {
            producer.try_push(0.5).unwrap();
        }
        let mut renderer = Renderer::new(24000, 1, consumer).unwrap();
        let mut frames = [7.0_f32; 4];
        renderer.render(&mut frames);
        assert_eq!(frames, [0.0; 4]);
        assert!(!producer.shared.started.load(Ordering::Acquire));
        producer.try_push(0.5).unwrap();
        renderer.render(&mut frames);
        assert_eq!(frames, [0.5; 4]);
        assert!(producer.shared.started.load(Ordering::Acquire));
        let (mut producer, consumer) = PcmQueue::new(48000, PlaybackCancel::new()).unwrap().split();
        producer.try_push(0.25).unwrap();
        producer.close();
        let mut renderer = Renderer::new(24000, 1, consumer).unwrap();
        renderer.render(&mut frames);
        assert_eq!(frames, [0.25, 0.0, 0.0, 0.0]);
        assert!(producer.shared.drained.load(Ordering::Acquire));
        let (mut producer, consumer) = PcmQueue::new(48000, PlaybackCancel::new()).unwrap().split();
        let mut renderer = Renderer::new(24000, 1, consumer).unwrap();
        for _ in 0..2400 {
            producer.try_push(0.25).unwrap();
        }
        let mut consume = vec![0.0_f32; 2401];
        renderer.render(&mut consume);
        assert_eq!(consume.last(), Some(&0.0));
        assert!(!producer.shared.drained.load(Ordering::Acquire));
        producer.try_push(0.5).unwrap();
        producer.close();
        renderer.render(&mut frames);
        assert_eq!(frames[0], 0.25);
        assert_eq!(frames[1], 0.5);
    }

    /// Plays `seconds` of audio arriving in 20 ms pieces at `speed` times real time and
    /// returns how many separate silences broke it up.
    fn gaps_in_slow_audio(seconds: usize, speed: f64) -> usize {
        const PIECE: usize = 480;
        let (mut producer, consumer) = PcmQueue::new(48_000, PlaybackCancel::new())
            .unwrap()
            .split();
        let mut renderer = Renderer::new(24_000, 1, consumer).unwrap();
        let total = seconds * 24_000;
        let (mut sent, mut due) = (0, 0.0);
        let (mut gaps, mut silent, mut begun) = (0, true, false);
        let mut frames = [0.0_f32; PIECE];
        while !producer.shared.drained.load(Ordering::Acquire) {
            due = (due + speed).min(100.0);
            // Like the player, wait while the queue has no room.
            while due >= 1.0 && sent < total && renderer.consumer.len() + PIECE <= 48_000 {
                due -= 1.0;
                for _ in 0..PIECE {
                    producer.try_push(0.5).unwrap();
                }
                sent += PIECE;
            }
            if sent >= total {
                producer.close();
            }
            renderer.render(&mut frames);
            for frame in frames {
                let quiet = frame == 0.0;
                gaps += usize::from(quiet && !silent && begun);
                begun |= !quiet;
                silent = quiet;
            }
        }
        gaps
    }

    #[test]
    fn audio_that_falls_behind_pauses_a_few_times_instead_of_stuttering() {
        // One second of buffer covers four seconds at this speed.
        let gaps = gaps_in_slow_audio(20, 0.8);
        assert!(gaps <= 10, "{gaps} gaps in 20 s of speech");
        assert!(gaps_in_slow_audio(20, 1.5) <= 1);
    }

    #[test]
    fn a_short_tail_after_an_underrun_is_not_held_until_more_arrives() {
        let (mut producer, consumer) = PcmQueue::new(48_000, PlaybackCancel::new())
            .unwrap()
            .split();
        let mut renderer = Renderer::new(24_000, 1, consumer).unwrap();
        for _ in 0..2400 {
            producer.try_push(0.25).unwrap();
        }
        renderer.render(&mut vec![0.0_f32; 3000]);
        for _ in 0..500 {
            producer.try_push(0.5).unwrap();
        }
        let mut later = vec![0.0_f32; 24_000];
        renderer.render(&mut later);
        assert!(later.contains(&0.5), "the tail never played");
    }

    fn fixture() -> Renderer {
        let (mut producer, consumer) = PcmQueue::new(48_000, PlaybackCancel::new())
            .unwrap()
            .split();
        for value in [0.0, 1.0, 0.0, -1.0] {
            producer.try_push(value).unwrap();
        }
        producer.close();
        Renderer::new(48_000, 2, consumer).unwrap()
    }

    #[test]
    fn rate_channel_sample_format_conversion_is_continuous() {
        let expected = [
            0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 0.5, 0.5, 0.0, 0.0, -0.5, -0.5, -1.0, -1.0, -1.0, -1.0,
        ];
        let mut entire = fixture();
        let mut result = [0.0; 16];
        entire.render(&mut result);
        assert_eq!(result, expected);
        let mut split = fixture();
        let mut result = [0.0; 16];
        for piece in result.chunks_mut(4) {
            split.render(piece);
        }
        assert_eq!(result, expected);
        let mut signed = fixture();
        let mut result = [0_i16; 16];
        signed.render(&mut result);
        assert_eq!(
            result,
            [
                0, 0, 16384, 16384, 32767, 32767, 16384, 16384, 0, 0, -16384, -16384, -32768,
                -32768, -32768, -32768
            ]
        );
        let mut unsigned = fixture();
        let mut result = [0_u16; 16];
        unsigned.render(&mut result);
        assert_eq!(
            result,
            [
                32768, 32768, 49152, 49152, 65535, 65535, 49152, 49152, 32768, 32768, 16384, 16384,
                0, 0, 0, 0
            ]
        );
    }

    #[test]
    fn cancellation_stops_feed_without_waiting_and_unsupported_configs_fail() {
        let cancel = PlaybackCancel::new();
        let (mut producer, consumer) = PcmQueue::new(48000, cancel.clone()).unwrap().split();
        for _ in 0..2400 {
            producer.try_push(0.25).unwrap();
        }
        let mut renderer = Renderer::new(48000, 2, consumer).unwrap();
        cancel.cancel();
        let mut output = [0.5; 8];
        renderer.render(&mut output);
        assert_eq!(output, [0.0; 8]);
        for (rate, channels) in [(0, 1), (7999, 1), (192_001, 1), (24000, 0), (24000, 33)] {
            let (_, consumer) = PcmQueue::new(48000, PlaybackCancel::new()).unwrap().split();
            assert!(Renderer::new(rate, channels, consumer).is_err());
        }
    }
}
