/// Curated speech failures that never contain credentials, prose or provider response bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TtsError {
    /// The configured voice identifier is invalid.
    #[error("Choose a valid voice in Settings.")]
    InvalidVoice,
    /// Normalized prose exceeded the single-request scalar cap.
    #[error("This reply is too long to speak. You can still read it.")]
    TooLong,
    /// The independent cloud-speech disclosure is not acknowledged.
    #[error("Confirm the ElevenLabs disclosure in Settings.")]
    DisclosureRequired,
    /// No nonempty speech-provider key is stored.
    #[error("Add an ElevenLabs API key in Settings.")]
    MissingKey,
    /// The platform secret service could not perform the operation.
    #[error("The platform keystore is unavailable. Text chat is still available.")]
    KeystoreUnavailable,
    /// The provider rejected authentication.
    #[error("ElevenLabs rejected speech authorization. Check your API key or account policy.")]
    Auth,
    /// The account lacks permission for this operation.
    #[error("Check your ElevenLabs account permissions in Settings.")]
    Permission,
    /// The provider blocked generation under an account or abuse policy.
    #[error("ElevenLabs blocked speech under its account or abuse policy. Check your ElevenLabs account policy.")]
    AccountRestricted,
    /// The provider requires a subscription for this request.
    #[error("ElevenLabs requires a paid plan for this speech request. Check your account and selected voice.")]
    PlanRequired,
    /// The selected voice or fixed model is unavailable.
    #[error("The speech voice or model is unavailable. Check voice setup in Settings.")]
    Unavailable,
    /// The account exhausted its credit or rate allowance.
    #[error("Check your ElevenLabs credits or rate limit. No automatic retry was made.")]
    RateLimited,
    /// The provider rejected the request's validation.
    #[error("ElevenLabs rejected the speech request. Check voice setup in Settings.")]
    Rejected,
    /// The guarded transport failed.
    #[error("Speech could not connect. You can still read the reply.")]
    Network,
    /// Speech preparation or playback exceeded its deadline.
    #[error("Speech timed out. You can still read the reply.")]
    Timeout,
    /// The audio response was empty or malformed.
    #[error("Speech returned invalid audio. You can still read the reply.")]
    MalformedAudio,
    /// A bounded audio or catalogue limit was exceeded.
    #[error("Speech reached a safety limit. You can still read the reply.")]
    Limit,
    /// The default output device failed or is unsupported.
    #[error("Speech output is unavailable. Check your default audio device.")]
    Device,
    /// Another operation or recording session prevents admission.
    #[error("Speech is busy. Stop the current operation and try again.")]
    Busy,
    /// The owner intentionally invalidated the operation.
    #[error("Speech stopped.")]
    Cancelled,
    /// An owned worker ended unexpectedly.
    #[error("The speech worker stopped. You can still read the reply.")]
    Worker,
    /// The starter-credits balance cannot cover this reply.
    #[error("Out of starter credits.")]
    CreditsExhausted,
    /// The Hamnava account session is missing or was revoked.
    #[error("Sign in again in Settings to use starter credits.")]
    CreditsSignedOut,
}

impl TtsError {
    /// Returns a stable non-sensitive code for presentation and diagnostics.
    ///
    /// # Examples
    /// ```
    /// use hamnava_audio::TtsError;
    /// assert_eq!(TtsError::Auth.code(), "auth");
    /// ```
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidVoice => "invalid_voice",
            Self::TooLong => "too_long",
            Self::DisclosureRequired => "disclosure_required",
            Self::MissingKey => "missing_key",
            Self::KeystoreUnavailable => "keystore_unavailable",
            Self::Auth => "auth",
            Self::Permission => "permission",
            Self::AccountRestricted => "account_restricted",
            Self::PlanRequired => "plan_required",
            Self::Unavailable => "unavailable",
            Self::RateLimited => "rate_limited",
            Self::Rejected => "rejected",
            Self::Network => "network",
            Self::Timeout => "timeout",
            Self::MalformedAudio => "malformed_audio",
            Self::Limit => "limit",
            Self::Device => "device",
            Self::Busy => "busy",
            Self::Cancelled => "cancelled",
            Self::Worker => "worker",
            Self::CreditsExhausted => "credits_exhausted",
            Self::CreditsSignedOut => "credits_signed_out",
        }
    }
}
