//! Procedural chunk generation, driven entirely by the biome table.

use idk_shared::content::{Biome, Item, Species, Tile};
use idk_shared::geo::{CHUNK_AREA, CHUNK_SIZE, ChunkPos, Pos};

use super::noise::fbm;
use crate::game::Inventory;
use crate::rng::{Rng, hash2};

pub struct Generator {
    seed: u64,
}

pub struct Generated {
    pub tiles: Vec<Tile>,
    pub biomes: Vec<Biome>,
    /// Animals to create the first time this chunk exists.
    pub spawns: Vec<(Species, Pos)>,
    /// Coin nord-ouest de la ruine du chunk, si elle existe.
    pub ruin: Option<Pos>,
}

/// Dessin d'une ruine, ligne par ligne (`.` = terrain laissé tel quel).
const RUIN: [&str; 7] = ["##.####", "#,,,,,#", "#,,$,,.", ".,,,,,#", "#,,,,?#", "#,,,,,.", "##.#.##"];
/// Côté d'une ruine, en cases.
const RUIN_SIZE: i32 = RUIN.len() as i32;
/// Un chunk sur `RUIN_ODDS` reçoit une ruine.
const RUIN_ODDS: u64 = 20;
/// Dessin d'un comptoir (abri éclairé avec un étal), même légende que `RUIN`.
const OUTPOST: [&str; 5] = ["#####", "#=S=#", "#===#", "i===i", ".===."];
/// Côté d'un comptoir, en cases.
const OUTPOST_SIZE: i32 = OUTPOST.len() as i32;
/// Un chunk sur `OUTPOST_ODDS` reçoit un comptoir, sauf s'il porte déjà une ruine.
const OUTPOST_ODDS: u64 = 60;
/// Un chunk sur `TREASURE_ODDS` cache un trésor, sauf s'il porte une ruine ou un comptoir.
const TREASURE_ODDS: u64 = 30;
/// Dessin d'un sanctuaire (grande salle du colosse, piliers isolés pour se cacher), même légende que `RUIN`.
const SANCTUARY: [&str; 11] = [
    "###########",
    "#,,,,,,,,,#",
    "#,,,,#,,,,#",
    "#,,i,,,i,,#",
    "#,,,,,,,,,#",
    "#,#,,,,,#,#",
    "#,,,,,,,,,#",
    "#,,i,,,i,,#",
    "#,,,,#,,,,#",
    "#,,,,,,,,,#",
    "####,,,####",
];
/// Côté d'un sanctuaire, en cases.
const SANCTUARY_SIZE: i32 = SANCTUARY.len() as i32;
/// Un chunk sur `SANCTUARY_ODDS` reçoit un sanctuaire, sauf s'il porte une ruine, un comptoir ou un trésor.
const SANCTUARY_ODDS: u64 = 150;
/// Biomes d'eau et de relief : ni les coins ni le centre d'une ruine, d'un comptoir ou d'un sanctuaire n'y tombent, ni un trésor.
const NO_RUIN_BIOMES: &[Biome] = &[Biome::DeepLake, Biome::Lake, Biome::Shore, Biome::Mountain, Biome::Peak];
/// Butin possible d'un coffre de ruine : (objet, minimum, maximum).
const LOOT: &[(Item, u16, u16)] = &[
    (Item::Wood, 5, 15),
    (Item::Stone, 5, 15),
    (Item::Seed, 2, 6),
    (Item::Bread, 1, 3),
    (Item::Cake, 1, 1),
    (Item::Iron, 1, 3),
    (Item::Map, 1, 1),
];
/// Nombre de lignes différentes de `LOOT` dans un coffre.
const LOOT_LINES: usize = 3;

/// Case du coffre (`$` du dessin) d'une ruine de coin nord-ouest `corner`.
pub fn ruin_chest(corner: Pos) -> Pos {
    Pos::new(corner.x + 3, corner.y + 2)
}

