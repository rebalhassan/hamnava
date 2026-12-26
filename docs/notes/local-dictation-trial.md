# Windows local dictation: feature branch trial

From `apps/hamnava-desktop` in `.worktrees/moonshine-dictation`, start Hamnava with the normal command:

```bash
npm run tauri dev
```

Dictation runs Cohere Transcribe 2 Nano through transcribe.cpp, compiled from source into the app on the first build (it adds a few minutes; nothing is downloaded at build time). The launcher puts the official CMake ahead of Strawberry Perl's older copy; there are no dictation environment variables or DLLs to copy. The normal Windows Rust, CMake, MSVC and native Perl build prerequisites still apply.

1. Open **Settings → Dictation**. Click **Download dictation model** (about 386 MB), then **Enable dictation**. Installing the model does not enable dictation or open the microphone. The app verifies the model's size and SHA-256 before publishing the download, and removes an old Moonshine trial model if one is present.
2. Focus an editable Notepad document. Hold **Ctrl+Alt+D** (change it under **Shortcut** on the same page), speak a short sentence, then release. Green sound bars show under the pet while it listens and types. Try a chat composer next. Dictation never presses Enter or sends.
3. To stop using dictation, click **Disable dictation** in Settings. It cancels active dictation, unregisters the shortcut, and keeps the installed model. Ask and chat still use Whisper.

Text goes into whichever editable field has focus when it is ready, even if you moved since pressing the shortcut. If the field refuses it (for example because a modifier key is still down), Hamnava keeps trying for 3 s, then copies the text to the clipboard and says so. Password fields and elevated windows are never typed into. Spoken “bullet”, “new line” and “new paragraph” cues become line breaks only in fields where Enter makes a new line (documents, multi-line Win32 edits with `ES_WANTRETURN`, and fields reporting ARIA `multiline=true`); breaks are typed as Shift+Enter, never Enter. Single-line fields always get one line.

4. Optional: turn on **AI cleanup** on the Dictation page. After release, the transcript and the focused app's name go to your active AI provider (only if its cloud disclosure is accepted; Ollama stays local). The prompt describes the field: single- or multi-line, and Markdown for editors such as Obsidian, VS Code, Notion, Discord and Notepad. The reply streams into the field at word boundaries, each chunk re-checking the same field and that no modifier is held. If the first text takes longer than 4 s, the provider fails before any text, or cleanup is off, Hamnava uses the local transcript. A streamed reply stays in one field: if that field is out of reach for 3 s mid-reply, typing stops and the full text is copied to the clipboard.

5. Optional: pick the spoken **Language** (English by default). The model knows English, Arabic, Chinese (Mandarin), Dutch, French, German, Greek, Italian, Japanese, Korean, Polish, Portuguese, Spanish and Vietnamese. **Detect automatically** is less accurate on takes under about 4 s. Other languages come out as nonsense: three Urdu clips from FLEURS were unusable with every setting tried, on both the Nano and 2B models. The spoken layout cues are English only.

The model is not streaming, so all decoding happens after release: on an i7-12800H a warm 3.7 s take decodes in about 235 ms and a 16 s take in about 830 ms (`examples/dictation_bench.rs`). The 400 ms physical release-to-visible target has not been measured end to end in this build. Windows does not lock focus for `SendInput`; don't use this prototype for sensitive work. If Hamnava says only part of the text was typed, check the field before pasting. Production installer verification is out of scope for this trial.
