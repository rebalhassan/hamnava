//! Downscale + JPEG encode. Every buffer here lives only in memory; the
//! `image` crate's encoder is invoked against an in-memory `Vec<u8>`
//! writer, never a file path.

use std::io::Cursor;

use hamnava_platform::{CaptureFrame, CaptureRequest, CaptureSession, ScreenCapturer};
use image::buffer::ConvertBuffer;
use image::{imageops::FilterType, ImageBuffer, RgbImage, Rgba};
use zeroize::Zeroize;

use crate::error::VisionError;
use crate::secret_bytes::SecretBytes;

/// Longest edge, in pixels, an encoded image is allowed to have.
const MAX_LONG_EDGE: u32 = 1568;
/// JPEG quality passed to the encoder (0-100 scale).
const JPEG_QUALITY: u8 = 80;

/// A screen capture ready to attach to a `ChatRequest` as an `ImagePayload`.
///
/// `Debug` is safe to derive: the only non-trivial field, `bytes`, is a
/// `SecretBytes` whose own `Debug` impl is already redacted.
#[derive(Debug)]
pub struct CapturedImage {
    /// JPEG-encoded bytes, zeroized on drop.
    pub bytes: SecretBytes,
    /// Width of the encoded (post-downscale) image.
    pub width: u32,
    /// Height of the encoded (post-downscale) image.
    pub height: u32,
    /// Platform monitor identifier retained for subsequent normalized input.
    pub monitor: hamnava_platform::MonitorIdRef,
}

/// Downscales `frame` to a long edge of at most 1568 px and JPEG-encodes
/// it at quality 80, entirely in memory.
///
/// Every raw pixel buffer, including `frame` itself, is zeroized before
/// it is freed (SEC-14).
///
/// # Errors
/// Returns [`VisionError::EmptyFrame`] if either dimension is zero, or
/// [`VisionError::Encode`] if resize/encode fails.
pub fn encode_frame(frame: CaptureFrame) -> Result<CapturedImage, VisionError> {
    let long_edge = frame.width.max(frame.height);
    let (width, height) = if long_edge > MAX_LONG_EDGE {
        let scale = f64::from(MAX_LONG_EDGE) / f64::from(long_edge);
        // `scale` is always < 1 here (`long_edge > MAX_LONG_EDGE`) and
        // `frame.width`/`height` are screen pixel dimensions, so the
        // scaled result stays well within u32 range, never negative.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let scaled = |edge: u32| ((f64::from(edge) * scale).round() as u32).max(1);
        (scaled(frame.width), scaled(frame.height))
    } else {
        (frame.width, frame.height)
    };
    encode_frame_at(frame, width, height)
}

/// Resizes `frame` to exactly `target_w` x `target_h` and JPEG-encodes it.
///
/// Quality is 80. This lives here, not in the caller, so the pixel work is
/// compiled with this crate's optimizations even in dev builds.
///
/// Every raw pixel buffer, including `frame` itself, is zeroized before
/// it is freed (SEC-14).
///
/// # Errors
/// Returns [`VisionError::EmptyFrame`] if either dimension is zero or the
/// buffer does not match its size, or [`VisionError::Encode`] if encoding
/// fails.
///
/// # Examples
///
/// ```
/// use hamnava_platform::CaptureFrame;
///
/// let frame = CaptureFrame { rgba: vec![0; 40 * 20 * 4], width: 40, height: 20, monitor: 0 };
/// let image = hamnava_vision::encode_frame_at(frame, 20, 10).unwrap();
/// assert_eq!((image.width, image.height), (20, 10));
/// ```
pub fn encode_frame_at(
    frame: CaptureFrame,
    target_w: u32,
    target_h: u32,
) -> Result<CapturedImage, VisionError> {
    let mut frame = frame;
    let expected = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|px| px.checked_mul(4));
    if frame.width == 0
        || frame.height == 0
        || target_w == 0
        || target_h == 0
        || expected != Some(frame.rgba.len())
    {
        frame.rgba.zeroize();
        return Err(VisionError::EmptyFrame {
            width: frame.width,
            height: frame.height,
        });
    }
    let (frame_width, frame_height) = (frame.width, frame.height);

    // Length checked above, so `from_raw` cannot fail here.
    let buffer: ImageBuffer<Rgba<u8>, Vec<u8>> =
        ImageBuffer::from_raw(frame_width, frame_height, frame.rgba).ok_or(
            VisionError::EmptyFrame {
                width: frame_width,
                height: frame_height,
            },
        )?;

    let scaled = if (target_w, target_h) == (frame_width, frame_height) {
        buffer
    } else {
        // Bilinear: several times cheaper than Lanczos3 and plenty sharp
        // for text at the 1.5-2x downscales screenshots need.
        let resized = image::imageops::resize(&buffer, target_w, target_h, FilterType::Triangle);
        buffer.into_raw().zeroize();
        resized
    };

    let (width, height) = scaled.dimensions();
    // JPEG has no alpha channel; convert before handing to the encoder so
    // the encoder doesn't have to guess.
    let rgb: RgbImage = scaled.convert();
    scaled.into_raw().zeroize();

    let mut jpeg_bytes = Vec::new();
    let written = {
        let mut cursor = Cursor::new(&mut jpeg_bytes);
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut cursor, JPEG_QUALITY);
        rgb.write_with_encoder(encoder)
    };
    rgb.into_raw().zeroize();
    if let Err(err) = written {
        jpeg_bytes.zeroize();
        return Err(err.into());
    }

    Ok(CapturedImage {
        bytes: SecretBytes::new(jpeg_bytes),
        width,
        height,
        monitor: frame.monitor,
    })
}

