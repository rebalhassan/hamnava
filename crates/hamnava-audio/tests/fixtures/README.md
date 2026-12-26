# Voice fixtures

`speech-en.wav`: generated with eSpeak NG (`espeak-ng -v en-us -s 130 -w speech-source.wav 'What is the regular expression for an email address?'`), converted from its output sample rate to 16 kHz mono signed 16-bit PCM. This is synthetic test data, not captured user audio. eSpeak NG is GPL-3.0-or-later; its synthesized output is generated speech, not a copy of its program. `silence.wav` is one second of digitally generated zeros.

Real-model tests are ignored by default. Set `HAMNAVA_TEST_MODELS` to a directory holding the manifest-verified Whisper base/small and Silero artifacts, then run the ignored tests explicitly. Test output never includes a user's utterance; fixture assertions are about this fixed generated phrase.
