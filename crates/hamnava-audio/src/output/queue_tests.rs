use super::*;
use crate::output::PlaybackCancel;
use std::sync::atomic::Ordering;

#[test]
fn source_queue_and_scratch_stay_bounded() {
    let (mut producer, mut consumer) = PcmQueue::new(48_000, PlaybackCancel::new())
        .unwrap()
        .split();
    for _ in 0..48_000 {
        assert_eq!(producer.try_push(0.5), Ok(()));
    }
    assert_eq!(producer.try_push(0.7), Err(QueueError::Full));
    assert_eq!(consumer.len(), 48_000);
    assert_eq!(producer.shared.peak.load(Ordering::Acquire), 48_000);
    for _ in 0..48_000 {
        assert_eq!(consumer.pop(), Some(0.5));
    }
    assert!(consumer.pop().is_none());
    assert!(producer
        .shared
        .slots
        .iter()
        .all(|slot| slot.load(Ordering::Acquire) == 0));
    assert!(PcmQueue::new(48_001, PlaybackCancel::new()).is_err());
    assert!(PcmQueue::new(0, PlaybackCancel::new()).is_err());
}

#[test]
fn eof_drains_and_cancel_closes_and_wipes_samples() {
    let cancel = PlaybackCancel::new();
    let (mut producer, mut consumer) = PcmQueue::new(2, cancel.clone()).unwrap().split();
    producer.try_push(0.25).unwrap();
    producer.close();
    assert_eq!(producer.try_push(0.5), Err(QueueError::Closed));
    assert!(consumer.eof());
    assert_eq!(consumer.pop(), Some(0.25));
    assert!(consumer.pop().is_none());
    let (mut producer, mut consumer) = PcmQueue::new(2, cancel.clone()).unwrap().split();
    producer.try_push(0.7).unwrap();
    cancel.cancel();
    producer.wipe();
    assert_eq!(producer.try_push(0.5), Err(QueueError::Closed));
    assert!(consumer.pop().is_none());
    assert!(producer
        .shared
        .slots
        .iter()
        .all(|slot| slot.load(Ordering::Acquire) == 0));
}

#[test]
fn independent_single_producer_consumer_preserve_order_across_wraps() {
    let (mut producer, mut consumer) = PcmQueue::new(17, PlaybackCancel::new()).unwrap().split();
    let writer = std::thread::spawn(move || {
        for value in 0_i16..20_000 {
            while producer.try_push(f32::from(value)).is_err() {
                std::thread::yield_now();
            }
        }
        producer.close();
    });
    let reader = std::thread::spawn(move || {
        for value in 0_i16..20_000 {
            loop {
                if let Some(sample) = consumer.pop() {
                    assert_eq!(sample.to_bits(), f32::from(value).to_bits());
                    break;
                }
                std::thread::yield_now();
            }
        }
        assert!(consumer.pop().is_none());
    });
    writer.join().unwrap();
    reader.join().unwrap();
}
