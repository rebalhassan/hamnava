use super::{PcmDecoder, PlaybackCancel, PreparedOutput, MAX_SPEECH_SECS};
use crate::{tts::PcmStream, TtsError};

/// 24 kHz mono samples in the longest allowed reply.
#[allow(clippy::cast_possible_truncation)] // 600 s * 24 kHz fits every usize.
const MAX_SAMPLES: usize = (MAX_SPEECH_SECS * 24_000) as usize;
use futures_util::StreamExt;
use std::{future::Future, sync::Arc, time::Duration};
use tokio::sync::watch;
use zeroize::Zeroizing;

/// Plays bounded streaming PCM with cancellation, caps and exactly-once lease cleanup.
///
/// The callback follows valid-sample playback metadata, not response headers.
/// No complete response is collected; the native output owns prefill/resampling/draining.
///
/// # Errors
/// Returns source/device/malformed/limit/timeout/cancellation failures, preserving the original
/// failure if cleanup also fails. Cleanup is bounded and never waits for a remote provider.
///
/// # Examples
/// ```
/// # async fn example(stream:hamnava_audio::tts::PcmStream,output:Box<dyn hamnava_audio::output::PreparedOutput>) {
/// let cancel=hamnava_audio::output::PlaybackCancel::new();
/// let _result=hamnava_audio::output::play_stream(stream,output,cancel,std::sync::Arc::new(||{})).await;
/// # }
/// ```
pub async fn play_stream(
    mut stream: PcmStream,
    mut output: Box<dyn PreparedOutput>,
    cancel: PlaybackCancel,
    on_started: Arc<dyn Fn() + Send + Sync>,
) -> Result<(), TtsError> {
    let mut started = output.started();
    let mut announced = false;
    let result = {
        let operation = run(
            &mut stream,
            output.as_mut(),
            &mut started,
            &mut announced,
            &on_started,
        );
        tokio::pin!(operation);
        tokio::select! {biased;
            ()=cancel.cancelled()=>Err(TtsError::Cancelled),
            ()=tokio::time::sleep(Duration::from_secs(MAX_SPEECH_SECS))=>Err(TtsError::Timeout),
            result=&mut operation=>result,
        }
    };
    // Release the HTTP body before waiting for any native cleanup acknowledgement.
    drop(stream);
    if result.is_err() {
        cancel.cancel();
    }
    let cleanup = tokio::time::timeout(Duration::from_secs(1), output.close())
        .await
        .unwrap_or(Err(TtsError::Device));
    result.and(cleanup)
}

async fn run(
    stream: &mut PcmStream,
    output: &mut dyn PreparedOutput,
    started: &mut watch::Receiver<bool>,
    announced: &mut bool,
    on_started: &Arc<dyn Fn() + Send + Sync>,
) -> Result<(), TtsError> {
    let mut decoder = PcmDecoder::new();
    let mut wire_bytes = 0usize;
    let mut samples = 0usize;
    loop {
        let chunk = with_start(
            async { Ok(stream.next().await) },
            started,
            announced,
            on_started,
        )
        .await?;
        let Some(chunk) = chunk else {
            break;
        };
        let chunk = chunk?;
        wire_bytes = wire_bytes.checked_add(chunk.len()).ok_or(TtsError::Limit)?;
        if wire_bytes > MAX_SAMPLES * 2 {
            return Err(TtsError::Limit);
        }
        let mut offset = 0;
        while offset < chunk.len() {
            let end = offset.saturating_add(9600).min(chunk.len());
            let frames = Zeroizing::new(decoder.feed(chunk.slice(offset..end))?);
            samples = samples.checked_add(frames.len()).ok_or(TtsError::Limit)?;
            if samples > MAX_SAMPLES {
                return Err(TtsError::Limit);
            }
            if !frames.is_empty() {
                with_start(output.push(frames), started, announced, on_started).await?;
            }
            offset = end;
        }
    }
    decoder.finish()?;
    if samples == 0 {
        return Err(TtsError::MalformedAudio);
    }
    with_start(output.finish(), started, announced, on_started).await
}

async fn with_start<F, T>(
    future: F,
    started: &mut watch::Receiver<bool>,
    announced: &mut bool,
    on_started: &Arc<dyn Fn() + Send + Sync>,
) -> Result<T, TtsError>
where
    F: Future<Output = Result<T, TtsError>>,
{
    tokio::pin!(future);
    let mut listening = true;
    loop {
        announce(started, announced, on_started);
        tokio::select! {biased;
            changed=started.changed(),if listening && !*announced=> {if changed.is_err() {listening=false;}},
            result=&mut future=>{announce(started,announced,on_started);return result;}
        }
    }
}

fn announce(
    started: &mut watch::Receiver<bool>,
    announced: &mut bool,
    on_started: &Arc<dyn Fn() + Send + Sync>,
) {
    if !*announced && *started.borrow_and_update() {
        *announced = true;
        on_started();
    }
}
