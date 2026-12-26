use thiserror::Error;

/// Local audio/setup failures; no captured content is included.
#[derive(Debug, Error)]
pub enum AudioError {
    /// No usable microphone, or permission was denied.
    #[error("Couldn't open your microphone. Check Voice settings and microphone permissions.")]
    Microphone,
    /// Output cleanup could not safely finish before microphone admission.
    #[error("Voice output is stopping. Try recording again.")]
    OutputStopping,
    /// The input format is unsupported.
    #[error("Your microphone's audio format isn't supported.")]
    Format,
    /// Device stopped delivering usable audio.
    #[error("Your microphone disconnected. Check Voice settings.")]
    Disconnected,
    /// The streaming consumer could not keep up with the microphone.
    #[error("Dictation couldn't keep up with your microphone. Please try again.")]
    CaptureOverrun,
    /// An earlier dictation still holds the microphone or inference worker.
    #[error("Finish or cancel the current dictation first.")]
    DictationBusy,
    /// Worker failed to complete.
    #[error("Voice input couldn't finish. Please try again.")]
    Worker,
    /// User cancellation.
    #[error("Voice input cancelled.")]
    Cancelled,
    /// Model setup required.
    #[error("Install a local voice model in Voice settings first.")]
    ModelMissing,
    /// Artifact integrity failed.
    #[error("The voice model failed its integrity check. Download it again in Voice settings.")]
    Integrity,
    /// The loaded ONNX Runtime cannot provide the required C API.
    #[error("The loaded ONNX Runtime is incompatible (API 18 required). Rebuild with a compatible runtime and refresh its DLL.")]
    RuntimeIncompatible,
    /// Model backend couldn't process audio.
    #[error("Local transcription failed. Check Voice settings.")]
    Transcription,
    /// Model network request failed (never includes signed URLs in the UI).
    #[error(
        "Couldn't download the voice model. Check your connection and retry in Voice settings."
    )]
    Network(#[from] hamnava_net::NetError),
    /// Filesystem failure.
    #[error("Couldn't access local voice models.")]
    Io(#[from] std::io::Error),
}
