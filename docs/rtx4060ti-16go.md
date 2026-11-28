# RTX 4060 Ti 16 Go : réglages et mesures (27/11/2026)

Branche `kaxus/rtx4060ti-16go` : trustno1-coder/VIctory-NVIDIA `c437b05` (base foxhound), avec un lanceur réglé pour
cette machine (`scripts/play-rtx4060ti.ps1`) et un outil de mesure (`scripts/regime-stable.cjs`). Le code de la
couche n'est pas modifié.

## Machine

RTX 4060 Ti 16 Go en **PCIe 4.0 x8** (pilote 616.92, Resizable BAR actif), Ryzen 5 7500F (6 cœurs, 12 fils),
32 Go de RAM, écran 1080p, Windows 11. Le titre en build Xbox Series v1.0.2.1, profil Series X.

## Invariant de qualité

La cible est le rendu complet de toute la carte, pas un FPS obtenu en supprimant silencieusement du travail. Une
table de descripteurs refusée, un draw/dispatch sans pipeline, une texture durablement en attente ou une ressource
remplacée par du noir est un défaut à corriger. Les optimisations doivent réduire le coût, l'attente ou la mémoire
sans faire disparaître de géométrie, de matériaux, de visages ni d'éclairage ; ce critère reste valable jusqu'à la
fin du jeu et dans chaque nouvelle zone visitée.

## Lancer

```powershell
.\Get-NVIDIA-DLSS.cmd
cargo build --release --locked -p victory
.\scripts\play-rtx4060ti.ps1 -Exe 'D:\MaCopie\game_scarlett_master.exe'
```

- Les fichiers DLSS viennent du dépôt d'NVIDIA (`github.com/NVIDIA-RTX/Streamline`, v2.14.16, environ 70 Mo) ;
  `victory upscaler-check --output 2560x1440 --device` vérifie qu'ils marchent sur la carte.
- Pour garder un cache à part, `victory.toml` (ignoré par git) peut fixer `cache_dir`. Les sauvegardes restent
  dans `%LOCALAPPDATA%\victory\data` : la progression des autres builds est reprise.
- La première partie d'un build compile ses pipelines : environ 2 minutes de scène noire puis délavée, puis plus
  rien. La bibliothèque de pipelines est gardée pour la partie suivante.

## Ce que fait le lanceur

Par-dessus `play-foxhound.ps1` (Series X, sortie native 2560×1440, DLSS Quality 1707×960 → 2560×1440) :

| Réglage | Pourquoi |
|---|---|
| `VICTORY_SUBMIT_FRAMES=2`, `VICTORY_SUBMIT_DEPTH=128` | le titre restait bloqué 32 ms par image à ses présentations ; 0 ms avec, +23 % d'images calculées |
| génération d'images DLSS x2 (`-FrameGen`) | environ 2 images affichées pour une calculée ; textures à 80 % de la carte |
| `VICTORY_AMBIENT=1.2` | lumière d'appoint plus forte que 0,8 : les zones à l'ombre étaient trop noires |
| `VICTORY_LEVELS_ON_DEMAND=1`, rattrapage textures 8/24 ms | réserve seulement les mipmaps détenues par le titre et vide le retard de streaming |
| `VICTORY_DYNAMIC_SLOTS=524288` | agrandit la réserve NVIDIA (plafonnée à 499 999) afin qu'une table refusée ne supprime plus son draw |
| `VICTORY_FRAMEGEN_WAITABLE=1` | empêche le pacer DLSS-G de bloquer `Present` sur le fil qui prépare les soumissions (PR 86, à mesurer sur cette carte) |

## Mesures

Régime calculé par `scripts/regime-stable.cjs` : à partir du moment où plus aucun pipeline n'est en fabrication,
relevés à 2 000 draws ou plus.

| Partie | Réglages en plus du lanceur du fork | Images calculées : moyenne / médiane / 10e centile | Images affichées |
|---|---|---|---|
| 1 | aucun (première partie) | 12,0 / 13,1 / 7,0 | = calculées |
| 2 | `PLACED_ORDER=1`, `WINDOWS_BAR_MB=2048` | 11,9 / 12,8 / 8,8 (20 min) | = calculées |
| 3 | + lumière de l'eau, `FILL_TITLE=1` | 12,0 / 12,2 / 9,6 | = calculées |
| 4 | partie 2 + génération x2, `AMBIENT=1.2` | 10,4 / 10,4 / 7,9 | 22,4 (10e centile 18) |
| 5 | partie 4 + `SUBMIT_FRAMES=2` | **12,9 / 12,9 / 8,9** (10 min) | environ 25 |

- Immobile : 13 à 14 images calculées par seconde. En ville dense, au-delà de 10 000 draws : 10 à 11.
- Avec la génération d'images, la carte est la limite : environ 77 ms de travail par image calculée, dont environ
  18 ms pour la génération. La carte tourne vers 70 W sans elle, 86 W avec.
- Le titre prend environ 24 Go de RAM : sur 32 Go, il reste 0,5 à 3 Go libres. En marchant vers des zones
  nouvelles, les images ralentissent (chargement du monde).

## Ce qui n'est pas gardé

- **Lumière de l'eau** (`VICTORY_WATER_LIGHT=1`, F1 « WATER LIGHT ») : l'eau retrouve la lumière de sa profondeur,
  mais l'attente de la carte passe de 15 à 29 ms par image (5 à 10 % de fps en moins à draws égaux), et des carrés
  sombres peuvent apparaître.
- **`VICTORY_FILL_TITLE=1`** : aucun gain visible sur ce build.
- **`VICTORY_PLACED_ORDER=1` et `VICTORY_WINDOWS_BAR_MB=2048`** : des véhicules entièrement verts sont apparus dans
  les parties qui les avaient. Ce sont les deux suspects restants ; le commentaire de `PLACED_ORDER`
  (`card_steps.rs`) dit qu'il n'a été vérifié que par ses tests. Victory n'a pas de couleur verte de remplacement :
  le vert vient des shaders du titre lisant une mauvaise donnée. Pas encore tranché.

## Défauts connus

- Pas de ray tracing (pas de constructeur de structures sur NVIDIA) : ombres, feuillage et reflets plus plats ;
  l'estimation de lumière les remplace.
- Trois programmes de calcul en vagues de 64 ne se traduisent pas (`6b82bc7d22016cb5`, `57f1b81de55c2842`,
  `407eca669212d400`) : des particules et des effets collés aux surfaces, pas les ombres ni la végétation.
- 170 à 550 draws par image n'ont pas de pipeline, sans qu'aucun soit en fabrication. Le build release ne dit pas
  lesquels.

Rapport complet des mesures du 27/11, avec l'analyse de la ligne M6 : PR #85 de Grimkaaah/Victory
(`docs/rapports/2026-11-27-seriesx-rtx4060ti.md`).
