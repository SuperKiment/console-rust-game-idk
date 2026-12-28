//! Tile storage: chunks generated on demand, modifications tracked for saving.

mod generator;
mod noise;

use std::collections::{HashMap, HashSet};

use idk_shared::content::{Biome, Species, Tile};
use idk_shared::geo::{ChunkPos, Pos};
use idk_shared::protocol::ChunkData;

use crate::game::Inventory;

pub use generator::Generator;

/// Longueur maximale (en caractères) du texte d'un panneau.
pub const MAX_SIGN: usize = 120;
/// Portée, en chunks, des recherches d'un panneau de ruine (ruine suivante, comptoir, sanctuaire) et d'une carte au trésor.
const NEXT_RUIN_CHUNKS: i32 = 12;

pub struct Chunk {
    pub tiles: Vec<Tile>,
    pub biomes: Vec<Biome>,
    /// Differs from what the generator produces: must be saved.
    pub modified: bool,
    /// Animals generated with the chunk, not yet handed to the game.
    pending_spawns: Vec<(Species, Pos)>,
    /// Coin nord-ouest de la ruine générée dans ce chunk (butin et texte du panneau posés par [`World::load`]).
    ruin: Option<Pos>,
}

pub struct World {
    pub seed: u64,
    generator: Generator,
    chunks: HashMap<ChunkPos, Chunk>,
    /// Chunks whose animals were already created (survives restarts, prevents duplicates).
    spawned: HashSet<ChunkPos>,
    spawn: std::cell::OnceCell<Pos>,
    /// Texte des panneaux ; une entrée n'existe que tant que la tuile est un `Tile::Sign`.
    signs: HashMap<Pos, String>,
    /// Contenu des coffres ; une entrée n'existe que tant que la tuile est un `Tile::Chest`.
    chests: HashMap<Pos, Inventory>,
}

