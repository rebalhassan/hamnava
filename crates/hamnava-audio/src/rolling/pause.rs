use crate::vad::{FRAME, SPEECH_THRESHOLD};

/// Consecutive non-speech frames that close a chunk (480 ms).
pub const PAUSE_FRAMES: usize = 15;
/// Shortest chunk worth decoding on its own (2 s).
pub const MIN_CHUNK_SAMPLES: usize = 32_000;

/// Length from which an eager tracker settles for a shorter pause (6 s).
const LONG_CHUNK_SAMPLES: usize = 96_000;
/// Consecutive non-speech frames that close a long chunk (256 ms).
const LONG_CHUNK_PAUSE_FRAMES: usize = 8;
/// Consecutive non-speech frames after which the speaker may be done (160 ms).
const QUIET_FRAMES: usize = 5;

/// Decides where a recording can be cut, from per-frame speech probabilities alone.
pub struct PauseTracker {
    frames: usize,
    silent_frames: usize,
    chunk_start: usize,
    heard_speech: bool,
    eager: bool,
}

impl PauseTracker {
    /// An `eager` tracker also cuts long chunks at shorter pauses.
    pub const fn new(eager: bool) -> Self {
        Self {
            frames: 0,
            silent_frames: 0,
            chunk_start: 0,
            heard_speech: false,
            eager,
        }
    }

    /// Whether speech in the open chunk has just been followed by a short silence.
    pub const fn fell_quiet(&self) -> bool {
        self.heard_speech && self.silent_frames >= QUIET_FRAMES
    }

    const fn pause_frames(&self) -> usize {
        let open = self
            .frames
            .saturating_mul(FRAME)
            .saturating_sub(self.chunk_start);
        if self.eager && open >= LONG_CHUNK_SAMPLES {
            LONG_CHUNK_PAUSE_FRAMES
        } else {
            PAUSE_FRAMES
        }
    }

    /// Feeds the probability of the next frame. Returns the absolute sample
    /// offset to cut at when this frame completes a pause.
    pub fn push(&mut self, probability: f32) -> Option<usize> {
        self.frames = self.frames.saturating_add(1);
        // NaN fails this comparison, so a broken score counts as silence.
        if probability >= SPEECH_THRESHOLD {
            self.heard_speech = true;
            self.silent_frames = 0;
            return None;
        }
        self.silent_frames = self.silent_frames.saturating_add(1);
        if !self.heard_speech || self.silent_frames < self.pause_frames() {
            return None;
        }
        let silence_start = self.frames.saturating_sub(self.silent_frames);
        let cut = silence_start
            .saturating_add(self.silent_frames / 2)
            .saturating_mul(FRAME);
        if cut.saturating_sub(self.chunk_start) < MIN_CHUNK_SAMPLES {
            return None;
        }
        self.chunk_start = cut;
        self.heard_speech = false;
        Some(cut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn cuts(probabilities: impl IntoIterator<Item = f32>) -> Vec<usize> {
        cuts_by(PauseTracker::new(false), probabilities)
    }
    fn cuts_by(
        mut tracker: PauseTracker,
        probabilities: impl IntoIterator<Item = f32>,
    ) -> Vec<usize> {
        probabilities
            .into_iter()
            .filter_map(|probability| tracker.push(probability))
            .collect()
    }
    /// Expands `(probability, frames)` runs into one probability per frame.
    fn runs(runs: &[(f32, usize)]) -> Vec<f32> {
        runs.iter()
            .flat_map(|&(probability, frames)| std::iter::repeat(probability).take(frames))
            .collect()
    }

    #[test]
    fn silence_alone_never_cuts() {
        assert_eq!(cuts(runs(&[(0.0, 500)])), [] as [usize; 0]);
    }
    #[test]
    fn unbroken_speech_never_cuts() {
        assert_eq!(cuts(runs(&[(0.9, 500)])), [] as [usize; 0]);
    }
    #[test]
    fn a_pause_cuts_at_its_midpoint() {
        assert_eq!(cuts(runs(&[(0.9, 100), (0.1, 15)])), [100 * 512 + 7 * 512]);
    }
    #[test]
    fn the_threshold_itself_is_speech() {
        assert_eq!(cuts(runs(&[(0.9, 100), (0.5, 15)])), [] as [usize; 0]);
    }
    #[test]
    fn a_shorter_silence_does_not_cut() {
        assert_eq!(
            cuts(runs(&[(0.9, 100), (0.1, 14), (0.9, 100)])),
            [] as [usize; 0]
        );
    }
    #[test]
    fn a_short_chunk_waits_for_a_later_pause() {
        assert_eq!(cuts(runs(&[(0.9, 10), (0.1, 15)])), [] as [usize; 0]);
        assert_eq!(
            cuts(runs(&[(0.9, 10), (0.1, 15), (0.9, 60), (0.1, 15)])),
            [(85 + 7) * 512]
        );
    }
    #[test]
    fn only_an_eager_tracker_cuts_a_long_chunk_at_a_short_pause() {
        let long = runs(&[(0.9, 190), (0.1, 8), (0.9, 10)]);
        assert_eq!(cuts(long.clone()), [] as [usize; 0]);
        assert_eq!(cuts_by(PauseTracker::new(true), long), [194 * 512]);
        let short = runs(&[(0.9, 100), (0.1, 8), (0.9, 10)]);
        assert_eq!(cuts_by(PauseTracker::new(true), short), [] as [usize; 0]);
    }
    #[test]
    fn quiet_needs_earlier_speech_and_ends_with_new_speech() {
        let mut tracker = PauseTracker::new(true);
        let mut feed = |probability: f32, frames: usize| {
            for _ in 0..frames {
                tracker.push(probability);
            }
            tracker.fell_quiet()
        };
        assert!(!feed(0.1, 20));
        assert!(!feed(0.9, 10));
        assert!(!feed(0.1, 4));
        assert!(feed(0.1, 1));
        assert!(!feed(0.9, 1));
    }
    #[test]
    fn each_pause_cuts_once() {
        assert_eq!(
            cuts(runs(&[(0.9, 100), (0.1, 200), (0.9, 100), (0.1, 15)])),
            [107 * 512, 407 * 512]
        );
    }
    #[test]
    fn nan_counts_as_silence() {
        assert_eq!(cuts(runs(&[(0.9, 100), (f32::NAN, 15)])), [107 * 512]);
    }

    fn probabilities() -> impl Strategy<Value = Vec<f32>> {
        prop_oneof![
            proptest::collection::vec(any::<f32>(), 0..400),
            // Uniform noise almost never pauses, so also build realistic runs.
            proptest::collection::vec((prop_oneof![Just(0.1f32), Just(0.9f32)], 1usize..80), 0..12)
                .prop_map(|spans| runs(&spans)),
        ]
    }
    proptest! {
        #[test]
        fn cuts_are_ordered_aligned_and_inside_silence(probabilities in probabilities(), eager in any::<bool>()) {
            let mut tracker = PauseTracker::new(eager);
            let mut previous = 0;
            for (index, probability) in probabilities.iter().enumerate() {
                let Some(cut) = tracker.push(*probability) else { continue };
                prop_assert!(cut >= previous + MIN_CHUNK_SAMPLES);
                prop_assert_eq!(cut % FRAME, 0);
                prop_assert!(cut <= (index + 1) * FRAME);
                for beside in [cut / FRAME - 1, cut / FRAME] {
                    let score = probabilities[beside];
                    prop_assert!(score.is_nan() || score < SPEECH_THRESHOLD);
                }
                previous = cut;
            }
        }
    }
}
