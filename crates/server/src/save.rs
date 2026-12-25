//! World persistence: one postcard file, written atomically.

use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

use idk_shared::content::{Item, Species, Tile};
use idk_shared::geo::{CHUNK_AREA, ChunkPos, Dir, Pos};
use idk_shared::protocol::EntityId;
use serde::{Deserialize, Serialize};

use crate::game::{Game, Inventory, MAX_MAIL, unix_now};
use crate::world::World;

/// Version courante du format. Ajouter une version (3 étapes) :
/// 1. copier la struct `SaveData` actuelle, figée, dans un module `v<N>` (N = ancienne version) ;
/// 2. incrémenter `SAVE_VERSION` puis modifier `SaveData` ;
/// 3. ajouter dans [`decode`] le bras `N => v<N>::SaveData décodé puis converti en SaveData`.
///
/// `version` doit rester le premier champ de `SaveData` : [`decode`] le lit seul en tête.
pub const SAVE_VERSION: u32 = 8;
const FILE: &str = "world.bin";

/// Format de la version 1, figé : ne plus le modifier (sert uniquement à décoder les vieilles saves).
mod v1 {
    use super::*;

    #[derive(Serialize, Deserialize)]
    pub struct SaveData {
        pub version: u32,
        pub seed: u64,
        pub next_id: EntityId,
        pub players: Vec<(String, Pos, Dir)>,
        pub chunks: Vec<(ChunkPos, Vec<Tile>)>,
        pub spawned: Vec<ChunkPos>,
        pub animals: Vec<(Species, Pos, Option<String>)>,
    }
}

/// Format de la version 2, figé : ne plus le modifier (sert uniquement à décoder les vieilles saves).
/// Alias d'inventaire local (pas celui de `game`) pour que le format ne bouge jamais.
mod v2 {
    use super::*;

    type Inventory = Vec<(Item, u16)>;

    #[derive(Serialize, Deserialize)]
    pub struct SaveData {
        pub version: u32,
        pub seed: u64,
        pub next_id: EntityId,
        pub players: Vec<(String, Pos, Dir, Inventory)>,
        pub chunks: Vec<(ChunkPos, Vec<Tile>)>,
        pub spawned: Vec<ChunkPos>,
        pub animals: Vec<(Species, Pos, Option<String>)>,
    }
}

/// Format de la version 3, figé : ne plus le modifier (sert uniquement à décoder les vieilles saves).
/// Alias d'inventaire local (pas celui de `game`) pour que le format ne bouge jamais.
mod v3 {
    use super::*;

    type Inventory = Vec<(Item, u16)>;

    #[derive(Serialize, Deserialize)]
    pub struct SaveData {
        pub version: u32,
        pub seed: u64,
        pub next_id: EntityId,
        pub players: Vec<(String, Pos, Dir, Inventory, Option<Pos>)>,
        pub chunks: Vec<(ChunkPos, Vec<Tile>)>,
        pub spawned: Vec<ChunkPos>,
        pub animals: Vec<(Species, Pos, Option<String>)>,
    }
}

/// Format de la version 4, figé : ne plus le modifier (sert uniquement à décoder les vieilles saves).
/// Alias d'inventaire local et copie figée de `SavedPlayer` pour que le format ne bouge jamais.
mod v4 {
    use super::*;

    type Inventory = Vec<(Item, u16)>;

    #[derive(Serialize, Deserialize)]
    pub struct SavedPlayer {
        pub name: String,
        pub pos: Pos,
        pub facing: Dir,
        pub inventory: Inventory,
        pub home: Option<Pos>,
        pub last_seen: u64,
    }

    #[derive(Serialize, Deserialize)]
    pub struct SaveData {
        pub version: u32,
        pub seed: u64,
        pub next_id: EntityId,
        pub players: Vec<SavedPlayer>,
        pub chunks: Vec<(ChunkPos, Vec<Tile>)>,
        pub spawned: Vec<ChunkPos>,
        pub animals: Vec<(Species, Pos, Option<String>, bool)>,
    }
}

/// Format de la version 5, figé : ne plus le modifier (sert uniquement à décoder les vieilles saves).
/// Alias d'inventaire local et copie figée de `SavedPlayer` et d'`SavedAnimal` pour que le format ne bouge jamais.
mod v5 {
    use super::*;

    type Inventory = Vec<(Item, u16)>;
    type SavedAnimal = (Species, Pos, Option<String>, bool, Option<String>);

    #[derive(Serialize, Deserialize)]
    pub struct SavedPlayer {
        pub name: String,
        pub pos: Pos,
        pub facing: Dir,
        pub inventory: Inventory,
        pub home: Option<Pos>,
        pub last_seen: u64,
    }

    #[derive(Serialize, Deserialize)]
    pub struct SaveData {
        pub version: u32,
        pub seed: u64,
        pub next_id: EntityId,
        pub players: Vec<SavedPlayer>,
        pub chunks: Vec<(ChunkPos, Vec<Tile>)>,
        pub spawned: Vec<ChunkPos>,
        pub animals: Vec<SavedAnimal>,
    }
}

/// Format de la version 6, figé : ne plus le modifier (sert uniquement à décoder les vieilles saves).
/// Alias d'inventaire local et copie figée de `SavedPlayer` et d'`SavedAnimal` pour que le format ne bouge jamais.
mod v6 {
    use super::*;

    type Inventory = Vec<(Item, u16)>;
    type SavedAnimal = (Species, Pos, Option<String>, bool, Option<String>);

    #[derive(Serialize, Deserialize)]
    pub struct SavedPlayer {
        pub name: String,
        pub pos: Pos,
        pub facing: Dir,
        pub inventory: Inventory,
        pub home: Option<Pos>,
        pub last_seen: u64,
    }