impl World {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            generator: Generator::new(seed),
            chunks: HashMap::new(),
            spawned: HashSet::new(),
            spawn: Default::default(),
            signs: HashMap::new(),
            chests: HashMap::new(),
        }
    }

    /// Makes sure a chunk exists and, the first time it is called for it, fills its ruin (chest
    /// and sign) and hands over its animals.
    pub fn load(&mut self, cp: ChunkPos) -> Vec<(Species, Pos)> {
        self.chunk(cp);
        let fresh = self.spawned.insert(cp);
        if !fresh {
            return Vec::new();
        }
        let chunk = self.chunks.get_mut(&cp).expect("generated above");
        let spawns = std::mem::take(&mut chunk.pending_spawns);
        // Pas de `set_tile` : le chunk reste non modifié, seuls `chests`, `signs` et `spawned` sont sauvegardés.
        if let Some(corner) = chunk.ruin {
            let (chest, sign) = (generator::ruin_chest(corner), generator::ruin_sign(corner));
            let has_sign = chunk.tiles[sign.local_index()] == Tile::Sign;
            if chunk.tiles[chest.local_index()] == Tile::Chest {
                self.chests.entry(chest).or_insert_with(|| self.generator.ruin_loot(cp));
            }
            if has_sign && !self.signs.contains_key(&sign) {
                let mut text = match self.next_ruin(sign) {
                    Some(p) => format!("Another ruin lies {} tiles {}.", sign.dist(p), sign.compass(p)),
                    None => "Nothing but wind beyond these walls.".to_string(),
                };
                if let Some(p) = self.nearest_outpost(sign) {
                    text += &format!(" Traders camp {} tiles {}.", sign.dist(p), sign.compass(p));
                }
                if let Some(p) = self.nearest_sanctuary(sign) {
                    text += &format!(" Sanctuary {} tiles {}.", sign.dist(p), sign.compass(p));
                }
                self.set_sign(sign, text);
            }
        }
        spawns
    }

    /// Coffre de la ruine la plus proche de `from`, à [`NEXT_RUIN_CHUNKS`] chunks ou moins, dont le chunk n'a
    /// jamais été chargé.
    fn next_ruin(&self, from: Pos) -> Option<Pos> {
        nearest(from, |cp| {
            let ruin = self.generator.ruin(cp).filter(|_| !self.spawned.contains(&cp));
            ruin.map(generator::ruin_chest)
        })
    }

    /// Étal du comptoir le plus proche de `from`, à [`NEXT_RUIN_CHUNKS`] chunks ou moins, chargé ou non.
    fn nearest_outpost(&self, from: Pos) -> Option<Pos> {
        nearest(from, |cp| self.generator.outpost(cp).map(generator::outpost_stall))
    }

    /// Centre du sanctuaire le plus proche de `from`, à [`NEXT_RUIN_CHUNKS`] chunks ou moins, chargé ou non.
    fn nearest_sanctuary(&self, from: Pos) -> Option<Pos> {
        nearest(from, |cp| self.generator.sanctuary(cp).map(generator::sanctuary_center))
    }

    /// Trésor non déterré le plus proche de `from`, à [`NEXT_RUIN_CHUNKS`] chunks ou moins. Ne génère aucun
    /// chunk : un chunk absent de la mémoire n'a jamais été creusé.
    pub fn treasure_near(&self, from: Pos) -> Option<Pos> {
        nearest(from, |cp| {
            self.generator
                .treasure(cp)
                .filter(|p| self.chunks.get(&cp).is_none_or(|c| c.tiles[p.local_index()] != Tile::Hole))
        })
    }

    /// Un trésor est (ou a été) enterré en `p`.
    pub fn is_treasure(&self, p: Pos) -> bool {
        self.generator.treasure(p.chunk()) == Some(p)
    }

    /// The chunk, generated if needed (its animals wait in `pending_spawns` until [`World::load`]).
    fn chunk(&mut self, cp: ChunkPos) -> &mut Chunk {
        let (generator, spawned) = (&self.generator, &self.spawned);
        self.chunks.entry(cp).or_insert_with(|| {
            let g = generator.generate(cp);
            // A chunk whose animals were created before a restart regenerates without them.
            let pending_spawns = if spawned.contains(&cp) { Vec::new() } else { g.spawns };
            Chunk { tiles: g.tiles, biomes: g.biomes, modified: false, pending_spawns, ruin: g.ruin }
        })
    }

    /// Tile at `p`. Unloaded chunks are generated (their animals are created later, when a player comes near).
    pub fn tile(&mut self, p: Pos) -> Tile {
        self.chunk(p.chunk()).tiles[p.local_index()]
    }

    /// Biome de la tuile `p` (chunk généré au besoin, comme `tile`).
    pub fn biome(&mut self, p: Pos) -> Biome {
        self.chunk(p.chunk()).biomes[p.local_index()]
    }

    /// Test : impose le biome d'une tuile.
    #[cfg(test)]
    pub fn set_biome(&mut self, p: Pos, biome: Biome) {
        self.chunk(p.chunk()).biomes[p.local_index()] = biome;
    }

    pub fn set_tile(&mut self, p: Pos, tile: Tile) {
        let c = self.chunk(p.chunk());
        c.tiles[p.local_index()] = tile;
        c.modified = true;
        if tile != Tile::Sign {
            self.signs.remove(&p);
        }
        if tile != Tile::Chest {
            self.chests.remove(&p);
        }
    }

    pub fn sign(&self, p: Pos) -> Option<&str> {
        self.signs.get(&p).map(String::as_str)
    }

    /// Texte tronqué à [`MAX_SIGN`] caractères. L'appelant garantit que la tuile est un `Sign`.
    pub fn set_sign(&mut self, p: Pos, text: String) {
        self.signs.insert(p, text.chars().take(MAX_SIGN).collect());
    }

    pub fn signs(&self) -> impl Iterator<Item = (Pos, &str)> {
        self.signs.iter().map(|(p, t)| (*p, t.as_str()))
    }

    pub fn chest(&self, p: Pos) -> Option<&Inventory> {
        self.chests.get(&p)
    }

    /// Contenu du coffre, créé vide au besoin. L'appelant garantit que la tuile est un `Chest`.
    pub fn chest_mut(&mut self, p: Pos) -> &mut Inventory {
        self.chests.entry(p).or_default()
    }

    pub fn chests(&self) -> impl Iterator<Item = (Pos, &Inventory)> {
        self.chests.iter().map(|(p, inv)| (*p, inv))
    }

    pub fn chunk_data(&mut self, cp: ChunkPos) -> ChunkData {
        let c = self.chunk(cp);
        ChunkData { pos: cp, tiles: c.tiles.clone(), biomes: c.biomes.clone() }
    }

    pub fn spawn_point(&self) -> Pos {
        *self.spawn.get_or_init(|| self.generator.spawn_point())
    }

    // --- persistence ---

    pub fn modified_chunks(&self) -> impl Iterator<Item = (ChunkPos, &Vec<Tile>)> {
        self.chunks.iter().filter(|(_, c)| c.modified).map(|(p, c)| (*p, &c.tiles))
    }

    pub fn spawned(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.spawned.iter().copied()
    }

    /// Rebuilds a world from saved data: modified chunks keep their tiles, others regenerate.
    pub fn restore(
        seed: u64,
        modified: impl IntoIterator<Item = (ChunkPos, Vec<Tile>)>,
        spawned: impl IntoIterator<Item = ChunkPos>,
    ) -> Self {
        let mut w = World::new(seed);
        w.spawned.extend(spawned);
        for (cp, tiles) in modified {
            let g = w.generator.generate(cp);
            let chunk =
                Chunk { tiles, biomes: g.biomes, modified: true, pending_spawns: Vec::new(), ruin: g.ruin };
            w.chunks.insert(cp, chunk);
        }
        w
    }
}

