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

pub struct Chunk {
    pub tiles: Vec<Tile>,
    pub biomes: Vec<Biome>,
    /// Differs from what the generator produces: must be saved.
    pub modified: bool,
    /// Animals generated with the chunk, not yet handed to the game.
    pending_spawns: Vec<(Species, Pos)>,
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

    /// Makes sure a chunk exists and hands over its animals the first time it is called for it.
    pub fn load(&mut self, cp: ChunkPos) -> Vec<(Species, Pos)> {
        self.chunk(cp);
        let fresh = self.spawned.insert(cp);
        let chunk = self.chunks.get_mut(&cp).expect("generated above");
        if fresh { std::mem::take(&mut chunk.pending_spawns) } else { Vec::new() }
    }

    /// The chunk, generated if needed (its animals wait in `pending_spawns` until [`World::load`]).
    fn chunk(&mut self, cp: ChunkPos) -> &mut Chunk {
        let (generator, spawned) = (&self.generator, &self.spawned);
        self.chunks.entry(cp).or_insert_with(|| {
            let g = generator.generate(cp);
            // A chunk whose animals were created before a restart regenerates without them.
            let pending_spawns = if spawned.contains(&cp) { Vec::new() } else { g.spawns };
            Chunk { tiles: g.tiles, biomes: g.biomes, modified: false, pending_spawns }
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
            let biomes = w.generator.generate(cp).biomes;
            w.chunks.insert(cp, Chunk { tiles, biomes, modified: true, pending_spawns: Vec::new() });
        }
        w
    }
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
