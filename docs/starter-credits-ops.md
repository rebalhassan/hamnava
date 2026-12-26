# Starter credits — operations

## Deploy (Free tier, building and testing)

Deployment and billing changes are operator actions; the implementation does not perform them.

1. Install the Supabase CLI (local validation used `npx --yes supabase@2.121.0`) and Deno 2.
2. `supabase link --project-ref <ref>` and `supabase db push`.
3. Dashboard → Auth → Email: enable **Confirm email**. A password signup must not create a verified session before the user proves email ownership.
4. Dashboard → Auth → Email templates: use `supabase/templates/otp.html` for **Confirm signup** and **Magic Link**. Both emails contain a six-digit code, never a sign-in link. Set OTP expiry to 600 seconds and OTP length to 6.
5. Dashboard → Auth → Attack protection: enable Turnstile using the Cloudflare secret. Register the actual release hostnames/origins and review Auth rate limits (4 emails/hour; 30 sign-in attempts and verifications per 5 minutes; 150 refreshes per 5 minutes).
6. Set the proxy secrets (run it yourself so keys never land in shared logs; `supabase/functions/.env.example` lists them all):
   - Chat/agent: `ANTHROPIC_API_KEY`, `CREDITS_MODEL`, `CREDITS_INPUT_MICROS_PER_MTOK`, `CREDITS_OUTPUT_MICROS_PER_MTOK`, `CREDITS_MAX_TOKENS=16000` (1–64000; 4096 truncates agent tool calls that write whole programs such as 3D scenes).
   - Vision (any request with a screenshot): `CREDITS_VISION_MODEL`, `CREDITS_VISION_INPUT_MICROS_PER_MTOK`, `CREDITS_VISION_OUTPUT_MICROS_PER_MTOK`.
   - Voice: `ELEVENLABS_API_KEY`, `CREDITS_VOICE_ID`, `CREDITS_VOICE_MODEL`, `CREDITS_VOICE_MICROS_PER_KCHAR` (USD per 1,000 characters × 1,000,000).
   - Web search: `TAVILY_API_KEY`, `SEARCH_PRICE_MICRO_USD` (flat, USD per search × 1,000,000). A search that Tavily fails is refunded in full. Apply migration `20261218000000_credits_search.sql` first: it admits the `search` reservation kind (30 a minute, 2 open at once).
   The function refuses to start if any of these is missing or a price is not a positive integer.
7. `supabase functions deploy proxy`. Keep gateway JWT verification enabled for compatible signing keys; the function independently verifies the user with Auth and requires a verified email. Verify compatibility with the hosted project's actual signing keys before launch.
8. Build with `HAMNAVA_SUPABASE_URL=https://<ref>.supabase.co HAMNAVA_SUPABASE_ANON_KEY=<public anon key> VITE_TURNSTILE_SITE_KEY=<public site key>`.

Only the project URL, public anon key, and public captcha site key belong in a desktop build. Never embed a service-role key, provider key, or Turnstile secret. Session tokens stay in the native OS keyring and are never returned to JavaScript.

Choose currently supported low-cost Anthropic models; the vision model must accept images; the example model identifier is not a pricing or availability guarantee. Prices are **integer micro-USD per million tokens**: multiply the published USD/MTok rate by 1,000,000. Invalid or zero rates fail startup. Review prices and token caps together whenever changing the model. Voice is billed per Unicode code point of reply text (ceil to the next micro-USD); one server-chosen voice and model serve every credits user, and the client sends only the text. A voice reply is charged in full at its first audio byte, so a stream cut short later is never left as an open hold. The proxy streams at playback speed, so one reply lives as long as its audio: a 4,000-character reply runs about 4.5 minutes. That fits Pro's 400-second edge-function wall clock but not the Free tier's 150 seconds, where replies over roughly 2,000 characters are cut off and still charged.

## Local verification

`supabase/config.toml` disables captcha only for local testing. Hosted captcha must be enabled separately. Rootless Podman can be used with its Docker-compatible socket in `DOCKER_HOST`; no privileged Docker access is required. Optional analytics, realtime, studio, and storage services are not needed for these tests.

