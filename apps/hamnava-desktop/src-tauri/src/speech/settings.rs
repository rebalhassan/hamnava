//! Serialized setup writes and bounded explicit catalogue acquisition.
use super::{Dependencies, SpeechController};
use hamnava_audio::{
    output::PlaybackCancel,
    tts::{VoiceChoice, VoiceId},
    TtsConfig, TtsError,
};
use hamnava_secrets::{Secret, SecretKey};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

/// Longest voice name kept in the config.
const MAX_VOICE_NAME_CHARS: usize = 100;

/// Serializes a non-TTS writer while preserving the latest native speech authority.
/// The blocking worker owns the gate even if its async caller is cancelled.
pub async fn update_config(
    path: PathBuf,
    gate: Arc<tokio::sync::Mutex<()>>,
    controller: Arc<SpeechController>,
    change: impl FnOnce(hamnava_core::Config) -> Result<hamnava_core::Config, TtsError> + Send + 'static,
) -> Result<hamnava_core::Config, TtsError> {
    let owned_gate = gate.lock_owned().await;
    let authority = controller.clone();
    controller
        .deps
        .blocking
        .run(move || {
            let _gate = owned_gate;
            let current = hamnava_core::load_config(&path).map_err(|_| TtsError::Worker)?;
            let mut config = change(current)?;
            config.tts = authority.config();
            hamnava_core::save_config(&path, &config).map_err(|_| TtsError::Worker)?;
            Ok(config)
        })
        .await?
}

/// Only nonsecret preferences are accepted from Settings.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TtsPreferences {
    /// Automatic output preference, independent of cloud consent.
    pub enabled: bool,
    /// Explicit selected voice; changing it requires the current catalogue.
    pub voice_id: Option<String>,
}
/// Bounded plain-text catalogue DTO; opaque cursors/account metadata stay native.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogStatus {
    /// At most 1000 unique validated voice choices.
    pub voices: Vec<VoiceChoice>,
    /// An explicit Load more action can obtain another page.
    pub has_more: bool,
    /// This sequence reached its page or unique-choice budget.
    pub limit_reached: bool,
}
struct Catalog {
    generation: u64,
    cancel: PlaybackCancel,
    voices: Vec<VoiceChoice>,
    cursor: Option<String>,
    tokens: HashSet<String>,
    pages: usize,
    has_more: bool,
    limit_reached: bool,
    busy: bool,
}
impl Default for Catalog {
    fn default() -> Self {
        Self {
            generation: 0,
            cancel: PlaybackCancel::new(),
            voices: Vec::new(),
            cursor: None,
            tokens: HashSet::new(),
            pages: 0,
            has_more: false,
            limit_reached: false,
            busy: false,
        }
    }
}
impl Catalog {
    fn status(&self) -> CatalogStatus {
        CatalogStatus {
            voices: self.voices.clone(),
            has_more: self.has_more,
            limit_reached: self.limit_reached,
        }
    }
}
// Async cancellation must not leave an apparently ready but permanently blocked setup.
struct ChangeGuard {
    controller: Arc<SpeechController>,
    epoch: u64,
    committed: bool,
}
impl Drop for ChangeGuard {
    fn drop(&mut self) {
        if !self.committed {
            let mut policy = self.controller.deps.policy();
            if policy.epoch == self.epoch {
                policy.blocked = true;
                policy.config.disclosure_acknowledged = false;
                policy.config.voice_id = None;
                policy.config.voice_name = None;
                policy.config.voice_name = None;
            }
        }
    }
}

enum KeyChange {
    Keep,
    Set(Secret),
    Delete,
}

struct CatalogWork<'settings> {
    settings: &'settings SpeechSettings,
    generation: u64,
}
impl Drop for CatalogWork<'_> {
    fn drop(&mut self) {
        let mut catalog = self.settings.catalog();
        if catalog.generation == self.generation {
            catalog.busy = false;
        }
    }
}