/// Case du panneau (`?` du dessin) d'une ruine de coin nord-ouest `corner`.
pub fn ruin_sign(corner: Pos) -> Pos {
    Pos::new(corner.x + 5, corner.y + 4)
}

/// Case de l'étal (`S` du dessin) d'un comptoir de coin nord-ouest `corner`.
pub fn outpost_stall(corner: Pos) -> Pos {
    Pos::new(corner.x + 2, corner.y + 1)
}

/// Case centrale d'un sanctuaire de coin nord-ouest `corner` : le colosse y apparaît.
pub fn sanctuary_center(corner: Pos) -> Pos {
    Pos::new(corner.x + SANCTUARY_SIZE / 2, corner.y + SANCTUARY_SIZE / 2)
}

impl Generator {
    pub fn new(seed: u64) -> Self {
        Self { seed }
    }

    pub fn biome(&self, p: Pos) -> Biome {
        let s = self.seed;
        let elevation = fbm(s, p.x, p.y, 160.0, 5);
        let temperature = fbm(s ^ 0x7E3A, p.x, p.y, 420.0, 3) * 1.2 + 0.5;
        let moisture = fbm(s ^ 0x5C11, p.x, p.y, 300.0, 3) * 1.2 + 0.5;
        Biome::select(elevation, temperature, moisture)
    }

    pub fn tile(&self, p: Pos, biome: Biome) -> Tile {
        let palette = biome.def().tiles;
        let total: u32 = palette.iter().map(|(_, w)| *w as u32).sum();
        let mut roll = (hash2(self.seed ^ 0x711E, p.x, p.y) % total as u64) as u32;
        for (tile, w) in palette {
            if roll < *w as u32 {
                return *tile;
            }
            roll -= *w as u32;
        }
        unreachable!("weights sum to total")
    }

    /// Hachage du chunk dont dérivent la présence, la position et le butin de sa ruine.
    fn ruin_hash(&self, cp: ChunkPos) -> u64 {
        hash2(self.seed ^ 0x2019, cp.x, cp.y)
    }

    /// Coin nord-ouest de la ruine du chunk `cp`, s'il en a une. Elle tient entière dans le chunk.
    pub fn ruin(&self, cp: ChunkPos) -> Option<Pos> {
        self.site(cp, self.ruin_hash(cp), RUIN_ODDS, RUIN_SIZE)
    }

    /// Coin nord-ouest du comptoir du chunk `cp`, s'il en a un. Jamais dans un chunk à ruine.
    pub fn outpost(&self, cp: ChunkPos) -> Option<Pos> {
        let h = hash2(self.seed ^ 0x7ADE, cp.x, cp.y);
        self.site(cp, h, OUTPOST_ODDS, OUTPOST_SIZE).filter(|_| self.ruin(cp).is_none())
    }

    /// Case du trésor enterré du chunk `cp`, s'il en a un. Jamais dans un chunk à ruine ou à comptoir. Rien
    /// n'est dessiné : `generate` l'ignore.
    pub fn treasure(&self, cp: ChunkPos) -> Option<Pos> {
        let h = hash2(self.seed ^ 0x607D, cp.x, cp.y);
        self.site(cp, h, TREASURE_ODDS, 1).filter(|_| self.ruin(cp).is_none() && self.outpost(cp).is_none())
    }

    /// Coin nord-ouest du sanctuaire du chunk `cp`, s'il en a un. Jamais dans un chunk à ruine, à comptoir ou
    /// à trésor.
    pub fn sanctuary(&self, cp: ChunkPos) -> Option<Pos> {
        let h = hash2(self.seed ^ 0x5A9C, cp.x, cp.y);
        self.site(cp, h, SANCTUARY_ODDS, SANCTUARY_SIZE)
            .filter(|_| self.ruin(cp).is_none() && self.outpost(cp).is_none() && self.treasure(cp).is_none())
    }

