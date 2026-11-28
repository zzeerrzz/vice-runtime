# RTX 4060 Ti 16 Go (PCIe 4.0 x8), Ryzen 5 7500F, 32 Go : les réglages mesurés le 27/11/2026
# (docs/rtx4060ti-16go.md), par-dessus le lanceur du fork (play-foxhound.ps1 : Series X 2560x1440, DLSS Quality).
#
#   .\scripts\play-rtx4060ti.ps1 -Exe 'D:\MaCopie\game_scarlett_master.exe'
#   .\scripts\play-rtx4060ti.ps1 -Exe ... -SansGeneration          sans génération d'images
#   .\scripts\play-rtx4060ti.ps1 -Exe ... -Plus @{VICTORY_AMBIENT='1'}   ajouter ou changer un réglage
#
# Avant le lancement, les sauvegardes (%LOCALAPPDATA%\victory\data\7952987A\saves) sont copiées dans
# %LOCALAPPDATA%\victory\sauvegardes\<date-heure>. Le DLSS demande les fichiers d'NVIDIA (Get-NVIDIA-DLSS.cmd).
param(
    [Parameter(Mandatory)][string]$Exe,
    [switch]$SansGeneration,
    [hashtable]$Plus = @{}
)
$saves = Join-Path $env:LOCALAPPDATA 'victory\data\7952987A\saves'
if (Test-Path $saves) {
    $copie = Join-Path $env:LOCALAPPDATA ('victory\sauvegardes\' + (Get-Date -Format 'yyyyMMdd-HHmmss'))
    New-Item -ItemType Directory -Force $copie | Out-Null
    Copy-Item -Path (Join-Path $saves '*') -Destination $copie -Recurse -Force
    Write-Host "Sauvegardes copiées dans $copie"
}
$more = @{
    # Le titre prépare l'image suivante pendant que la carte dessine la précédente. Avec 1 (défaut), il restait
    # bloqué 32 ms par image à ses présentations ; avec 2, 0 ms, et 10,4 -> 12,8 images calculées par seconde.
    # Une image de latence en plus. Environ 38 soumissions par image : la file passe de 64 à 128.
    VICTORY_SUBMIT_FRAMES = '2'; VICTORY_SUBMIT_DEPTH = '128'
    # Lumière d'appoint plus forte que 0,8 : les zones à l'ombre étaient jugées trop noires.
    VICTORY_AMBIENT = '1.2'
    # La carte atteignait sa limite logicielle de 80 % en déplacement : les nouvelles textures attendaient et
    # le visage pouvait rester sans sa copie hôte. Les grosses textures ne réservent maintenant que les mipmaps
    # réellement détenues par le titre (environ 3 Go économisés dans les mesures foxhound).
    VICTORY_LEVELS_ON_DEMAND = '1'
    # Le framegen a besoin d'une marge stable : 84 % a poussé le run à 14,95/16,38 Go et 126,9 ms/image.
    # À 80 %, les nouvelles textures attendent parfois, mais le pilote ne commence pas à paginer la scène.
    VICTORY_TEXTURE_ROOM_PERCENT = '80'
    # DirectStorage remplit des pages physiques sans faire fauter les vues du titre. Réveiller aussi les slots
    # de textures du monde touchés par ces écritures évite qu'une façade ou un panneau conserve aléatoirement
    # la copie noire/précédente jusqu'au prochain contrôle d'empreinte (4, 12, 40... images plus tard).
    VICTORY_PAGE_WRITES = '1'
    # Un passage ordinaire consacre 8 ms au streaming. Avec au moins 1024 textures en retard, le rattrapage
    # monte temporairement à 24 ms, assez pour vider la file sans les pointes de 48 ms du budget précédent.
    VICTORY_TEXTURE_CATCHUP = '1'; VICTORY_TEXTURE_STAGE_MS = '8'
    # NVIDIA limite le tas visible à 1 000 000 de vues. Les 262 144 slots dynamiques par défaut se vidaient
    # dans le monde et chaque table refusée supprimait un draw. Le code plafonne cette demande à la moitié du tas.
    VICTORY_DYNAMIC_SLOTS = '524288'
    # Streamline cadence lui-même les images générées ; ce drapeau évite que Present bloque le fil de soumission.
    # Sur la RTX 4090 de la PR 86 : 45,7 -> 3,0 ms dans Present et 14,0 -> 26,5 FPS natifs.
    VICTORY_FRAMEGEN_WAITABLE = '1'
}
foreach ($k in $Plus.Keys) { $more[$k] = $Plus[$k] }
$launch = @{ Exe = $Exe; More = $more }
# Génération d'images DLSS x2 (RTX 40) : environ 2 images affichées par image calculée ; le lanceur laisse alors
# 80 % de la carte aux textures. Elle coûte environ 18 ms de carte par image calculée.
if (-not $SansGeneration) { $launch.FrameGen = $true }
& (Join-Path $PSScriptRoot 'play-foxhound.ps1') @launch
