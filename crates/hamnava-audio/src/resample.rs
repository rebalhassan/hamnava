use zeroize::Zeroize;

// Rational box resampling: integrate a mono frame over output intervals.
// All partial channel and output-frame state survives arbitrary callback chunks.
pub struct Converter {
    rate: u32,
    channels: usize,
    channel_count: usize,
    channel_sum: f32,
    output_time: u32,
    output_sum: f32,
}
impl Converter {
    pub fn new(rate: u32, channels: usize) -> Option<Self> {
        if !(8_000..=192_000).contains(&rate) || !(1..=32).contains(&channels) {
            return None;
        }
        Some(Self {
            rate,
            channels,
            channel_count: 0,
            channel_sum: 0.0,
            output_time: 0,
            output_sum: 0.0,
        })
    }
    #[cfg(test)]
    pub fn feed(&mut self, data: &[f32], pcm: &mut crate::SensitivePcm) {
        for sample in data {
            self.sample(*sample, pcm);
        }
    }
    pub fn sample(&mut self, sample: f32, pcm: &mut crate::SensitivePcm) {
        self.sample_with(sample, |value| {
            pcm.push(&[value]);
        });
    }

    #[allow(clippy::cast_precision_loss)] // rates/channels are explicitly bounded above.
    pub fn sample_with(&mut self, sample: f32, mut emit: impl FnMut(f32)) {
        self.channel_sum += if sample.is_finite() {
            sample.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        self.channel_count += 1;
        if self.channel_count != self.channels {
            return;
        }
        let mono = self.channel_sum / self.channels as f32;
        self.channel_count = 0;
        self.channel_sum = 0.0;
        let mut duration = crate::SAMPLE_RATE;
        while duration > 0 {
            let take = duration.min(self.rate - self.output_time);
            self.output_sum = mono.mul_add(take as f32, self.output_sum);
            self.output_time += take;
            duration -= take;
            if self.output_time == self.rate {
                emit(self.output_sum / self.rate as f32);
                self.output_time = 0;
                self.output_sum = 0.0;
            }
        }
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        self.channel_sum.zeroize();
        self.output_sum.zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    #[test]
    fn stereo_48000_converts_to_mono_16000() {
        let mut converter = Converter::new(48_000, 2).unwrap();
        let mut pcm = crate::SensitivePcm::new(16_000);
        converter.feed(&vec![0.25; 96_000], &mut pcm);
        assert_eq!(pcm.samples().len(), 16_000);
        assert!(pcm.samples().iter().all(|x| (*x - 0.25).abs() < 0.001));
    }
    #[test]
    fn invalid_input_format_is_rejected() {
        assert!(Converter::new(0, 2).is_none());
        assert!(Converter::new(48_000, 0).is_none());
    }
    proptest! {
        #[test]
        fn conversion_is_independent_of_chunks(rate in 8_000u32..96_001, channels in 1usize..5, chunk in 1usize..300) {
            let data: Vec<f32> = (0u16..3000).map(|i| f32::from(i % 17) / 17.0).collect();
            let mut one = Converter::new(rate, channels).unwrap();
            let mut many = Converter::new(rate, channels).unwrap();
            let mut a = crate::SensitivePcm::new(10_000);
            let mut b = crate::SensitivePcm::new(10_000);
            one.feed(&data, &mut a);
            for part in data.chunks(chunk) { many.feed(part, &mut b); }
            prop_assert_eq!(a.samples(), b.samples());
            prop_assert!(a.samples().iter().all(|x| x.is_finite()));
        }
    }
}
