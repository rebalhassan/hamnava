//! A zeroizing byte buffer for captured/encoded screen images. Same
//! discipline as `hamnava_secrets::Secret`: no `Display`, no `Serialize`,
//! a `Debug` that reveals nothing, and one conspicuously-named accessor.

use std::fmt;

use zeroize::Zeroize;

/// Holds image bytes (raw RGBA or encoded JPEG) that must never survive
/// longer than needed and must never be logged.
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    /// Wraps `bytes`, taking ownership.
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// Returns the underlying bytes. Named to be conspicuous at call sites
    /// and in review -- every call site is a place the bytes could leak.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    /// Number of bytes held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True if no bytes are held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretBytes(***)")
    }
}

impl Drop for SecretBytes {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::SecretBytes;

    #[test]
    fn debug_output_never_contains_the_bytes() {
        let secret = SecretBytes::new(vec![0xDE, 0xAD, 0xBE, 0xEF]);
        let rendered = format!("{secret:?}");
        assert!(
            !rendered.contains("222"),
            "Debug leaked byte values: {rendered}"
        );
        assert_eq!(rendered, "SecretBytes(***)");
    }

    #[test]
    fn expose_returns_the_original_bytes() {
        let bytes = vec![1, 2, 3, 4, 5];
        let secret = SecretBytes::new(bytes.clone());
        assert_eq!(secret.expose(), bytes.as_slice());
    }

    #[test]
    fn len_and_is_empty_match_the_buffer() {
        assert_eq!(SecretBytes::new(vec![1, 2, 3]).len(), 3);
        assert!(SecretBytes::new(Vec::new()).is_empty());
    }
}
