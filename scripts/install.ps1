# Builds a release and installs it to %LOCALAPPDATA%\Programs\RankedStats with a Start menu
# and a desktop shortcut (per user, no admin).
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
# cargo writes progress to stderr, which "Stop" would treat as a failure when it's redirected
try { $ErrorActionPreference = "Continue"; cargo build --release; if ($LASTEXITCODE) { throw "build failed" } } finally { $ErrorActionPreference = "Stop"; Pop-Location }
$dest = Join-Path $env:LOCALAPPDATA "Programs\RankedStats"
New-Item -ItemType Directory -Force $dest | Out-Null
Get-Process ranked-stats -ErrorAction SilentlyContinue | Stop-Process
Start-Sleep -Milliseconds 300
Copy-Item (Join-Path $root "target\release\ranked-stats.exe") $dest -Force
$exe = Join-Path $dest "ranked-stats.exe"
$shell = New-Object -ComObject WScript.Shell
foreach ($dir in @([Environment]::GetFolderPath("Programs"), [Environment]::GetFolderPath("Desktop"))) {
    $lnk = $shell.CreateShortcut((Join-Path $dir "Ranked Stats.lnk"))
    $lnk.TargetPath = $exe; $lnk.WorkingDirectory = $dest; $lnk.Save()
}
Write-Host "Installed to $dest"
