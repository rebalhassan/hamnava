use hamnava_platform::CaptureFrame;
use hamnava_vision::encode_frame;

/// Builds a synthetic RGBA frame of the given size, filled with a simple
/// gradient so JPEG compression has real work to do (an all-zero buffer
/// compresses trivially and would not exercise the encoder honestly).
fn synthetic_frame(width: u32, height: u32) -> CaptureFrame {
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            rgba.push((x % 256) as u8);
            rgba.push((y % 256) as u8);
            rgba.push(((x + y) % 256) as u8);
            rgba.push(255);
        }
    }
    CaptureFrame {
        rgba,
        width,
        height,
        monitor: 0,
    }
}

#[test]
fn downscales_to_long_edge_1568() {
    let frame = synthetic_frame(3840, 2160); // 4K, long edge 3840
    let image = encode_frame(frame).expect("encode should succeed");

    let long_edge = image.width.max(image.height);
    assert!(
        long_edge <= 1568,
        "long edge {long_edge} exceeds the 1568px cap"
    );
    // aspect ratio preserved within a pixel of rounding
    assert_eq!(image.width, 1568);
    assert_eq!(image.height, 882); // 2160 * (1568/3840), rounded
}

#[test]
fn leaves_small_frames_unscaled() {
    let frame = synthetic_frame(800, 600); // already under the cap
    let image = encode_frame(frame).expect("encode should succeed");
    assert_eq!((image.width, image.height), (800, 600));
}

#[test]
fn output_is_valid_jpeg() {
    let frame = synthetic_frame(1024, 768);
    let image = encode_frame(frame).expect("encode should succeed");
    let decoded =
        image::load_from_memory_with_format(image.bytes.expose(), image::ImageFormat::Jpeg)
            .expect("output must decode as JPEG");
    assert_eq!(decoded.width(), image.width);
    assert_eq!(decoded.height(), image.height);
}

#[test]
fn zero_sized_frame_is_rejected() {
    let frame = synthetic_frame(0, 0);
    let err = encode_frame(frame).expect_err("zero-sized frame must be rejected");
    assert!(matches!(
        err,
        hamnava_vision::VisionError::EmptyFrame { .. }
    ));
}

use hamnava_platform::{CaptureRequest, CaptureSession, PlatformError, ScreenCapturer};
use hamnava_vision::capture_and_encode;

struct StubCapturer {
    frame: hamnava_platform::CaptureFrame,
}

#[async_trait::async_trait]
impl ScreenCapturer for StubCapturer {
    async fn capture_once(
        &self,
        _req: CaptureRequest,
        _session: &mut CaptureSession,
    ) -> Result<hamnava_platform::CaptureFrame, PlatformError> {
        Ok(self.frame.clone())
    }
}

#[tokio::test]
async fn capture_and_encode_downscales_the_captured_frame() {
    let capturer = StubCapturer {
        frame: synthetic_frame(3200, 1800),
    };
    let mut session = CaptureSession::default();
    let req = CaptureRequest {
        monitor: None,
        exclude_titles: Vec::new(),
    };

    let image = capture_and_encode(&capturer, &mut session, req)
        .await
        .expect("capture_and_encode should succeed");

    assert!(image.width.max(image.height) <= 1568);
    assert!(!image.bytes.is_empty());
}
