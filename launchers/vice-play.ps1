# vice-runtime : lance le build source ou le paquet Windows precompile.
#
# Usage :
#   .\vice-play.ps1
#   .\vice-play.ps1 -Game 'D:\dump\game_scarlett_master.exe'
#   .\vice-play.ps1 -Preload
#   .\vice-play.ps1 -Plus 'VICTORY_A=1,VICTORY_B=2'
[CmdletBinding()]
param(
    [string]$Game = $env:VICE_GAME,
    [string]$Plus = '',
    [switch]$SansFermer,
    [switch]$Preload,
    [switch]$Diag,
    [switch]$DryRun,
    [switch]$NoPersist,
    [switch]$NoDialog
)

$ErrorActionPreference = 'Stop'

function Resolve-GameExecutable {
    param([string]$Candidate, [string[]]$Nearby, [switch]$DisableDialog)

    $tries = [Collections.Generic.List[string]]::new()
    if ($Candidate) { $tries.Add([Environment]::ExpandEnvironmentVariables($Candidate.Trim('"'))) }
    foreach ($path in $Nearby) { if ($path) { $tries.Add($path) } }

    foreach ($path in $tries) {
        $picked = $path
        if (Test-Path -LiteralPath $picked -PathType Container) {
            $picked = Join-Path $picked 'game_scarlett_master.exe'
        }
        if (Test-Path -LiteralPath $picked -PathType Leaf) {
            if ([IO.Path]::GetFileName($picked) -ne 'game_scarlett_master.exe') { continue }
            return (Resolve-Path -LiteralPath $picked).ProviderPath
        }
    }

    if (-not $DisableDialog) {
        try {
            Add-Type -AssemblyName System.Windows.Forms
            $dialog = [Windows.Forms.OpenFileDialog]::new()
            $dialog.Title = 'Choisis game_scarlett_master.exe dans ton propre dump'
            $dialog.Filter = 'Executable du jeu (game_scarlett_master.exe)|game_scarlett_master.exe'
            $dialog.CheckFileExists = $true
            $dialog.Multiselect = $false
            if ($dialog.ShowDialog() -eq [Windows.Forms.DialogResult]::OK) {
                return (Resolve-Path -LiteralPath $dialog.FileName).ProviderPath
            }
        } catch {
            Write-Warning "Le selecteur Windows n'a pas pu s'ouvrir : $($_.Exception.Message)"
        }
    }

    throw "game_scarlett_master.exe introuvable. Relance JOUER.bat et selectionne le fichier de ton propre dump."
}

function Find-StandaloneRuntime {
    param([string]$LauncherDir, [string]$Repository, [switch]$Diagnostics)

    $profile = if ($Diagnostics) { 'diag' } else { 'release' }
    $candidates = @(
        (Join-Path $LauncherDir 'victory.exe'),
        (Join-Path $Repository 'victory.exe'),
        (Join-Path $Repository "target\$profile\victory.exe")
    )
    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            return (Resolve-Path -LiteralPath $candidate).ProviderPath
        }
    }
    return $null
}

$launcherDir = $PSScriptRoot
$repo = Split-Path $launcherDir -Parent
$nearbyGames = @(
    (Join-Path $launcherDir 'game_scarlett_master.exe'),
    (Join-Path $repo 'game_scarlett_master.exe'),
    (Join-Path (Get-Location).Path 'game_scarlett_master.exe')
)
$Game = Resolve-GameExecutable -Candidate $Game -Nearby $nearbyGames -DisableDialog:$NoDialog
$env:VICE_GAME = $Game
if (-not $NoPersist) {
    [Environment]::SetEnvironmentVariable('VICE_GAME', $Game, [EnvironmentVariableTarget]::User)
}

