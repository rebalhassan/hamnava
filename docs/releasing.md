# Releasing and auto-update

Installed copies of hamnava update themselves. There is no update server:
GitHub Actions builds signed installers, and a public GitHub release hosts
them along with the `latest.json` feed the app polls.

## Cut a release

1. On `main`, with nothing uncommitted, run `npm version patch` in
   `apps/hamnava-desktop`. It sets the new version in every file that holds
   it. Use `patch` for fixes (0.1.0 → 0.1.1), `minor` for features
   (0.1.0 → 0.2.0), or give an exact version.
2. Run the commit, tag and push commands it prints.
3. `.github/workflows/release.yml` builds the NSIS and MSI installers, signs
   them, and publishes them with `latest.json` to
   <https://github.com/rebalhassan/hamnava/releases>. With the Apple
   secrets set, the release also holds the macOS app (see [macOS](#macos)).

Running apps pick it up within six hours, and at the next launch.

## Build on your own PC

When GitHub Actions is not available, build the MSI locally, from
`apps/hamnava-desktop`:

`powershell -ExecutionPolicy Bypass -File scripts/build-msi.ps1`

It stops if a setting the app needs is missing. The MSI lands in
`target/release/bundle/msi`. It has no update signature, so it can be a first
install, but existing installs only update from the workflow's signed builds.

## What the app does

`src-tauri/src/updater.rs`, release builds only:

- 15 s after launch, then every 6 h, fetch
  `…/hamnava/releases/latest/download/latest.json`.
- If newer, download the installer and verify its signature against
  `plugins.updater.pubkey`. A bad signature is rejected.
- **Windows:** wait until the user has been inactive for 2 minutes (only the
  bare pet is showing: no chat bar, reply bubble, settings, permission, snip,
  canvas, or "Listening/Thinking" notch). Then shut down cleanly and run the
  installer in passive mode, which reopens hamnava on the new version.
  NSIS installs are per-user, so there is no UAC prompt. MSI installs are
  per-machine and will prompt.
- **macOS/Linux:** install in place on quit, and use it from the next launch.
  The release workflow does not build Linux.

## One-time setup

Secrets on `rebalhassan/hamnava` (Settings → Secrets → Actions):

| Secret | Value |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | contents of the updater private key |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | its password |

The signing key cannot be replaced without breaking updates for everyone
already installed: an app only accepts updates signed by the key whose public
half it shipped with. Keep the private key and password in a password manager.

## macOS

Apple silicon only, macOS 13 or later.

### Release secrets

A tag without `APPLE_CERTIFICATE` publishes Windows only. Once it is set, the
other five are required and a failed macOS build stops the whole release; fix
it and re-run the failed jobs. All six need a paid Apple Developer account:

| Secret | Where it comes from |
| --- | --- |
| `APPLE_CERTIFICATE` | A "Developer ID Application" certificate from developer.apple.com, exported from Keychain Access with its private key as a `.p12`, then `base64 -i cert.p12 \| pbcopy` |
| `APPLE_CERTIFICATE_PASSWORD` | the password you chose for that `.p12` export |
| `APPLE_SIGNING_IDENTITY` | the certificate's full name, `Developer ID Application: <name> (<team id>)`, as printed by `security find-identity -v -p codesigning` |
| `APPLE_ID` | the Apple Account email of the developer account |
| `APPLE_PASSWORD` | an app-specific password from account.apple.com (Sign-In and Security), not the account password |
| `APPLE_TEAM_ID` | the ten-character Team ID on developer.apple.com, under Membership details |

### Build on your own Mac

macOS ties the Screen Recording and Accessibility permissions to the app's
signature, so an unsigned build asks again after every rebuild. Create a
signing certificate once: in Keychain Access, open Certificate Assistant,
Create a Certificate, name it `Hamnava Dev` and choose type Code Signing.

Then, from `apps/hamnava-desktop`:

```bash
npm run tauri -- build --bundles app
./scripts/mac-dev-sign.sh ../../target/release/bundle/macos/Hamnava.app
```

This build is for your own Mac: it is not notarized, so other Macs block it.
