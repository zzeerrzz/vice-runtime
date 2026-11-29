# Investigation du shader gris `2901dccc09da003e`

**Date :** 28/11/2026  
**Contexte :** le programme `2901dccc09da003e` (cuisson de la LUT 3D, PQ/ST.2084) rend l'image grise quand `VICTORY_PSO_DESERIALIZE=1` est activé dans la branche de Grim (AMD, RX 7900 XTX). L'interrupteur est désactivé par défaut. Aucun autre shader ne pose problème (0 non traduit, 0 refusé par le pilote).

## Ce qui a été vérifié

### `v_fmamk_f32` — correct

L'instruction unique à ce shader (135 occurrences, absente des 4 270 autres shaders traduits).

- **Décodeur** (`gfx10/fields.rs:538-539`) : pour `v_fmamk_f32`, les opérandes sont `[src0, Literal(K), vsrc1]`, ce qui correspond à l'ISA AMD (`D = S0 × K + S1`).
- **Traducteur** (`emit/lower.rs:9001-9005`) : `fmad(src[0], src[1], src[2])` = `src0 × K + vsrc1`. Conforme.

### Parsing FSPX — correct dans la base

`native.rs:474-566` : le conteneur FSPX est lu correctement. Le code, le paquet (taille du groupe, drapeaux wave32/64, RSRC1/RSRC2) et les métadonnées (ressources 0x41, déclarations de vues 0x42, hash 0x43) sont extraits avec vérification des bornes et cohérence de la taille du code.

### Ce qui manque sur ce PC

| Élément | Localisation | Sur ce PC ? |
|---|---|---|
| Code `VICTORY_PSO_DESERIALIZE` (device.rs, pipeline.rs) | Branche Grim post-v1.0 | ❌ |
| Fonction `fspx_container` (reconstruit le conteneur depuis les morceaux sérialisés) | native.rs post-v1.0 | ❌ |
| Binaire du shader `2901dccc09da003e` | Dump sur le PC de Grim | ❌ |
| Compilateur console DXC (`bin\Scarlett\pixsc\dxc.exe`) | GDK installé chez Grim | ❌ |
| Logs des sessions avec `PSO_DESERIALIZE` | `logs/` chez Grim | ❌ |

Les clones Victory disponibles ici :
- `victory-trustno1` (branche NVIDIA, pas de PSO_DESERIALIZE)
- `victory-grim-e66afd5` (snapshot v1.0, avant PSO_DESERIALIZE)

## Hypothèses sur la cause du gris

D'après le CHANGES.md de Grim, le bug est apparu après l'ajout de `fspx_container` et de la reconstruction des pipelines sérialisés. La LUT 3D est calculée correctement quand le titre recrée le même pipeline depuis ses flux de shaders (chemin normal), mais pas quand il est reconstruit depuis les morceaux FSPX sérialisés.

**Causes les plus probables :**

1. **Ressources du shader mal liées.** La fonction `fspx_container` reconstruit les descripteurs de ressources (0x41) et les déclarations de vues (0x42). Si un descripteur est mal reconstruit (mauvais `user_data`, `slot`, ou `dwords`), le shader lit de mauvaises données et calcule une LUT fausse.

2. **Accès au tas de vues (view heap, type=2).** Grim a ajouté le support des déclarations de vues avec la valeur 2 (accès au tas de vues par index, l'adresse est le dernier SGPR utilisateur). Si le dernier SGPR est mal identifié pour ce shader spécifique, les lectures de textures renvoient des zéros → gris.

3. **Longueur du code mal coupée.** Le titre arrondit le code à 64 octets. Si la coupure enlève des instructions finales (avant `s_endpgm`) ou en ajoute (zéros décodés comme `v_cndmask_b32`), le programme traduit est faux.

4. **Repli `s_bfm_b64` pour les samplers.** 120 programmes ont été débloqués en pliant `s_bfm_b64` comme constante pour les descripteurs de sampler. Si le pliage produit une mauvaise valeur pour le sampler de la LUT, la lecture de texture est fausse.

## Conclusion

L'investigation est bloquée : le code du PSO_DESERIALIZE et le binaire du shader n'existent que sur le PC de Grim (AMD). Le décodeur et le traducteur de base sont corrects pour `v_fmamk_f32`. Le GDK n'a pas été utilisé (source non fiable, pas le distributeur officiel).

**Pour avancer :**
- **Sur le PC de Grim :** sauver le shader `2901dccc09da003e` tel que `fspx_container` le reconstruit (`VICTORY_SHADER_SAVE`), le désassembler, comparer avec la version du chemin normal (flux de shaders), et identifier l'instruction ou le descripteur qui diffère.
- **Sans le PC de Grim :** attendre que le correctif soit trouvé par l'autre session Claude qui travaille déjà sur le traducteur ACO (visible dans les captures d'écran).
- **Rappel :** `PSO_DESERIALIZE` est désactivé par défaut. L'image est correcte sans lui. La branche trustno1 (NVIDIA, 4060 Ti) n'a pas ce code.