/// Smallest crop edge, in source pixels; anything smaller is a stray click.
const MIN_CROP_EDGE: u32 = 8;

/// A rectangle as fractions (0–1) of a frame.
///
/// Width and height may be negative when the user dragged right-to-left or
/// bottom-to-top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropRect {
    /// Left edge (fraction of width).
    pub x: f64,
    /// Top edge (fraction of height).
    pub y: f64,
    /// Width (fraction of width); negative for a right-to-left drag.
    pub width: f64,
    /// Height (fraction of height); negative for a bottom-to-top drag.
    pub height: f64,
}

/// Maps a 0–1 fraction (clamped) onto `0..=extent` pixels.
// Clamped to 0..=1 first, so the product is within 0..=extent: no sign
// loss and no truncation beyond the intended rounding.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn to_px(fraction: f64, extent: u32) -> u32 {
    (fraction.clamp(0.0, 1.0) * f64::from(extent)).round() as u32
}

/// Crops `frame` to `rect`, clamped to the frame. The source pixels are
/// zeroized once copied.
///
/// # Errors
///
/// Returns [`VisionError::EmptyFrame`] if any value is non-finite or the
/// clamped region is under 8 px on either edge.
///
/// # Examples
///
/// ```
/// use hamnava_platform::CaptureFrame;
/// use hamnava_vision::{crop_frame, CropRect};
///
/// let frame = CaptureFrame { rgba: vec![0; 100 * 100 * 4], width: 100, height: 100, monitor: 0 };
/// let rect = CropRect { x: 0.0, y: 0.0, width: 0.5, height: 0.5 };
/// assert_eq!(crop_frame(frame, rect).unwrap().width, 50);
/// ```
pub fn crop_frame(frame: CaptureFrame, rect: CropRect) -> Result<CaptureFrame, VisionError> {
    let mut frame = frame;
    let result = crop_pixels(&frame, rect);
    frame.rgba.zeroize();
    result
}

fn crop_pixels(frame: &CaptureFrame, rect: CropRect) -> Result<CaptureFrame, VisionError> {
    let empty = || VisionError::EmptyFrame {
        width: 0,
        height: 0,
    };
    if ![rect.x, rect.y, rect.width, rect.height]
        .iter()
        .all(|v| v.is_finite())
    {
        return Err(empty());
    }
    let (x0, x1) = (
        rect.x.min(rect.x + rect.width),
        rect.x.max(rect.x + rect.width),
    );
    let (y0, y1) = (
        rect.y.min(rect.y + rect.height),
        rect.y.max(rect.y + rect.height),
    );
    let (px0, px1) = (to_px(x0, frame.width), to_px(x1, frame.width));
    let (py0, py1) = (to_px(y0, frame.height), to_px(y1, frame.height));
    let (out_w, out_h) = (px1.saturating_sub(px0), py1.saturating_sub(py0));
    if out_w < MIN_CROP_EDGE || out_h < MIN_CROP_EDGE {
        return Err(empty());
    }
    let stride = (frame.width as usize).saturating_mul(4);
    let row_bytes = (out_w as usize).saturating_mul(4);
    let mut rgba = Vec::with_capacity(row_bytes.saturating_mul(out_h as usize));
    for row in py0..py1 {
        let start = (row as usize)
            .saturating_mul(stride)
            .saturating_add((px0 as usize).saturating_mul(4));
        let end = start.saturating_add(row_bytes);
        rgba.extend_from_slice(frame.rgba.get(start..end).ok_or_else(empty)?);
    }
    Ok(CaptureFrame {
        rgba,
        width: out_w,
        height: out_h,
        monitor: frame.monitor,
    })
}

