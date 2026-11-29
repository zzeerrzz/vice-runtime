# Menu de mod en jeu : conception et état au 29/11/2026

Binaire étudié : `game_scarlett_master.exe` v1.0.2.1 (base préférée `0x140000000`, `.text` à `0x1000` sur `0x5f3f966` octets). Branche : `kaxus/mod-menu`, worktree `Desktop\victory-modmenu`. Le prototype se compile mais **n'a pas tourné en jeu**.

## Résumé

- **Ce qui est trouvé.** Le `gameSkeleton` du jeu, qui enregistre l'init, la mise à jour et l'arrêt de chaque sous-système sous le hash joaat de son nom de classe. On y trouve `CTheScripts`, avec sa mise à jour par image (RVA `0xb1ae00`). C'est un point d'accroche propre pour exécuter notre code sur le thread des scripts.
- **Ce qui ne l'est pas encore : la table des natives.** Elle n'existe pas en clair dans le fichier : aucun hash connu de GTA V ou de RDR2, aucun hash joaat de nom de native, aucun tableau `{hash, handler}` statique. Elle est construite à l'exécution. Les adresses de `PLAYER_PED_ID`, `CREATE_VEHICLE`, etc. ne sont donc **pas** connues.
- **Le prototype.** Il pose le détour, le mécanisme d'appel des natives, le godmode (F5) et l'apparition d'un véhicule (F6). Il ajoute un **scanner en lecture seule** qui, au prochain lancement, écrit les tables candidates dans un fichier. Tant que `victory-natives.txt` ne donne pas les adresses, F5 et F6 ne font rien (ils l'écrivent dans le journal).

## 1. Ce que le binaire montre

### gameSkeleton (trouvé)

Quatre fonctions d'enregistrement, appelées depuis un gros bloc d'init statique (`0x14589f…`–`0x1458a3…`) :

| Fonction | Rôle (déduit) | Forme de l'appel |
|---|---|---|
| `0x141bb1c30` | init/arrêt d'un système, avec un masque de modes (`esi ≤ 0x1f`) | `lea rcx, fn ; mov edx, joaat(nom) ; call` (554 sites) |
| `0x141bb1b00` | élément de mise à jour par image (objet de 0x20 octets `{vtable, hash, 0, fn}`) | `lea rcx, fn ; mov edx, joaat(nom) ; call` (31 sites) |
| `0x141bb1cf0` | autre liste (arrêt probable), troisième argument `r8d = 0` | `mov rcx, fn ; mov edx, joaat ; xor r8d, r8d ; call` |

Les hashes sont des joaat des noms de classes. Ils sont vérifiés par le test `joaat_matches_the_title` :

| Classe | joaat | Fonction enregistrée |
|---|---|---|
| `CTheScripts` | `0x249760f7` | mise à jour `0x140b1ae00` (→ corps `0x140b1ae10`) ; `Init(mode)` `0x1429deb90` (cas 2, 0x10, 0x20) |
| `CScriptHud` | `0xe2156445` | `0x1429df820` |
| `CScriptDebug` | `0x481538de` | `0x140004380` |
| `CScriptPeds` | `0x806a092f` | `0x1429e2c80` |
| `CStreaming` | `0x9a0892b1` | `0x14227b700` |
| `CStreamingRequestList` | `0xe9b96fae` | `0x142298860` |
| `CNetwork` | `0xb6331929` | `0x142209ef0` |
| `CPedPopulation` | `0xc09bae66` | `0x143b68df0` |
| `CVehiclePopulation` | `0xab533b92` | `0x143106230` |
| `CPhysics` | `0x782937ba` | `0x14390d420` |
| `CTask` | `0xdffc5283` | `0x1433b6210` |

`0x140b1ae00` contient exactement `e9 0b 00 00 00` (un `jmp` vers `0x140b1ae10`), suivi de 11 `int3`. Ces 16 octets suffisent pour un saut absolu de 14 octets, sans déplacer d'instruction.

### Hashes de modèles

Les modèles portent toujours le joaat de leur nom : `joaat("police") = 0x79fbb0c5` apparaît 7 fois dans le code (premier site `0x142d2e9df`). La création de véhicule pourra donc nommer le modèle en clair.

### Table des natives : pistes écartées

