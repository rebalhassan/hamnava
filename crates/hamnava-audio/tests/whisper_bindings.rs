//! Compile/layout regression for forward-declared Whisper parameters on modern libclang.
#![cfg(feature = "inference")]
#![forbid(unsafe_code)]

// Link hamnava-audio even though this test only uses its Whisper types: its
// build script adds advapi32, which ggml needs on Windows and whisper-rs-sys
// never links. An unreferenced dependency would be dropped at link time.
use hamnava_audio as _;
use whisper_rs::whisper_rs_sys::whisper_full_params;

#[test]
fn forward_declared_whisper_parameters_expose_every_named_field() {
    // An incomplete `_address` placeholder fails compilation here, not at first microphone use.
    macro_rules! offsets {
        ($($field:ident),+ $(,)?) => { [$(std::mem::offset_of!(whisper_full_params, $field)),+] };
    }
    let fields = offsets!(
        strategy,
        n_threads,
        n_max_text_ctx,
        offset_ms,
        duration_ms,
        translate,
        no_context,
        no_timestamps,
        single_segment,
        print_special,
        print_progress,
        print_realtime,
        print_timestamps,
        token_timestamps,
        thold_pt,
        thold_ptsum,
        max_len,
        split_on_word,
        max_tokens,
        debug_mode,
        audio_ctx,
        tdrz_enable,
        suppress_regex,
        initial_prompt,
        prompt_tokens,
        prompt_n_tokens,
        language,
        detect_language,
        suppress_blank,
        suppress_non_speech_tokens,
        temperature,
        max_initial_ts,
        length_penalty,
        temperature_inc,
        entropy_thold,
        logprob_thold,
        no_speech_thold,
        greedy,
        beam_search,
        new_segment_callback,
        new_segment_callback_user_data,
        progress_callback,
        progress_callback_user_data,
        encoder_begin_callback,
        encoder_begin_callback_user_data,
        abort_callback,
        abort_callback_user_data,
        logits_filter_callback,
        logits_filter_callback_user_data,
        grammar_rules,
        n_grammar_rules,
        i_start_rule,
        grammar_penalty,
    );
    assert!(fields.windows(2).all(|pair| match pair {
        [left, right] => left < right,
        _ => false,
    }));
    assert!(fields
        .last()
        .is_some_and(|offset| *offset < std::mem::size_of::<whisper_full_params>()));
    assert_eq!(
        std::mem::offset_of!(whisper_full_params, greedy.best_of),
        std::mem::offset_of!(whisper_full_params, greedy)
    );
    assert_eq!(
        std::mem::offset_of!(whisper_full_params, beam_search.beam_size),
        std::mem::offset_of!(whisper_full_params, beam_search)
    );
    assert!(
        std::mem::offset_of!(whisper_full_params, beam_search.patience)
            > std::mem::offset_of!(whisper_full_params, beam_search.beam_size)
    );
}
