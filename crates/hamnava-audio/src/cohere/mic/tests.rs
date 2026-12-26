use super::*;

#[tokio::test]
async fn dictation_mic_worker_reports_missing_model_without_opening_mic() {
    let empty = tempfile::tempdir().unwrap();
    let store = ModelStore::new(
        empty.path().join("voice"),
        hamnava_net::NetClient::shared().unwrap(),
    );
    let assets = CohereAssets::new(empty.path().to_owned());
    let worker = CohereMicWorker::spawn(assets, Arc::new(store.unwrap())).unwrap();
    let (levels, mut meter) = tokio::sync::mpsc::channel(1);
    let mut session = worker.start(levels, None).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(2), &mut session.result)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(result, Err(AudioError::ModelMissing)));
    assert_eq!(meter.recv().await, None);
}

#[tokio::test]
async fn dictation_mic_cancel_discards_queued_result() {
    let (result, receiver) = oneshot::channel();
    result.send(Ok(Some("stale text".to_owned()))).unwrap();
    let session = CohereMicSession {
        control: Control::default(),
        result: receiver,
    };
    session.cancel();
    assert!(matches!(session.finish().await, Err(AudioError::Cancelled)));
}

#[tokio::test]
async fn dictation_mic_cancel_waits_for_worker_cleanup_acknowledgement() {
    let (result, receiver) = oneshot::channel();
    let session = CohereMicSession {
        control: Control::default(),
        result: receiver,
    };
    session.cancel();
    let finish = session.finish();
    tokio::pin!(finish);
    assert!(tokio::time::timeout(Duration::ZERO, &mut finish)
        .await
        .is_err());
    result.send(Err(AudioError::Cancelled)).unwrap();
    assert!(matches!(finish.await, Err(AudioError::Cancelled)));
}

#[test]
fn dictation_mic_never_finalizes_an_unsealed_gap() {
    let result = pump(
        || Ok(PcmEvent::Sealed { end_sample: 1 }),
        |_| panic!("a seal is not audio"),
        &AtomicBool::new(false),
    );
    assert!(matches!(result, Err(AudioError::CaptureOverrun)));
}

#[test]
fn dictation_mic_cancellation_during_receive_wins() {
    let cancelled = AtomicBool::new(false);
    let result = pump(
        || {
            cancelled.store(true, Ordering::Release);
            Ok(PcmEvent::Sealed { end_sample: 0 })
        },
        |_| panic!("cancelled audio cannot reach the decoder"),
        &cancelled,
    );
    assert!(matches!(result, Err(AudioError::Cancelled)));
}

#[test]
fn dictation_mic_pump_buffers_every_contiguous_frame_in_order() {
    let input: Vec<f32> = (0..3_202)
        .map(|i| if i < 3_200 { 0.25 } else { 0.75 })
        .collect();
    let mut reader = crate::capture::streaming::test_stream(&input);
    let mut take = Vec::new();
    let result = pump(
        || reader.receive(),
        |block| buffer(&mut take, block),
        &AtomicBool::new(false),
    );
    assert!(result.is_ok());
    assert_eq!(take, input);
}

#[test]
fn dictation_mic_buffer_rejects_takes_longer_than_a_minute() {
    let mut take = vec![0.0; MAX_SAMPLES - 1];
    assert!(buffer(&mut take, &[0.0]).is_ok());
    assert!(matches!(buffer(&mut take, &[0.0]), Err(AudioError::Format)));
    assert_eq!(take.len(), MAX_SAMPLES);
}