    #[derive(Serialize, Deserialize)]
    pub struct SaveData {
        pub version: u32,
        pub seed: u64,
        pub next_id: EntityId,
        pub players: Vec<SavedPlayer>,
        pub chunks: Vec<(ChunkPos, Vec<Tile>)>,
        pub spawned: Vec<ChunkPos>,
        pub animals: Vec<SavedAnimal>,
        pub signs: Vec<(Pos, String)>,
    }
}

/// Format de la version 7, figé : ne plus le modifier (sert uniquement à décoder les vieilles saves).
/// Alias d'inventaire local et copie figée de `SavedPlayer` et d'`SavedAnimal` pour que le format ne bouge jamais.
mod v7 {
    use super::*;

    type Inventory = Vec<(Item, u16)>;
    type SavedAnimal = (Species, Pos, Option<String>, bool, Option<String>);

    #[derive(Serialize, Deserialize)]
    pub struct SavedPlayer {
        pub name: String,
        pub pos: Pos,
        pub facing: Dir,
        pub inventory: Inventory,
        pub home: Option<Pos>,
        pub last_seen: u64,
    }

    #[derive(Serialize, Deserialize)]
    pub struct SaveData {
        pub version: u32,
        pub seed: u64,
        pub next_id: EntityId,
        pub players: Vec<SavedPlayer>,
        pub chunks: Vec<(ChunkPos, Vec<Tile>)>,
        pub spawned: Vec<ChunkPos>,
        pub animals: Vec<SavedAnimal>,
        pub signs: Vec<(Pos, String)>,
        pub chests: Vec<(Pos, Inventory)>,
    }
}

/// Joueur d'une save antérieure : `last_seen` = heure du chargement.
fn player_from_old(
    name: String,
    pos: Pos,
    facing: Dir,
    inventory: Inventory,
    home: Option<Pos>,
) -> SavedPlayer {
    SavedPlayer { name, pos, facing, inventory, home, last_seen: unix_now() }
}

/// Animaux d'une save antérieure à la v4 : ils suivent leur maître (`staying = false`), sans nom.
fn animals_from_old(old: Vec<(Species, Pos, Option<String>)>) -> Vec<SavedAnimal> {
    old.into_iter().map(|(species, pos, owner)| (species, pos, owner, false, None)).collect()
}

impl From<v7::SaveData> for SaveData {
    /// Les saves v7 ne gardaient pas le courrier hors ligne : aucun.
    fn from(old: v7::SaveData) -> Self {
        SaveData {
            version: SAVE_VERSION,
            seed: old.seed,
            next_id: old.next_id,
            players: old
                .players
                .into_iter()
                .map(|p| SavedPlayer {
                    name: p.name,
                    pos: p.pos,
                    facing: p.facing,
                    inventory: p.inventory,
                    home: p.home,
                    last_seen: p.last_seen,
                })
                .collect(),
            chunks: old.chunks,
            spawned: old.spawned,
            animals: old.animals,
            signs: old.signs,
            chests: old.chests,
            mail: Vec::new(),
        }
    }
}

impl From<v6::SaveData> for SaveData {
    /// Les saves v6 n'avaient pas de contenu de coffre : aucun.
    fn from(old: v6::SaveData) -> Self {
        SaveData {
            version: SAVE_VERSION,
            seed: old.seed,
            next_id: old.next_id,
            players: old
                .players
                .into_iter()
                .map(|p| SavedPlayer {
                    name: p.name,
                    pos: p.pos,
                    facing: p.facing,
                    inventory: p.inventory,
                    home: p.home,
                    last_seen: p.last_seen,
                })
                .collect(),
            chunks: old.chunks,
            spawned: old.spawned,
            animals: old.animals,
            signs: old.signs,
            chests: Vec::new(),
            mail: Vec::new(),
        }
    }
}

impl From<v5::SaveData> for SaveData {
    /// Les saves v5 n'avaient pas de texte de panneau : aucun.
    fn from(old: v5::SaveData) -> Self {
        SaveData {
            version: SAVE_VERSION,
            seed: old.seed,
            next_id: old.next_id,
            players: old
                .players
                .into_iter()
                .map(|p| SavedPlayer {
                    name: p.name,
                    pos: p.pos,
                    facing: p.facing,
                    inventory: p.inventory,
                    home: p.home,
                    last_seen: p.last_seen,
                })
                .collect(),
            chunks: old.chunks,
            spawned: old.spawned,
            animals: old.animals,
            signs: Vec::new(),
            chests: Vec::new(),
            mail: Vec::new(),
        }
    }
}

impl From<v4::SaveData> for SaveData {
    /// Les animaux de la v4 n'avaient pas de nom (`None`).
    fn from(old: v4::SaveData) -> Self {
        SaveData {
            version: SAVE_VERSION,
            seed: old.seed,
            next_id: old.next_id,
            players: old
                .players
                .into_iter()
                .map(|p| SavedPlayer {
                    name: p.name,
                    pos: p.pos,
                    facing: p.facing,
                    inventory: p.inventory,
                    home: p.home,
                    last_seen: p.last_seen,
                })
                .collect(),
            chunks: old.chunks,
            spawned: old.spawned,
            animals: old.animals.into_iter().map(|(s, p, o, st)| (s, p, o, st, None)).collect(),
            signs: Vec::new(),
            chests: Vec::new(),
            mail: Vec::new(),
        }
    }
}

impl From<v3::SaveData> for SaveData {
    /// Les joueurs de la v3 n'avaient pas de `last_seen` (heure du chargement), les animaux pas de `staying` (`false`).
    fn from(old: v3::SaveData) -> Self {
        SaveData {
            version: SAVE_VERSION,
            seed: old.seed,
            next_id: old.next_id,
            players: old
                .players
                .into_iter()
                .map(|(n, p, d, inv, h)| player_from_old(n, p, d, inv, h))
                .collect(),
            chunks: old.chunks,
            spawned: old.spawned,
            animals: animals_from_old(old.animals),
            signs: Vec::new(),
            chests: Vec::new(),
            mail: Vec::new(),
        }
    }
}

