//! SEC-34: abort releases every held modifier within the 100 ms budget.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use hamnava_agent::TaggedInjector;
use hamnava_platform::{InputInjector, MouseButton, PlatformError};
use tokio::sync::Notify;

/// Starts a chord press and never finishes it, so the modifiers stay
/// held exactly as they would if an abort landed mid-chord.
struct HangingChordInjector {
    entered: Arc<Notify>,
    released: Arc<Mutex<Vec<Vec<String>>>>,
}

#[async_trait]
impl InputInjector for HangingChordInjector {
    async fn move_pointer(&self, _u: f64, _v: f64, _monitor: u32) -> Result<(), PlatformError> {
        Ok(())
    }
    async fn click(&self, _button: MouseButton, _count: u8) -> Result<(), PlatformError> {
        Ok(())
    }
    async fn scroll(&self, _dx: i32, _dy: i32) -> Result<(), PlatformError> {
        Ok(())
    }
    async fn type_text(&self, _text: &str) -> Result<(), PlatformError> {
        Ok(())
    }
    async fn press_chord(&self, _chord: &str) -> Result<(), PlatformError> {
        self.entered.notify_one();
        std::future::pending::<()>().await;
        Ok(())
    }
    async fn release_keys(&self, keys: &[String]) -> Result<(), PlatformError> {
        self.released.lock().expect("lock").push(keys.to_vec());
        Ok(())
    }
}

#[tokio::test]
async fn abort_releases_held_modifiers_within_100ms() {
    let entered = Arc::new(Notify::new());
    let released = Arc::new(Mutex::new(Vec::new()));
    let injector = Arc::new(TaggedInjector::new(HangingChordInjector {
        entered: Arc::clone(&entered),
        released: Arc::clone(&released),
    }));

    let pressing = {
        let injector = Arc::clone(&injector);
        tokio::spawn(async move { injector.press_keys_tagged("Ctrl+Shift+A").await })
    };
    entered.notified().await;
    assert_eq!(
        injector.currently_held_modifiers().await,
        vec!["Ctrl".to_string(), "Shift".to_string()],
        "the chord is mid-press, so both modifiers are held"
    );

    let start = Instant::now();
    injector
        .release_held_modifiers()
        .await
        .expect("release succeeds");
    let elapsed = start.elapsed();

    assert!(
        injector.currently_held_modifiers().await.is_empty(),
        "no modifier left held after abort"
    );
    assert_eq!(
        released.lock().expect("lock").as_slice(),
        [vec!["Ctrl".to_string(), "Shift".to_string()]],
        "both modifiers got a key-up"
    );
    assert!(
        elapsed < Duration::from_millis(100),
        "release took {elapsed:?}, over the SEC-34 100 ms budget"
    );
    pressing.abort();
}
