use zeroize::Zeroize;

/// Test-only metadata counter for application-owned sensitive samples, not allocator RSS.
#[cfg(feature = "test-observers")]
#[derive(Clone, Default)]
pub struct PcmProbe(std::sync::Arc<std::sync::atomic::AtomicUsize>);

#[cfg(feature = "test-observers")]
impl PcmProbe {
    /// Reports samples not yet cleared or dropped, without exposing audio.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::{PcmProbe, SensitivePcm};
    /// let probe = PcmProbe::default();
    /// let mut pcm = SensitivePcm::with_probe(8, probe.clone());
    /// pcm.push(&[0.5]);
    /// assert_eq!(probe.retained_samples(), 1);
    /// pcm.clear();
    /// assert_eq!(probe.retained_samples(), 0);
    /// ```
    #[must_use]
    pub fn retained_samples(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn change(&self, count: usize, adding: bool) {
        use std::sync::atomic::Ordering::SeqCst;
        // A plain CAS loop: `fetch_update` is deprecated on newer toolchains
        // and its replacement `try_update` is above this crate's MSRV.
        let mut current = self.0.load(SeqCst);
        loop {
            let next = if adding {
                current.saturating_add(count)
            } else {
                current.saturating_sub(count)
            };
            match self.0.compare_exchange_weak(current, next, SeqCst, SeqCst) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
    }
}

/// Bounded sensitive PCM; storage is never written to disk.
pub struct SensitivePcm {
    storage: Vec<f32>,
    used: usize,
    #[cfg(feature = "test-observers")]
    probe: Option<PcmProbe>,
}

impl SensitivePcm {
    /// Allocates bounded storage.
    #[must_use]
    pub fn new(max_samples: usize) -> Self {
        Self {
            storage: vec![0.0; max_samples],
            used: 0,
            #[cfg(feature = "test-observers")]
            probe: None,
        }
    }
    /// Allocates a buffer with opt-in lifecycle ownership instrumentation.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::{PcmProbe, SensitivePcm};
    /// let probe = PcmProbe::default();
    /// { let mut pcm = SensitivePcm::with_probe(4, probe.clone()); pcm.push(&[0.5]); }
    /// assert_eq!(probe.retained_samples(), 0);
    /// ```
    #[cfg(feature = "test-observers")]
    #[must_use]
    pub fn with_probe(max_samples: usize, probe: PcmProbe) -> Self {
        let mut pcm = Self::new(max_samples);
        pcm.probe = Some(probe);
        pcm
    }

    /// Copies samples into a buffer of exactly their length.
    ///
    /// # Examples
    /// ```
    /// let mut copy = hamnava_audio::SensitivePcm::from_samples(&[0.5, 0.25]);
    /// assert_eq!(copy.samples(), &[0.5, 0.25]);
    /// assert_eq!(copy.push(&[0.1]), 0);
    /// ```
    #[must_use]
    pub fn from_samples(samples: &[f32]) -> Self {
        let mut pcm = Self::new(samples.len());
        pcm.push(samples);
        pcm
    }

    /// Accepts samples until the capacity is exhausted.
    pub fn push(&mut self, samples: &[f32]) -> usize {
        let count = samples
            .len()
            .min(self.storage.len().saturating_sub(self.used));
        for (slot, value) in self.storage[self.used..]
            .iter_mut()
            .zip(samples.iter())
            .take(count)
        {
            *slot = if value.is_finite() {
                value.clamp(-1.0, 1.0)
            } else {
                0.0
            };
        }
        self.used = self.used.saturating_add(count);
        #[cfg(feature = "test-observers")]
        if let Some(probe) = &self.probe {
            probe.change(count, true);
        }
        count
    }
    /// Returns the valid samples.
    #[must_use]
    pub fn samples(&self) -> &[f32] {
        &self.storage[..self.used]
    }
    /// Wipes the oldest `count` samples and moves the rest to the front.
    #[cfg(any(feature = "inference", test))]
    pub(crate) fn release_prefix(&mut self, count: usize) {
        let count = count.min(self.used);
        let kept = self.used.saturating_sub(count);
        self.storage.copy_within(count..self.used, 0);
        // Overwriting covered the front; this covers the stale copies left behind it.
        self.storage[kept..self.used].zeroize();
        self.used = kept;
        #[cfg(feature = "test-observers")]
        if let Some(probe) = &self.probe {
            probe.change(count, false);
        }
    }
    /// Wipes stored samples and empties the buffer.
    pub fn clear(&mut self) {
        self.storage.as_mut_slice().zeroize();
        #[cfg(feature = "test-observers")]
        if let Some(probe) = &self.probe {
            probe.change(self.used, false);
        }
        self.used = 0;
    }
}

impl Drop for SensitivePcm {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    #[test]
    fn cap_is_960000_samples() {
        let mut pcm = SensitivePcm::new(crate::MAX_SAMPLES);
        assert_eq!(
            pcm.push(&vec![0.2; crate::MAX_SAMPLES + 1]),
            crate::MAX_SAMPLES
        );
        assert_eq!(pcm.samples().len(), crate::MAX_SAMPLES);
        assert_eq!(pcm.push(&[1.0]), 0);
    }
    #[test]
    fn nonfinite_samples_are_replaced_with_zero() {
        let mut pcm = SensitivePcm::new(3);
        assert_eq!(pcm.push(&[0.2, f32::NAN, 0.4, 0.5]), 3);
        assert_eq!(pcm.samples(), &[0.2, 0.0, 0.4]);
    }
    #[test]
    fn clear_zeroizes_owned_samples() {
        let mut pcm = SensitivePcm::new(3);
        pcm.push(&[0.2, 0.4]);
        pcm.clear();
        assert_eq!(pcm.samples(), [] as [f32; 0]);
        assert_eq!(pcm.storage, vec![0.0; 3]);
    }
    #[test]
    fn released_samples_are_wiped_and_the_rest_kept() {
        let mut pcm = SensitivePcm::new(6);
        pcm.push(&[0.1, 0.2, 0.3, 0.4, 0.5]);
        pcm.release_prefix(2);
        assert_eq!(pcm.samples(), &[0.3, 0.4, 0.5]);
        assert_eq!(pcm.storage, [0.3, 0.4, 0.5, 0.0, 0.0, 0.0]);
        pcm.push(&[0.6]);
        assert_eq!(pcm.samples(), &[0.3, 0.4, 0.5, 0.6]);
        pcm.release_prefix(9);
        assert_eq!(pcm.storage, vec![0.0; 6]);
    }
    #[cfg(feature = "test-observers")]
    #[test]
    fn released_samples_leave_the_probe_count() {
        let probe = PcmProbe::default();
        let mut pcm = SensitivePcm::with_probe(6, probe.clone());
        pcm.push(&[0.1; 5]);
        pcm.release_prefix(2);
        assert_eq!(probe.retained_samples(), 3);
        pcm.release_prefix(9);
        assert_eq!(probe.retained_samples(), 0);
    }
    proptest! {
        #[test]
        fn arbitrary_samples_stay_bounded_and_finite(samples in proptest::collection::vec(any::<f32>(), 0..300), cap in 0usize..100) {
            let mut pcm = SensitivePcm::new(cap);
            let accepted = pcm.push(&samples);
            prop_assert_eq!(accepted, samples.len().min(cap));
            prop_assert!(pcm.samples().iter().all(|value| value.is_finite()));
        }
    }
}