| Méthode | Résultat |
|---|---|
| Hashes 64 bits connus (GTA V et RDR2 : `CREATE_VEHICLE` `0xAF35D0D2583051B0`, `PLAYER_PED_ID`…) | 0 occurrence |
| joaat des noms de natives (`PLAYER_PED_ID` `0xfa92e226`…), sur 40 noms | 0 (un faux positif sur `WAIT`) |
| Fonction appelée des milliers de fois avec `mov rcx, imm64` | aucune (`0x140c884b0`, 19 178 appels, enregistre des `parStructure`) |
| Tableaux `{hash, ptr}` (pas de 16, 24 ou 32 octets) dans `.rdata` et `.data` | aucun |
| Pointeurs de code dans `.data` | 173 au total : les tables sont remplies à l'exécution |
| Longues suites de pointeurs dans `.rdata` (≈ 2 000) | vtables (le premier pointeur est un destructeur) |
| Interpréteur (switch de 127 à 200 cas, `rol ax,8` ou `movbe` près de `shr 2` et `and 3`) | aucun candidat convaincant ; `0x14061d090` est un switch de 167 cas sur `ecx`, pas une boucle de bytecode |
| Graphe d'appels de `CTheScripts::Init` sur deux niveaux | rien qui enregistre en masse |

**Conclusion.** L'enregistrement passe par du code qui n'a pas la forme de RAGE sur GTA V (registres calculés, enregistrement en ligne, ou tables chiffrées). Le plus court chemin est maintenant dynamique : lire la table une fois remplie.

## 2. Où brancher le menu

**Choix : dans Victory, sans toucher au fichier du jeu.** Victory mappe déjà l'image et la corrige légèrement (`victory-loader::prepare`). Il connaît sa base (`victory_hle::runtime::set_main_image`) et dessine déjà en surimpression (le menu F1 `host/menu.rs`, le panneau, les notices). Une DLL injectée referait tout cela et devrait trouver la base elle-même : elle n'a d'intérêt que pour un lanceur autre que Victory.

- `victory_hle::runtime::set_main_image` → `victory_gpu::mods::attach(base)`. C'est désactivé sans `VICTORY_MODS=1`.
- `attach` vérifie les 16 octets à `base + 0xb1ae00`. S'ils diffèrent (autre build), le détour reste coupé et un avertissement va au journal. Sinon il écrit `jmp [rip+0] ; dq mods::update` (`VirtualProtect` le temps de la copie).
- `mods::update` s'exécute une fois par image, sur le thread qui fait tourner les scripts, juste avant eux. Il lit les touches, applique les options, puis appelle le corps d'origine (`base + 0xb1ae10`).

## 3. Appel d'une native depuis l'hôte

Une native se présente sous la forme `void handler(scrNativeCallContext*)`. Le prototype suppose la disposition de RAGE sur GTA V et RDR2, **à confirmer** sur le premier handler identifié (un handler lit ses arguments à `[rcx+0x10]` et écrit son retour via `[rcx]`) :

```
+0x00 void*  ret        // emplacements de retour, 8 octets chacun (Vector3 = 3 emplacements)
+0x08 u32    arg_count
+0x10 u64*   args       // int, bool, hash : 32 bits en bas ; float : bits IEEE en bas
+0x18 u32    data_count // vecteurs à recopier (SetVectorResults)
+0x20 ...    scratch
```

`mods::invoke(nom, Call)` cherche l'adresse dans `victory-natives.txt` (`NOM=0xRVA`, une par ligne, chemin réglable par `VICTORY_MODS_NATIVES`), construit le contexte et appelle le handler. Une native absente du fichier n'est jamais appelée.

Natives nécessaires (noms de GTA V, signatures supposées inchangées) :

| Option | Natives |
|---|---|
| Godmode | `PLAYER_ID`, `SET_PLAYER_INVINCIBLE(player, bool)` ; à défaut `PLAYER_PED_ID`, `SET_ENTITY_INVINCIBLE(ped, bool)`, réappliqué à chaque image |
| Véhicule | `PLAYER_PED_ID`, `GET_ENTITY_COORDS(ped, bool)`, `GET_ENTITY_HEADING(ped)`, `REQUEST_MODEL(hash)`, `HAS_MODEL_LOADED(hash)`, `CREATE_VEHICLE(hash, x, y, z, cap, réseau=false, script=false)`, `SET_MODEL_AS_NO_LONGER_NEEDED(hash)` |
| Position (téléportation) | `SET_ENTITY_COORDS` |

Le véhicule apparaît à 5 m devant le joueur. Le modèle est demandé à l'appui sur F6, puis le véhicule est créé à la première image où le modèle est chargé (abandon au bout de 10 s). Modèle : `VICTORY_MODS_CAR` (`police` par défaut, dont le hash est présent dans le binaire).

