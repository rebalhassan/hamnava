use super::*;

#[test]
fn dictation_feeds_blocks_once_and_flushes_tail() {
    let (mut publisher, mut receiver, done) = channel(4);
    for _ in 0..FRAME_SAMPLES {
        publisher.push(0.25).unwrap();
    }
    publisher.push(0.75).unwrap();
    publisher.push(-0.5).unwrap();
    assert_eq!(publisher.finish().unwrap(), 322);
    done.send(Ok(322)).unwrap();

    let PcmEvent::Block(first) = receiver.receive().unwrap() else {
        panic!("missing first block")
    };
    assert_eq!(first.start_sample(), 0);
    assert_eq!(first.samples(), &[0.25; 320]);
    let PcmEvent::Block(last) = receiver.receive().unwrap() else {
        panic!("missing partial block")
    };
    assert_eq!(last.start_sample(), 320);
    assert_eq!(last.samples(), &[0.75, -0.5]);
    assert!(matches!(
        receiver.receive().unwrap(),
        PcmEvent::Sealed { end_sample: 322 }
    ));
}

#[test]
fn dictation_overrun_is_explicit() {
    let (mut publisher, mut receiver, done) = channel(1);
    for _ in 0..FRAME_SAMPLES {
        publisher.push(0.25).unwrap();
    }
    for _ in 1..FRAME_SAMPLES {
        publisher.push(0.75).unwrap();
    }
    assert!(matches!(
        publisher.push(0.75),
        Err(AudioError::CaptureOverrun)
    ));
    done.send(publisher.finish()).unwrap();
    assert!(matches!(receiver.receive(), Ok(PcmEvent::Block(_))));
    assert!(matches!(
        receiver.receive(),
        Err(AudioError::CaptureOverrun)
    ));
}

#[test]
fn dictation_release_during_start_never_admits_capture() {
    let stop = CaptureStop::new();
    stop.request();
    let (levels, _other) = tokio::sync::mpsc::channel(1);
    let (_capture, mut audio) = StreamingCapture::start(levels, stop).unwrap();
    assert!(matches!(audio.receive(), Err(AudioError::Cancelled)));
}

#[test]
fn dictation_stop_does_not_wait_for_decode() {
    let stop = CaptureStop::new();
    let loop_stop = stop.clone();
    let (ready, armed) = mpsc::channel();
    let (done, stopped) = mpsc::channel();
    let capsule = std::thread::spawn(move || {
        let _ = loop_stop.0.owner.set(std::thread::current());
        ready.send(()).unwrap();
        if !loop_stop.is_requested() {
            std::thread::park_timeout(Duration::from_secs(2));
        }
        done.send(loop_stop.is_requested()).unwrap();
    });
    armed.recv_timeout(Duration::from_secs(1)).unwrap();
    stop.request();
    assert!(stopped.recv_timeout(Duration::from_millis(750)).unwrap());
    capsule.join().unwrap();
}
