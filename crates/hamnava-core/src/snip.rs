//! The one pending snip: a cropped screenshot waiting to ride along with
//! the next prompt. Lives only in memory and is taken exactly once.

use std::sync::{Arc, Mutex, PoisonError};

use hamnava_agent::teamwork::WorkerId;
use hamnava_llm::ImagePayload;
use hamnava_platform::MonitorBounds;

/// Where a snip sits on screen: its monitor, and the crop as 0-1 fractions
/// of that monitor. Lets the reply point back at what the model saw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImagePlacement {
    /// The monitor the snip was taken from, in physical pixels.
    pub bounds: MonitorBounds,
    /// Left edge of the crop (fraction of the monitor).
    pub x: f64,
    /// Top edge of the crop.
    pub y: f64,
    /// Width of the crop.
    pub width: f64,
    /// Height of the crop.
    pub height: f64,
}

impl ImagePlacement {
    /// Maps a 0-1 point in the image to ten-thousandths of the monitor.
    ///
    /// # Examples
    /// ```
    /// use hamnava_core::ImagePlacement;
    /// use hamnava_platform::MonitorBounds;
    /// let bounds = MonitorBounds { x: 0, y: 0, width: 100, height: 100 };
    /// let place = ImagePlacement { bounds, x: 0.5, y: 0.0, width: 0.5, height: 0.5 };
    /// assert_eq!(place.to_monitor(0.5, 1.0), [7500, 5000]);
    /// ```
    #[must_use]
    pub fn to_monitor(&self, u: f64, v: f64) -> [u16; 2] {
        // Clamped to 0..=10000 first, so the cast cannot truncate.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let scale = |f: f64| (f * 10_000.0).round().clamp(0.0, 10_000.0) as u16;
        [
            scale(u.mul_add(self.width, self.x)),
            scale(v.mul_add(self.height, self.y)),
        ]
    }
}

/// A shared, single-image slot. Cloning is cheap and every clone sees the
/// same slot: the desktop shell `put`s a snip, the actor `take`s it when
/// a prompt is submitted with `attach_snip`.
///
/// The workers circled on
/// their tabs wait beside it for a prompt submitted with `circled_workers`.
///
/// # Examples
///
/// ```
/// use hamnava_core::SnipSlot;
/// use hamnava_llm::ImagePayload;
///
/// let slot = SnipSlot::new();
/// slot.put(ImagePayload { jpeg_bytes: vec![1], width: 1, height: 1 });
/// assert!(slot.take().is_some());
/// assert!(slot.take().is_none());
/// ```
#[derive(Clone, Default)]
pub struct SnipSlot {
    image: Arc<Mutex<Option<Placed>>>,
    circled: Arc<Mutex<Vec<WorkerId>>>,
}

/// A snip and, when known, where it sits on screen.
pub type Placed = (ImagePayload, Option<ImagePlacement>);

impl std::fmt::Debug for SnipSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print image bytes (SEC-14).
        f.debug_struct("SnipSlot")
            .field("filled", &self.is_filled())
            .finish()
    }
}

impl SnipSlot {
    /// Creates an empty slot.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Placed>> {
        self.image.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stores `image`, replacing any older snip.
    pub fn put(&self, image: ImagePayload) {
        self.put_placed(image, None);
    }

    /// Stores `image` with where it sits on screen, if known.
    pub fn put_placed(&self, image: ImagePayload, placement: Option<ImagePlacement>) {
        *self.lock() = Some((image, placement));
    }

    /// Removes and returns the pending snip, if any.
    #[must_use]
    pub fn take(&self) -> Option<ImagePayload> {
        self.take_placed().map(|(image, _)| image)
    }

    /// Removes and returns the pending snip with its placement.
    #[must_use]
    pub fn take_placed(&self) -> Option<Placed> {
        self.lock().take()
    }

    /// Drops the pending snip, if any.
    pub fn clear(&self) {
        *self.lock() = None;
    }

    /// Whether a snip is waiting.
    #[must_use]
    pub fn is_filled(&self) -> bool {
        self.lock().is_some()
    }

    fn circled(&self) -> std::sync::MutexGuard<'_, Vec<WorkerId>> {
        self.circled.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds the workers the user circled, replacing any older circle.
    pub fn put_circled(&self, workers: Vec<WorkerId>) {
        *self.circled() = workers;
    }

    /// Removes and returns the circled workers, leaving none.
    #[must_use]
    pub fn take_circled(&self) -> Vec<WorkerId> {
        std::mem::take(&mut *self.circled())
    }

    /// Drops the circled workers, if any.
    pub fn clear_circled(&self) {
        self.circled().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::SnipSlot;
    use hamnava_llm::ImagePayload;

    fn image() -> ImagePayload {
        ImagePayload {
            jpeg_bytes: vec![1, 2, 3],
            width: 10,
            height: 10,
        }
    }

    #[test]
    fn take_empties_the_slot() {
        let slot = SnipSlot::new();
        slot.put(image());
        assert!(slot.is_filled());
        assert!(slot.take().is_some());
        assert!(slot.take().is_none());
    }

    #[test]
    fn put_replaces_an_older_snip() {
        let slot = SnipSlot::new();
        slot.put(image());
        slot.put(ImagePayload {
            jpeg_bytes: vec![9],
            width: 1,
            height: 1,
        });
        assert_eq!(slot.take().map(|i| i.jpeg_bytes), Some(vec![9]));
    }

    #[test]
    fn clear_drops_a_pending_snip() {
        let slot = SnipSlot::new();
        slot.put(image());
        slot.clear();
        assert!(!slot.is_filled());
    }

    #[test]
    fn circled_workers_are_taken_once_and_kept_apart_from_the_image() {
        use hamnava_agent::teamwork::WorkerId;
        let slot = SnipSlot::new();
        slot.put(image());
        slot.put_circled(vec![WorkerId(2), WorkerId(1)]);
        slot.clear();
        let other = slot.clone();
        assert_eq!(other.take_circled(), vec![WorkerId(2), WorkerId(1)]);
        assert_eq!(slot.take_circled(), Vec::<WorkerId>::new());
        slot.put_circled(vec![WorkerId(3)]);
        slot.clear_circled();
        assert_eq!(slot.take_circled(), Vec::<WorkerId>::new());
    }

    #[test]
    fn clones_share_one_slot() {
        let a = SnipSlot::new();
        let b = a.clone();
        a.put(image());
        assert!(b.is_filled());
    }

    #[test]
    fn debug_never_prints_the_image() {
        let slot = SnipSlot::new();
        slot.put(image());
        assert_eq!(format!("{slot:?}"), "SnipSlot { filled: true }");
    }
}
