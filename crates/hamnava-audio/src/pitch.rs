//! Finds the pitch of a hum, with the YIN method (de Cheveigné and Kawahara, 2002).

/// Lowest pitch looked for, just under a deep hum.
const LOWEST_HZ: f32 = 80.0;
/// Highest pitch looked for, above a child's hum.
const HIGHEST_HZ: f32 = 700.0;
/// Root mean square below which a window counts as quiet.
const QUIET: f32 = 0.008;
/// How much of the signal may differ from one period to the next.
const UNLIKE: f32 = 0.15;

/// Returns the pitch of `samples` in hertz, or `None` for quiet, noise or speech-like sound.
///
/// Needs about 50 ms of sound: two periods of the lowest pitch plus some to compare.
///
/// # Examples
/// ```
/// let tone: Vec<f32> = (0_u16..1280)
///     .map(|i| (f32::from(i) * 220.0 * std::f32::consts::TAU / 16_000.0).sin() * 0.3)
///     .collect();
/// let hz = hamnava_audio::pitch::detect(&tone, 16_000.0).unwrap_or_default();
/// assert!((hz - 220.0).abs() < 3.0);
/// assert_eq!(hamnava_audio::pitch::detect(&[0.0; 1280], 16_000.0), None);
/// ```
#[must_use]
pub fn detect(samples: &[f32], sample_rate: f32) -> Option<f32> {
    if !sample_rate.is_finite() || sample_rate < 2.0 * HIGHEST_HZ {
        return None;
    }
    let shortest = whole(sample_rate / HIGHEST_HZ);
    let longest = whole(sample_rate / LOWEST_HZ);
    let compared = samples.len().checked_sub(longest)?;
    if compared < longest {
        return None;
    }
    let loudness = level(samples);
    if loudness.is_nan() || loudness < QUIET {
        return None;
    }

    // How unlike itself the sound is when shifted by each lag, over the average so far.
    let mut unlike = Vec::with_capacity(longest.saturating_add(1));
    unlike.push(1.0_f32);
    let mut total = 0.0_f32;
    for lag in 1..=longest {
        let shifted = samples.get(lag..)?;
        let difference: f32 = samples
            .iter()
            .zip(shifted)
            .take(compared)
            .map(|(a, b)| (a - b) * (a - b))
            .sum();
        total += difference;
        unlike.push(if total > 0.0 {
            difference * count(lag) / total
        } else {
            1.0
        });
    }

    // The first dip is the period; later ones are its multiples.
    let mut lag = (shortest..longest).find(|lag| at(&unlike, *lag) < UNLIKE)?;
    while lag < longest && at(&unlike, lag.saturating_add(1)) < at(&unlike, lag) {
        lag = lag.saturating_add(1);
    }
    let (before, here, after) = (
        at(&unlike, lag.saturating_sub(1)),
        at(&unlike, lag),
        at(&unlike, lag.saturating_add(1)),
    );
    // The bottom of the curve through the dip sits between two samples.
    let bend = 2.0_f32.mul_add(-here, before + after);
    let shift = if bend > f32::EPSILON {
        ((before - after) / (2.0 * bend)).clamp(-0.5, 0.5)
    } else {
        0.0
    };
    Some(sample_rate / (count(lag) + shift))
}

/// Root mean square of `samples`, which tracks how loud they sound.
///
/// # Examples
/// ```
/// assert!((hamnava_audio::pitch::level(&[0.5, -0.5]) - 0.5).abs() < 1e-6);
/// ```
#[must_use]
pub fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / count(samples.len())).sqrt()
}

/// The value at `lag`; past the end nothing matches.
fn at(unlike: &[f32], lag: usize) -> f32 {
    unlike.get(lag).copied().unwrap_or(1.0)
}

/// A small count as a float.
#[allow(clippy::cast_precision_loss)] // Window lengths are far below 2^23.
const fn count(value: usize) -> f32 {
    value as f32
}

/// The whole part of a small positive number of samples.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Positive and below 2^16 here.
const fn whole(value: f32) -> usize {
    value as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 16_000.0;

    /// A tone of `hz` whose harmonics have the given strengths.
    fn tone(hz: f32, harmonics: &[f32]) -> Vec<f32> {
        (0..1280)
            .map(|i| {
                let phase = count(i) * hz * std::f32::consts::TAU / RATE;
                harmonics
                    .iter()
                    .zip(1_u8..)
                    .map(|(strength, n)| strength * (phase * f32::from(n)).sin())
                    .sum()
            })
            .collect()
    }

    fn assert_near(samples: &[f32], hz: f32) {
        let found = detect(samples, RATE).unwrap_or_default();
        assert!((found - hz).abs() < hz * 0.02, "{hz} Hz read as {found}");
    }

    #[test]
    fn reads_plain_tones_across_the_humming_range() {
        for hz in [90.0, 110.0, 220.0, 440.0, 600.0] {
            assert_near(&tone(hz, &[0.2]), hz);
        }
    }

    #[test]
    fn reads_the_fundamental_of_a_hum_with_strong_harmonics() {
        assert_near(&tone(150.0, &[0.1, 0.2, 0.15, 0.05]), 150.0);
    }

    #[test]
    fn quiet_noise_and_bad_input_have_no_pitch() {
        assert_eq!(detect(&[0.0; 1280], RATE), None);
        assert_eq!(detect(&tone(220.0, &[0.001]), RATE), None);
        assert_eq!(detect(&[0.2; 10], RATE), None);
        assert_eq!(detect(&[f32::NAN; 1280], RATE), None);
        assert_eq!(detect(&tone(220.0, &[0.2]), f32::NAN), None);
        let mut seed = 1_u32;
        let noise: Vec<f32> = (0..1280)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                count((seed >> 16) as usize) / 65_536.0 - 0.5
            })
            .collect();
        assert_eq!(detect(&noise, RATE), None);
    }
}
