//! A secret value in memory. No `Display`, no `Serialize`, no `Clone` —
//! it cannot reach a log line, a `tracing` field, cross the Tauri IPC
//! boundary, or be silently duplicated by accident. `Debug` reveals
//! nothing. When dropped, it zeroizes its backing buffer.

use std::fmt;

use zeroize::Zeroize;

/// A secret value in memory. See the module docs for the discipline
/// this type enforces.
pub struct Secret(String);

impl Secret {
    /// Wraps a plaintext value, taking ownership so the caller's own
    /// copy can be dropped (and zeroized) once this exists.
    ///
    /// # Examples
    ///
    /// ```
    /// use hamnava_secrets::Secret;
    ///
    /// let secret = Secret::new("sk-ant-example".to_string());
    /// assert_eq!(secret.expose(), "sk-ant-example");
    /// ```
    // Not `const fn`: the public signature deliberately leaves `const` out.
    #[must_use]
    #[allow(clippy::missing_const_for_fn)]
    pub fn new(value: String) -> Self {
        Self(value)
    }

    /// The only accessor. Named to be conspicuous at every call site and
    /// in code review — grepping for `expose(` finds every place a
    /// secret touches plaintext.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(***)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expose_returns_the_wrapped_value() {
        let secret = Secret::new("sk-ant-hunter2".to_string());
        assert_eq!(secret.expose(), "sk-ant-hunter2");
    }

    #[test]
    fn debug_never_reveals_the_value() {
        let secret = Secret::new("sk-ant-hunter2".to_string());
        let rendered = format!("{secret:?}");
        assert!(!rendered.contains("hunter2"));
        assert_eq!(rendered, "Secret(***)");
    }
}
