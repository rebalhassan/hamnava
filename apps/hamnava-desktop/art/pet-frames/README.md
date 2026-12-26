# Pet poses

Original JPEGs are kept unchanged. `processed/` contains transparent 192×192
previews with aligned faces. Idle uses `idle1.jpeg`; its processed frame is also
saved as `public/pet/idle.png` for the fallback.

Rebuild the sheet from the repository root (Python + Pillow required):

```sh
python apps/hamnava-desktop/scripts/build_pet_sheet.py
cd apps/hamnava-desktop
python -m unittest discover -s scripts -p 'test_pet_sheet.py'
```

The output is `public/pet/states.png`, five 192×192 cells in this order:
idle, listening, thinking, working, speaking. Keep this order synchronized
with `PET_POSES` in `src/pet/petPose.ts`.

The background remover flood-fills near-black pixels from the image edges,
preserving enclosed dark details. Source-specific face anchors and scales are
in the build script; update them if you replace the original artwork.

Runtime poses come from actor `core-event` broadcasts and existing voice/TTS
activity. Recording takes priority over playback, then transcription, then
actor state. Agent planning shows thinking; observing/executing shows working;
waiting for user input, paused, done, and idle show idle. These are static poses,
not multi-frame animations. No model requests or polling are added.