    /// Coin nord-ouest d'un carré de côté `size` tiré du hachage `h` : 1 chunk sur `odds`, hors
    /// `NO_RUIN_BIOMES`.
    fn site(&self, cp: ChunkPos, h: u64, odds: u64, size: i32) -> Option<Pos> {
        if !h.is_multiple_of(odds) {
            return None;
        }
        let span = (CHUNK_SIZE - size + 1) as u64;
        let o = cp.origin();
        let corner = Pos::new(o.x + ((h >> 16) % span) as i32, o.y + ((h >> 40) % span) as i32);
        let end = size - 1;
        [(0, 0), (end, 0), (0, end), (end, end), (end / 2, end / 2)]
            .iter()
            .all(|(dx, dy)| !NO_RUIN_BIOMES.contains(&self.biome(Pos::new(corner.x + dx, corner.y + dy))))
            .then_some(corner)
    }

    /// Butin du coffre de la ruine du chunk `cp` : `LOOT_LINES` objets différents.
    pub fn ruin_loot(&self, cp: ChunkPos) -> Inventory {
        let mut rng = Rng::new(self.ruin_hash(cp));
        let mut table = LOOT.to_vec();
        (0..LOOT_LINES)
            .map(|_| {
                let (item, min, max) = table.swap_remove(rng.below(table.len()));
                (item, min + rng.below((max - min + 1) as usize) as u16)
            })
            .collect()
    }

    pub fn generate(&self, cp: ChunkPos) -> Generated {
        let biomes: Vec<Biome> = (0..CHUNK_AREA).map(|i| self.biome(cp.tile_pos(i))).collect();
        let mut tiles: Vec<Tile> =
            biomes.iter().enumerate().map(|(i, b)| self.tile(cp.tile_pos(i), *b)).collect();
        // Avant les animaux : aucun n'apparaît dans un mur.
        let ruin = self.ruin(cp);
        if let Some(corner) = ruin {
            draw(&mut tiles, corner, &RUIN);
        }
        if let Some(corner) = self.outpost(cp) {
            draw(&mut tiles, corner, &OUTPOST);
        }
        let sanctuary = self.sanctuary(cp);
        if let Some(corner) = sanctuary {
            draw(&mut tiles, corner, &SANCTUARY);
        }

        let mut rng = Rng::new(hash2(self.seed ^ 0x5BA3, cp.x, cp.y));
        let mut spawns = Vec::new();
        let center = biomes[CHUNK_AREA / 2 + CHUNK_SIZE as usize / 2];
        for (species, avg) in center.def().spawns {
            let count = avg.floor() as usize + rng.chance(avg.fract()) as usize;
            for _ in 0..count {
                // A few attempts to land on walkable ground of the right biome.
                let spot = (0..8).map(|_| rng.below(CHUNK_AREA)).find(|&i| {
                    tiles[i].def().walkable
                        && biomes[i] == center
                        && !spawns.iter().any(|(_, p)| *p == cp.tile_pos(i))
                });
                if let Some(i) = spot {
                    spawns.push((*species, cp.tile_pos(i)));
                }
            }
        }
        // Le gardien ou le colosse, après les animaux et sans consommer `rng` : leur tirage ne change pas.
        if let Some(corner) = ruin {
            spawns.push((Species::Guardian, Pos::new(corner.x + 3, corner.y + 3)));
        }
        if let Some(corner) = sanctuary {
            let center = sanctuary_center(corner);
            // Un animal déjà tiré au centre laisse sa place.
            spawns.retain(|(_, p)| *p != center);
            spawns.push((Species::Colossus, center));
        }
        Generated { tiles, biomes, spawns, ruin }
    }

    /// `p` est dans le carré d'une ruine, d'un comptoir ou d'un sanctuaire.
    fn in_building(&self, p: Pos) -> bool {
        let inside = |corner: Option<Pos>, size: i32| {
            corner.is_some_and(|c| (c.x..c.x + size).contains(&p.x) && (c.y..c.y + size).contains(&p.y))
        };
        inside(self.ruin(p.chunk()), RUIN_SIZE)
            || inside(self.outpost(p.chunk()), OUTPOST_SIZE)
            || inside(self.sanctuary(p.chunk()), SANCTUARY_SIZE)
    }