impl From<v2::SaveData> for SaveData {
    /// Les joueurs de la v2 n'avaient pas de home : `None` ; ni `last_seen` ni `staying` (voir la v3).
    fn from(old: v2::SaveData) -> Self {
        SaveData {
            version: SAVE_VERSION,
            seed: old.seed,
            next_id: old.next_id,
            players: old
                .players
                .into_iter()
                .map(|(n, p, d, inv)| player_from_old(n, p, d, inv, None))
                .collect(),
            chunks: old.chunks,
            spawned: old.spawned,
            animals: animals_from_old(old.animals),
            signs: Vec::new(),
            chests: Vec::new(),
            mail: Vec::new(),
        }
    }
}

impl From<v1::SaveData> for SaveData {
    /// Les joueurs de la v1 n'avaient ni inventaire ni home : sacs vides, `None` ; ni `last_seen` ni `staying` (voir la v3).
    fn from(old: v1::SaveData) -> Self {
        SaveData {
            version: SAVE_VERSION,
            seed: old.seed,
            next_id: old.next_id,
            players: old
                .players
                .into_iter()
                .map(|(n, p, d)| player_from_old(n, p, d, Vec::new(), None))
                .collect(),
            chunks: old.chunks,
            spawned: old.spawned,
            animals: animals_from_old(old.animals),
            signs: Vec::new(),
            chests: Vec::new(),
            mail: Vec::new(),
        }
    }
}

/// Joueur sauvegardé. L'ordre des champs est le format postcard : ne pas le changer sans nouvelle version.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct SavedPlayer {
    pub name: String,
    pub pos: Pos,
    pub facing: Dir,
    pub inventory: Inventory,
    pub home: Option<Pos>,
    /// Dernière présence, en secondes Unix (connecté : heure de la sauvegarde).
    pub last_seen: u64,
}

/// `(espèce, position, maître, staying, nom)`.
pub type SavedAnimal = (Species, Pos, Option<String>, bool, Option<String>);

#[derive(Serialize, Deserialize)]
pub struct SaveData {
    pub version: u32,
    pub seed: u64,
    pub next_id: EntityId,
    pub players: Vec<SavedPlayer>,
    pub chunks: Vec<(ChunkPos, Vec<Tile>)>,
    pub spawned: Vec<ChunkPos>,
    /// `(espèce, position, maître, staying, nom)`.
    pub animals: Vec<SavedAnimal>,
    /// `(position, texte)` des panneaux.
    pub signs: Vec<(Pos, String)>,
    /// `(position, contenu)` des coffres non vides (dernier champ, ajouté en v7).
    pub chests: Vec<(Pos, Inventory)>,
    /// `(destinataire, [(expéditeur, texte)])` : messages en attente pour les joueurs hors ligne, dans l'ordre
    /// d'envoi (dernier champ, ajouté en v8).
    pub mail: Vec<(String, Vec<(String, String)>)>,
}

impl Game {
    pub fn to_save(&self) -> SaveData {
        let now = unix_now();
        let online = self.players.values().map(|p| SavedPlayer {
            name: p.name.clone(),
            pos: p.pos,
            facing: p.facing,
            inventory: p.inventory.clone(),
            home: p.home,
            last_seen: now,
        });
        let offline = self.offline.iter().map(|(n, (pos, facing, inv, home, last_seen))| SavedPlayer {
            name: n.clone(),
            pos: *pos,
            facing: *facing,
            inventory: inv.clone(),
            home: *home,
            last_seen: *last_seen,
        });
        SaveData {
            version: SAVE_VERSION,
            seed: self.world.seed,
            next_id: self.next_id,
            players: online.chain(offline).collect(),
            chunks: self.world.modified_chunks().map(|(p, t)| (p, t.clone())).collect(),
            spawned: self.world.spawned().collect(),
            animals: self
                .animals()
                .values()
                .map(|a| (a.species, a.pos(), a.tamed_by.clone(), a.staying, a.name.clone()))
                .collect(),
            signs: self.world.signs().map(|(p, t)| (p, t.to_string())).collect(),
            chests: self
                .world
                .chests()
                .filter(|(_, inv)| !inv.is_empty())
                .map(|(p, inv)| (p, inv.clone()))
                .collect(),
            mail: {
                // Trié par destinataire : fichier déterministe malgré le `HashMap`.
                let mut mail: Vec<_> = self.mail.iter().map(|(to, q)| (to.clone(), q.clone())).collect();
                mail.sort_by(|a, b| a.0.cmp(&b.0));
                mail
            },
        }
    }

