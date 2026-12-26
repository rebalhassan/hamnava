//! Error type for the vision capture/encode pipeline.

use hamnava_platform::PlatformError;

/// Everything that can go wrong turning a raw frame into an attachable image.
#[derive(Debug, thiserror::Error)]
pub enum VisionError {
    /// The platform backend could not produce a frame.
    #[error("screen capture failed: {0}")]
    Capture(#[from] PlatformError),

    /// The captured frame was empty (zero width or height).
    #[error("captured frame had zero-sized dimensions ({width}x{height})")]
    EmptyFrame {
        /// Width reported by the capturer.
        width: u32,
        /// Height reported by the capturer.
        height: u32,
    },

    /// Resize or JPEG encode failed.
    #[error("image encode failed: {0}")]
    Encode(#[from] image::ImageError),
}