/// Native setup authority using the same serialization gate as every config writer.
pub struct SpeechSettings {
    path: PathBuf,
    config_write: Arc<tokio::sync::Mutex<()>>,
    controller: Arc<SpeechController>,
    catalog: Mutex<Catalog>,
    catalog_write: tokio::sync::Mutex<()>,
}
impl SpeechSettings {
    /// Creates setup state without fetching a catalogue or synthesizing.
    #[must_use]
    pub fn new(
        config_path: PathBuf,
        config_write: Arc<tokio::sync::Mutex<()>>,
        controller: Arc<SpeechController>,
    ) -> Self {
        Self {
            path: config_path,
            config_write,
            controller,
            catalog: Mutex::new(Catalog::default()),
            catalog_write: tokio::sync::Mutex::new(()),
        }
    }
    fn catalog(&self) -> MutexGuard<'_, Catalog> {
        self.catalog
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
    fn begin_change(&self, change: impl FnOnce(&mut TtsConfig)) -> u64 {
        self.cancel_catalog();
        let mut policy = self.controller.deps.policy();
        let epoch = SpeechController::change_setup(&mut policy);
        policy.blocked = true;
        let previous_voice = policy.config.voice_id.clone();
        let previous_name = policy.config.voice_name.clone();
        change(&mut policy.config);
        if previous_voice != policy.config.voice_id {
            policy.voice_missing = false;
            // A name left over from the old voice would label the new one wrongly.
            if policy.config.voice_name == previous_name {
                policy.config.voice_name = None;
            }
        }
        epoch
    }
    fn current(&self, epoch: u64) -> Result<(), TtsError> {
        let policy = self.controller.deps.policy();
        if policy.closed || policy.epoch != epoch {
            Err(TtsError::Cancelled)
        } else {
            Ok(())
        }
    }
    async fn persist(&self, epoch: u64, key_change: KeyChange) -> Result<(), TtsError> {
        let mut repair = ChangeGuard {
            controller: self.controller.clone(),
            epoch,
            committed: false,
        };
        let gate = self.config_write.clone().lock_owned().await;
        self.current(epoch)?;
        let path = self.path.clone();
        let controller = self.controller.clone();
        self.controller
            .deps
            .blocking
            .run(move || {
                let _gate = gate;
                if controller.deps.policy().epoch != epoch {
                    return Err(TtsError::Cancelled);
                }
                let mut config = hamnava_core::load_config(&path).map_err(|_| TtsError::Worker)?;
                config.tts = controller.config();
                hamnava_core::save_config(&path, &config).map_err(|_| TtsError::Worker)?;
                if controller.deps.policy().epoch != epoch {
                    return Err(TtsError::Cancelled);
                }
                match key_change {
                    KeyChange::Keep => Ok(()),
                    KeyChange::Set(key) => controller
                        .deps
                        .secrets
                        .set(SecretKey::ElevenLabsApiKey, &key),
                    KeyChange::Delete => {
                        controller.deps.secrets.delete(SecretKey::ElevenLabsApiKey)
                    }
                }
                .map_err(|_| TtsError::KeystoreUnavailable)?;
                Ok(())
            })
            .await??;
        self.current(epoch)?;
        repair.committed = true;
        Ok(())
    }
    fn finish_change(&self, epoch: u64, result: Result<(), TtsError>) -> Result<(), TtsError> {
        let mut policy = self.controller.deps.policy();
        if policy.epoch != epoch {
            return Err(TtsError::Cancelled);
        }
        if result.is_ok() {
            policy.blocked = policy.key_repair_required;
        } else {
            policy.config.disclosure_acknowledged = false;
            policy.config.voice_id = None;
            policy.config.voice_name = None;
        }
        result
    }
    /// Replaces a key only after persisting cleared voice and disclosure; failures stay closed.
    /// # Errors
    /// Returns curated persistence/keystore/cancellation failures without including the key.
    pub async fn set_key(&self, key: String) -> Result<(), TtsError> {
        self.change_key(Some(Secret::new(key))).await
    }
    /// Deletes the key after invalidating old account consent, voice selection and catalogue.
    /// # Errors
    /// Returns curated persistence/keystore/cancellation failures.
    pub async fn delete_key(&self) -> Result<(), TtsError> {
        self.change_key(None).await
    }
    async fn change_key(&self, key: Option<Secret>) -> Result<(), TtsError> {
        let epoch = self.begin_change(|config| {
            config.voice_id = None;
            config.disclosure_acknowledged = false;
        });
        {
            let mut catalog = self.catalog();
            catalog.voices.clear();
            catalog.cursor = None;
            catalog.tokens.clear();
            catalog.pages = 0;
            catalog.has_more = false;
            catalog.limit_reached = false;
        }
        {
            let mut policy = self.controller.deps.policy();
            if policy.epoch == epoch {
                policy.key_repair_required = true;
            }
        }
        let result = self
            .persist(epoch, key.map_or_else(|| KeyChange::Delete, KeyChange::Set))
            .await;
        if result.is_ok() {
            let mut policy = self.controller.deps.policy();
            if policy.epoch == epoch {
                policy.key_repair_required = false;
            }
        }
        self.finish_change(epoch, result)
    }
    /// Persists independent cloud consent; revocation cancels immediately, not after a queued save.
    /// # Errors
    /// Returns curated persistence/cancellation failures.
    pub async fn acknowledge(&self, acknowledged: bool) -> Result<(), TtsError> {
        let epoch = self.begin_change(|config| config.disclosure_acknowledged = acknowledged);
        let result = self.persist(epoch, KeyChange::Keep).await;
        self.finish_change(epoch, result)
    }
    /// Persists output preferences without sending speech or choosing a voice implicitly.
    /// # Errors
    /// Returns `InvalidVoice` for a changed selection not in the current catalogue, or write failure.
    pub async fn set_preferences(&self, preferences: TtsPreferences) -> Result<(), TtsError> {
        if let Some(voice) = &preferences.voice_id {
            VoiceId::parse(voice.clone())?;
        }
        // A newly chosen voice must be in the catalogue; its name comes from there.
        let mut chosen_name = None;
        if preferences.voice_id != self.controller.config().voice_id {
            if let Some(voice) = &preferences.voice_id {
                let catalog = self.catalog();
                let choice = catalog
                    .voices
                    .iter()
                    .find(|choice| choice.voice_id.as_str() == voice)
                    .ok_or(TtsError::InvalidVoice)?;
                chosen_name = Some(
                    choice
                        .name
                        .chars()
                        .take(MAX_VOICE_NAME_CHARS)
                        .collect::<String>(),
                );
                drop(catalog);
            }
        }
        let epoch = self.begin_change(|config| {
            config.enabled = preferences.enabled;
            config.voice_id = preferences.voice_id;
            // An unchanged id keeps its name; begin_change drops a stale one.
            if chosen_name.is_some() {
                config.voice_name = chosen_name;
            }
        });
        let result = self.persist(epoch, KeyChange::Keep).await;
        self.finish_change(epoch, result)
    }
    /// Invalidates and wakes any current catalogue request without touching panel reply eligibility.
    pub fn cancel_catalog(&self) {
        let mut catalog = self.catalog();
        catalog.cancel.cancel();
        catalog.generation = catalog.generation.saturating_add(1);
        catalog.busy = false;
    }
    /// Explicitly replaces the catalogue sequence; never follows preview URLs or selects a voice.
    /// # Errors
    /// Returns curated consent/key/transport/pagination failures.
    pub async fn refresh_voices(&self) -> Result<CatalogStatus, TtsError> {
        self.cancel_catalog();
        let generation = {
            let mut catalog = self.catalog();
            catalog.voices.clear();
            catalog.cursor = None;
            catalog.tokens.clear();
            catalog.pages = 0;
            catalog.has_more = false;
            catalog.limit_reached = false;
            catalog.busy = true;
            catalog.cancel = PlaybackCancel::new();
            catalog.generation
        };
        self.page(generation).await
    }
    /// Obtains one bounded page using only the cursor stored by the native sequence.
    /// # Errors
    /// Returns Busy for concurrent acquisition or Limit when the sequence cannot progress.
    pub async fn load_more_voices(&self) -> Result<CatalogStatus, TtsError> {
        let generation = {
            let mut catalog = self.catalog();
            if catalog.busy {
                return Err(TtsError::Busy);
            }
            if !catalog.has_more || catalog.limit_reached {
                return Ok(catalog.status());
            }
            catalog.busy = true;
            catalog.generation
        };
        self.page(generation).await
    }
    async fn page(&self, generation: u64) -> Result<CatalogStatus, TtsError> {
        let _work = CatalogWork {
            settings: self,
            generation,
        };
        let _gate = self.catalog_write.lock().await;
        let (cancel, cursor) = {
            let catalog = self.catalog();
            if catalog.generation != generation {
                return Err(TtsError::Cancelled);
            }
            (catalog.cancel.clone(), catalog.cursor.clone())
        };
        let epoch = {
            let policy = self.controller.deps.policy();
            Dependencies::authorized(&policy, policy.epoch)?;
            policy.epoch
        };
        let operation = async {
            let key = self.controller.deps.key().await?;
            self.controller
                .deps
                .authorized_future(
                    epoch,
                    &cancel,
                    None,
                    self.controller.deps.provider.voices(key, cursor),
                )
                .await
        };
        let result = tokio::select! { biased;
            () = cancel.cancelled() => Err(TtsError::Cancelled),
            result = tokio::time::timeout(Duration::from_secs(60), operation) => result.unwrap_or(Err(TtsError::Timeout)),
        };
        let mut catalog = self.catalog();
        if catalog.generation != generation {
            return Err(TtsError::Cancelled);
        }
        catalog.busy = false;
        let page = result?;
        if page.voices.len() > 200 {
            return Err(TtsError::Limit);
        }
        let previous = catalog.voices.len();
        for voice in page.voices {
            if !catalog
                .voices
                .iter()
                .any(|existing| existing.voice_id.as_str() == voice.voice_id.as_str())
            {
                if catalog.voices.len() == 1000 {
                    catalog.limit_reached = true;
                    break;
                }
                catalog.voices.push(voice);
            }
        }
        catalog.pages = catalog.pages.saturating_add(1);
        catalog.has_more = page.has_more;
        catalog.cursor = None;
        if page.has_more {
            let Some(token) = page
                .next_page_token
                .filter(|token| !token.is_empty() && token.len() <= 2048)
            else {
                catalog.has_more = false;
                return Err(TtsError::Limit);
            };
            if previous == catalog.voices.len() || !catalog.tokens.insert(token.clone()) {
                catalog.has_more = false;
                return Err(TtsError::Limit);
            }
            if catalog.pages >= 20 || catalog.voices.len() >= 1000 {
                catalog.limit_reached = true;
                catalog.has_more = false;
            } else {
                catalog.cursor = Some(token);
            }
        }
        if !catalog.has_more && !catalog.limit_reached {
            let mut policy = self.controller.deps.policy();
            policy.voice_missing = policy.config.voice_id.as_ref().is_some_and(|selected| {
                !catalog
                    .voices
                    .iter()
                    .any(|voice| voice.voice_id.as_str() == selected)
            });
        }
        Ok(catalog.status())
    }
    /// Cancels acquisition and waits for the settings-owned request gate to drain.
    /// # Errors
    /// No provider request survives the cancelled gate; infrastructure failures are curated.
    pub async fn shutdown(&self) -> Result<(), TtsError> {
        self.cancel_catalog();
        let _gate = self.catalog_write.lock().await;
        Ok(())
    }
}
