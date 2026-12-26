# hamnava — Design System v1 ("Clear Sky: Explorer's calm glass, the agent's mood under the notch")

*Source: /hone:design, 2026-11-11 (rev. same day: nav groups and placement rule match the first build). Hybrid of Ⅰ Sky Pane + Ⅲ Colorized (`design/hamnava-brand.html`, Ⅳ). User forks: "modern Aero" (not full Frutiger) · light panes in tinted chrome · one Explorer nav pane. Brief quote: "windows 7 liquid glass … a frosted glass notch which gets really wide when you ask … then in one smooth animation reduces to a point where it vanishes."*

**The rule:** Ⅰ Sky Pane owns every window: sky-glass chrome, opaque white panes, one Aero-blue accent, hairline groups. Ⅲ Colorized owns exactly one thing, the notch's **underglow**, which says who has the mouse (blue = listening, violet = thinking, ember = driving). Mood color never touches Settings, panels or cards. Glass is used for chrome and the notch only. Content is never translucent (Win7 practice: glass frame, opaque client area, per [Windows Aero](https://en.wikipedia.org/wiki/Windows_Aero) and [MS UX Guide: Window Frames](https://learn.microsoft.com/en-gb/windows/win32/uxguide/win-window-frames), accessed 2026-11-11).

## Product truth
Desktop pet + AI agent for Windows/KDE users who ask in a few seconds (hotkey/voice) about the screen they already have open. Register: friendly, clear, trustworthy, because it moves your mouse. Competitive set: ChatGPT desktop, Claude desktop, Copilot, Raycast AI, Shimeji/Desktop Goose. Category default to defect from: charcoal window + Inter + shadcn cards + blue-purple glow + black Dynamic-Island pill (today's `src/notch/notch.css:20`, `src/driving/driving.css:31`).

## Tokens (light only in v1; dark = token swap, not component swap, later)
`--sky-glass #9CC9EC` (title bars, notch tint, nav-pane top) · `--sky-glass-2 #C9E3F5` (right end of the title-bar gradient) · `--aero #2E7FD0` (the one accent: primary button, toggles on, focus ring, selected nav icon) · `--aero-hi #5AB0F2` (upper half of glossy buttons only) · `--pane #F7FAFC` (window background) · `--surface #FEFEFD` (groups, inputs; never pure white) · `--chrome #EEF3F8` (footer bar, nav pane base) · `--ink #0E2A44` (all text; no #000) · `--ink-2 #5B6878` (secondary text, row hints) · `--hair rgba(14,42,68,.10)` (all dividers, group outlines) · `--field-edge #AAB9C8` (input borders) · `--danger #C7422C` (close button, destructive text, error copy) · mood: `--mood-listen #2E8BE6` · `--mood-think #8A5BD6` · `--mood-drive #E0663A` (notch underglow + dot only).

## Type
Outfit 600 = window titles, pane headings (24px), notch text (14px); never below 14px, never in rows. Atkinson Hyperlegible 400/700 = all UI text (14px rows, 12.5px hints); chosen for legibility when glanced at mid-task. `ui-monospace` = hotkeys in `<kbd>` and API-key masks only. Fonts are self-hosted via `@fontsource/*` (CSP `style-src 'self'`, `tauri.conf.json:15`); no Google CDN in the app.

## Signature components
**Window shell:** no in-app title bar; "Hamnava" in Outfit 600 15px heads the 200px nav pane (`linear-gradient(#EAF3FA, --pane)`, right hairline). Content pane padding 28px 32px, content max-width 640px. 56px footer (`--chrome`, top hairline) holding Cancel + Save right-aligned and status text left.
**Nav pane (replaces Settings/Memory/Conversations tabs + section sidebar):** groups Assistant (Model, Voice input, Voice output, Prompt) · Pet (Pet: appearance + hotkeys) · Agent (Tools: MCP + approvals) · Library (Memory, Conversations). Group label 11px uppercase `--ink-2`, letter-spacing .08em. Item 32px, radius 6, 18px glossy-blue icon chip. Hover `#EDF5FC`. Selected `linear-gradient(#E3F1FC,#CDE6FA)` + inset 1px `#8EC1EA`. Focus: 2px `--aero` ring.
**Setting group:** `--surface`, radius 10, outline `0 0 0 1px --hair`, no shadow. Rows min 48px, padding 12px 16px, label left (hint below in 12.5px `--ink-2`), control right (150px min). 18px between groups. A pane has at most 3 groups above the fold.
**Buttons:** 32px tall, radius 6, padding 0 18px, Atkinson 700 13.5px. Primary = `linear-gradient(--aero-hi 0 50%, --aero 50%)` + 1px `#1F5F9E` edge + 1px inset top highlight `rgba(255,255,255,.6)`. Secondary = `linear-gradient(#FBFDFF 0 50%, #E4ECF3 50%)` + 1px `#9AAEC2`. Destructive = `--danger` text on secondary, never filled. Press = gradient halves swap, 80ms.
**Notch (the frosted glass notch):** hangs flush from the top edge, centred on the active monitor. Fill smoked sky glass `linear-gradient(rgba(70,104,138,.78) 0 48%, rgba(14,42,68,.82) 52%)` (darkened on user request 2026-11-11) + `backdrop-filter: blur(14px) saturate(160%)`. 1px `rgba(255,255,255,.35)` edge (no top edge) + `0 0 0 1px rgba(16,48,77,.2)`. Underglow `0 10px 28px -8px var(--mood)`. Height 46px, bottom radius 24px, text `#F2F7FC` Outfit 600 14px. Widths: bead 14px · asking 300px · working up to `min(560px, 100vw-16px)`. 10px mood dot. Prompt/confirm cards use the same fill but grow vertically.

## Material rules
1. Glass (blur + highlight band) on title bars and the notch only; panes, groups, cards and the chat are opaque.
2. The Aero highlight band (a hard 50% gradient stop) appears on primary/secondary buttons, chat bubbles (user = gold `#FFD45E`/`#E9A90F`, Hamnava = Aero blue) and the notch. Nowhere else.
3. One shadow per floating surface: windows `0 16px 40px rgba(20,60,100,.28)`, notch = underglow only. Groups and rows never carry shadows.
4. Mood color appears only in the notch underglow + dot and the driving vignette. Never as fills, text or borders elsewhere.
5. Rotation budget 0° everywhere. The pet sprite is the only playful object.
6. Banned: dark charcoal panels, purple/blue gradient glows, inner shadows on content, glass on content panes, emoji in UI, Inter, pure #FFF/#000, a second accent hue.
7. Spacing scale 4/8/12/16/18/24/28/32 only. Page side gutter is never under 24px in Settings.

## Motion (named moves)
**STRETCH** (signature): bead → asking width when a question is sent. 420ms `cubic-bezier(.32,.72,0,1)` on width/height/radius together; text fades in at +120ms over 180ms.
**WIDEN**: asking → working width when a plan uses computer-use tools. 360ms, same curve; underglow crossfades blue→ember over 600ms (registered `@property --mood`).
**FOLD** (the exit): on Idle, text fades out 120ms, then width/height shrink to a 14px bead over 380ms `cubic-bezier(.4,0,.2,1)`, then the bead scales to 0 and fades over 160ms. One continuous motion; the window hides only after `animationend`.
**MOOD SHIFT**: listen↔think↔drive changes the underglow color only, 600ms ease. Shape doesn't change.
**PANE SWAP**: nav selection crossfades the content pane, 140ms ease-out in. No slide.
`prefers-reduced-motion`: STRETCH/WIDEN/FOLD become 120ms opacity fades. The vignette is static.

## Copy rules
Controls stay functional ("Save", "Show tools", "Always allow this tool"). Voice lives in the notch, empty states and errors. Errors name the thing and the fix. Full spec: `design/VOICE.md`.

## Screen inventory (14)
Welcome / first run★ (`onboarding`,`states`) · Settings shell + nav pane (`navigation-shell`,`settings-account`) · Model & provider★ (`settings-account`,`forms`,`states`) · Voice input (`settings-account`,`forms`,`states`) · Voice output (`settings-account`,`forms`) · Prompt (`forms`) · Pet + hotkeys (`settings-account`,`forms`,`microcopy`) · Tools: MCP + approvals (`forms`,`states`,`microcopy`) · Memory (`states`,`dashboards`) · Conversations (`navigation-shell`,`states`) · Notch status★ (listening/thinking/driving, `motion`,`states`) · Notch prompt: confirm/question/permission (`user-flows`,`microcopy`) · Pet chat bar (`forms`,`microcopy`) · Snip/Draw overlays (`user-flows`,`motion`).
(★ = funnel-critical: Welcome, Model & provider, Notch status.)
Placement rule: notch windows are sized and positioned before `show()` and placed again after it, because on GNOME `windows::place` can only move a mapped window (`src-tauri/src/windows/mod.rs:136`).
