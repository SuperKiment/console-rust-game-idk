# shared

> Dépôt `console-rust-game-idk`, chemin `crates/shared/` (paquet `idk-shared`). Vérifié le 2026-12-16 depuis `crates/shared/Cargo.toml` et `crates/shared/src/`.

## À quoi ça sert

Code commun au serveur et au client, pour qu'ils ne puissent pas diverger :
- `src/geo.rs` : `Pos`, `ChunkPos`, `Dir`, `CHUNK_SIZE = 32`, conversions position/chunk/index local.
- `src/content/` : tables de contenu (`Tile`, `Biome`, `Species`, `Effect`, `Item`) générées par la macro `content_table!`, plus `Rgb`, `Glyph`, `PLAYER_GLYPH`, `PLAYER_COLORS`.
- `src/protocol.rs` : `ClientMsg`, `ServerMsg` (dont `Inventory`, sac complet du joueur), `PROTOCOL_VERSION`, `DEFAULT_PORT`, `VIEW_CHUNKS`, `KEEP_CHUNKS`, `MAX_NAME` (16), `MAX_CHAT` (240), `MAX_HP` (10), `is_hidden_char` (propriété Unicode `Default_Ignorable_Code_Point` + contrôles, sans contexte), `is_hidden_after` (idem avec contexte : garde un sélecteur de variante derrière un caractère visible), `strip_hidden`, `has_visible_char` (vrai s'il reste un caractère visible : ni blanc, ni caché, ni ZWJ seul, ni marque combinante courante), `clean_name` (nettoyage du nom, `player` si rien de visible, partagé serveur et client).
- `src/net.rs` : `split()`, `Reader::recv`, `Writer::send` (longueur + postcard).

## Techno

Bibliothèque Rust (`Cargo.toml` de `crates/shared`). Dépendances : `serde`, `postcard`, `tokio` (feature `net`), `tokio-util` (codec), `bytes`, `futures`.

## Dépendances

Ne dépend d'aucun autre crate du workspace. Utilisé par `idk-server` et `idk-client`.

## Place dans l'ensemble

Source de vérité du contenu (une ligne de table = variante + définition) et du format réseau. Le serveur lit les champs de gameplay (`walkable`, `breaks_into`, `drops`, `tool`, `tool_bonus`, `bonus`, `cost`, `toggles_to`, `regrow`, `light`, `Ai`, `spawns`, `BiomeDef.prowler`, `SpeciesDef.food`, `SpeciesDef.shear`, `ItemDef.damage`, `ItemDef.heal`, `ItemDef.armor`, `ItemDef.light`), le client les champs d'affichage (`glyph`, `fg`, `bg`, `light`, `connects`, `BiomeDef.precip`, `ItemDef.light` pour le rayon autour du joueur) et `cost` (panneau `you`).

## Tests

Tests unitaires dans `src/net.rs` (aller-retour TCP), `src/content/mod.rs` (glyphes larges, `stumps_have_distinct_glyphs`, `tall_grass_breaks_into_grass_and_drops_fiber`, biomes valides, invariants des espèces : `step_ms` > 0, phrases de caresse non vides, sons ; durée des effets ; tuiles cassées praticables ; `light_tiles_are_buildable` : toute tuile avec `light` > 0 est constructible), `src/content/species.rs` (`species_ascii_glyphs_are_unique`, `every_species_food_is_obtainable`, `species_sounds_are_short_cries`, `only_farm_animals_give_an_item_with_x`), `src/content/biomes.rs` (`elevation_bands_cover_range`, `climate_picks_nearest`, `cold_biomes_snow_desert_dry`), `src/content/items.rs` (`dropping_tiles_are_breakable`, `tool_tiles_have_a_drop`, `buildable_tiles_are_breakable`, `only_the_shield_protects`, `tool_bonus_requires_a_tool_and_valid_odds`, `planks_are_walkable_and_buildable`, `fence_blocks_and_is_buildable`, `flowers_drop_flower`, `berry_bush_drops_berry_and_empties`, `mushroom_drops_mushroom_and_is_walkable`, `item_names_are_unique`), `src/geo.rs` (géométrie), `src/protocol.rs` (`clean_name`, `is_hidden_char`, `strip_hidden`, `has_visible_char`, emoji `❤️` et ZWJ conservés). `cargo test -p idk-shared`.

## Docs liées

- [carto-protocole.md](../carto-protocole.md)
- [guide-ajout-contenu.md](../guide-ajout-contenu.md)
- [Carte du dépôt](../vue-ensemble.md)