    pub fn from_save(s: SaveData, now: Instant) -> Game {
        let mut g = Game::new(World::restore(s.seed, s.chunks, s.spawned));
        g.next_id = s.next_id;
        for (pos, text) in s.signs {
            // Panneau sur une tuile qui n'est plus un `Sign` : texte orphelin, ignoré.
            if g.world.tile(pos) == Tile::Sign {
                g.world.set_sign(pos, text);
            }
        }
        for (pos, contents) in s.chests {
            // Contenu sur une tuile qui n'est plus un `Chest` : orphelin, ignoré.
            if g.world.tile(pos) == Tile::Chest {
                *g.world.chest_mut(pos) = contents;
            }
        }
        g.offline = s
            .players
            .into_iter()
            .map(|p| (p.name, (p.pos, p.facing, p.inventory, p.home, p.last_seen)))
            .collect();
        for (to, mut queue) in s.mail {
            // Destinataire inconnu de `offline` : boîte orpheline, ignorée. Trop longue : on garde les premiers.
            if g.offline.contains_key(&to) {
                queue.truncate(MAX_MAIL);
                g.mail.insert(to, queue);
            }
        }
        for (species, pos, tamed_by, staying, name) in s.animals {
            // Deux animaux sur la même tuile (vieille save) : le second est ignoré.
            match g.insert_animal(species, pos, tamed_by, staying, now) {
                Some(id) => g.animal_mut(id).name = name,
                None => tracing::warn!(?pos, "save has two animals on one tile, one dropped"),
            }
        }
        // Les échéances de repousse ne sont pas sauvegardées : délai complet après redémarrage.
        let regrowing: Vec<Pos> = g
            .world
            .modified_chunks()
            .flat_map(|(cp, tiles)| {
                tiles
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.def().regrow.is_some())
                    .map(move |(i, _)| cp.tile_pos(i))
            })
            .collect();
        for pos in regrowing {
            g.schedule_regrow(pos, now);
        }
        g
    }
}

pub fn read(dir: &Path) -> io::Result<Option<SaveData>> {
    let path = dir.join(FILE);
    let bytes = match std::fs::read(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        r => r?,
    };
    // Le chemin dans le message : le serveur refuse de démarrer, l'utilisateur doit savoir quel fichier.
    decode(&bytes).map(Some).map_err(|e| io::Error::other(format!("{}: {e}", path.display())))
}

/// Lit `version` seule (premier champ, varint) avant de décoder le reste : un ancien format
/// dont la structure diffère n'échoue donc pas au décodage de la struct courante.
fn decode(bytes: &[u8]) -> io::Result<SaveData> {
    let (version, _) = postcard::take_from_bytes::<u32>(bytes).map_err(io::Error::other)?;
    let data = match version {
        SAVE_VERSION => postcard::from_bytes::<SaveData>(bytes).map_err(io::Error::other)?,
        7 => postcard::from_bytes::<v7::SaveData>(bytes).map_err(io::Error::other)?.into(),
        6 => postcard::from_bytes::<v6::SaveData>(bytes).map_err(io::Error::other)?.into(),
        5 => postcard::from_bytes::<v5::SaveData>(bytes).map_err(io::Error::other)?.into(),
        4 => postcard::from_bytes::<v4::SaveData>(bytes).map_err(io::Error::other)?.into(),
        3 => postcard::from_bytes::<v3::SaveData>(bytes).map_err(io::Error::other)?.into(),
        2 => postcard::from_bytes::<v2::SaveData>(bytes).map_err(io::Error::other)?.into(),
        1 => postcard::from_bytes::<v1::SaveData>(bytes).map_err(io::Error::other)?.into(),
        v => return Err(io::Error::other(format!("unsupported save version {v}"))),
    };
    validate(&data)?;
    Ok(data)
}

/// Refuse une save dont un chunk n'a pas `CHUNK_AREA` tuiles (sinon panic d'index au 1er accès).
/// Un id de tuile inconnu est déjà refusé par le décodage postcard (variante d'enum invalide).
fn validate(data: &SaveData) -> io::Result<()> {
    for (cp, tiles) in &data.chunks {
        if tiles.len() != CHUNK_AREA {
            return Err(io::Error::other(format!("invalid chunk at ({}, {})", cp.x, cp.y)));
        }
    }
    Ok(())
}

pub fn write(dir: &Path, data: &SaveData) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let bytes = postcard::to_stdvec(data).map_err(io::Error::other)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    // fsync du tmp, puis du dossier après le rename : une coupure de courant ne laisse
    // jamais un `world.bin` vide ou tronqué (soit l'ancien, soit le nouveau).
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    std::fs::rename(tmp, dir.join(FILE))?;
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}

