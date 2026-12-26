//! Screen-context capture orchestration: negotiates the portal session at
//! first use and persists `restore_token` via `hamnava-secrets` for
//! silent reuse thereafter (§6.4).

use std::{future::Future, sync::Arc};

use hamnava_platform::{CaptureFrame, CaptureRequest, CaptureSession, ScreenCapturer};
use hamnava_secrets::{Secret, SecretKey, SecretStore};
use hamnava_vision::{encode_frame_at, CapturedImage, VisionError};

const CONTEXT_LONG_EDGE: u32 = 1280;
/// Whether screenshots go out at the monitor's own resolution instead of
/// 1280 px; set `HAMNAVA_FULL_RESOLUTION` to turn it on.
#[must_use]
pub fn full_resolution() -> bool {
    std::env::var_os("HAMNAVA_FULL_RESOLUTION").is_some()
}

/// Captures the current screen for attachment to a prompt, reusing a
/// previously-negotiated portal session when one is stored.
///
/// A `SecretsError` reading or writing the token is treated as "no
/// stored token" / "could not persist" rather than a capture failure —
/// the token is a reuse optimization (skip the consent dialog), never a
/// precondition for capturing at all.
///
/// # Errors
/// Returns capture or encoding errors from the screen-context pipeline.
///
/// Images are capped at 1280 pixels on the longest edge without cropping.
/// Tool coordinates stay normalized (0–1), so clicks and drawings still map
/// through the real monitor bounds, not these encoded dimensions.
pub async fn capture_screen_context(
    capturer: &dyn ScreenCapturer,
    secrets: Arc<dyn SecretStore>,
) -> Result<CapturedImage, VisionError> {
    encode_context_frame(capture_frame(capturer, secrets).await?)
}

/// Captures one raw frame with the saved portal token, saving the new one,
/// so every capture path (prompt, snip, agent) shares one consent.
///
/// # Errors
/// Returns the platform's capture error.
///
/// # Examples
///
/// ```no_run
/// # async fn demo(capturer: &dyn hamnava_platform::ScreenCapturer) {
/// let secrets = std::sync::Arc::new(hamnava_secrets::NullSecretStore::new());
/// let frame = hamnava_core::capture_frame(capturer, secrets).await;
/// # }
/// ```
pub async fn capture_frame(
    capturer: &dyn ScreenCapturer,
    secrets: Arc<dyn SecretStore>,
) -> Result<CaptureFrame, hamnava_platform::PlatformError> {
    // Linux's synchronous keyring drives zbus's own Tokio runtime. Calling
    // it on an async worker panics while holding the backend's shared mutex,
    // poisoning subsequent API-key and encrypted-memory-key reads too.
    let reader = Arc::clone(&secrets);
    let existing_token = if let Ok(Ok(secret)) =
        tokio::task::spawn_blocking(move || reader.get(SecretKey::PortalRestoreToken)).await
    {
        secret.map(|secret| secret.expose().to_owned())
    } else {
        tracing::warn!("could not read portal restore token; capture will re-negotiate");
        None
    };

    capture_screen_context_with(capturer, existing_token, |token| async move {
        let saved = tokio::task::spawn_blocking(move || {
            secrets.set(SecretKey::PortalRestoreToken, &Secret::new(token))
        })
        .await;
        if !matches!(saved, Ok(Ok(()))) {
            tracing::warn!(
                "could not persist portal restore token; next capture will re-negotiate"
            );
        }
    })
    .await
}

/// Asks for screen-share consent up front when none is saved, so the portal
/// dialog shows at launch instead of interrupting the first prompt.
///
/// # Examples
///
/// ```no_run
/// # async fn demo(capturer: &dyn hamnava_platform::ScreenCapturer) {
/// let secrets = std::sync::Arc::new(hamnava_secrets::NullSecretStore::new());
/// hamnava_core::request_screen_consent(capturer, secrets).await;
/// # }
/// ```
pub async fn request_screen_consent(capturer: &dyn ScreenCapturer, secrets: Arc<dyn SecretStore>) {
    let reader = Arc::clone(&secrets);
    let saved =
        tokio::task::spawn_blocking(move || reader.get(SecretKey::PortalRestoreToken)).await;
    if matches!(saved, Ok(Ok(Some(_)))) {
        return;
    }
    if let Err(error) = capture_screen_context(capturer, secrets).await {
        tracing::info!(%error, "screen-share consent not granted at launch");
    }
}

/// Testable core of [`capture_screen_context`]: takes the existing token
/// and a persist callback instead of a concrete `SecretStore`, so unit
/// tests don't need a real keychain.
async fn capture_screen_context_with<F: Future<Output = ()>>(
    capturer: &dyn ScreenCapturer,
    existing_token: Option<String>,
    persist_token: impl FnOnce(String) -> F,
) -> Result<CaptureFrame, hamnava_platform::PlatformError> {
    let mut session = CaptureSession {
        restore_token: existing_token,
    };
    let req = CaptureRequest {
        monitor: None,
        exclude_titles: Vec::new(),
    };

    let frame = capturer.capture_once(req, &mut session).await;
    // Saved even when the frame fails: the portal already spent the old token.
    if let Some(token) = session.restore_token {
        persist_token(token).await;
    }
    frame
}

