6
| Lignes | Section |
|---|---|
| 22-28 | Glyphes |
| 29-50 | Exemples |
| 51-53 | Tests de non-régression |
# Ajouter du contenu (tuiles, biomes, animaux, effets, objets)

Tout le contenu est déclaré dans des tables de `crates/shared/src/content/`, via la macro `content_table!` (`content/mod.rs`). Une ligne de table génère à la fois la variante d'enum (identifiant réseau et de sauvegarde) et sa définition : impossible de les désynchroniser.

> [!WARNING]
> L'ordre des lignes (index de variante, encodé par postcard) est le format réseau et de sauvegarde. **Ajoute toujours les lignes à la fin** d'une table. Réordonner ou supprimer une ligne casse les sauvegardes existantes (voir CLAUDE.md, convention de migration).

| Table | Fichier | Ce qu'une ligne définit |
|---|---|---|
| `Tile` / `TILES` | `content/tiles.rs` | nom, glyphe (ASCII / Unicode / large), couleur, fond optionnel (`bg`, sinon fond du biome), praticable, ce qu'elle devient une fois cassée, objet donné quand on la casse (`drops`), outil qui en donne 1 de plus (`tool`, `None` par défaut), objet trouvé seulement avec cet outil, 1 chance sur n (`tool_bonus`, `None` par défaut), objet donné en plus avec 1 chance sur n (`bonus`, `None` par défaut), coût de construction (`cost`, liste vide = non constructible), raccord en traits de boîte, tuile vers laquelle `interact` bascule (`toggles_to`, `None` par défaut), repousse (`regrow`, `None` par défaut), rayon de lumière la nuit (`light`, 0 = aucune ; `Torch` = 5, `Campfire` = 8) |
| `Biome` / `BIOMES` | `content/biomes.rs` | couleur de sol, bande d'altitude, climat préféré (température, humidité), palette pondérée de tuiles, apparitions d'animaux par chunk, précipitation (`precip` : `Precip::None`, `Rain` ou `Snow`), espèce qui rôde la nuit (`prowler`, `Option<Species>` ; `Wolf` en forêt, taïga et toundra) |
| `Species` / `SPECIES` | `content/species.rs` | nom, glyphe, couleur, paramètres d'IA (`Ai`), sons, réactions aux caresses, don par `x` (`shear`, `Option<Shear>` : objet donné et messages, `None` = rien), aliment (`food`, `Option<Item>` : nourrir avec `interact`, doit être obtenable en cassant une tuile ou être le poisson, pêché face à l'eau, testé ; `None` = ne mange rien) |
| `Effect` / `EFFECTS` | `content/effects.rs` | glyphe, couleur et durée d'un effet visuel éphémère |
| `Item` / `ITEMS` | `content/items.rs` | nom, glyphe, couleur d'un objet, PV retirés par un lancer (`damage`, 0 = inoffensif), PV rendus quand on le mange (`heal`, 0 = pas comestible), PV retirés de chaque coup reçu (`armor`, 0 = aucune protection), rayon éclairé autour de son porteur (`light`, 0 = n'éclaire pas) |

## Glyphes

`glyph(ascii, unicode, wide)` : le client choisit le jeu selon l'assistant de configuration.
- `ascii` : 7 bits, toujours lisible.
- `unicode` : un seul caractère d'une cellule.
- `wide` : exactement deux cellules (un emoji, ou deux caractères étroits). Test `wide_glyphs_are_two_cells_or_one_emoji`.

## Exemples

