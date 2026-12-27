# Windows has its own, older onnxruntime.dll in System32 and prefers it to PATH.
# Cargo 1.100+ gives each test its own folder, so put the right DLL in those.
# Run after `cargo test --no-run`; needs ORT_LIB_LOCATION set to the lib folder.
$ErrorActionPreference = "Stop"
$dll = Join-Path $env:ORT_LIB_LOCATION "onnxruntime.dll"
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
$folders = Get-ChildItem "$target/debug/build/hamnava*/*/out/*.exe" | ForEach-Object DirectoryName | Sort-Object -Unique
if (-not $folders) { throw "no test programs under $target/debug/build" }
$folders | ForEach-Object { Copy-Item $dll $_ -Force }
Write-Output "copied onnxruntime.dll to $(@($folders).Count) folders"
