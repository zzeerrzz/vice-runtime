# Éviction des textures marquées : correctif du 29/11/2026

Machine : Ryzen 5 7500F, RTX 4060 Ti 16 Go (PCIe 4.0 x8), 32 Go DDR5-4800. Console émulée : Series X, 1440p, DLSS équilibré, génération d'images x2.

## Le problème

Avec les réglages de base, la carte graphique se remplit de textures et ne s'en débarrasse jamais. En une dizaine de minutes de jeu :

- elle occupe 16,6 Go pour un budget de 15,1 Go, dont 11,7 Go de textures ;
- le journal répète « no room, new textures wait », et les zones jamais visitées restent blanches ;
- les fps natifs passent d'environ 12 à environ 6, parce que la carte lit le débordement dans la mémoire du PC par le bus PCIe (100 à 120 ms par image).

Les textures que les shaders choisissent par index (bindless) ne peuvent pas être retirées par l'éviction par slots (`VICTORY_SLOT_EVICT=1`), car rien ne dit si un shader les lit encore. Le marquage `VICTORY_SAMPLED_MARKS=1`, avec `VICTORY_SAMPLED_EVICT=1`, sert à le savoir : les shaders cochent les slots qu'ils lisent.

## Pourquoi le marquage plantait

Le premier essai (journal `victory-nvidia-20261129-111357.log`) a planté environ 1 minute après l'entrée dans le monde :

- dans les secondes qui suivent la première image du monde, 11 234 slots (7,6 Go) ont été lâchés ;
- ces textures avaient été créées pendant l'écran de chargement et aucun shader ne les avait encore dessinées, d'où l'absence de marque ;
- à 2 fps, les marques, relevées 1/8 à chaque image, arrivaient après le délai d'inactivité : des textures affichées à l'écran ont été retirées ;
- la préparation est montée à 480 ms par image, avec 377 Mo recopiés à chaque image ; le jeu s'est figé 30 s, puis son chien de garde l'a arrêté.

Le marquage lui-même n'était pas en cause : le tampon des marques est bien en mémoire vidéo (`in_card=true`).

## Le correctif (`crates/victory-gpu/src/resource.rs`, `descriptor.rs`, `sampled.rs`)

1. **Une fenêtre stable.** Les marques ne comptent que sur une fenêtre de `VICTORY_SAMPLED_EVICT_IDLE_S` secondes (30 par défaut), dont chaque seconde a dessiné au moins `VICTORY_SAMPLED_EVICT_DRAWS` draws par image (1 500 par défaut ; un écran de chargement ou un menu en dessine quelques centaines). Cette fenêtre doit aussi se terminer au moins 2 × 8 images avant l'image en cours, le temps que les marques arrivent.
2. **Aucune texture récente.** Une texture créée ou utilisée dans cette fenêtre reste en mémoire.
3. **Un débit limité.** Au plus `VICTORY_SAMPLED_EVICT_MB_S` Mo par seconde (256 par défaut).
4. **Des compteurs dans le journal.** Ils donnent les passes refusées faute de fenêtre stable, les textures trop jeunes et les octets au-delà du débit.

Tests : `steady_cutoff` et `bucket_take` (`cargo test -p victory-gpu --lib`), 592 tests réussis.

## Mesure (journal `victory-nvidia-20261129-140132.log`)

| | Avant | Avec le correctif |
|---|---|---|
| fps natifs à ~6 000 draws | 13 à 15 | 18 |
| Carte | 16,4 Go et plus (débordement) | 14,9 Go (au niveau du budget) |
| Draws sautés | 1 479 au premier essai | 315 à 339 (normal) |
| Slots lâchés | 11 234 d'un coup | 20 462 en 1,5 min, dont 672 revenus (3 %) |

La partie a duré 1,5 minute. Le jeu s'est ensuite figé 30 s, au moment où un désassembleur lourd démarrait sur le même PC, et le chien de garde l'a arrêté. La cause n'est pas prouvée. **Il reste à confirmer sur 10 minutes de jeu.**

## Activer

```
VICTORY_SLOT_EVICT=1,VICTORY_SAMPLED_MARKS=1,VICTORY_SAMPLED_EVICT=1
```

`VICTORY_SAMPLED_MARKS` fait partie de la clé du cache des shaders : la première fois, il faut un préchargement complet.
