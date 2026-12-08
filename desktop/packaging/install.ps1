# Installs TransliterationLM for the current user and starts it at login.
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$dest = Join-Path $env:LOCALAPPDATA "TransliterationLM"
New-Item -ItemType Directory -Force -Path (Join-Path $dest "data") | Out-Null
Copy-Item (Join-Path $here "tlm-desktop.exe") $dest -Force
Copy-Item (Join-Path $here "tlm.exe") $dest -Force
Copy-Item (Join-Path $here "data\*") (Join-Path $dest "data") -Force
& (Join-Path $dest "tlm-desktop.exe") --install
Start-Process (Join-Path $dest "tlm-desktop.exe")
Write-Host "Installed to $dest and started."
