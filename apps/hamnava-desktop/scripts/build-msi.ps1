# Builds the Windows MSI on this PC, for when GitHub Actions is not available.
# See docs/releasing.md. Run from apps/hamnava-desktop:
#   powershell -ExecutionPolicy Bypass -File scripts/build-msi.ps1
$ErrorActionPreference = "Stop"

# These are compiled into the app. Missing ones silently turn features off.
$needed = "ORT_LIB_LOCATION", "HAMNAVA_POSTHOG_KEY", "HAMNAVA_SUPABASE_URL",
    "HAMNAVA_SUPABASE_ANON_KEY", "VITE_TURNSTILE_SITE_KEY"
$missing = $needed | Where-Object { -not [Environment]::GetEnvironmentVariable($_) }
if ($missing) { throw "Set these environment variables first: $($missing -join ', ')" }

& (Join-Path $PSScriptRoot "collect-runtime.ps1")
Push-Location (Join-Path $PSScriptRoot "..")
try {
    npm run tauri -- build --bundles msi --config src-tauri/tauri.release.conf.json
    if ($LASTEXITCODE -ne 0) { throw "the build failed" }
} finally {
    Pop-Location
}