/// Case la plus proche de `from` parmi celles que `find` donne aux chunks à [`NEXT_RUIN_CHUNKS`] ou moins.
fn nearest(from: Pos, find: impl Fn(ChunkPos) -> Option<Pos>) -> Option<Pos> {
    let (c, r) = (from.chunk(), NEXT_RUIN_CHUNKS);
    (-r..=r)
        .flat_map(|dy| (-r..=r).map(move |dx| ChunkPos::new(c.x + dx, c.y + dy)))
        .filter_map(find)
        .min_by_key(|p| p.dist(from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use idk_shared::content::Item;

    #[test]
    fn reading_a_tile_does_not_lose_the_chunk_animals() {
        let mut w = World::new(9);
        // Find a chunk with animals, touch it through a tile read first, then load it.
        let cp = (0..200)
            .map(|i| ChunkPos::new(i, 0))
            .find(|cp| !World::new(9).load(*cp).is_empty())
            .expect("some chunk has animals");
        let expected = World::new(9).load(cp);
        w.tile(cp.origin());
        assert_eq!(w.load(cp), expected);
        assert!(w.load(cp).is_empty(), "animals are handed over once");
    }

    #[test]
    fn restored_world_does_not_respawn_animals() {
        let cp = ChunkPos::new(0, 0);
        let mut w = World::restore(9, [], [cp]);
        assert!(w.load(cp).is_empty());
    }

    /// Premier chunk (graine 5) qui porte une ruine, et la case de son coffre.
    fn ruin_chunk() -> (ChunkPos, Pos) {
        let g = Generator::new(5);
        (0..500)
            .map(|i| ChunkPos::new(i, 0))
            .find_map(|cp| g.ruin(cp).map(|corner| (cp, generator::ruin_chest(corner))))
            .expect("some chunk has a ruin")
    }

    #[test]
    fn loading_a_ruin_chunk_fills_its_chest_without_marking_it_modified() {
        let (cp, chest) = ruin_chunk();
        let mut w = World::new(5);
        w.tile(chest);
        assert_eq!(w.chest(chest), None, "le butin est posé par load");
        w.load(cp);
        assert_eq!(w.chest(chest), Some(&Generator::new(5).ruin_loot(cp)));
        assert_eq!(w.modified_chunks().count(), 0);
        w.chest_mut(chest).clear();
        w.load(cp);
        assert_eq!(w.chest(chest), Some(&vec![]), "un coffre vidé ne se remplit pas de nouveau");
    }

    #[test]
    fn ruin_sign_points_to_the_nearest_unexplored_ruin() {
        let (cp, chest) = ruin_chunk();
        let sign = generator::ruin_sign(Generator::new(5).ruin(cp).unwrap());
        let mut w = World::new(5);
        w.load(cp);
        let first = w.next_ruin(sign).expect("une ruine à portée");
        assert_ne!(first, chest);
        assert_eq!(w.tile(first), Tile::Chest, "la ruine désignée existe");
        let camp = w.nearest_outpost(sign).expect("un comptoir à portée");
        let sanctuary = w.nearest_sanctuary(sign).expect("un sanctuaire à portée");
        let camp = format!(
            "Traders camp {} tiles {}. Sanctuary {} tiles {}.",
            sign.dist(camp),
            sign.compass(camp),
            sign.dist(sanctuary),
            sign.compass(sanctuary)
        );
        let text = format!("Another ruin lies {} tiles {}. {camp}", sign.dist(first), sign.compass(first));
        assert_eq!(w.sign(sign), Some(text.as_str()));
        assert_eq!(w.modified_chunks().count(), 0);

        // Même panneau, mais la première ruine est déjà explorée : il en désigne une autre, plus loin.
        let mut w = World::new(5);
        w.load(first.chunk());
        w.load(cp);
        let second = w.next_ruin(sign).expect("une autre ruine à portée");
        assert_ne!(second, first);
        assert!(sign.dist(second) >= sign.dist(first));
        let text = format!("Another ruin lies {} tiles {}. {camp}", sign.dist(second), sign.compass(second));
        assert_eq!(w.sign(sign), Some(text.as_str()));
    }

    #[test]
    fn ruin_sign_without_any_unexplored_ruin_or_camp_still_names_a_sanctuary() {
        // Graine 5 : ruine sans aucun comptoir à portée.
        let cp = ChunkPos::new(19, 11);
        let r = NEXT_RUIN_CHUNKS;
        let around = (-r..=r)
            .flat_map(|dy| (-r..=r).map(move |dx| ChunkPos::new(cp.x + dx, cp.y + dy)))
            .filter(|c| *c != cp);
        let mut w = World::restore(5, [], around);
        w.load(cp);
        let sign = generator::ruin_sign(Generator::new(5).ruin(cp).unwrap());
        assert_eq!(w.sign(sign), Some("Nothing but wind beyond these walls. Sanctuary 328 tiles NE."));
    }

    #[test]
    fn ruin_sign_mentions_the_nearest_camp_even_if_explored() {
        // Graine 5 : ruine de coin (15, -103) ; tout est exploré à portée, comptoirs compris.
        let cp = Pos::new(15, -103).chunk();
        let r = NEXT_RUIN_CHUNKS;
        let around = (-r..=r)
            .flat_map(|dy| (-r..=r).map(move |dx| ChunkPos::new(cp.x + dx, cp.y + dy)))
            .filter(|c| *c != cp);
        let mut w = World::restore(5, [], around);
        w.load(cp);
        let sign = generator::ruin_sign(Generator::new(5).ruin(cp).unwrap());
        assert_eq!(
            w.sign(sign),
            Some("Nothing but wind beyond these walls. Traders camp 123 tiles E. Sanctuary 187 tiles SW.")
        );
        assert_eq!(w.tile(Pos::new(143, -125)), Tile::Stall, "le comptoir désigné existe");
    }

    #[test]
    fn the_longest_ruin_sign_fits() {
        let far = NEXT_RUIN_CHUNKS * 32 + 31;
        let text = format!(
            "Another ruin lies {far} tiles NW. Traders camp {far} tiles NW. Sanctuary {far} tiles NW."
        );
        assert!(text.chars().count() <= MAX_SIGN);
    }

    #[test]
    fn a_sanctuary_hands_over_its_colossus_once() {
        let g = Generator::new(5);
        let (cp, corner) = (0..2000)
            .map(|i| ChunkPos::new(i % 50, i / 50))
            .find_map(|cp| g.sanctuary(cp).map(|c| (cp, c)))
            .expect("un sanctuaire");
        let colossus = (Species::Colossus, generator::sanctuary_center(corner));
        let mut w = World::new(5);
        assert!(w.load(cp).contains(&colossus));
        assert!(w.load(cp).is_empty());
        assert_eq!(w.modified_chunks().count(), 0);
        assert!(World::restore(5, [], [cp]).load(cp).is_empty(), "pas de second colosse au redémarrage");
    }

    #[test]
    fn already_spawned_ruin_chunk_has_an_empty_chest() {
        let (cp, chest) = ruin_chunk();
        let mut w = World::restore(5, [], [cp]);
        w.load(cp);
        assert_eq!(w.tile(chest), Tile::Chest);
        assert_eq!(w.chest(chest), None);
    }

    #[test]
    fn modified_chunk_never_loaded_gets_loot_only_if_the_chest_is_still_there() {
        let (cp, chest) = ruin_chunk();
        let tiles = Generator::new(5).generate(cp).tiles;
        let mut kept = World::restore(5, [(cp, tiles.clone())], []);
        kept.load(cp);
        assert!(kept.chest(chest).is_some());
        let mut broken = World::restore(5, [(cp, tiles)], []);
        broken.set_tile(chest, Tile::Grass);
        broken.load(cp);
        assert_eq!(broken.chest(chest), None);
    }

    #[test]
    fn treasure_near_generates_no_chunk_and_skips_holes() {
        let mut w = World::new(5);
        let from = Pos::new(0, 0);
        let first = w.treasure_near(from).expect("un trésor à portée");
        assert!(w.chunks.is_empty());
        w.set_tile(first, Tile::Hole);
        let second = w.treasure_near(from).expect("un autre trésor à portée");
        assert_ne!(second, first);
        assert_eq!(w.chunks.len(), 1);
    }

    #[test]
    fn set_sign_truncates_to_max() {
        let mut w = World::new(1);
        let p = Pos::new(0, 0);
        w.set_tile(p, Tile::Sign);
        w.set_sign(p, "é".repeat(MAX_SIGN + 30));
        assert_eq!(w.sign(p).unwrap().chars().count(), MAX_SIGN);
    }

    #[test]
    fn replacing_the_tile_clears_the_sign_text() {
        let mut w = World::new(1);
        let p = Pos::new(0, 0);
        w.set_tile(p, Tile::Sign);
        w.set_sign(p, "hi".into());
        w.set_tile(p, Tile::Sign);
        assert_eq!(w.sign(p), Some("hi"), "rewriting a sign keeps its text");
        w.set_tile(p, Tile::Grass);
        assert_eq!(w.sign(p), None);
    }

    #[test]
    fn replacing_the_tile_clears_the_chest_contents() {
        let mut w = World::new(1);
        let p = Pos::new(0, 0);
        w.set_tile(p, Tile::Chest);
        assert_eq!(w.chest(p), None);
        w.chest_mut(p).push((Item::Wood, 2));
        w.set_tile(p, Tile::Chest);
        assert_eq!(w.chest(p), Some(&vec![(Item::Wood, 2)]), "rewriting a chest keeps its contents");
        assert_eq!(w.chests().count(), 1);
        w.set_tile(p, Tile::Grass);
        assert_eq!(w.chest(p), None);
        assert_eq!(w.chests().count(), 0);
    }
}