/// Copies tournantes : `world.bin.1` = la plus récente, `world.bin.<keep>` = la plus ancienne.
/// À appeler avant `write` (même thread) : `world.bin` est copié, l'original reste en place.
pub fn rotate_backups(dir: &Path, keep: u32) -> io::Result<()> {
    let current = dir.join(FILE);
    if keep == 0 || !current.exists() {
        return Ok(());
    }
    let backup = |i: u32| dir.join(format!("{FILE}.{i}"));
    match std::fs::remove_file(backup(keep)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    for i in (1..keep).rev() {
        match std::fs::rename(backup(i), backup(i + 1)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    std::fs::copy(&current, backup(1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use idk_shared::content::Item;

    fn sample() -> SaveData {
        SaveData {
            version: SAVE_VERSION,
            seed: 42,
            next_id: 7,
            players: vec![SavedPlayer {
                name: "bob".into(),
                pos: Pos::new(1, 2),
                facing: Dir::North,
                inventory: vec![(Item::Wood, 3)],
                home: None,
                last_seen: 1_000,
            }],
            chunks: vec![],
            spawned: vec![],
            animals: vec![],
            signs: vec![],
            chests: vec![],
            mail: vec![],
        }
    }

    #[test]
    fn loaded_save_has_consistent_animal_index() {
        let now = Instant::now();
        let mut data = sample();
        let (a, b) = (Pos::new(3, 4), Pos::new(5, 6));
        data.animals = vec![
            (Species::Cow, a, None, false, None),
            (Species::Dog, b, Some("bob".into()), false, None),
            (Species::Rabbit, a, None, false, None), // doublon : ignoré
        ];
        let g = Game::from_save(data, now);
        assert_eq!(g.animals().len(), 2);
        assert!(g.animal_at(a).is_some() && g.animal_at(b).is_some());
        g.assert_animal_index();
    }

    #[test]
    fn loaded_empty_bush_is_scheduled_to_regrow() {
        let now = Instant::now();
        let mut data = sample();
        let cp = ChunkPos::new(3, -2);
        let mut tiles = vec![Tile::Grass; CHUNK_AREA];
        tiles[5] = Tile::BushEmpty;
        data.chunks = vec![(cp, tiles)];
        let mut g = Game::from_save(data, now);
        let pos = cp.tile_pos(5);
        g.tick(now + std::time::Duration::from_secs(300));
        assert_eq!(g.world.tile(pos), Tile::BerryBush, "full delay after loading");
        assert_eq!(g.world.tile(cp.tile_pos(6)), Tile::Grass);
    }

    #[test]
    fn roundtrip_current_version() {
        let dir = std::env::temp_dir().join(format!("idk-save-test-{}", std::process::id()));
        write(&dir, &sample()).unwrap();
        let back = read(&dir).unwrap().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((back.version, back.seed, back.next_id), (SAVE_VERSION, 42, 7));
        assert_eq!(back.players.len(), 1);
    }

    #[test]
    fn inventory_roundtrips_through_game() {
        let now = Instant::now();
        let mut data = sample();
        data.players.push(SavedPlayer {
            name: "carl".into(),
            pos: Pos::new(3, 3),
            facing: Dir::East,
            inventory: vec![(Item::Stone, 9), (Item::Fiber, 1)],
            home: Some(Pos::new(8, 9)),
            last_seen: 2_000,
        });
        let g = Game::from_save(data, now);
        assert_eq!(g.offline["bob"].2, vec![(Item::Wood, 3)]);
        let back = g.to_save();
        let mut players = back.players;
        players.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(players[0].inventory, vec![(Item::Wood, 3)]);
        assert_eq!(players[1].inventory, vec![(Item::Stone, 9), (Item::Fiber, 1)]);
        assert_eq!((players[0].home, players[1].home), (None, Some(Pos::new(8, 9))));
    }

    #[test]
    fn home_roundtrips_through_game_and_file() {
        let now = Instant::now();
        let mut g = Game::from_save(sample(), now);
        g.offline.get_mut("bob").unwrap().3 = Some(Pos::new(-4, 11));
        let dir = temp_dir("home");
        write(&dir, &g.to_save()).unwrap();
        let back = Game::from_save(read(&dir).unwrap().unwrap(), now);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back.offline["bob"].3, Some(Pos::new(-4, 11)));
    }

    #[test]
    fn staying_and_last_seen_roundtrip_through_game_and_file() {
        let now = Instant::now();
        let mut data = sample();
        data.animals = vec![
            (Species::Dog, Pos::new(5, 5), Some("bob".into()), true, None),
            (Species::Rabbit, Pos::new(6, 6), Some("bob".into()), false, None),
        ];
        let mut g = Game::from_save(data, now);
        let dir = temp_dir("staying");
        write(&dir, &g.to_save()).unwrap();
        let back = Game::from_save(read(&dir).unwrap().unwrap(), now);
        std::fs::remove_dir_all(&dir).unwrap();
        // `last_seen` d'un joueur hors ligne : valeur stockée, inchangée.
        assert_eq!(back.offline["bob"].4, 1_000);
        let staying = |species| back.animals().values().find(|a| a.species == species).unwrap().staying;
        assert!(staying(Species::Dog) && !staying(Species::Rabbit));
        // Joueur en ligne : `last_seen` = heure de la sauvegarde.
        let (tx, _rx) = tokio::sync::mpsc::channel(crate::game::SEND_QUEUE);
        g.event(crate::game::Event::Join { conn: 1, name: "bob".into(), tx }, now);
        let before = unix_now();
        let saved = g.to_save();
        let bob = saved.players.iter().find(|p| p.name == "bob").unwrap();
        assert!(bob.last_seen >= before);
    }

    #[test]
    fn leaving_records_last_seen() {
        let now = Instant::now();
        let mut g = Game::from_save(sample(), now);
        let (tx, _rx) = tokio::sync::mpsc::channel(crate::game::SEND_QUEUE);
        g.event(crate::game::Event::Join { conn: 1, name: "bob".into(), tx }, now);
        let before = unix_now();
        g.event(crate::game::Event::Leave(1), now);
        assert!(g.offline["bob"].4 >= before);
    }

    #[test]
    fn animal_name_roundtrips_through_game_and_file() {
        let now = Instant::now();
        let mut data = sample();
        data.animals = vec![(Species::Dog, Pos::new(5, 5), Some("bob".into()), false, Some("Rex".into()))];
        let g = Game::from_save(data, now);
        let dir = temp_dir("animal-name");
        write(&dir, &g.to_save()).unwrap();
        let back = Game::from_save(read(&dir).unwrap().unwrap(), now);
        std::fs::remove_dir_all(&dir).unwrap();
        let dog = back.animals().values().next().unwrap();
        assert_eq!(dog.name.as_deref(), Some("Rex"));
    }

    #[test]
    fn sign_roundtrips_through_game_and_file() {
        let now = Instant::now();
        let mut g = Game::from_save(sample(), now);
        let p = Pos::new(3, 3);
        g.world.set_tile(p, Tile::Sign);
        g.world.set_sign(p, "hello".into());
        let dir = temp_dir("sign");
        write(&dir, &g.to_save()).unwrap();
        let mut back = Game::from_save(read(&dir).unwrap().unwrap(), now);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back.world.tile(p), Tile::Sign);
        assert_eq!(back.world.sign(p), Some("hello"));
    }

    #[test]
    fn sign_on_non_sign_tile_is_ignored_on_load() {
        let mut data = sample();
        let p = Pos::new(3, 3);
        let cp = p.chunk();
        data.chunks = vec![(cp, vec![Tile::Grass; CHUNK_AREA])];
        data.signs = vec![(p, "orphan".into())];
        let g = Game::from_save(data, Instant::now());
        assert_eq!(g.world.sign(p), None);
    }

    #[test]
    fn chest_roundtrips_through_game_and_file() {
        let now = Instant::now();
        let mut g = Game::from_save(sample(), now);
        let (full, empty) = (Pos::new(3, 3), Pos::new(4, 3));
        g.world.set_tile(full, Tile::Chest);
        g.world.set_tile(empty, Tile::Chest);
        g.world.chest_mut(full).push((Item::Stone, 5));
        g.world.chest_mut(empty);
        let data = g.to_save();
        assert_eq!(data.chests.len(), 1, "empty chests are not saved");
        let dir = temp_dir("chest");
        write(&dir, &data).unwrap();
        let mut back = Game::from_save(read(&dir).unwrap().unwrap(), now);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back.world.tile(full), Tile::Chest);
        assert_eq!(back.world.chest(full), Some(&vec![(Item::Stone, 5)]));
        assert_eq!(back.world.chest(empty), None);
    }

    #[test]
    fn chest_contents_on_non_chest_tile_are_ignored_on_load() {
        let mut data = sample();
        let p = Pos::new(3, 3);
        data.chunks = vec![(p.chunk(), vec![Tile::Grass; CHUNK_AREA])];
        data.chests = vec![(p, vec![(Item::Wood, 1)])];
        let g = Game::from_save(data, Instant::now());
        assert_eq!(g.world.chest(p), None);
    }

    /// Charge des chunks jusqu'à la première ruine : son chunk et la case de son coffre.
    fn load_a_ruin(g: &mut Game) -> (ChunkPos, Pos) {
        (0..500)
            .map(|i| ChunkPos::new(i, 0))
            .find_map(|cp| {
                g.world.load(cp);
                g.world.chests().next().map(|(p, _)| (cp, p))
            })
            .expect("some chunk has a ruin")
    }

    #[test]
    fn untouched_ruin_loot_roundtrips_through_game_and_file() {
        let now = Instant::now();
        let mut g = Game::from_save(sample(), now);
        let (cp, chest) = load_a_ruin(&mut g);
        let loot = g.world.chest(chest).cloned();
        let signs = |g: &Game| {
            let mut signs: Vec<_> = g.world.signs().map(|(p, t)| (p, t.to_string())).collect();
            signs.sort_by_key(|(p, _)| (p.x, p.y));
            signs
        };
        let written = signs(&g);
        assert!(written.iter().any(|(p, _)| p.chunk() == cp), "le panneau de la ruine a un texte");
        let data = g.to_save();
        assert!(data.chunks.is_empty(), "the ruin chunk is not modified");
        let dir = temp_dir("ruin-loot");
        write(&dir, &data).unwrap();
        let mut back = Game::from_save(read(&dir).unwrap().unwrap(), now);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back.world.chest(chest).cloned(), loot);
        back.world.load(cp);
        assert_eq!(back.world.chest(chest).cloned(), loot);
        assert_eq!(signs(&back), written);
    }

    #[test]
    fn emptied_ruin_chest_stays_empty_after_reload() {
        let now = Instant::now();
        let mut g = Game::from_save(sample(), now);
        let (cp, chest) = load_a_ruin(&mut g);
        g.world.chest_mut(chest).clear();
        let dir = temp_dir("ruin-emptied");
        write(&dir, &g.to_save()).unwrap();
        let mut back = Game::from_save(read(&dir).unwrap().unwrap(), now);
        std::fs::remove_dir_all(&dir).unwrap();
        back.world.load(cp);
        assert_eq!(back.world.tile(chest), Tile::Chest);
        assert_eq!(back.world.chest(chest), None);
    }

    #[test]
    fn mail_roundtrips_through_game_and_file() {
        let now = Instant::now();
        let mut data = sample();
        data.mail = vec![
            ("bob".into(), vec![("ann".into(), "one".into()), ("cid".into(), "two".into())]),
            ("ghost".into(), vec![("ann".into(), "lost".into())]),
        ];
        let g = Game::from_save(data, now);
        assert!(!g.mail.contains_key("ghost"), "mailbox of an unknown player is ignored");
        let saved = g.to_save();
        assert_eq!(saved.mail.len(), 1);
        let dir = temp_dir("mail");
        write(&dir, &saved).unwrap();
        let back = Game::from_save(read(&dir).unwrap().unwrap(), now);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            back.mail["bob"],
            vec![("ann".to_string(), "one".to_string()), ("cid".into(), "two".into())]
        );
    }

    #[test]
    fn mail_over_the_cap_is_truncated_on_load() {
        let mut data = sample();
        let queue = (0..MAX_MAIL + 5).map(|i| ("ann".to_string(), format!("m{i}"))).collect();
        data.mail = vec![("bob".into(), queue)];
        let g = Game::from_save(data, Instant::now());
        assert_eq!(g.mail["bob"].len(), MAX_MAIL);
        assert_eq!(g.mail["bob"][0].1, "m0");
        assert_eq!(g.mail["bob"][MAX_MAIL - 1].1, format!("m{}", MAX_MAIL - 1));
    }

    #[test]
    fn v7_save_loads_without_mail() {
        let old = v7::SaveData {
            version: 7,
            seed: 42,
            next_id: 7,
            players: vec![v7::SavedPlayer {
                name: "bob".into(),
                pos: Pos::new(1, 2),
                facing: Dir::North,
                inventory: vec![(Item::Wood, 3)],
                home: None,
                last_seen: 1_234,
            }],
            chunks: vec![(ChunkPos::new(0, 0), vec![Tile::Grass; CHUNK_AREA])],
            spawned: vec![ChunkPos::new(0, 0)],
            animals: vec![(Species::Dog, Pos::new(5, 5), Some("bob".into()), true, Some("Rex".into()))],
            signs: vec![(Pos::new(2, 2), "hi".into())],
            chests: vec![(Pos::new(3, 3), vec![(Item::Stone, 5)])],
        };
        let data = decode(&postcard::to_stdvec(&old).unwrap()).unwrap();
        assert_eq!((data.version, data.seed, data.next_id), (SAVE_VERSION, 42, 7));
        assert_eq!(data.players[0].last_seen, 1_234);
        assert_eq!(data.animals.len(), 1);
        assert_eq!(data.signs, vec![(Pos::new(2, 2), "hi".to_string())]);
        assert_eq!(data.chests, vec![(Pos::new(3, 3), vec![(Item::Stone, 5)])]);
        assert!(data.mail.is_empty());
    }

    #[test]
    fn v6_save_loads_without_chests() {
        let old = v6::SaveData {
            version: 6,
            seed: 42,
            next_id: 7,
            players: vec![v6::SavedPlayer {
                name: "bob".into(),
                pos: Pos::new(1, 2),
                facing: Dir::North,
                inventory: vec![(Item::Wood, 3)],
                home: None,
                last_seen: 1_234,
            }],
            chunks: vec![(ChunkPos::new(0, 0), vec![Tile::Grass; CHUNK_AREA])],
            spawned: vec![ChunkPos::new(0, 0)],
            animals: vec![(Species::Dog, Pos::new(5, 5), Some("bob".into()), true, Some("Rex".into()))],
            signs: vec![(Pos::new(2, 2), "hi".into())],
        };
        let data = decode(&postcard::to_stdvec(&old).unwrap()).unwrap();
        assert_eq!((data.version, data.seed, data.next_id), (SAVE_VERSION, 42, 7));
        assert_eq!(data.players[0].last_seen, 1_234);
        assert_eq!(data.animals.len(), 1);
        assert_eq!(data.signs, vec![(Pos::new(2, 2), "hi".to_string())]);
        assert!(data.chests.is_empty());
        assert!(data.mail.is_empty());
    }

    #[test]
    fn v5_save_loads_without_signs() {
        let old = v5::SaveData {
            version: 5,
            seed: 42,
            next_id: 7,
            players: vec![v5::SavedPlayer {
                name: "bob".into(),
                pos: Pos::new(1, 2),
                facing: Dir::North,
                inventory: vec![(Item::Wood, 3)],
                home: None,
                last_seen: 1_234,
            }],
            chunks: vec![(ChunkPos::new(0, 0), vec![Tile::Grass; CHUNK_AREA])],
            spawned: vec![ChunkPos::new(0, 0)],
            animals: vec![(Species::Dog, Pos::new(5, 5), Some("bob".into()), true, Some("Rex".into()))],
        };
        let data = decode(&postcard::to_stdvec(&old).unwrap()).unwrap();
        assert_eq!((data.version, data.seed, data.next_id), (SAVE_VERSION, 42, 7));
        assert_eq!(data.players[0].last_seen, 1_234);
        assert_eq!(data.animals.len(), 1);
        assert!(data.signs.is_empty());
    }

    #[test]
    fn v4_save_loads_with_unnamed_animals() {
        let old = v4::SaveData {
            version: 4,
            seed: 42,
            next_id: 7,
            players: vec![v4::SavedPlayer {
                name: "bob".into(),
                pos: Pos::new(1, 2),
                facing: Dir::North,
                inventory: vec![(Item::Wood, 3)],
                home: Some(Pos::new(4, 5)),
                last_seen: 1_234,
            }],
            chunks: vec![(ChunkPos::new(0, 0), vec![Tile::Grass; CHUNK_AREA])],
            spawned: vec![ChunkPos::new(0, 0)],
            animals: vec![(Species::Dog, Pos::new(5, 5), Some("bob".into()), true)],
        };
        let data = decode(&postcard::to_stdvec(&old).unwrap()).unwrap();
        assert_eq!((data.version, data.seed, data.next_id), (SAVE_VERSION, 42, 7));
        assert_eq!(data.players[0].last_seen, 1_234);
        assert_eq!(data.animals, vec![(Species::Dog, Pos::new(5, 5), Some("bob".to_string()), true, None)]);
    }

    #[test]
    fn v3_save_loads_with_fresh_last_seen_and_following_animals() {
        let old = v3::SaveData {
            version: 3,
            seed: 42,
            next_id: 7,
            players: vec![(
                "bob".into(),
                Pos::new(1, 2),
                Dir::North,
                vec![(Item::Wood, 3)],
                Some(Pos::new(4, 5)),
            )],
            chunks: vec![(ChunkPos::new(0, 0), vec![Tile::Grass; CHUNK_AREA])],
            spawned: vec![ChunkPos::new(0, 0)],
            animals: vec![(Species::Dog, Pos::new(5, 5), Some("bob".into()))],
        };
        let before = unix_now();
        let data = decode(&postcard::to_stdvec(&old).unwrap()).unwrap();
        assert_eq!((data.version, data.seed, data.next_id), (SAVE_VERSION, 42, 7));
        let p = &data.players[0];
        assert_eq!(
            (&p.name, p.pos, p.facing, &p.inventory, p.home),
            (&"bob".to_string(), Pos::new(1, 2), Dir::North, &vec![(Item::Wood, 3)], Some(Pos::new(4, 5)))
        );
        assert!(p.last_seen >= before);
        assert_eq!(data.animals, vec![(Species::Dog, Pos::new(5, 5), Some("bob".to_string()), false, None)]);
        assert_eq!((data.chunks.len(), data.spawned.len()), (1, 1));
    }

    #[test]
    fn v2_save_loads_with_no_homes() {
        let old = v2::SaveData {
            version: 2,
            seed: 42,
            next_id: 7,
            players: vec![("bob".into(), Pos::new(1, 2), Dir::North, vec![(Item::Wood, 3)])],
            chunks: vec![(ChunkPos::new(0, 0), vec![Tile::Grass; CHUNK_AREA])],
            spawned: vec![ChunkPos::new(0, 0)],
            animals: vec![(Species::Cow, Pos::new(5, 5), None)],
        };
        let data = decode(&postcard::to_stdvec(&old).unwrap()).unwrap();
        assert_eq!((data.version, data.seed, data.next_id), (SAVE_VERSION, 42, 7));
        let p = &data.players[0];
        assert_eq!(
            (&p.name, p.pos, &p.inventory, p.home),
            (&"bob".to_string(), Pos::new(1, 2), &vec![(Item::Wood, 3)], None)
        );
        assert_eq!((data.chunks.len(), data.spawned.len(), data.animals.len()), (1, 1, 1));
    }

    #[test]
    fn v1_save_loads_with_empty_inventories() {
        let old = v1::SaveData {
            version: 1,
            seed: 42,
            next_id: 7,
            players: vec![("bob".into(), Pos::new(1, 2), Dir::North)],
            chunks: vec![(ChunkPos::new(0, 0), vec![Tile::Grass; CHUNK_AREA])],
            spawned: vec![ChunkPos::new(0, 0)],
            animals: vec![(Species::Cow, Pos::new(5, 5), None)],
        };
        let data = decode(&postcard::to_stdvec(&old).unwrap()).unwrap();
        assert_eq!((data.version, data.seed, data.next_id), (SAVE_VERSION, 42, 7));
        let p = &data.players[0];
        assert_eq!(
            (&p.name, p.pos, p.facing, p.inventory.len(), p.home),
            (&"bob".to_string(), Pos::new(1, 2), Dir::North, 0, None)
        );
        assert_eq!(data.animals, vec![(Species::Cow, Pos::new(5, 5), None, false, None)]);
        assert_eq!((data.chunks.len(), data.spawned.len(), data.animals.len()), (1, 1, 1));
    }

    #[test]
    fn version_9_is_rejected() {
        let mut bytes = postcard::to_stdvec(&9u32).unwrap();
        bytes.extend_from_slice(&[0, 0, 0]);
        let err = decode(&bytes).err().unwrap();
        assert_eq!(err.to_string(), "unsupported save version 9");
    }

    #[test]
    fn corrupt_file_error_names_the_path() {
        let dir = std::env::temp_dir().join(format!("idk-save-corrupt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut bytes = postcard::to_stdvec(&sample()).unwrap();
        bytes.truncate(bytes.len() / 2);
        std::fs::write(dir.join(FILE), bytes).unwrap();
        let err = read(&dir).err().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(err.to_string().contains("world.bin"), "{err}");
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("idk-save-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn rotation_keeps_the_newest_copies() {
        let dir = temp_dir("rotate");
        for n in 1..=4u8 {
            std::fs::write(dir.join(FILE), [n]).unwrap();
            rotate_backups(&dir, 3).unwrap();
        }
        let read = |name: &str| std::fs::read(dir.join(name)).unwrap();
        assert_eq!(read("world.bin"), [4]);
        assert_eq!(read("world.bin.1"), [4]);
        assert_eq!(read("world.bin.2"), [3]);
        assert_eq!(read("world.bin.3"), [2]);
        assert!(!dir.join("world.bin.4").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rotation_with_keep_zero_does_nothing() {
        let dir = temp_dir("rotate-zero");
        std::fs::write(dir.join(FILE), [1]).unwrap();
        rotate_backups(&dir, 0).unwrap();
        assert!(!dir.join("world.bin.1").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rotation_without_world_file_is_ok() {
        let dir = temp_dir("rotate-empty");
        rotate_backups(&dir, 3).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn unknown_version_is_reported_before_decoding() {
        let mut bytes = postcard::to_stdvec(&999u32).unwrap();
        bytes.extend_from_slice(&[0xff, 0xfe, 0xfd]); // structure différente, non décodable
        let err = decode(&bytes).err().unwrap();
        assert_eq!(err.to_string(), "unsupported save version 999");
    }

    #[test]
    fn version_is_read_without_decoding_the_rest() {
        let mut bytes = postcard::to_stdvec(&SAVE_VERSION).unwrap();
        bytes.extend_from_slice(&[0xff, 0xff, 0xff]);
        // Version reconnue : l'erreur vient du décodage du reste, pas de la version.
        let err = decode(&bytes).err().unwrap();
        assert!(!err.to_string().contains("unsupported save version"));
    }

    #[test]
    fn truncated_chunk_is_rejected() {
        let mut data = sample();
        data.chunks = vec![(ChunkPos::new(3, -2), vec![Tile::Grass; 10])];
        let bytes = postcard::to_stdvec(&data).unwrap();
        let err = decode(&bytes).err().unwrap();
        assert_eq!(err.to_string(), "invalid chunk at (3, -2)");
    }

    #[test]
    fn unknown_tile_id_is_rejected() {
        let mut data = sample();
        data.chunks = vec![(ChunkPos::new(0, 0), vec![Tile::Grass; CHUNK_AREA])];
        let mut bytes = postcard::to_stdvec(&data).unwrap();
        // Dernière tuile de la liste : Grass = 0 ; on la remplace par un id hors table.
        // Après les tuiles viennent `spawned` (len 0) et `animals` et `signs` (len 0) : 3 octets.
        let i = bytes.len() - 4;
        // < 128 : un seul octet en varint, l'erreur vient bien de l'enum et pas d'une troncature.
        let ok = bytes.clone();
        bytes[i] = 100;
        assert!(decode(&ok).is_ok(), "témoin : la save non modifiée se charge");
        assert!(decode(&bytes).is_err());
    }
}