## 4. Identifier les natives au prochain lancement

1. Lancer avec `VICTORY_MODS=1` et `VICTORY_MODS_DISCOVER=90`. 90 s après la première mise à jour de `CTheScripts`, le détour lit **une fois**, sans écrire, la mémoire `PAGE_READWRITE` engagée (privée, ou dans l'image). Il écrit dans `victory-natives-scan.txt` chaque endroit où au moins 4 pointeurs de suite visent le `.text` du jeu, à côté d'au moins 4 valeurs 64 bits de forme « hash ». Chaque ligne donne l'adresse et 24 mots autour, pour reconnaître la disposition (seaux de 7 comme sur GTA V : `{next, handlers[7], count, hashes[7]}`, ou tableau plat). Le scan bloque une image pendant sa durée, une seule fois.
2. Dans Ghidra, ouvrir quelques handlers de la table trouvée et les reconnaître à leur comportement. `PLAYER_PED_ID` renvoie l'index du ped du joueur local, quelques instructions sans argument. `GET_ENTITY_COORDS` prend 2 arguments et renvoie 3 emplacements. `CREATE_VEHICLE` prend 7 arguments, dont 4 flottants, et appelle la fabrique de véhicules. On peut aussi relier un handler aux sous-systèmes déjà nommés : un handler qui appelle le code de `CStreaming` est un candidat pour `REQUEST_MODEL`.
3. Écrire les RVA dans `victory-natives.txt`, puis tester F5 et F6.

Variante si le scan ne trouve rien : poser un point d'arrêt matériel (registre de débogage, posé par Victory sur le thread des scripts) sur un handler candidat, ou échantillonner la pile de ce thread (`VICTORY_STACKS`) pendant que les scripts tournent. L'interpréteur et l'appel des natives y apparaissent forcément.

## 5. Le menu

Phase suivante, une fois les natives connues. Elle reprend le rendu du menu F1 (`host/menu.rs` : texte blanc sur boîte noire copiée sur le back buffer, `GetAsyncKeyState` filtré par la fenêtre active, `SETTINGS_MENU_OPEN` pour couper le clavier au jeu).

```
F2  MODS                                   ESC FERME
    HAUT/BAS CHOISIT  GAUCHE/DROITE CHANGE  ENTRÉE LANCE

  JOUEUR
    GODMODE ............................ OUI / NON
    SANTÉ ET ARMURE PLEINES ............ ENTRÉE
    RECHERCHE POLICE ................... 0 1 2 3 4 5 / BLOQUÉE
  VÉHICULES
    MODÈLE ............................. POLICE / ... (liste des hashes connus)
    FAIRE APPARAÎTRE DEVANT ............ ENTRÉE
    S'ASSEOIR DEDANS ................... OUI / NON
    RÉPARER LE VÉHICULE ACTUEL ......... ENTRÉE
  MONDE
    HEURE .............................. 0–23
    MÉTÉO .............................. ...
  POSITION
    COORDONNÉES ........................ X Y Z (lecture)
    TÉLÉPORTER AU REPÈRE ............... ENTRÉE

  NATIVES CONNUES : 7/12 (victory-natives.txt)
```

- Les commandes passent du thread de rendu (menu) au thread des scripts (`mods::update`) par une file sous `Mutex`. Les natives ne sont jamais appelées depuis le thread de rendu.
- Une ligne dont une native manque est grisée, avec « NATIVE INCONNUE ».
- F5 et F6 restent des raccourcis directs.

## 6. Limites et précautions

- Lié à v1.0.2.1 : une autre version n'est pas détournée (vérification des octets), et les RVA du fichier ne valent que pour cette version.
- Solo uniquement. `CREATE_VEHICLE` est appelé avec `isNetwork=false`. Le multijoueur est hors sujet.
- La disposition du contexte d'appel est supposée : à confirmer sur un premier handler avant d'appeler quoi que ce soit avec des arguments.
- Rien n'est envoyé hors du PC. Aucun fichier du GDKX n'a servi.

## Fichiers

- `crates/victory-gpu/src/mods.rs` : détour, contexte d'appel, godmode, véhicule, scanner, joaat et test.
- `crates/victory-gpu/src/lib.rs` : `pub mod mods` (Windows).
- `crates/victory-hle/src/runtime.rs` : appel de `attach` après le mappage de l'image.
