# Natives de GTA VI : l'interpréteur, l'appel par adresse et les noms retrouvés

29/11/2026. Suite de [2026-11-29-menu-mod-conception.md](2026-11-29-menu-mod-conception.md). Exe : `game_scarlett_master.exe` v1.0.2.1 (Xbox Series, lancé par Victory). Adresses données pour Ghidra (base 0x140000000) ou en RVA quand c'est précisé.

## Résumé

- **Il n'y a ni table de natives ni hash dans GTA VI.** Le bytecode des scripts contient l'adresse de chaque native (décalage depuis la base de l'image). C'est pour ça que toutes les recherches de tables `{hash, pointeur}` avaient échoué.
- L'interpréteur est trouvé. C'est du code en fil : chaque instruction saute directement à la suivante, et les opcodes sont brouillés. Son gestionnaire 139 appelle les natives. Un traceur posé sur cet appel a relevé **1 375 natives et 3,2 millions d'appels** en jeu, sans plantage.
- **6 803 natives** ont été retrouvées dans l'exe grâce à leur prologue commun. Leur nombre d'arguments et de résultats se lit dans le code : il correspond à la trace pour 1 341 natives tracées sur 1 372.
- **Les natives sont rangées par ordre alphabétique de leur nom dans chaque groupe.** Croisé avec les noms de GTA V et RDR2, avec la forme des appels et avec les implémentations, cet ordre a permis de nommer les natives utiles au menu : joueur, entité, santé, protections, modèles, véhicule.
- Le god mode (F5) et l'apparition de véhicule (F6) sont codés dans Victory (branche locale `kaxus/mod-menu`). **Ce code n'a été ni compilé ni testé** : le jeu tournait, et la règle est de ne pas compiler pendant qu'il tourne.

## 1. Comment les scripts s'exécutent

| Étape | Adresse | Rôle |
|---|---|---|
| `CTheScripts::Update` | `0x140b1ae10` | relâche le verrou du thread, lance un graphe de tâches, attend |
| Lancement / attente | `0x1429e0890` → `0x14509b3e0` ; `0x1429e0b10` → `0x145098940` | graphe de tâches générique du moteur |
| Graphe des scripts | objet `0x147bc4ff0` (0x700 octets, vtable `0x14630a370`), construit par `0x1429eb630` | 400 tâches `CScriptProgramRunnerNode%i` (nom chiffré, décodé : octet + 16 − i) |
| Tâche | `0x1429ed500` → `0x1429e5a80(index)` | une instance de programme, 4 rappels `{id, drapeaux, ptr}` |
| Rappel | bit 29 des drapeaux | fonction C++ appelée directement, sinon bytecode |
| Appel VM | `0x140051860` → `vtable+0x88` du VM (TLS +0x1478) = `0x143de1f10` | empile les arguments, TLS +0x1478 = VM, appelle l'interpréteur |
| **Interpréteur** | `0x143de2550` (30 Ko) | boucle en fil |

`CTheScripts::Update` ne passe qu'environ 0,5 % du temps dans les scripts. L'échantillonneur de la session précédente voyait donc ce thread toujours en attente : les scripts tournent sur les threads de tâches.

## 2. L'interpréteur

- Opcode sur 16 bits, multiplié par `0x3315` (mod 2^16). Le résultat indexe la table `0x146553900` (530 entrées, 487 gestionnaires distincts).
- Opérandes : 8 octets lus d'avance, déchiffrés par `((o ^ clé[i]) * 0x6d) & 0xff` avec la clé `85 94 a7 b6 c1 d0 e3 f2` (`0x146178ee0`).
- C'est pour ça que la recherche « par taille du switch » échouait : il n'y a pas de switch, et la table est petite.
- **Gestionnaire 139 = appel de native** (`0x143de7411`). Opérandes : décalage u32, argc u8, retc u8 ; instruction de 8 octets.
- Adresse appelée = `[0x1498c1810]` + décalage. La base est posée au chargement d'un programme par `0x141c18340` : `&FUN_141d109b0 − (rotr(hdr[0x24], 12) ^ hdr[0x10])`. En pratique, c'est la base de l'image.
- **Contexte d'une native : `{u64* args, u64* ret, u32 argc, u32 retc}`.** C'est différent du `scrNativeCallContext` de GTA V.
- Autre voie : `0x143de2250` appelle des fonctions C++ enregistrées par un identifiant 32 bits (tables `0x1498c41e8` / `0x14abc3cd8`), avec le même contexte.

## 3. Les natives

- **Enrobages générés, tous sur le même modèle :**
  1. `if (argc < 0) *args = hash64` ;
  2. verrou `0x140004b40(0x14aad44e0)` ;
  3. appel d'une seule implémentation ;
  4. copie des résultats ;
  5. `jmp 0x144d9dab0` (déverrouillage).

  Le hash 64 bits est propre à chaque native. Il n'est pas dérivé du nom : FNV-1/1a, CRC-64, xxHash64, Murmur64 et joaat ont été testés, sur les natives d'horloge reconnues par leurs valeurs.
- Aucun nom de native dans l'exe (ni en ASCII, ni en UTF-16).
- **Ordre alphabétique**, prouvé sur l'horloge. Les natives `0x3cd0d70` à `0x3cd0f50` sont espacées de 0x50 et renvoient, dans l'ordre : jour du mois 29, jour de la semaine, heures 17, minutes 54, mois 6, secondes, année 2019. C'est l'ordre `DAY_OF_MONTH < DAY_OF_WEEK < HOURS < MINUTES < MONTH < SECONDS < YEAR`. L'ordre a ensuite été confirmé dans le groupe ENTITY par cinq implémentations successives (voir section 5).
- 41 groupes contigus. Les principaux :

  | Groupe | Natives | Contenu |
  |---|---|---|
  | `0x3c07e50` | 785 | ENTITY |
  | `0x3ccd530` | 558 | horloge et divers |
  | `0x445c500` | 614 | streaming et modèles |
  | `0x44fba00` | 696 | joueur |
  | `0x4a7e1c0` | 959 | VEHICLE |
  | `0x4bc69e0` | 804 | PED |

## 4. Conventions de GTA VI

- **Identifiant d'entité = 16 octets (2 cases)** : `0x4429d8e6d2cc83b2`, puis `(2 << 48) | (index << 32) | série`.
- **Vecteur = 16 octets** (float4 tassé x, y, z, w).
- **Angles en radians.**
- **Modèles = hash 64 bits** : `GET_ENTITY_MODEL` écrit `modelinfo+0x60` sur 64 bits.
- **Joueur = entier** (0 en solo).

Le contexte d'appel et les identifiants sur 2 cases rendent inutilisables, tels quels, les appels de natives à la manière de GTA V (NexusV2).

## 5. Natives identifiées

Fichier complet avec le niveau de confiance : `victory-modmenu\victory-natives.txt` (format `NOM=0xRVA`, lu par Victory).

| Native | RVA | Forme (cases) | Preuve |
|---|---|---|---|
| PLAYER_PED_ID | 0x4504480 | 0 → 2 | la plus appelée (~28 000/min), renvoie le personnage |
| GET_PLAYER_PED | 0x45013e0 | 1 → 2 | (0) → même personnage |
| GET_ENTITY_COORDS | 0x3c09d00 | 3 → 2 | vecteur des coordonnées |
| GET_ENTITY_HEADING | 0x3c09ed0 | 2 → 1 | `atan2` de la matrice, normalisé sur [0, 2π[ |
| GET_ENTITY_HEALTH | 0x3c09f50 | 2 → 1 | arrondi de GTA V (entre 0 et 1 → 1) |
| GET_ENTITY_MAX_HEALTH | 0x3c0a3e0 | 2 → 1 | 2e sortie de la lecture de santé |
| GET_ENTITY_MODEL | 0x3c0a460 | 2 → 1 | hash 64 bits du modèle |
| GET_ENTITY_CAN_BE_DAMAGED | 0x3c09b60 | 2 → 1 | `!(dégâts+0x10 & 0x10)` |
| SET_ENTITY_CAN_BE_DAMAGED_BY_RELATIONSHIP_GROUP | 0x3c132b0 | 4 → 0 | mode 1 du composant de dégâts |
| SET_ENTITY_COORDS | 0x3c135b0 | 8 → 0 | appelée par un script avec la position du joueur |
| SET_ENTITY_HEADING | 0x3c13b80 | 3 → 0 | `fmodf(x + π, 2π)` |
| SET_ENTITY_HEALTH | 0x3c13be0 | 7 → 0 | santé ≥ 0, composant de dégâts |
| SET_ENTITY_ONLY_DAMAGED_BY_PLAYER | 0x3c14980 | 3 → 0 | bit 5 des dégâts |
| SET_ENTITY_ONLY_DAMAGED_BY_RELATIONSHIP_GROUP | 0x3c149e0 | 4 → 0 | mode 2 |
| SET_ENTITY_PROOFS | 0x3c14ac0 | 4 → 0 | 8 protections tassées dans un masque, plus le bit 0x400 |
| WOULD_ENTITY_BE_OCCLUDED | 0x3c18650 | 4 → 1 | (modèle, position, bool), fin du groupe |
| REQUEST_MODEL | 0x4460770 | 1 → 0 | demande au gestionnaire de ressources (module 0xf), notée par script |
| IS_MODEL_A_PED / IS_MODEL_A_VEHICLE / IS_MODEL_VALID | 0x44604e0 / 0x4460540 / 0x44605a0 | 1 → 1 | type de modèle `+0x99 & 7` = 6 / 5 |
| GET_CLOSEST_VEHICLE | 0x4a85a50 | 5 → 2 | (position, rayon, modèle, drapeaux) → recherche spatiale `0x144aad680` ; d'abord prise à tort pour CREATE_VEHICLE |
| GET_VEHICLE_CLASS_FROM_NAME | 0x4a86280 | 1 → 1 | infos du modèle `+0x3da & 0x1f` |
| Horloge, GET_FRAME_COUNT, GET_GAME_TIMER | voir le fichier | | valeurs en jeu |

**Pas trouvés** : HAS_MODEL_LOADED, SET_MODEL_AS_NO_LONGER_NEEDED, SET_PLAYER_INVINCIBLE, et une native qui poserait directement le bit « aucun dégât » (SET_ENTITY_INVINCIBLE semble absente). `0x4a85930` / `0x4a859c0` sont des variantes de GET_CLOSEST_VEHICLE (modes 2 et 1, avec un argument de 16 octets de plus).

**La création de véhicule est asynchrone.** `0x4a80260` (14 cases, dans le bloc C… du groupe VEHICLE) est appelée par les scripts avec un modèle de véhicule. Elle reçoit une structure de 12 cases : modèle, libellé, `0`, `(0, −1)`, position, cap, drapeaux… Elle enregistre une demande (`0x1407920b0`, rappels `0x144ab8e10` / `0x144ab8e60` / `0x144ab8fc0`) et renvoie l'adresse de son suivi, pas un véhicule. Reste à trouver comment le script récupère le véhicule créé.

## 6. Dégâts et god mode

- Les entités ont des composants (ECS). Le composant de dégâts se lit par la table d'archétypes `0x14abbf3b0`, colonne +0x4f : `0x1452f71a0` en lecture seule, `0x14157b710` en lecture ou création.
- Drapeaux en +0x10, bit i posé par `0x1403dd960(D, i, v)` :
  - bit 4 (0x10) : ne subit aucun dégât (c'est celui que lit GET_ENTITY_CAN_BE_DAMAGED) ;
  - bit 5 : seulement les dégâts du joueur ;
  - bits 0-3, 6, 8, 9, 0xb et 0x400 : les protections de SET_ENTITY_PROOFS.
- Mode en +0x18/+0x1c : groupes de relation.
- God mode retenu, à chaque image : `SET_ENTITY_PROOFS(personnage, 0xff, 1)` puis la santé remise au maximum (`GET_ENTITY_HEALTH` / `GET_ENTITY_MAX_HEALTH` / `SET_ENTITY_HEALTH`).

## 7. Où le menu appelle les natives

Certaines natives lisent le script en cours, par exemple `REQUEST_MODEL`, qui range ses demandes par script (TLS +0x1478). Ce contexte est vide dans `CTheScripts::Update`. Victory accroche donc le site d'appel des natives de l'interpréteur dès `VICTORY_MODS=1` :
- `vzeroupper; call r15` en `0x143de750b` devient `call [rip+0x2b67]` ;
- l'adresse du relais est rangée dans 8 octets de remplissage `int3` en `0x143dea078` ;
- le relais est en assembleur, avec ses informations de déroulage SEH.

Après une native d'un vrai script, le relais lance `mods::pump`, une fois par image : c'est là que s'exécutent le god mode et la création de véhicule. Le même relais sert au traceur (`VICTORY_MODS_TRACE=1`, fichier `victory-native-trace.txt` réécrit toutes les 30 s).

Le traceur a été mesuré pendant la session : environ 2 500 appels par seconde, soit moins de 0,5 ms par image. La chute à 5-7 fps observée venait de la carte graphique : occupée à 82 %, avec un fil d'envoi qui l'attendait 86 ms par image.

## 8. Test en jeu (29/11, 17 h 45)

Build de `victory-modmenu` lancé par `reprise-modmenu\scripts\lancer-kaxus-mods.ps1`, sans plantage.

| Touche | Résultat |
|---|---|
| F5 god mode | **marche** : le joueur prend des tirs de policier à bout portant et sa santé ne bouge pas |
| F7 liste des véhicules | **marche** : registre lu sur un thread à part, 19 479 modèles dont **123 véhicules** et 1 158 personnages, écrits dans `victory-vehicle-models.txt` (hash 64 bits, index, classe, libellé). F7 passe au véhicule suivant. |
| F6 voiture | **ne marche pas encore** : la native utilisée était GET_CLOSEST_VEHICLE, et la création réelle est asynchrone (voir section 5) |

Registre des modèles, dans `.data` et rempli au démarrage :
- seaux de hachage en ligne à `0x1476d5cd8` (0x58 octets chacun, nombre en `0x1476d5cd4`) : entrées +4, hash +8, index +0x18 ;
- infos par index en `0x1476d5c98`, avec une table de bits de validité en `0x1476d5cc0` ;
- recherche : `FUN_1400bf810` par hash, `FUN_144e929d0` par index.

Les infos de modèle ne contiennent aucun nom en clair. Les noms GTA V de la liste YimMenu, passés en joaat, ne correspondent à aucun hash ni libellé : GTA VI a ses propres véhicules. Le nom lisible passera par la base de textes, à partir du libellé (`+0x118`).

Le menu Kaxus (DLL) n'est pas encore relié : ses cases « God Mode », « Never Wanted » et son bouton « Spawn Vehicle » ne font rien (fonctions vides). Code committé en local : `e29c407` (branche `kaxus/mod-menu`).

## 9. État et suite

| Élément | État |
|---|---|
| Traceur | commit `1e1c26f` (branche locale `kaxus/mod-menu`), testé en jeu |
| Pompe, god mode F5, registre des véhicules F7, conventions 2 cases (`mods.rs`, `mods/trace.rs`, `mods/models.rs`) | committé `e29c407`, testé en jeu (F5 et F7 marchent) |
| `victory-natives.txt` | committé, corrigé après le test |
| Lanceur | `reprise-modmenu\scripts\lancer-kaxus-mods.ps1` (l'export de session réécrase `lancer-kaxus-menu.ps1`) |

À faire, dans l'ordre :
1. Création de véhicule : décoder la demande asynchrone de `0x4a80260` (rappels, récupération du véhicule), puis brancher F6.
2. Noms lisibles des 123 véhicules : libellé `+0x118` → texte (cache de textes `0x143756db0`).
3. Brancher le menu Kaxus. La DLL n'appelle aujourd'hui aucune native : il faut qu'elle transmette ses commandes à Victory (God Mode, Spawn Vehicle, liste des modèles), qui les exécute avec la pompe.
4. Never Wanted : trouver les natives du niveau de recherche (groupe joueur).

## Outils et fichiers

- Outils Python (capstone) : `pe.py`, `all_natives.py`, `native_hash.py`, `native_shapes.py`, `impl_calls.py`, `comp_users.py`, `trace_parse.py`, `vm_table.py`, `vm_calls.py`. Copie dans `Desktop\reprise-modmenu\scripts\natives\`, avec les listes (`all-natives.txt`, `native-shapes.txt`, `native-groups.txt`).
- Reprise de session : `Desktop\reprise-modmenu\REPRISE-SESSION.md`.
- Ghidra : projet « Kaxus », GhidraMCP sur 127.0.0.1:8089.
