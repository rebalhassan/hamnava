//! In-memory screen capture, downscale, and JPEG encode. Nothing in this
//! crate ever writes to disk (SEC-14) — see `tests/no_disk_writes.rs`.

#![forbid(unsafe_code)]
#![warn(clippy::pedantic, clippy::nursery, missing_docs, rust_2018_idioms)]

mod error;
mod pipeline;
mod secret_bytes;

pub use error::VisionError;
pub use pipeline::{
    capture_and_encode, crop_frame, encode_frame, encode_frame_at, CapturedImage, CropRect,
};
pub use secret_bytes::SecretBytes;