Nouvel animal : une ligne dans `SPECIES` (comportement composé avec les champs de `Ai` : `flee_radius`, `curious_radius`, `tameable`, `tame_fed` (apprivoisable seulement pendant qu'il est nourri), `swims`, `grazes` (mange le blé mûr sur lequel il marche tant qu'il n'a pas de maître, sauf près d'un `Tile::Scarecrow`), `hunt_radius` et `bite` (chasse les joueurs dans le noir la nuit à cette distance, PV retirés par morsure ; une espèce chasseuse ne se reproduit pas et reste immobile quand elle est nourrie), `guards` (apprivoisé, fait détaler les chasseurs proches), `hp` (0 = animal ; sinon adversaire destructible à coups d'objets lancés, qui chasse de jour comme de nuit, même dans la lumière : voir le gardien de pierre)…) et `food` (`Some(item)` qui le nourrit, doit être lâché par au moins une tuile, ou être `Item::Fish` (pêché face à l'eau), vérifié par `every_species_food_is_obtainable` ; `None` = ne mange rien) ; `shear` : `Some(Shear { item, done, wait })` fait donner `item` par `x` face à l'animal (journal « You {done} and get 1 … », `wait` pendant le délai de 300 s par animal, la tuile dessous n'est pas cassée), `None` sinon (mouton : `Fiber`, vache : `Milk`, poule : `Egg`), puis l'ajouter aux `spawns` d'un ou plusieurs biomes. Une espèce nocturne va plutôt dans `prowler` (un seul par biome) : elle n'est pas générée avec les chunks, `Game::prowl` la fait apparaître la nuit près des joueurs, dans le noir, et retire au matin celles qui n'ont pas de maître.

Nouveau biome : une ligne dans `BIOMES`. Les biomes terrestres partagent la bande `LAND` ; dans une même bande, le biome au climat le plus proche gagne (`Biome::select`). Les bandes d'altitude doivent couvrir tout l'intervalle (test `elevation_bands_cover_range`). Ajouter aussi sa lettre à `BIOME_LETTER` (`crates/client/src/ui/worldmap.rs`, taille du tableau comprise).

Nouvel objet : une ligne dans `ITEMS` (nom unique, glyphe, couleur, `damage`, `heal`, `armor`, `light`), à la fin de la table. `damage` : PV retirés au joueur touché par un lancer (`Game::throw`) ; 0 = inoffensif, l'objet va alors dans son sac (`Stone` 2, `Wood` 1, les autres 0 ; testé par `only_stone_and_wood_hurt_when_thrown`, à compléter si le nouvel objet blesse). `heal` : PV rendus quand on le mange ; 0 = pas comestible (`Berry`, `Mushroom`, `Fish`, `Egg` 1, `Milk` 2, `FriedEgg` 3, `GrilledFish` 4, `Bread` 5, `Cake` 10, les autres 0 ; testé par `food_heals_and_the_rest_does_not`, à compléter si le nouvel objet se mange ; `/eat` rend ces PV). `armor` : PV retirés de chaque coup reçu tant que l'objet est dans le sac, au moins 1 PV perdu, seul le plus grand du sac compte (`Game::hurt`) ; 0 = aucune protection (`Shield` 1, les autres 0 ; testé par `only_the_shield_protects`, à compléter si le nouvel objet protège). `light` : rayon (`Pos::dist`) éclairé la nuit autour du porteur, qui n'est plus une proie des loups (`ai::prey`) ; côté client, le plus grand du sac remplace le rayon de 6 tuiles s'il est plus grand (`ui/map.rs`) ; 0 = n'éclaire pas (`Lantern` 10, les autres 0 ; testé par `only_the_lantern_is_a_carried_light`, à compléter si le nouvel objet éclaire). Pour qu'une tuile le donne quand on la casse, mettre `drops: Some(Item::X)` sur sa ligne de `TILES` : elle doit aussi avoir `breaks_into: Some(_)` (test `dropping_tiles_are_breakable`). Le serveur donne l'objet au joueur qui casse la tuile (`Game::break_tile`, `add_item`) et lui envoie son inventaire (`ServerMsg::Inventory`).

Recette de cuisine : une ligne `(ingrédients, résultat)` dans `RECIPES` (`crates/server/src/game.rs`). Au feu de camp, `Game::make` prend la première recette de la table que le sac couvre : l'ordre des lignes fait la priorité, du plat le plus riche au plus simple (sinon le plus simple prend toujours ses ingrédients). `/cook <plat>` choisit une recette précise.

Recette d'établi : une ligne dans `CRAFTS` (même fichier, même forme que `RECIPES`). `/craft <objet>` la fabrique ; `e` face à l'établi affiche seulement la liste. Échange d'étal : une ligne dans `TRADES`, même forme, un seul échange par objet obtenu ; `/trade <objet>` le fait. Une nouvelle station de fabrication est une constante `Station` (tuile, verbe, début du message de réussite, en-tête, table) comme `CAMPFIRE`, `WORKBENCH` et `STALL`.