    /// Walkable tile near the origin where new players appear, preferably in a welcoming biome.
    pub fn spawn_point(&self) -> Pos {
        let ok = |p: Pos, biomes: &[Biome]| {
            let b = self.biome(p);
            // `tile` ignore les ruines, comptoirs et sanctuaires : on écarte leur carré entier.
            biomes.contains(&b) && self.tile(p, b).def().walkable && !self.in_building(p)
        };
        let land: Vec<Biome> =
            Biome::ALL.iter().copied().filter(|b| b.def().elevation.0 >= LAND_MIN).collect();
        for biomes in [SPAWN_BIOMES, &land] {
            // Expanding square rings around (0, 0), sampled every 8 tiles.
            for r in (0..4000i32).step_by(8) {
                for i in (-r..=r).step_by(8) {
                    for p in [Pos::new(i, -r), Pos::new(i, r), Pos::new(-r, i), Pos::new(r, i)] {
                        if ok(p, biomes) {
                            return p;
                        }
                    }
                }
            }
        }
        Pos::default()
    }
}

/// Pose le dessin `rows` (`RUIN`, `OUTPOST` ou `SANCTUARY`) sur les tuiles du chunk qui contient `corner`.
fn draw(tiles: &mut [Tile], corner: Pos, rows: &[&str]) {
    for (dy, row) in (0..).zip(rows) {
        for (dx, c) in (0..).zip(row.chars()) {
            let tile = match c {
                '#' => Tile::Wall,
                ',' => Tile::Gravel,
                '$' => Tile::Chest,
                '?' => Tile::Sign,
                '=' => Tile::Planks,
                'S' => Tile::Stall,
                'i' => Tile::Torch,
                _ => continue,
            };
            tiles[Pos::new(corner.x + dx, corner.y + dy).local_index()] = tile;
        }
    }
}

