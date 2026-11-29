# vice-runtime : copie des sauvegardes, fermeture d'un jeu déjà ouvert, puis lancement en Series X 1440p
# avec DLSS et génération d'images x2 (réglages mesurés sur RTX 4060 Ti 16 Go, Ryzen 5 7500F, 32 Go).
#
# Usage :
#   powershell -ExecutionPolicy Bypass -File launchers\vice-play.ps1 -Game 'D:\dump\game_scarlett_master.exe'
#   (ou la variable d'environnement VICE_GAME)
#   -Plus 'VICTORY_A=1,VICTORY_B=2' : réglages en plus ; -Preload : précharge les pipelines ; -Diag : build diag
#
# Le jeu doit être TON propre dump, fait depuis TA console. Aucun fichier du jeu n'est fourni ici.
param([string]$Game = $env:VICE_GAME, [string]$Plus = '', [switch]$SansFermer, [switch]$Preload, [switch]$Diag)
if (-not $Game -or -not (Test-Path $Game)) { "donne le chemin de game_scarlett_master.exe : -Game '...' ou `$env:VICE_GAME"; exit 1 }
$repo = Split-Path $PSScriptRoot -Parent
$saves = Join-Path $env:LOCALAPPDATA 'victory\data\7952987A\saves'
if (Test-Path $saves) {
    $copie = Join-Path $env:USERPROFILE ('Documents\vice-runtime\sauvegardes\' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
    New-Item -ItemType Directory -Force $copie | Out-Null
    Copy-Item -Path (Join-Path $saves '*') -Destination $copie -Recurse -Force
    "sauvegardes copiées : $copie ($((Get-ChildItem $copie -Recurse -File).Count) fichiers)"
}
$p = Get-Process victory -ErrorAction SilentlyContinue
if ($p -and -not $SansFermer) {
    foreach ($q in $p) { [void]$q.CloseMainWindow(); [void]$q.WaitForExit(20000) }
    Get-Process victory -ErrorAction SilentlyContinue | Stop-Process -Force
}
if (Get-Process victory -ErrorAction SilentlyContinue) { 'un jeu tourne encore : rien lancé'; exit 1 }
# Réglages de base (voir docs/rtx4060ti-16go.md) ; -Plus les complète ou les remplace.
$base = 'VICTORY_LOG=info,VICTORY_AMBIENT=1.2,VICTORY_FRAMEGEN=1,VICTORY_FRAMEGEN_X=2,VICTORY_TEXTURE_ROOM_PERCENT=76,' +
        'VICTORY_SUBMIT_FRAMES=2,VICTORY_SUBMIT_DEPTH=128,VICTORY_LEVELS_ON_DEMAND=1,VICTORY_PAGE_WRITES=1,' +
        'VICTORY_TEXTURE_CATCHUP=1,VICTORY_TEXTURE_STAGE_MS=16,VICTORY_DYNAMIC_SLOTS=524288,VICTORY_FRAMEGEN_WAITABLE=1,' +
        'VICTORY_WATER_LIGHT=0'
$all = [ordered]@{}
foreach ($kv in (($base + ',' + $Plus) -split ',' | Where-Object { $_ -match '=' })) { $k, $v = $kv.Trim() -split '=', 2; $all[$k] = $v }
$more = ($all.Keys | ForEach-Object { "'$_'='$($all[$_])'" }) -join '; '
if ($Preload) { $env:VICTORY_PRELOAD = '1' }
$cmd = "`$Host.UI.RawUI.WindowTitle = 'vice-runtime'; & '$repo\scripts\play-foxhound.ps1' -Exe '$Game' -More @{$more}$(if ($Diag) { ' -Build diag' })"
$c = Start-Process powershell -ArgumentList @('-NoExit', '-ExecutionPolicy', 'Bypass', '-Command', $cmd) -PassThru
"lancé : console $($c.Id) ; journal dans $env:LOCALAPPDATA\victory\logs\"
