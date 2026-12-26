//! Replies spoken over one socket: order, cues, revocation, fallback and early preparation.
use super::*;
use crate::speech::socket::{FIRST_AUDIO_WAIT, IDLE_WAIT, READY_FOR};
use bytes::Bytes;
use hamnava_audio::tts::SpeechSocket;

#[derive(Default)]
struct Line {
    texts: Mutex<Vec<String>>,
    finished: AtomicBool,
    dropped: AtomicBool,
    fail_send: AtomicBool,
}
impl Line {
    fn texts(&self) -> Vec<String> {
        self.texts.lock().unwrap().clone()
    }
    fn is_finished(&self) -> bool {
        self.finished.load(Ordering::SeqCst)
    }
    fn is_dropped(&self) -> bool {
        self.dropped.load(Ordering::SeqCst)
    }
}
type Reply = Result<Option<Bytes>, TtsError>;
struct FakeSocket {
    line: Arc<Line>,
    replies: mpsc::UnboundedReceiver<Reply>,
}
impl Drop for FakeSocket {
    fn drop(&mut self) {
        self.line.dropped.store(true, Ordering::SeqCst);
    }
}
#[async_trait]
impl SpeechSocket for FakeSocket {
    async fn send(&mut self, text: &SpokenText) -> Result<(), TtsError> {
        let text = text.expose().to_owned();
        self.line.texts.lock().unwrap().push(text);
        if self.line.fail_send.load(Ordering::SeqCst) {
            return Err(TtsError::Network);
        }
        Ok(())
    }
    async fn finish(&mut self) -> Result<(), TtsError> {
        self.line.finished.store(true, Ordering::SeqCst);
        Ok(())
    }
    async fn next(&mut self) -> Reply {
        self.replies.recv().await.unwrap_or(Err(TtsError::Network))
    }
}

/// Two samples of sound.
#[allow(clippy::unnecessary_wraps)] // Shaped as the socket's reply.
fn sound() -> Reply {
    Ok(Some(Bytes::from_static(&[0, 1, 0, 1])))
}

impl SpeechFixture {
    fn offer_socket(&self) -> (Arc<Line>, mpsc::UnboundedSender<Reply>) {
        let line = Arc::new(Line::default());
        let (sender, replies) = mpsc::unbounded_channel();
        *self.provider.socket.lock().unwrap() = Some(Box::new(FakeSocket {
            line: line.clone(),
            replies,
        }));
        (line, sender)
    }
    fn say_segment(&self, id: MessageId, index: u32, text: &str, last: bool) {
        self.controller
            .observe_segment(segment(id, index, text, last));
    }
    fn cued(&self, id: MessageId, index: u32, text: &str, last: bool) -> Arc<Mutex<Option<usize>>> {
        let at = Arc::new(Mutex::new(None));
        let (fired, samples) = (at.clone(), self.output.samples.clone());
        let cue: Cue = Box::new(move || {
            *fired.lock().unwrap() = Some(samples.load(Ordering::SeqCst));
        });
        let unspoken = self
            .controller
            .observe_segment_cued(segment(id, index, text, last), Some(cue));
        assert!(unspoken.is_none());
        at
    }
    fn http_texts(&self) -> Vec<String> {
        self.provider.texts.lock().unwrap().clone()
    }
    fn opens(&self) -> usize {
        self.provider.socket_opens.load(Ordering::SeqCst)
    }
    fn played(&self) -> usize {
        self.output.samples.load(Ordering::SeqCst)
    }
    /// Lets every ready task run without moving time.
    async fn settle(&self) {
        for _ in 0..200 {
            tokio::task::yield_now().await;
        }
    }
}
async fn until(condition: impl Fn() -> bool + Send + Sync) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("condition was never met");
}