Outil : `tool: Some(Item::X)` donne 1 `drops` de plus au joueur qui a `X` dans son sac quand il casse la tuile (s'il tient dans la pile) ; la tuile doit avoir un `drops` (test `tool_tiles_have_a_drop`). `Tree` et `Pine` : `Axe` ; `Rock` : `Pickaxe`. `tool_bonus: Some((Item::X, n))` donne en plus `X` avec 1 chance sur n, seulement si le sac contient `tool` ; la tuile doit avoir un `tool` et n >= 1 (test `tool_bonus_requires_a_tool_and_valid_odds`). `Rock` donne ainsi du fer 1 fois sur 6 avec la pioche. `build` rend toujours 1 objet de la tuile remplacée.

Objet en plus : `bonus: Some((Item::X, n))` donne `X` en plus de `drops` quand un joueur casse la tuile, avec 1 chance sur n (1 = toujours) ; la tuile doit avoir `breaks_into: Some(_)` et n >= 1 (test `bonus_tiles_are_breakable_with_valid_odds`). `TallGrass` donne ainsi une graine 1 fois sur 3, `Wheat` toujours une. Le serveur le tire dans `break_tile` (`Game.rng`) ; `build` ne le donne pas.

Tuile constructible : `cost: &[(Item::X, n)]` sur sa ligne de `TILES` (vide par défaut = non constructible). Elle doit aussi avoir `breaks_into: Some(_)` (test `buildable_tiles_are_breakable`). `Game::build` retire le coût du sac (`remove_items`, tout ou rien) avant de poser la tuile demandée par `ClientMsg::Build(dir, tile)` ; une tuile sans coût est refusée. Exceptions : `Bridge` (pont) se pose uniquement sur `Tile::Water` (pas `DeepWater`, pas de terrain) ; `Sprout` (pousse de blé) uniquement sur `Grass`, `TallGrass`, `Dirt`, ou `Sand` irrigué (eau à 3 tuiles ou moins) ; toute autre tuile exige une cible praticable.

Tuile interactive (porte, portail) : `toggles_to: Some(Tile::X)` ; `Interact` la remplace par `X` (journal « You open the {nom de la tuile avant} » si `X` est praticable, « You close the {nom de la tuile après} » sinon, ex. « You open the door. », « You close the gate. »). Deux lignes réciproques suffisent (`Door` <-> `OpenDoor`, `Gate` <-> `OpenGate`) ; ajouter en fin de table (discriminants = format réseau/sauvegarde).

Tuile qui repousse : `regrow: Some((Tile::X, secondes))`. Quand une tuile avec `regrow` apparaît par `Game::break_tile`, `Game::build` ou broutage du blé mûr (`ai::act`) (ex. `BushEmpty` après cueillette d'un `BerryBush`, ou planté avec `b`), `Game::schedule_regrow` planifie son remplacement par `X` après le délai ; `Game::tick` l'applique (`TileChanged` aux joueurs). Générique : toute tuile avec `regrow` repousse, `BushEmpty` (300 s -> `BerryBush`), `Stump` (600 s -> `Tree`), `PineStump` (600 s -> `Pine`) et `Sprout` (600 s -> `Wheat`, 300 s si irriguée) l'utilisent. Une tuile changée avant l'échéance (mur posé, buisson cassé) n'est pas remplacée. Si un joueur ou un animal est sur la tuile et que `X` est un obstacle, la repousse est reportée de 10 s (`REGROW_RETRY`). Les échéances ne sont pas sauvegardées : `Game::from_save` replanifie chaque tuile `regrow` des chunks modifiés avec le délai complet.

## Tests de non-régression

Si tu changes le générateur, le bruit ou le RNG, le test golden (`golden_generation`, `crates/server/src/world/generator.rs`) casse : le mettre à jour seulement si le changement des mondes est voulu. Les tables sont aussi vérifiées par `species_rows_are_playable` et `effects_last_and_tiles_break_into_walkable` (`content/mod.rs`).
