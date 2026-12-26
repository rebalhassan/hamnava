use crate::TtsError;
use bytes::Bytes;
use zeroize::Zeroize;

/// Headerless mono s16le framer with one-byte carry across network chunks.
#[derive(Default)]
pub struct PcmDecoder {
    carry: Option<u8>,
}
impl PcmDecoder {
    /// Creates an empty decoder without allocating scratch storage.
    /// # Examples
    /// ```
    /// let _decoder=hamnava_audio::output::PcmDecoder::new();
    /// ```
    #[must_use]
    pub const fn new() -> Self {
        Self { carry: None }
    }
    /// Decodes at most 9600 bytes into at most 4800 normalized source samples.
    /// # Errors
    /// Returns Limit for oversized input; a trailing byte is retained until the next feed/finish.
    /// # Examples
    /// ```
    /// let mut decoder=hamnava_audio::output::PcmDecoder::new();
    /// assert_eq!(decoder.feed(bytes::Bytes::from_static(&[0,0]))?,vec![0.0]);
    /// # Ok::<(),hamnava_audio::TtsError>(())
    /// ```
    pub fn feed(&mut self, bytes: Bytes) -> Result<Vec<f32>, TtsError> {
        if bytes.len() > 9600 {
            return Err(TtsError::Limit);
        }
        let mut samples = Vec::with_capacity(bytes.len().saturating_add(1) / 2);
        for byte in bytes {
            if let Some(first) = self.carry.take() {
                samples.push(f32::from(i16::from_le_bytes([first, byte])) / 32768.0);
            } else {
                self.carry = Some(byte);
            }
        }
        Ok(samples)
    }
    /// Validates EOF and clears any carried byte.
    /// # Errors
    /// Returns [`TtsError::MalformedAudio`] for a final unmatched byte.
    /// # Examples
    /// ```
    /// let mut decoder=hamnava_audio::output::PcmDecoder::new();
    /// assert!(decoder.finish().is_ok());
    /// ```
    pub fn finish(&mut self) -> Result<(), TtsError> {
        let malformed = self.carry.is_some();
        self.carry.zeroize();
        if malformed {
            Err(TtsError::MalformedAudio)
        } else {
            Ok(())
        }
    }
}
impl Drop for PcmDecoder {
    fn drop(&mut self) {
        self.carry.zeroize();
    }
}