fn encode_context_frame(frame: CaptureFrame) -> Result<CapturedImage, VisionError> {
    let (width, height) = if full_resolution() {
        (frame.width, frame.height)
    } else {
        context_dimensions(frame.width, frame.height)
    };
    encode_frame_at(frame, width, height)
}

fn context_dimensions(width: u32, height: u32) -> (u32, u32) {
    let long_edge = width.max(height);
    if long_edge <= CONTEXT_LONG_EDGE {
        return (width, height);
    }
    let scaled = |edge: u32| {
        // u32 inputs multiplied in u64 cannot overflow. The quotient is
        // bounded by CONTEXT_LONG_EDGE; clamp a very thin edge to one pixel.
        let rounded = (u64::from(edge) * u64::from(CONTEXT_LONG_EDGE) + u64::from(long_edge / 2))
            / u64::from(long_edge);
        u32::try_from(rounded).unwrap_or(CONTEXT_LONG_EDGE).max(1)
    };
    (scaled(width), scaled(height))
}

#[cfg(test)]
mod tests {
    use hamnava_platform::{
        CaptureFrame, CaptureRequest, CaptureSession, PlatformError, ScreenCapturer,
    };

    proptest::proptest! {
        #[test]
        fn context_dimensions_preserve_the_full_monitor(
            width in 1..u32::MAX, height in 1..u32::MAX,
        ) {
            let (w, h) = super::context_dimensions(width, height);
            proptest::prop_assert!(w > 0 && h > 0 && w <= width && h <= height);
            proptest::prop_assert!(w.max(h) <= 1280);
            let aspect_error = (u64::from(w) * u64::from(height))
                .abs_diff(u64::from(h) * u64::from(width));
            proptest::prop_assert!(aspect_error <= u64::from(width.max(height)));
        }
    }

    #[test]
    fn malformed_context_frames_return_errors_without_resizing() {
        for (width, height) in [(0, 2000), (2000, 0), (u32::MAX, u32::MAX)] {
            assert!(super::encode_context_frame(CaptureFrame {
                rgba: vec![0; 4],
                width,
                height,
                monitor: 0,
            })
            .is_err());
        }
    }

    struct SizedCapturer(u32, u32);

    #[async_trait::async_trait]
    impl ScreenCapturer for SizedCapturer {
        async fn capture_once(
            &self,
            _req: CaptureRequest,
            _session: &mut CaptureSession,
        ) -> Result<CaptureFrame, PlatformError> {
            Ok(CaptureFrame {
                rgba: vec![127; self.0 as usize * self.1 as usize * 4],
                width: self.0,
                height: self.1,
                monitor: 7,
            })
        }
    }

    #[tokio::test]
    async fn context_capture_downscales_without_cropping_or_upscaling() {
        for (source, expected) in [
            ((2560, 1440), (1280, 720)),
            ((1440, 2560), (720, 1280)),
            ((640, 480), (640, 480)),
            ((3000, 1), (1280, 1)),
        ] {
            let image = super::encode_context_frame(
                super::capture_screen_context_with(
                    &SizedCapturer(source.0, source.1),
                    None,
                    |_| async {},
                )
                .await
                .unwrap(),
            )
            .unwrap();
            let expected = if super::full_resolution() {
                source
            } else {
                expected
            };
            assert_eq!((image.width, image.height), expected);
            assert_eq!(image.monitor, 7);
            let decoded = image::load_from_memory(image.bytes.expose()).unwrap();
            assert_eq!((decoded.width(), decoded.height()), expected);
        }
    }

    #[tokio::test]
    async fn reducing_context_does_not_reduce_other_capture_paths() {
        let image = hamnava_vision::capture_and_encode(
            &SizedCapturer(2560, 1440),
            &mut CaptureSession::default(),
            CaptureRequest {
                monitor: None,
                exclude_titles: Vec::new(),
            },
        )
        .await
        .unwrap();
        assert_eq!((image.width, image.height), (1568, 882));
    }

    struct FakeSecretStore {
        token: std::sync::Mutex<Option<String>>,
    }

    impl FakeSecretStore {
        fn get_restore_token(&self) -> Option<String> {
            self.token.lock().unwrap().clone()
        }
        fn set_restore_token(&self, token: String) {
            *self.token.lock().unwrap() = Some(token);
        }
    }

    // Linux's blocking Secret Service adapter drives its own runtime. This
    // exercises that same boundary without reading or changing a real wallet.
    struct RuntimeDrivingStore {
        runtime: tokio::runtime::Runtime,
        token: std::sync::Mutex<Option<String>>,
    }