```bash
supabase start
supabase test db
eval "$(supabase status -o env)"
export API_URL ANON_KEY SERVICE_ROLE_KEY MAILPIT_URL
# Legacy CLI versions call the email UI INBUCKET_URL; Mailpit is on port 54324.
export MAILPIT_URL=${MAILPIT_URL:-http://127.0.0.1:54324}
deno test --allow-net --allow-env --config supabase/tests/deno.json supabase/tests/credits_concurrency.test.ts
deno test --config supabase/functions/proxy/deno.json supabase/functions/proxy/
cargo test -p hamnava-account --test local_supabase -- --ignored
cargo test --workspace --all-features
cargo test --workspace --no-default-features
cargo clippy --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
cd apps/hamnava-desktop && npm test -- --maxWorkers=2 && npm run build
```

For a live model smoke test, populate the git-ignored `supabase/functions/.env` from `.env.example`, then `supabase functions serve proxy --env-file supabase/functions/.env`. Sign in with the Mailpit code, switch on starter credits, and send a short chat. Check that SSE ends with `message_stop` and the reservation settles with `0 < charged_micros <= reserved_micros`. Never put bearer tokens in logs, screenshots, or shared shell history.

## Launch gate — all must be true before real users get credits

- [ ] Dependency audit passes. Current baseline advisories require separate remediation before merge/release: `ammonia 4.2.0` (RUSTSEC-2021-0157/0158; patched in 4.2.3) and `rustls 0.23.45` (RUSTSEC-2026-0346/0347/0348/0349; patched in 0.23.46). These versions predate this feature and were not updated here.
- [ ] Project on **Pro** (backups, no Free-tier pausing, adequate log retention).
- [ ] Spend cap **on** — Billing → Cost control.
- [ ] Custom SMTP configured; the default sender is not suitable for public signup.
- [ ] Email confirmation is required, both email templates are code-only, and unverified password signup receives no session or credits.
- [ ] Captcha enabled and successfully verified in **release builds on Windows and Linux**. The embedded widget is provisional until this spike passes. If a release origin fails, implement and validate the plan's hosted-page/native-navigation fallback before enabling credits for users.
- [ ] Hosted JWT signing-key compatibility tested with the deployed gateway and valid, expired, missing, and revoked sessions.
- [ ] Auth rate limits reviewed; local captcha bypass is not enabled on the hosted project.
- [ ] Proxy text, vision and voice models and prices verified against the providers' current pricing pages; a real streamed request was metered and settled.
- [ ] A real voice request was metered and settled (`kind = 'voice'`, `characters` set, `0 < charged_micros <= reserved_micros`), and Stop mid-voice charged it once.
- [ ] Sign in → toggle on → $2.00 grant → chat + spoken reply → reduced balance → sign out (voice stops, own setup returns) tested end to end, including refresh rejection and Stop mid-stream.
- [ ] The proxy's Anthropic workspace and ElevenLabs account each have an independent monthly spend limit no greater than the amount the operator is willing to lose.
- [ ] Monitoring queries saved and reviewed at least weekly: `select sum(balance_micros) from public.credit_accounts` , `select count(*) from public.credit_reservations where settled_at is null and created_at < now() - interval '10 minutes'` and `select kind, count(*), sum(charged_micros) from public.credit_reservations where created_at > now() - interval '7 days' group by kind`.

## Credit holds and incident handling

Balances and grants are server-only. The starter grant is $2.00, one pool shared by chat, vision and voice, once per normalized email, even after account deletion; Gmail dots/aliases and plus tags are folded. Clients cannot reserve, settle, or write ledger tables.

An interrupted or unknown-usage stream keeps its full reservation. Settlement is idempotent. A failed settlement leaves a fully charged open hold; investigate using reservation IDs, not message contents or tokens. A hold counts toward the per-kind two-open limit (chat 2 open / 20 per minute; voice 2 open / 60 per minute) for 15 minutes, so an abandoned one does not lock the user out. Do not automatically refund them: upstream usage may already have been billed. Only a privileged operator should settle a verified abandoned reservation.

The proxy admits Hamnava's text and at most one inline screenshot per request, not documents, remote-image URLs, server tools, or premium prompt caching. Each screenshot reserves an additional 2,000 input-token allowance because compressed image bytes do not bound vision tokens. Keep this allowance aligned with the configured model's image preprocessing limits; validate a model change before deployment. Large screenshots can be refused while a small balance remains because reservations are conservative. The client must never switch silently to the user's paid API or ElevenLabs key; switching back requires disabling starter credits. There is no disclosure step: the Settings toggle is the only switch.