#[tokio::test]
async fn a_reply_uses_one_socket_in_order_and_plays_before_its_last_segment() {
    let fixture = SpeechFixture::ready();
    let (line, audio) = fixture.offer_socket();
    let id = fixture.start();
    fixture.say_segment(id, 0, "One. ", false);
    until(|| line.texts() == ["One."]).await;
    assert_eq!(fixture.played(), 0);
    audio.send(sound()).unwrap();
    until(|| fixture.played() == 2 && fixture.saw(SpeechState::Speaking)).await;
    fixture.say_segment(id, 1, "Two. ", false);
    fixture.say_segment(id, 2, "Three.", true);
    until(|| line.is_finished()).await;
    assert_eq!(line.texts(), ["One.", "Two.", "Three."]);
    audio.send(sound()).unwrap();
    audio.send(Ok(None)).unwrap();
    fixture.wait_idle().await;
    assert_eq!(fixture.played(), 4);
    assert_eq!(fixture.finished_count(), 1);
    assert_eq!(fixture.opens(), 1);
    assert_eq!(fixture.http_texts(), [""; 0]);
    assert!(line.is_dropped());
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn the_first_segments_cue_runs_with_the_first_audio_not_with_its_text() {
    let fixture = SpeechFixture::ready();
    let (line, audio) = fixture.offer_socket();
    let id = fixture.start();
    let cue = fixture.cued(id, 0, "Look here. ", true);
    until(|| line.is_finished()).await;
    fixture.settle().await;
    assert_eq!(*cue.lock().unwrap(), None);
    audio.send(sound()).unwrap();
    until(|| cue.lock().unwrap().is_some()).await;
    assert_eq!(*cue.lock().unwrap(), Some(0));
    audio.send(Ok(None)).unwrap();
    fixture.wait_idle().await;
    assert_eq!(fixture.finished_count(), 1);
    assert_eq!(fixture.http_texts(), [""; 0]);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_later_cue_moves_to_http_and_runs_only_after_the_sockets_audio() {
    let fixture = SpeechFixture::ready();
    let (line, audio) = fixture.offer_socket();
    let id = fixture.start();
    fixture.say_segment(id, 0, "One. ", false);
    until(|| line.texts().len() == 1).await;
    let cue = fixture.cued(id, 1, "Two. ", false);
    fixture.say_segment(id, 2, "Three.", true);
    until(|| line.is_finished()).await;
    audio.send(sound()).unwrap();
    // The cued sentence is requested while the socket's audio is still arriving.
    until(|| !fixture.http_texts().is_empty()).await;
    fixture.settle().await;
    assert_eq!(*cue.lock().unwrap(), None, "its audio has not started");
    audio.send(sound()).unwrap();
    audio.send(Ok(None)).unwrap();
    fixture.wait_idle().await;
    assert_eq!(*cue.lock().unwrap(), Some(4), "after all socket audio");
    assert_eq!(line.texts(), ["One."]);
    assert_eq!(fixture.http_texts(), ["Two.", "Three."]);
    assert_eq!(fixture.played(), 8);
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn failure_before_any_audio_speaks_the_whole_reply_once_over_http() {
    for fail_send in [true, false] {
        let fixture = SpeechFixture::ready();
        let (line, audio) = fixture.offer_socket();
        line.fail_send.store(fail_send, Ordering::SeqCst);
        let id = fixture.start();
        fixture.say_segment(id, 0, "One. ", false);
        until(|| line.texts().len() == 1).await;
        let cue = fixture.cued(id, 1, "Two. ", false);
        if !fail_send {
            until(|| line.is_finished()).await;
            audio.send(Err(TtsError::RateLimited)).unwrap();
        }
        fixture.say_segment(id, 2, "Three.", true);
        fixture.wait_idle().await;
        assert_eq!(line.texts(), ["One."]);
        assert!(line.is_dropped());
        assert_eq!(fixture.http_texts(), ["One.", "Two.", "Three."]);
        assert_eq!(*cue.lock().unwrap(), Some(2));
        assert!(!fixture.saw(SpeechState::Error));
        assert_eq!(fixture.finished_count(), 1);
        fixture.controller.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn failure_after_audio_stops_without_speaking_anything_again() {
    let fixture = SpeechFixture::ready();
    let (line, audio) = fixture.offer_socket();
    let id = fixture.start();
    fixture.say_segment(id, 0, "One. ", false);
    until(|| line.texts().len() == 1).await;
    audio.send(sound()).unwrap();
    until(|| fixture.played() == 2).await;
    audio.send(Err(TtsError::Network)).unwrap();
    fixture.wait_idle().await;
    fixture.say_segment(id, 1, "Two.", true);
    fixture.settle().await;
    let event = fixture.last_event();
    assert_eq!(event.state, SpeechState::Error);
    assert_eq!(event.code.as_deref(), Some("network"));
    assert_eq!(line.texts(), ["One."]);
    assert_eq!(fixture.http_texts(), [""; 0]);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_socket_that_never_answers_or_never_opens_falls_back() {
    let fixture = SpeechFixture::ready();
    let (line, _audio) = fixture.offer_socket();
    let id = fixture.start();
    fixture.say_segment(id, 0, "One.", true);
    until(|| line.is_finished()).await;
    tokio::time::sleep(FIRST_AUDIO_WAIT + Duration::from_secs(1)).await;
    fixture.wait_idle().await;
    assert_eq!(fixture.http_texts(), ["One."]);
    assert_eq!(fixture.finished_count(), 1);

    fixture.provider.socket_stall.store(true, Ordering::SeqCst);
    let id = fixture.start();
    fixture.say_segment(id, 0, "Two.", true);
    tokio::time::sleep(Duration::from_secs(3)).await;
    fixture.wait_idle().await;
    assert_eq!(fixture.http_texts(), ["One.", "Two."]);
    assert_eq!(fixture.finished_count(), 2);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_long_pause_retires_the_socket_and_the_reply_continues() {
    let fixture = SpeechFixture::ready();
    let (line, audio) = fixture.offer_socket();
    let id = fixture.start();
    fixture.say_segment(id, 0, "One. ", false);
    until(|| line.texts().len() == 1).await;
    audio.send(sound()).unwrap();
    until(|| fixture.played() == 2).await;
    assert!(!line.is_finished());
    tokio::time::sleep(IDLE_WAIT + Duration::from_secs(1)).await;
    assert!(line.is_finished());
    audio.send(Ok(None)).unwrap();
    until(|| line.is_dropped()).await;
    fixture.say_segment(id, 1, "Two.", true);
    fixture.wait_idle().await;
    assert_eq!(line.texts(), ["One."]);
    assert_eq!(fixture.http_texts(), ["Two."]);
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[derive(Clone, Copy, Debug)]
enum Revoke {
    Prompt,
    Stop,
    Hide,
    Setup,
    Capture,
}
impl SpeechFixture {
    fn revoke(&self, how: Revoke) {
        match how {
            Revoke::Prompt => self.controller.new_prompt_attempt(),
            Revoke::Stop => self.controller.stop_owner("panel".into()),
            Revoke::Hide => self.visible.store(false, Ordering::SeqCst),
            Revoke::Setup => self.controller.set_credits(true),
            Revoke::Capture => {
                self.controller.invalidate();
            }
        }
    }
}

#[tokio::test]
async fn revocation_at_every_stage_sends_no_further_text() {
    for how in [
        Revoke::Prompt,
        Revoke::Stop,
        Revoke::Hide,
        Revoke::Setup,
        Revoke::Capture,
    ] {
        for stage in ["opening", "open", "text", "audio"] {
            let fixture = SpeechFixture::ready();
            let (line, audio) = fixture.offer_socket();
            let opening = stage == "opening";
            fixture
                .provider
                .socket_stall
                .store(opening, Ordering::SeqCst);
            let id = fixture.start();
            until(|| fixture.opens() == 1).await;
            fixture.settle().await;
            let mut sent = 0;
            if matches!(stage, "text" | "audio") {
                fixture.say_segment(id, 0, "One. ", false);
                until(|| line.texts().len() == 1).await;
                sent = 1;
            } else if opening {
                // The reply is already waiting for the socket when it is revoked.
                fixture.say_segment(id, 0, "One. ", false);
                fixture.settle().await;
            }
            if stage == "audio" {
                audio.send(sound()).unwrap();
                until(|| fixture.played() == 2).await;
            }
            fixture.revoke(how);
            let next = u32::from(stage != "open");
            fixture.say_segment(id, next, "Never sent.", true);
            fixture.wait_idle().await;
            fixture.settle().await;
            assert_eq!(line.texts().len(), sent, "{how:?} while {stage}");
            assert_eq!(fixture.http_texts(), [""; 0], "{how:?} while {stage}");
            assert!(!fixture.saw(SpeechState::Finished), "{how:?} while {stage}");
            let played = fixture.played();
            let _ = audio.send(sound());
            fixture.settle().await;
            assert_eq!(fixture.played(), played, "{how:?} while {stage}");
            fixture.controller.shutdown().await.unwrap();
            assert!(line.is_dropped() || opening, "{how:?} while {stage}");
        }
    }
}

#[tokio::test]
async fn an_announced_reply_prepares_during_capture_without_text_or_output() {
    let fixture = SpeechFixture::ready();
    let (line, audio) = fixture.offer_socket();
    let microphone = fixture.controller.before_capture().unwrap();
    fixture.controller.reply_coming();
    until(|| fixture.opens() == 1).await;
    fixture.settle().await;
    assert!(line.texts().is_empty() && !line.is_finished() && !line.is_dropped());
    assert!(!fixture.output.preparing.load(Ordering::SeqCst));
    assert!(fixture.controller.status().await.unwrap().active.is_none());
    drop(microphone);
    // Submitting the prompt silences old speech but keeps what was prepared for the new.
    fixture.controller.new_prompt_attempt();
    let id = fixture.start();
    fixture.say_segment(id, 0, "One.", true);
    until(|| line.is_finished()).await;
    audio.send(sound()).unwrap();
    audio.send(Ok(None)).unwrap();
    fixture.wait_idle().await;
    assert_eq!(fixture.opens(), 1);
    assert_eq!(line.texts(), ["One."]);
    assert_eq!(fixture.finished_count(), 1);
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn preparation_without_a_reply_is_released_in_time() {
    let fixture = SpeechFixture::ready();
    let (line, _audio) = fixture.offer_socket();
    fixture.controller.reply_coming();
    until(|| fixture.opens() == 1).await;
    tokio::time::sleep(READY_FOR / 2).await;
    assert!(!line.is_dropped());
    tokio::time::sleep(READY_FOR).await;
    assert!(line.is_dropped());
    assert_eq!(line.texts(), [""; 0]);
    let ready = fixture.controller.deps.policy().ready.take().unwrap();
    assert!(ready.claim().await.is_none(), "the key is gone too");
    fixture.controller.shutdown().await.unwrap();
}

#[tokio::test]
async fn preparation_ends_when_setup_changes_the_panel_hides_or_the_app_quits() {
    for ending in ["setup", "hide", "whole", "quit"] {
        let fixture = SpeechFixture::ready();
        let (line, _audio) = fixture.offer_socket();
        fixture.controller.reply_coming();
        until(|| fixture.opens() == 1).await;
        fixture.settle().await;
        assert!(!line.is_dropped());
        match ending {
            "setup" => fixture.controller.set_credits(true),
            "hide" => fixture.controller.owner_hidden("panel".into()),
            "whole" => fixture.complete_turn("Spoken in one piece.".into()).await,
            _ => fixture.controller.shutdown().await.unwrap(),
        }
        until(|| line.is_dropped()).await;
        assert_eq!(line.texts(), [""; 0]);
        fixture.controller.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn nothing_is_prepared_when_replies_are_not_spoken_on_the_users_key() {
    let ready = SpeechFixture::ready().controller.config();
    for (config, credits) in [
        (ready.clone(), true),
        (
            TtsConfig {
                enabled: false,
                ..ready.clone()
            },
            false,
        ),
        (
            TtsConfig {
                disclosure_acknowledged: false,
                ..ready.clone()
            },
            false,
        ),
        (
            TtsConfig {
                voice_id: None,
                ..ready
            },
            false,
        ),
    ] {
        let fixture = SpeechFixture::build(Arc::new(BarrierStore::ready(false)), config, true);
        fixture.controller.set_credits(credits);
        fixture.controller.reply_coming();
        let id = fixture.start();
        fixture.settle().await;
        assert!(fixture.controller.deps.policy().ready.is_none());
        if credits {
            fixture.say_segment(id, 0, "On credits.", true);
            fixture.wait_idle().await;
            assert_eq!(*fixture.credits.texts.lock().unwrap(), ["On credits."]);
        }
        assert_eq!(fixture.opens(), 0);
        assert_eq!(fixture.credits.socket_opens.load(Ordering::SeqCst), 0);
        fixture.controller.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn a_socket_that_dies_while_waiting_is_not_used() {
    let fixture = SpeechFixture::ready();
    let (line, audio) = fixture.offer_socket();
    fixture.controller.reply_coming();
    audio.send(Err(TtsError::Network)).unwrap();
    until(|| line.is_dropped()).await;
    let id = fixture.start();
    fixture.say_segment(id, 0, "One.", true);
    fixture.wait_idle().await;
    assert_eq!(line.texts(), [""; 0]);
    assert_eq!(fixture.http_texts(), ["One."]);
    assert_eq!(fixture.finished_count(), 1);
    assert_eq!(fixture.opens(), 1);
    fixture.controller.shutdown().await.unwrap();
}
