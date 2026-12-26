# Puts the DLLs a clean Windows PC lacks into src-tauri/runtime, and writes
# the config that installs them next to the app. Used by build-msi.ps1 and
# .github/workflows/release.yml.
$ErrorActionPreference = "Stop"
$tauri = (Resolve-Path (Join-Path $PSScriptRoot "..\src-tauri")).Path
$runtime = Join-Path $tauri "runtime"
New-Item -ItemType Directory -Force $runtime | Out-Null

# Beside the exe, so Windows' older System32 copy is never loaded.
$onnx = Get-ChildItem $env:ORT_LIB_LOCATION -Recurse -Filter onnxruntime.dll | Select-Object -First 1
if (-not $onnx) { throw "no onnxruntime.dll under ORT_LIB_LOCATION ($env:ORT_LIB_LOCATION)" }
Copy-Item $onnx.FullName $runtime

# The app and onnxruntime.dll need the Visual C++ runtime.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$studio = & $vswhere -latest -products * -property installationPath
$crt = Get-ChildItem "$studio\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT" -Directory |
    Sort-Object { [version]$_.Parent.Parent.Name } | Select-Object -Last 1
if (-not $crt) { throw "no Visual C++ runtime found in Visual Studio" }
foreach ($dll in "msvcp140.dll", "msvcp140_1.dll", "vcruntime140.dll", "vcruntime140_1.dll") {
    Copy-Item (Join-Path $crt.FullName $dll) $runtime
}

$resources = @{}
Get-ChildItem $runtime -Filter *.dll | ForEach-Object { $resources["runtime/$($_.Name)"] = "./" }
$config = @{ bundle = @{ resources = $resources } } | ConvertTo-Json -Depth 5
# No BOM: Tauri's JSON parser rejects one.
[IO.File]::WriteAllText((Join-Path $tauri "tauri.release.conf.json"), $config)
Write-Output "Bundling: $((Get-ChildItem $runtime -Filter *.dll).Name -join ', ')"
