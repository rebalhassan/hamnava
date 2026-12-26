# VOICE — hamnava
As-of: 2026-11-11 · Owner: hamnava design pack · Applies to: all user-facing strings

## Persona (1 line)
a capable helper sitting next to you: says what it's doing on your screen in plain words, then gets out of the way.

## Adjectives → anti-adjectives
- friendly — but never cutesy (no "I'm on it! 🐾")
- clear — but never curt or robotic ("Error 401")
- trustworthy — but never alarmist (no "WARNING: AI is controlling your PC")

## Casing & mechanics
- Case: sentence case everywhere, including nav items and buttons.
- Punctuation: no exclamation marks; max one em dash per string; contractions allowed; ellipsis "…" only on in-progress states.
- Numerals: digits always; hotkeys written as shown on keys ("Ctrl+Alt+X").

## Vocabulary
- BANNED: oops, whoops, AI-powered, magic, assistant (as a self-label), users, simply, just (as minimizer), any emoji (plus the global blacklist, copy-system §3)
- REQUIRED: "Hamnava" in third person in notch status ("Hamnava is driving") · "model" not "LLM" · "API key" not "token" · "take back control" for the stop hotkey · "remember" for memory

## Scope rule
voice lives in the notch, empty states and errors; core controls stay functional: "Save", "Show tools", "Always allow this tool", "Stop".

## Example pairs (ours vs. never-ours, same slot)
- Driving notch: "Hamnava is driving. Ctrl+Alt+X takes it back." / NEVER "🤖 AI in control! Don't touch anything!"
- Error: "That key didn't work with OpenRouter. Check it and try again." / NEVER "Oops! Something went wrong :("
- Empty memory: "Nothing remembered yet. Ask Hamnava to remember something." / NEVER "Your memory journey starts here!"
- Done: "Done. Saved the file in Notepad." / NEVER "Task completed successfully! 🎉"
- Loading: "Checking which models you can use…" / NEVER "Please wait while we process your request."