/// Captures one frame via `capturer`, reusing/updating `session`'s portal
/// `restore_token`, then downscales and JPEG-encodes it. This is the
/// single entry point callers (`hamnava-core`) use.
///
/// # Errors
/// Returns [`VisionError::Capture`] if the platform backend fails, or the
/// encode errors from [`encode_frame`].
pub async fn capture_and_encode(
    capturer: &dyn ScreenCapturer,
    session: &mut CaptureSession,
    req: CaptureRequest,
) -> Result<CapturedImage, VisionError> {
    let frame = capturer.capture_once(req, session).await?;
    encode_frame(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient_frame(width: u32, height: u32) -> CaptureFrame {
        let mut rgba = Vec::new();
        for _y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&[u8::try_from(x).unwrap(), 0, 0, 255]);
            }
        }
        CaptureFrame {
            rgba,
            width,
            height,
            monitor: 0,
        }
    }

    const fn rect(x: f64, y: f64, width: f64, height: f64) -> CropRect {
        CropRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn crop_takes_the_requested_region() {
        let out = crop_frame(gradient_frame(100, 50), rect(0.5, 0.0, 0.5, 1.0)).unwrap();
        assert_eq!((out.width, out.height), (50, 50));
        assert_eq!(out.rgba[0], 50); // first pixel is source column 50
    }

    #[test]
    fn crop_clamps_a_rect_that_overhangs_the_frame() {
        let out = crop_frame(gradient_frame(100, 100), rect(0.8, 0.8, 0.9, 0.9)).unwrap();
        assert_eq!((out.width, out.height), (20, 20));
    }

    #[test]
    fn crop_normalises_negative_size_from_a_right_to_left_drag() {
        let out = crop_frame(gradient_frame(100, 100), rect(0.6, 0.6, -0.2, -0.2)).unwrap();
        assert_eq!((out.width, out.height), (20, 20));
    }

    #[test]
    fn crop_rejects_tiny_and_non_finite_rects() {
        let f = || gradient_frame(100, 100);
        assert!(crop_frame(f(), rect(0.1, 0.1, 0.01, 0.5)).is_err()); // <8 px wide
        assert!(crop_frame(f(), rect(f64::NAN, 0.0, 0.5, 0.5)).is_err());
        assert!(crop_frame(f(), rect(0.0, 0.0, f64::INFINITY, 0.5)).is_err());
        assert!(crop_frame(f(), rect(-5.0, -5.0, -1.0, -1.0)).is_err()); // fully off-frame
    }

    #[test]
    fn encode_rejects_a_buffer_that_does_not_match_its_size() {
        let mut frame = gradient_frame(10, 10);
        frame.rgba.truncate(12);
        assert!(encode_frame(frame).is_err());
    }

    #[test]
    fn encode_downscales_a_large_frame() {
        let frame = CaptureFrame {
            rgba: vec![128; 2000 * 10 * 4],
            width: 2000,
            height: 10,
            monitor: 0,
        };
        let image = encode_frame(frame).unwrap();
        assert_eq!(image.width, MAX_LONG_EDGE);
        assert_ne!(image.bytes.expose(), []);
    }

    #[test]
    fn crop_survives_a_frame_whose_buffer_is_too_short() {
        let mut frame = gradient_frame(100, 100);
        frame.rgba.truncate(10);
        assert!(crop_frame(frame, rect(0.0, 0.0, 1.0, 1.0)).is_err());
    }
}