$base = 'VICTORY_LOG=info,VICTORY_AMBIENT=1.2,VICTORY_FRAMEGEN=1,VICTORY_FRAMEGEN_X=2,VICTORY_TEXTURE_ROOM_PERCENT=76,' +
        'VICTORY_SUBMIT_FRAMES=2,VICTORY_SUBMIT_DEPTH=128,VICTORY_LEVELS_ON_DEMAND=1,VICTORY_PAGE_WRITES=1,' +
        'VICTORY_TEXTURE_CATCHUP=1,VICTORY_TEXTURE_STAGE_MS=16,VICTORY_DYNAMIC_SLOTS=524288,VICTORY_FRAMEGEN_WAITABLE=1,' +
        'VICTORY_WATER_LIGHT=0'
$settings = [ordered]@{}
foreach ($entry in (($base + ',' + $Plus) -split ',')) {
    if ($entry -notmatch '^\s*(VICTORY_[A-Z0-9_]+)=(.*)$') { continue }
    $settings[$Matches[1]] = $Matches[2].Trim()
}

$runtime = Find-StandaloneRuntime -LauncherDir $launcherDir -Repository $repo -Diagnostics:$Diag
$sourceLauncher = Join-Path $repo 'scripts\play-foxhound.ps1'
$mode = if ($runtime) { 'standalone' } elseif (Test-Path -LiteralPath $sourceLauncher) { 'source' } else { 'missing' }

if ($DryRun) {
    "MODE=$mode"
    "GAME=$Game"
    "RUNTIME=$runtime"
    "PRELOAD=$([int][bool]$Preload)"
    "PERSISTED=$([int](-not $NoPersist))"
    if ($mode -eq 'missing') { exit 2 }
    exit 0
}

if ($mode -eq 'missing') {
    throw 'victory.exe manque. Telecharge le ZIP de la derniere Release, extrais-le entierement, puis relance JOUER.bat.'
}

$saves = Join-Path $env:LOCALAPPDATA 'victory\data\7952987A\saves'
if (Test-Path -LiteralPath $saves) {
    $backup = Join-Path $env:USERPROFILE ('Documents\vice-runtime\sauvegardes\' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
    New-Item -ItemType Directory -Force -Path $backup | Out-Null
    Copy-Item -Path (Join-Path $saves '*') -Destination $backup -Recurse -Force
    "Sauvegardes copiees : $backup ($((Get-ChildItem $backup -Recurse -File).Count) fichiers)"
}

$running = Get-Process victory -ErrorAction SilentlyContinue
if ($running -and -not $SansFermer) {
    foreach ($process in $running) {
        [void]$process.CloseMainWindow()
        [void]$process.WaitForExit(20000)
    }
    Get-Process victory -ErrorAction SilentlyContinue | Stop-Process -Force
}
if (Get-Process victory -ErrorAction SilentlyContinue) {
    throw 'Une autre instance de Victory tourne encore : rien de nouveau n a ete lance.'
}

if ($mode -eq 'source') {
    $sourceArgs = @{ Exe = $Game; More = $settings; Preload = $Preload }
    if ($Diag) { $sourceArgs.Build = 'diag' }
    & $sourceLauncher @sourceArgs
    exit $LASTEXITCODE
}

foreach ($key in $settings.Keys) { Set-Item -LiteralPath "Env:$key" -Value $settings[$key] }
$settingsFile = Join-Path $launcherDir 'victory-settings.txt'
$env:VICTORY_MENU_FILE = $settingsFile
$natives = Join-Path $launcherDir 'victory-natives.txt'
if (Test-Path -LiteralPath $natives) { $env:VICTORY_MODS_NATIVES = $natives }

Write-Host "Jeu     : $Game"
Write-Host "Runtime : $runtime"
Write-Host "Reglages: $settingsFile"

if ($Preload) {
    Write-Host 'Prechargement des pipelines (30 a 40 minutes au premier passage)...'
    & $runtime preload ([IO.Path]::GetDirectoryName($Game))
    if ($LASTEXITCODE -ne 0) { throw "Le prechargement a echoue avec le code $LASTEXITCODE." }
}

& $runtime run $Game --console series-x --execute
exit $LASTEXITCODE