    impl hamnava_secrets::SecretStore for RuntimeDrivingStore {
        fn get(
            &self,
            key: hamnava_secrets::SecretKey,
        ) -> Result<Option<hamnava_secrets::Secret>, hamnava_secrets::SecretsError> {
            assert_eq!(key, hamnava_secrets::SecretKey::PortalRestoreToken);
            let token = self.token.lock().unwrap();
            self.runtime.block_on(async {});
            Ok(token.clone().map(hamnava_secrets::Secret::new))
        }

        fn set(
            &self,
            key: hamnava_secrets::SecretKey,
            value: &hamnava_secrets::Secret,
        ) -> Result<(), hamnava_secrets::SecretsError> {
            assert_eq!(key, hamnava_secrets::SecretKey::PortalRestoreToken);
            let mut token = self.token.lock().unwrap();
            self.runtime.block_on(async {});
            *token = Some(value.expose().to_owned());
            drop(token);
            Ok(())
        }

        fn delete(
            &self,
            _key: hamnava_secrets::SecretKey,
        ) -> Result<(), hamnava_secrets::SecretsError> {
            panic!("capture must not delete any credential");
        }

        fn is_available(&self) -> bool {
            true
        }
    }

    #[test]
    fn capture_token_read_and_write_allow_a_runtime_driving_secret_service() {
        let store = std::sync::Arc::new(RuntimeDrivingStore {
            runtime: tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap(),
            token: std::sync::Mutex::new(None),
        });
        let caller = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let frame = caller
            .block_on(super::capture_screen_context(
                &TokenIssuingCapturer,
                store.clone(),
            ))
            .unwrap();
        assert_eq!(frame.monitor, 0);
        assert_eq!(store.token.lock().unwrap().as_deref(), Some("new-token"));
    }

    #[tokio::test]
    async fn unavailable_wallet_still_allows_capture_with_fresh_consent() {
        let secrets = std::sync::Arc::new(hamnava_secrets::NullSecretStore::unavailable());
        let frame = super::capture_screen_context(&TokenIssuingCapturer, secrets)
            .await
            .unwrap();
        assert_eq!(frame.monitor, 0);
    }

    struct TokenIssuingCapturer;

    #[async_trait::async_trait]
    impl ScreenCapturer for TokenIssuingCapturer {
        async fn capture_once(
            &self,
            _req: CaptureRequest,
            session: &mut CaptureSession,
        ) -> Result<CaptureFrame, PlatformError> {
            assert_eq!(
                session.restore_token.as_deref(),
                None,
                "first call should have no token"
            );
            session.restore_token = Some("new-token".to_string());
            Ok(CaptureFrame {
                rgba: vec![0; 4],
                width: 1,
                height: 1,
                monitor: 0,
            })
        }
    }

    #[tokio::test]
    async fn first_capture_negotiates_and_persists_a_token() {
        let store = FakeSecretStore {
            token: std::sync::Mutex::new(None),
        };
        let capturer = TokenIssuingCapturer;

        super::capture_screen_context_with(&capturer, store.get_restore_token(), |t| async {
            store.set_restore_token(t);
        })
        .await
        .expect("capture should succeed");

        assert_eq!(store.get_restore_token().as_deref(), Some("new-token"));
    }

    struct TokenThenFailCapturer;

    #[async_trait::async_trait]
    impl ScreenCapturer for TokenThenFailCapturer {
        async fn capture_once(
            &self,
            _req: CaptureRequest,
            session: &mut CaptureSession,
        ) -> Result<CaptureFrame, PlatformError> {
            session.restore_token = Some("spent-old-got-new".to_string());
            Err(PlatformError::Portal("no frame".into()))
        }
    }

    #[tokio::test]
    async fn failed_frame_still_persists_the_new_token() {
        let store = FakeSecretStore {
            token: std::sync::Mutex::new(Some("old".into())),
        };
        let result = super::capture_screen_context_with(
            &TokenThenFailCapturer,
            store.get_restore_token(),
            |t| async { store.set_restore_token(t) },
        )
        .await;
        assert!(result.is_err());
        assert_eq!(
            store.get_restore_token().as_deref(),
            Some("spent-old-got-new")
        );
    }

    #[tokio::test]
    async fn consent_is_requested_only_without_a_saved_token() {
        let secrets = std::sync::Arc::new(hamnava_secrets::NullSecretStore::new());
        super::request_screen_consent(&TokenIssuingCapturer, secrets.clone()).await;
        assert!(hamnava_secrets::SecretStore::get(
            secrets.as_ref(),
            hamnava_secrets::SecretKey::PortalRestoreToken
        )
        .unwrap()
        .is_some());
        // TokenIssuingCapturer asserts it gets no token: a second call must not capture.
        super::request_screen_consent(&TokenIssuingCapturer, secrets).await;
    }
}