/// Biomes new players preferably appear in.
const SPAWN_BIOMES: &[Biome] = &[Biome::Plains, Biome::Meadow];
/// Lowest elevation considered dry land for the fallback spawn search.
const LAND_MIN: f32 = -0.3;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_is_deterministic() {
        let a = Generator::new(42).generate(ChunkPos::new(3, -2));
        let b = Generator::new(42).generate(ChunkPos::new(3, -2));
        assert_eq!(a.tiles, b.tiles);
        assert_eq!(a.spawns, b.spawns);
        assert_ne!(Generator::new(43).generate(ChunkPos::new(3, -2)).tiles, a.tiles);
    }

    #[test]
    fn spawn_point_is_walkable() {
        for seed in 0..5 {
            let g = Generator::new(seed);
            let p = g.spawn_point();
            assert!(g.tile(p, g.biome(p)).def().walkable);
        }
    }

    #[test]
    fn spawn_point_is_never_inside_a_ruin() {
        // Graines où la recherche sans ruines tombait sur un mur (689) ou dans l'enceinte (1368).
        for seed in [689, 1368] {
            let g = Generator::new(seed);
            let p = g.spawn_point();
            assert!(!g.in_building(p), "graine {seed} : apparition {p:?} dans une ruine");
        }
    }

    #[test]
    fn spawn_point_is_never_inside_an_outpost() {
        // Graines où la recherche sans comptoirs tombait dans l'un d'eux.
        for seed in [3373, 3610, 9562] {
            let g = Generator::new(seed);
            let p = g.spawn_point();
            assert!(!g.in_building(p), "graine {seed} : apparition {p:?} dans un comptoir");
        }
    }

    #[test]
    fn every_biome_appears_somewhere() {
        // Coarse survey across a few seeds: catches thresholds that make a biome unreachable.
        let mut seen = std::collections::HashSet::new();
        for seed in 0..3 {
            let g = Generator::new(seed);
            for y in (-4000..4000).step_by(40) {
                for x in (-4000..4000).step_by(40) {
                    seen.insert(g.biome(Pos::new(x, y)));
                }
            }
        }
        let missing: Vec<_> = Biome::ALL.iter().filter(|b| !seen.contains(b)).map(|b| b.def().name).collect();
        assert!(missing.is_empty(), "unreachable biomes: {missing:?}");
    }

    /// Coins des ruines trouvées sur 2000 chunks autour de (0, 0).
    fn ruins(g: &Generator) -> Vec<(ChunkPos, Pos)> {
        (-20..20)
            .flat_map(|y| (-25..25).map(move |x| ChunkPos::new(x, y)))
            .filter_map(|cp| g.ruin(cp).map(|corner| (cp, corner)))
            .collect()
    }

    #[test]
    fn ruins_are_deterministic_and_seed_dependent() {
        let a = ruins(&Generator::new(5));
        assert_eq!(a, ruins(&Generator::new(5)));
        assert_ne!(a, ruins(&Generator::new(6)));
    }

    #[test]
    fn ruins_are_whole_and_dry() {
        let g = Generator::new(5);
        let found = ruins(&g);
        assert!((20..=100).contains(&found.len()), "1 chunk sur 20 au plus : {}", found.len());
        for (cp, corner) in found {
            let out = g.generate(cp);
            assert_eq!(out.ruin, Some(corner));
            for (dy, row) in (0..).zip(RUIN) {
                for (dx, c) in (0..).zip(row.chars()) {
                    let p = Pos::new(corner.x + dx, corner.y + dy);
                    assert_eq!(p.chunk(), cp, "la ruine tient dans son chunk");
                    let tile = out.tiles[p.local_index()];
                    let expected = match c {
                        '#' => Tile::Wall,
                        ',' => Tile::Gravel,
                        '$' => Tile::Chest,
                        '?' => Tile::Sign,
                        _ => g.tile(p, g.biome(p)),
                    };
                    assert_eq!(tile, expected, "{p:?}");
                    assert!(!matches!(tile, Tile::Water | Tile::DeepWater), "eau en {p:?}");
                }
            }
            assert_eq!(out.tiles[ruin_chest(corner).local_index()], Tile::Chest);
            assert_eq!(out.tiles[ruin_sign(corner).local_index()], Tile::Sign);
            let guardian = (Species::Guardian, Pos::new(corner.x + 3, corner.y + 3));
            assert_eq!(out.spawns.last(), Some(&guardian), "un gardien par ruine, après les animaux");
            for (_, p) in out.spawns {
                assert!(out.tiles[p.local_index()].def().walkable, "animal dans un mur : {p:?}");
            }
        }
    }

    /// Comptoirs trouvés sur 2000 chunks autour de (0, 0).
    fn outposts(g: &Generator) -> Vec<(ChunkPos, Pos)> {
        (-20..20)
            .flat_map(|y| (-25..25).map(move |x| ChunkPos::new(x, y)))
            .filter_map(|cp| g.outpost(cp).map(|corner| (cp, corner)))
            .collect()
    }

    #[test]
    fn outposts_are_deterministic_and_seed_dependent() {
        let a = outposts(&Generator::new(5));
        assert_eq!(a, outposts(&Generator::new(5)));
        assert_ne!(a, outposts(&Generator::new(6)));
    }

    #[test]
    fn outposts_are_whole_and_never_share_a_chunk_with_a_ruin() {
        let g = Generator::new(5);
        let found = outposts(&g);
        assert!((5..=50).contains(&found.len()), "1 chunk sur 60 au plus : {}", found.len());
        for (cp, corner) in found {
            assert_eq!(g.ruin(cp), None);
            let out = g.generate(cp);
            for (dy, row) in (0..).zip(OUTPOST) {
                for (dx, c) in (0..).zip(row.chars()) {
                    let p = Pos::new(corner.x + dx, corner.y + dy);
                    assert_eq!(p.chunk(), cp, "le comptoir tient dans son chunk");
                    let expected = match c {
                        '#' => Tile::Wall,
                        '=' => Tile::Planks,
                        'S' => Tile::Stall,
                        'i' => Tile::Torch,
                        _ => g.tile(p, g.biome(p)),
                    };
                    assert_eq!(out.tiles[p.local_index()], expected, "{p:?}");
                }
            }
            assert_eq!(out.tiles[outpost_stall(corner).local_index()], Tile::Stall);
            for (species, p) in out.spawns {
                assert_ne!(species, Species::Guardian, "pas de gardien hors des ruines");
                assert!(out.tiles[p.local_index()].def().walkable, "animal dans un mur : {p:?}");
            }
        }
    }

    #[test]
    fn treasures_are_deterministic_reachable_and_outside_buildings() {
        let treasures = |g: &Generator| -> Vec<(ChunkPos, Pos)> {
            (-20..20)
                .flat_map(|y| (-25..25).map(move |x| ChunkPos::new(x, y)))
                .filter_map(|cp| g.treasure(cp).map(|p| (cp, p)))
                .collect()
        };
        let g = Generator::new(5);
        let found = treasures(&g);
        assert_eq!(found, treasures(&Generator::new(5)));
        assert_ne!(found, treasures(&Generator::new(6)));
        assert!((10..=90).contains(&found.len()), "1 chunk sur 30 au plus : {}", found.len());
        for (cp, p) in found {
            assert_eq!(p.chunk(), cp);
            assert_eq!((g.ruin(cp), g.outpost(cp)), (None, None));
            let def = g.generate(cp).tiles[p.local_index()].def();
            assert!(
                def.walkable || def.breaks_into.is_some(),
                "trésor inatteignable en {p:?} : {}",
                def.name
            );
        }
    }

    /// Sanctuaires trouvés sur 2000 chunks autour de (0, 0).
    fn sanctuaries(g: &Generator) -> Vec<(ChunkPos, Pos)> {
        (-20..20)
            .flat_map(|y| (-25..25).map(move |x| ChunkPos::new(x, y)))
            .filter_map(|cp| g.sanctuary(cp).map(|corner| (cp, corner)))
            .collect()
    }

    #[test]
    fn sanctuaries_are_whole_alone_in_their_chunk_and_hold_a_colossus() {
        let g = Generator::new(5);
        let found = sanctuaries(&g);
        assert_eq!(found, sanctuaries(&Generator::new(5)));
        assert_ne!(found, sanctuaries(&Generator::new(6)));
        assert!((2..=30).contains(&found.len()), "1 chunk sur 150 au plus : {}", found.len());
        for (cp, corner) in found {
            assert_eq!((g.ruin(cp), g.outpost(cp), g.treasure(cp)), (None, None, None));
            let out = g.generate(cp);
            for (dy, row) in (0..).zip(SANCTUARY) {
                for (dx, c) in (0..).zip(row.chars()) {
                    let p = Pos::new(corner.x + dx, corner.y + dy);
                    assert_eq!(p.chunk(), cp, "le sanctuaire tient dans son chunk");
                    let expected = match c {
                        '#' => Tile::Wall,
                        ',' => Tile::Gravel,
                        _ => Tile::Torch,
                    };
                    assert_eq!(out.tiles[p.local_index()], expected, "{p:?}");
                }
            }
            let colossus = (Species::Colossus, sanctuary_center(corner));
            assert_eq!(out.spawns.last(), Some(&colossus), "un colosse, après les animaux");
            assert_eq!(out.spawns.iter().filter(|(_, p)| *p == colossus.1).count(), 1);
            for (_, p) in out.spawns {
                assert!(out.tiles[p.local_index()].def().walkable, "animal dans un mur : {p:?}");
            }
        }
    }

    #[test]
    fn every_sanctuary_floor_tile_is_reachable_from_the_entrance() {
        let floor: std::collections::HashSet<(i32, i32)> = (0..)
            .zip(SANCTUARY)
            .flat_map(|(y, row)| (0..).zip(row.chars()).filter(|(_, c)| *c == ',').map(move |(x, _)| (x, y)))
            .collect();
        let mut seen = std::collections::HashSet::from([(5, 10)]);
        let mut todo = vec![(5, 10)];
        while let Some((x, y)) = todo.pop() {
            for next in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
                if floor.contains(&next) && seen.insert(next) {
                    todo.push(next);
                }
            }
        }
        assert_eq!(seen, floor);
        assert!([(4, 10), (5, 10), (6, 10)].iter().all(|p| floor.contains(p)), "entrée de 3 cases au sud");
    }

    /// Golden : ajouter une structure ne déplace ni les ruines, ni les comptoirs, ni les trésors.
    #[test]
    fn golden_sites() {
        let g = Generator::new(5);
        let hash = |find: fn(&Generator, ChunkPos) -> Option<Pos>| {
            let all = (-20..20).flat_map(|y| (-25..25).map(move |x| ChunkPos::new(x, y)));
            let sites = all.filter_map(|cp| find(&g, cp));
            fnv1a(sites.flat_map(|p| [p.x, p.y]).flat_map(i32::to_le_bytes))
        };
        let got = [hash(Generator::ruin), hash(Generator::outpost), hash(Generator::treasure)];
        assert_eq!(
            got,
            [12660873348327162714, 17878571984416122798, 617971088572573157],
            "une structure existante a bougé"
        );
    }

    #[test]
    fn ruin_loot_is_three_different_items_within_bounds() {
        let g = Generator::new(5);
        let mut seen = std::collections::HashSet::new();
        for (cp, _) in ruins(&g) {
            let loot = g.ruin_loot(cp);
            assert_eq!(loot, g.ruin_loot(cp));
            let items: std::collections::HashSet<_> = loot.iter().map(|(item, _)| *item).collect();
            assert_eq!((loot.len(), items.len()), (3, 3), "{loot:?}");
            for (item, n) in loot {
                let (_, min, max) = LOOT.iter().find(|line| line.0 == item).expect("objet de la table");
                assert!((*min..=*max).contains(&n), "{item:?} x{n}");
                seen.insert(item);
            }
        }
        assert_eq!(seen.len(), LOOT.len(), "toute la table sort");
    }

    /// FNV-1a 64 bits maison : sortie garantie stable (contrairement à `DefaultHasher`).
    fn fnv1a(bytes: impl IntoIterator<Item = u8>) -> u64 {
        bytes
            .into_iter()
            .fold(0xCBF2_9CE4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01B3))
    }

    /// Golden : seed fixe, chunks dont négatifs. Si ce test casse, le générateur, le bruit ou le RNG
    /// a changé.
    #[test]
    fn golden_generation() {
        const MSG: &str = "le générateur a changé : les mondes existants changeront ; mettre à jour le golden seulement si voulu";
        let g = Generator::new(1234);
        let mut got = Vec::new();
        for (x, y) in [(0, 0), (-3, 5), (-7, -2)] {
            let out = g.generate(ChunkPos::new(x, y));
            let tiles = fnv1a(out.tiles.iter().flat_map(|t| (*t as u16).to_le_bytes()));
            let biomes = fnv1a(out.biomes.iter().flat_map(|b| (*b as u16).to_le_bytes()));
            let spawns: Vec<_> = out.spawns.iter().map(|(s, p)| (s.def().name, p.x, p.y)).collect();
            got.push((tiles, biomes, spawns));
        }
        let expected = vec![
            (8302391169136521743, 9390684443042579344, vec![]),
            (16088214437430752799, 14064201926726868322, vec![("duck", -89, 169)]),
            (15750686000984056924, 17805690994692547365, vec![("sheep", -203, -38), ("cow", -215, -55)]),
        ];
        assert_eq!(got, expected, "{MSG}");
    }
}
