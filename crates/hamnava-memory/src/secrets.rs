//! DB encryption key lifecycle: generated once via `getrandom`-backed RNG,
//! stored in the OS keychain under `memory.db_key` (`DESIGN_Core.md`
//! §8.2), reused after.
use rand::RngCore;

use crate::error::MemoryError;

/// Loads the existing `memory.db_key` entry, or generates and stores a
/// fresh 256-bit key if none exists yet.
///
/// # Errors
/// Returns `MemoryError::KeyError` if the keychain read/write fails —
/// callers surface this as "memory feature unavailable" rather than
/// falling back to an unencrypted DB or a hardcoded key (per the design
/// doc's explicit refusal policy for an unavailable keychain).
pub fn load_or_create_db_key(
    store: &(impl hamnava_secrets::SecretStore + ?Sized),
) -> Result<String, MemoryError> {
    // The memory writer, the agent ledger and the inspector each load the
    // key on their own. Without this lock, overlapping first-run callers
    // each mint a key: the file ends up encrypted with one while the
    // keychain keeps another, and the database is unreadable from then on.
    static KEY_INIT: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = KEY_INIT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    if let Some(existing) = store
        .get(hamnava_secrets::SecretKey::MemoryDbKey)
        .map_err(|_| MemoryError::KeyError)?
    {
        return Ok(existing.expose().to_string());
    }

    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let hex_key = bytes.iter().fold(String::with_capacity(64), |mut acc, b| {
        use std::fmt::Write as _;
        let _ = write!(acc, "{b:02x}");
        acc
    });

    store
        .set(
            hamnava_secrets::SecretKey::MemoryDbKey,
            &hamnava_secrets::Secret::new(hex_key.clone()),
        )
        .map_err(|_| MemoryError::KeyError)?;

    Ok(hex_key)
}
