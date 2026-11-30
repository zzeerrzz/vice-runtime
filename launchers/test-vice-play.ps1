$ErrorActionPreference = 'Stop'
$temp = Join-Path ([IO.Path]::GetTempPath()) ('vice-launcher-' + [Guid]::NewGuid().ToString('N'))

try {
    New-Item -ItemType Directory -Path $temp | Out-Null
    $gameDir = Join-Path $temp 'game'
    New-Item -ItemType Directory -Path $gameDir | Out-Null
    $game = Join-Path $gameDir 'game_scarlett_master.exe'
    New-Item -ItemType File -Path $game | Out-Null

    $sourceRoot = Join-Path $temp 'source'
    $sourceLaunchers = Join-Path $sourceRoot 'launchers'
    $sourceScripts = Join-Path $sourceRoot 'scripts'
    New-Item -ItemType Directory -Path $sourceLaunchers,$sourceScripts | Out-Null
    Copy-Item (Join-Path $PSScriptRoot 'vice-play.ps1') $sourceLaunchers
    New-Item -ItemType File -Path (Join-Path $sourceScripts 'play-foxhound.ps1') | Out-Null
    $sourceOutput = & powershell -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $sourceLaunchers 'vice-play.ps1') -Game $game -DryRun -NoPersist -NoDialog 2>&1
    if ($LASTEXITCODE -ne 0) { throw "Le test source a echoue : $sourceOutput" }
    if ($sourceOutput -notcontains 'MODE=source') { throw "Mode source absent : $sourceOutput" }
    if ($sourceOutput -notcontains "GAME=$game") { throw "Chemin du jeu absent : $sourceOutput" }

    $package = Join-Path $temp 'package'
    New-Item -ItemType Directory -Path $package | Out-Null
    Copy-Item (Join-Path $PSScriptRoot 'vice-play.ps1') $package
    New-Item -ItemType File -Path (Join-Path $package 'victory.exe') | Out-Null
    $packageOutput = & powershell -NoLogo -NoProfile -ExecutionPolicy Bypass -File (Join-Path $package 'vice-play.ps1') -Game $game -DryRun -NoPersist -NoDialog -Preload 2>&1
    if ($LASTEXITCODE -ne 0) { throw "Le test du paquet a echoue : $packageOutput" }
    if ($packageOutput -notcontains 'MODE=standalone') { throw "Mode standalone absent : $packageOutput" }
    if ($packageOutput -notcontains 'PRELOAD=1') { throw "Option Preload absente : $packageOutput" }

    'OK - lanceur source et paquet Windows'
} finally {
    Remove-Item -LiteralPath $temp -Recurse -Force -ErrorAction SilentlyContinue
}
