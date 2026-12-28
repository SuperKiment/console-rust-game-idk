//! Authoritative game state. Owned by a single task: no locks, every change goes through [`Game::event`]
//! or [`Game::tick`].

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime};

use idk_shared::content::{Biome, Effect, Item, Shear, Species, TILES, Tile, player_color_index};
use idk_shared::geo::{CHUNK_SIZE, ChunkPos, Dir, Pos};
use idk_shared::protocol::{
    ClientMsg, EntityId, EntityView, KEEP_CHUNKS, LogKind, LogLine, Look, MAX_CHAT, MAX_HP, ServerMsg,
    VIEW_CHUNKS, has_visible_char, strip_hidden,
};
use tokio::sync::mpsc::Sender;
use tokio::sync::mpsc::error::TrySendError;

use crate::commands;
use crate::rng::Rng;
use crate::world::World;

pub type ConnId = u64;

pub const TICK: Duration = Duration::from_millis(50);
const MOVE_COOLDOWN: Duration = Duration::from_millis(90);
/// Le même à cheval, ou à pied avec `Buff::Speed` : avec le `TICK` de 50 ms, un pas par tick contre un sur deux à pied.
const RIDE_COOLDOWN: Duration = Duration::from_millis(45);
const MARK_COOLDOWN: Duration = Duration::from_secs(2);
/// Délai minimal entre deux tentatives de pêche d'un joueur.
const FISH_COOLDOWN: Duration = Duration::from_secs(1);
/// Portée d'un lancer, en tuiles.
const THROW_RANGE: i32 = 6;
/// Portée d'une flèche, tirée seulement avec un arc dans le sac.
const ARROW_RANGE: i32 = 12;
/// Délai minimal entre deux lancers d'un joueur.
const THROW_COOLDOWN: Duration = Duration::from_millis(500);
/// Invulnérabilité après un coup.
const HURT_COOLDOWN: Duration = Duration::from_secs(1);
/// Période de régénération d'un point de vie, comptée aussi depuis le dernier coup.
const HEAL_EVERY: Duration = Duration::from_secs(10);
/// La même avec une amulette (`Item::Amulet`) dans le sac.
const AMULET_HEAL_EVERY: Duration = Duration::from_secs(5);
/// Période d'envoi de `ServerMsg::Positions`.
const POSITIONS_EVERY: Duration = Duration::from_secs(1);
/// Durée par défaut d'un jour du monde (minuit à minuit).
pub const DAY_LEN: Duration = Duration::from_secs(20 * 60);
/// Période de renvoi de `ServerMsg::Time` à tous (corrige la dérive de l'horloge client).
const TIME_EVERY: Duration = Duration::from_secs(60);
/// Durée (secondes, min et max inclus) d'un épisode de temps clair.
const CLEAR_SECS: (u64, u64) = (300, 900);
/// Durée (secondes, min et max inclus) d'un épisode de précipitations.
const RAIN_SECS: (u64, u64) = (180, 600);
pub const VIEW_TILES: i32 = VIEW_CHUNKS * CHUNK_SIZE;
/// Taille de la file d'envoi par client (messages). Pleine = client trop lent ou gelé : déconnecté.
pub const SEND_QUEUE: usize = 256;
/// Rayon maximal (en tuiles) de la recherche d'une tuile praticable à la connexion.
const MAX_SPAWN_SEARCH: i32 = 32;
/// Rayon (tuiles) de recherche d'une place libre pour un animal prévu dont la tuile est prise.
const SPAWN_SLIDE: i32 = 2;
/// Délai avant de réessayer une repousse bloquée par un joueur ou un animal sur la tuile.
const REGROW_RETRY: Duration = Duration::from_secs(10);
/// Une pousse avec de l'eau à cette distance ou moins (carré, en tuiles) est irriguée.
const IRRIGATION_RADIUS: i32 = 3;
/// Une ruche ne se remplit qu'avec des fleurs à cette distance ou moins (carré, en tuiles).
const HIVE_RADIUS: i32 = 3;
/// Délai avant de pouvoir tondre à nouveau le même animal.
const SHEAR_COOLDOWN: Duration = Duration::from_secs(300);
/// Période de vérification des rôdeurs (`Game::prowl`).
const PROWL_EVERY: Duration = Duration::from_secs(15);
/// Nombre de rôdeurs sauvages à `PROWL_COUNT_RADIUS` d'un joueur au-delà duquel aucun autre n'apparaît pour lui.
const MAX_PROWLERS: usize = 2;
const PROWL_COUNT_RADIUS: i32 = 40;
/// Distance (min et max inclus) entre le joueur et le rôdeur qui apparaît ; le min vaut pour tous les joueurs.
const PROWL_DIST: (i32, i32) = (12, 20);
/// Positions tirées par joueur et par vérification.
const PROWL_TRIES: u32 = 8;
/// Sans action pendant cette durée, le joueur passe absent tout seul (comme `/afk`).
pub(crate) const AFK_AFTER: Duration = Duration::from_secs(5 * 60);

/// Durée tirée du prochain épisode météo (précipitations si `raining`, sinon temps clair).
fn weather_duration(rng: &mut Rng, raining: bool) -> Duration {
    let (min, max) = if raining { RAIN_SECS } else { CLEAR_SECS };
    Duration::from_secs(min + rng.below((max - min + 1) as usize) as u64)
}

/// Secondes écoulées depuis l'epoch Unix (0 si l'horloge est avant l'epoch).
pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Millisecondes écoulées depuis l'epoch Unix (0 si l'horloge est avant l'epoch).
pub fn unix_ms_now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Taille maximale d'une pile d'objets. Au-delà, l'objet est perdu.
pub const MAX_STACK: u16 = 999;
/// Butin d'un trésor déterré.
const TREASURE: &[(Item, u16)] = &[(Item::Iron, 5), (Item::Cake, 2), (Item::Relic, 1)];
/// Messages en attente par joueur hors ligne ; au-delà, le plus ancien est retiré.
pub const MAX_MAIL: usize = 20;
/// Recettes du feu de camp : (ingrédients, résultat), du plat le plus riche au plus simple. `e` cuisine la
/// première que le sac couvre, `/cook <plat>` en choisit une.
const RECIPES: &[(&[(Item, u16)], Item)] = &[
    (&[(Item::Wheat, 2), (Item::Milk, 1), (Item::Egg, 1)], Item::Cake),
    (&[(Item::Wheat, 2)], Item::Bread),
    (&[(Item::Fish, 1)], Item::GrilledFish),
    (&[(Item::Egg, 1)], Item::FriedEgg),
];
/// Pêche face à l'eau profonde : une prise sur `IRON_CATCH_ODDS` est du fer.
const IRON_CATCH_ODDS: usize = 6;
/// Recettes de l'établi, même forme que `RECIPES` ; `/craft <objet>` en choisit une.
const CRAFTS: &[(&[(Item, u16)], Item)] = &[
    (&[(Item::Wood, 2), (Item::Stone, 3)], Item::Axe),
    (&[(Item::Wood, 3), (Item::Stone, 3)], Item::Pickaxe),
    (&[(Item::Iron, 3), (Item::Wood, 2)], Item::Shield),
    (&[(Item::Iron, 2), (Item::Fiber, 1)], Item::Lantern),
    (&[(Item::Wood, 8), (Item::Fiber, 4)], Item::Boat),
    (&[(Item::Fiber, 6), (Item::Iron, 1)], Item::Saddle),
    (&[(Item::Wood, 3), (Item::Iron, 2)], Item::Shovel),
    (&[(Item::Wood, 4), (Item::Fiber, 6)], Item::Bow),
    (&[(Item::Wood, 1), (Item::Fiber, 1)], Item::Arrow),
];
/// Échanges de l'étal d'un comptoir, même forme que `RECIPES`, un seul par objet obtenu ; `/trade <objet> [n]` en fait.
const TRADES: &[(&[(Item, u16)], Item)] = &[
    (&[(Item::Berry, 3)], Item::Seed),
    (&[(Item::Flower, 12)], Item::Cake),
    (&[(Item::Bread, 3)], Item::Iron),
    (&[(Item::GrilledFish, 4)], Item::Lantern),
    (&[(Item::Relic, 3)], Item::Amulet),
    (&[(Item::Honey, 5)], Item::Map),
];
/// Recettes du chaudron, même forme que `RECIPES` ; `/brew <potion>` en choisit une.
const BREWS: &[(&[(Item, u16)], Item)] = &[
    (&[(Item::Berry, 3), (Item::Honey, 1)], Item::SpeedPotion),
    (&[(Item::Mushroom, 3), (Item::Honey, 1)], Item::StrengthPotion),
    (&[(Item::Flower, 4), (Item::Mushroom, 2)], Item::StealthPotion),
];

/// Effet temporaire d'une potion bue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Buff {
    /// À pied, avance aussi vite qu'à cheval.
    Speed,
    /// Un lancer qui blesse retire 1 PV de plus.
    Strength,
    /// N'est plus la proie de personne, jusqu'à son prochain lancer.
    Stealth,
}

impl Buff {
    pub(crate) fn start_text(self) -> &'static str {
        match self {
            Buff::Speed => "You feel swift.",
            Buff::Strength => "You feel strong.",
            Buff::Stealth => "You fade from sight.",
        }
    }

    fn end_text(self) -> &'static str {
        match self {
            Buff::Speed => "Your speed fades.",
            Buff::Strength => "Your strength fades.",
            Buff::Stealth => "You are visible again.",
        }
    }
}

/// Potions et leur effet (`/drink`), qui dure `BUFF_FOR`.
pub(crate) const DRINKS: &[(Item, Buff)] = &[
    (Item::SpeedPotion, Buff::Speed),
    (Item::StrengthPotion, Buff::Strength),
    (Item::StealthPotion, Buff::Stealth),
];
pub(crate) const BUFF_FOR: Duration = Duration::from_secs(60);

/// Tuile devant laquelle on fabrique des objets à partir d'une table de recettes.
pub(crate) struct Station {
    pub(crate) tile: Tile,
    /// Verbe des messages, aussi le nom de la commande de chat.
    pub(crate) verb: &'static str,
    /// Début du message de réussite.
    done: &'static str,
    /// Début de la liste des recettes.
    header: &'static str,
    recipes: &'static [(&'static [(Item, u16)], Item)],
}

pub(crate) const CAMPFIRE: Station =
    Station { tile: Tile::Campfire, verb: "cook", done: "You cook", header: "Cook here", recipes: RECIPES };
pub(crate) const WORKBENCH: Station = Station {
    tile: Tile::Workbench,
    verb: "craft",
    done: "You craft",
    header: "Craft here",
    recipes: CRAFTS,
};
pub(crate) const STALL: Station = Station {
    tile: Tile::Stall,
    verb: "trade",
    done: "You trade for",
    header: "Trade here",
    recipes: TRADES,
};
pub(crate) const CAULDRON: Station =
    Station { tile: Tile::Cauldron, verb: "brew", done: "You brew", header: "Brew here", recipes: BREWS };

/// Sac d'un joueur : une pile par objet, dans l'ordre d'obtention.
pub type Inventory = Vec<(Item, u16)>;

/// Délai de régénération d'un PV pour le porteur de ce sac ; plusieurs amulettes ne se cumulent pas.
fn heal_every(inventory: &Inventory) -> Duration {
    if inventory.iter().any(|(item, _)| *item == Item::Amulet) { AMULET_HEAL_EVERY } else { HEAL_EVERY }
}

/// Ajoute 1 `item` au sac. `false` si sa pile est pleine (`MAX_STACK`) : l'objet est perdu.
pub fn add_item(inv: &mut Inventory, item: Item) -> bool {
    match inv.iter_mut().find(|(i, _)| *i == item) {
        Some((_, n)) if *n >= MAX_STACK => false,
        Some((_, n)) => {
            *n += 1;
            true
        }
        None => {
            inv.push((item, 1));
            true
        }
    }
}

/// Retire `cost` du sac : tout ou rien. Une pile tombée à 0 est retirée. `false` si un objet manque.
pub fn remove_items(inv: &mut Inventory, cost: &[(Item, u16)]) -> bool {
    let has = |item: Item, n: u16| inv.iter().any(|&(i, c)| i == item && c >= n);
    if !cost.iter().all(|&(item, n)| has(item, n)) {
        return false;
    }
    for &(item, n) in cost {
        if let Some((_, c)) = inv.iter_mut().find(|(i, _)| *i == item) {
            *c -= n;
        }
    }
    inv.retain(|&(_, c)| c > 0);
    true
}

/// `cost` en toutes lettres : « 2 wood and 1 stone ».
fn cost_text(cost: &[(Item, u16)]) -> String {
    let list: Vec<String> = cost.iter().map(|(item, n)| format!("{n} {}", item.def().name)).collect();
    list.join(" and ")
}

/// `name` précédé de son article : « an egg », « a stone ».
pub(crate) fn with_article(name: &str) -> String {
    let article = if name.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
    format!("{article} {name}")
}

/// What the network layer reports to the game.
pub enum Event {
    Join {
        conn: ConnId,
        name: String,
        tx: Sender<ServerMsg>,
    },
    Msg(ConnId, ClientMsg),
    Leave(ConnId),
    /// Ligne tapée par l'hôte sur l'entrée standard du serveur (`commands::console`).
    Console(String),
}

pub struct Player {
    pub id: EntityId,
    pub name: String,
    pub color: u8,
    pub pos: Pos,
    pub facing: Dir,
    pub inventory: Inventory,
    /// Points de vie, au plus `MAX_HP` (non sauvegardé).
    pub hp: u8,
    /// Dernier coup reçu (`None` : aucun), pour `HURT_COOLDOWN`.
    last_hurt: Option<Instant>,
    /// Prochaine régénération, si `hp < MAX_HP`.
    next_heal: Instant,
    /// Position mémorisée par `/sethome`.
    pub home: Option<Pos>,
    /// Position quittée par le dernier téléport, pour `/back` (non sauvegardé).
    pub back: Option<Pos>,
    /// Dernier joueur qui t'a envoyé un `/msg`, pour `/r` (non sauvegardé).
    pub last_msg_from: Option<String>,
    tx: Sender<ServerMsg>,
    /// Passe à vrai quand la file d'envoi est pleine ; `tick` déconnecte alors le joueur.
    overflow: Cell<bool>,
    /// Chunks this client currently holds.
    sent: HashSet<ChunkPos>,
    next_move: Instant,
    next_mark: Instant,
    /// Prochaine tentative de pêche autorisée (non sauvegardé).
    next_fish: Instant,
    /// Objet lancé par `throw`, la pierre à la connexion (non sauvegardé).
    pub throw_item: Item,
    /// Prochain lancer autorisé (non sauvegardé).
    next_throw: Instant,
    /// Couché dans un lit (non sauvegardé) : la nuit passe quand tous les joueurs en ligne le sont.
    /// Levé au premier déplacement, au lancer, au téléport, à un coup reçu, à la casse du lit voisin et au lever du jour.
    pub asleep: bool,
    /// Absent (posé par `/afk` ou par `AFK_AFTER`, non sauvegardé) : annoncé à tous, levé au premier déplacement, lancer ou message public.
    pub away: bool,
    pending_move: Option<Dir>,
    /// Monture (`/ride`, non sauvegardé). L'animal existe, il est sur la tuile du joueur et n'a pas d'autre
    /// cavalier : `/ride` le noue, `try_move` fait avancer les deux, `dismount` le rompt.
    pub riding: Option<EntityId>,
    /// Effets des potions bues et leur fin, un par `Buff` (non sauvegardé, vide à chaque connexion).
    pub(crate) buffs: Vec<(Buff, Instant)>,
    /// Dernière action reçue (hors `Hello` et `Ping`), non sauvegardé : sert à l'AFK automatique.
    last_active: Instant,
}

impl Player {
    pub(crate) fn has_buff(&self, buff: Buff, now: Instant) -> bool {
        self.buffs.iter().any(|&(b, end)| b == buff && end > now)
    }

    /// Donne `buff` pour `BUFF_FOR` ; déjà actif, sa durée repart de zéro.
    pub(crate) fn add_buff(&mut self, buff: Buff, now: Instant) {
        self.buffs.retain(|&(b, _)| b != buff);
        self.buffs.push((buff, now + BUFF_FOR));
    }

    /// Envoie sans bloquer. File pleine : le joueur sera déconnecté au prochain tick.
    /// File fermée : la tâche réseau se termine, son `Leave` arrive de lui-même.
    pub fn send(&self, msg: ServerMsg) {
        if let Err(TrySendError::Full(_)) = self.tx.try_send(msg) {
            self.overflow.set(true);
        }
    }
}

/// Espèce qui rôde la nuit dans au moins un biome (`BiomeDef::prowler`).
fn is_prowler(species: Species) -> bool {
    Biome::ALL.iter().any(|b| b.def().prowler == Some(species))
}

pub struct Animal {
    pub id: EntityId,
    pub species: Species,
    /// Privé : l'index `Game::animal_index` en dépend, seul [`Game::move_animal`] la modifie.
    pos: Pos,
    pub facing: Dir,
    /// Name of the player it follows.
    pub tamed_by: Option<String>,
    /// Apprivoisé et prié de rester sur place (caresse du maître). Sauvegardé.
    pub staying: bool,
    /// Nom donné par le maître (`/name`). Sauvegardé.
    pub name: Option<String>,
    pub next_step: Instant,
    /// Nourri jusqu'à cet instant (`None` : pas nourri). Prêt à se reproduire tant que c'est dans le futur. Non sauvegardé.
    pub fed_until: Option<Instant>,
    /// Pas de nouveau repas ni de reproduction avant cet instant (délai après une naissance). Non sauvegardé.
    pub next_breed: Instant,
    /// Pas de nouvelle tonte avant cet instant. Non sauvegardé.
    pub next_shear: Instant,
    /// Effrayé par un projectile jusqu'à cet instant : il détale (`ai::act`). Non sauvegardé.
    pub scared_until: Option<Instant>,
    /// Points de vie restants d'un adversaire (`Ai::hp` à la création ; 0 pour un animal). Non sauvegardé.
    pub hp: u8,
}

impl Animal {
    pub fn pos(&self) -> Pos {
        self.pos
    }

    /// Un repas est accepté : pas déjà nourri, et hors du délai qui suit une naissance.
    pub fn can_eat(&self, now: Instant) -> bool {
        !self.fed_until.is_some_and(|t| t > now) && now >= self.next_breed
    }

    /// Nom affiché dans les messages : le nom donné par le maître, sinon « The dog ».
    pub fn label(&self) -> String {
        self.name.clone().unwrap_or_else(|| format!("The {}", self.species.def().name))
    }
}

pub struct Game {
    pub world: World,
    pub players: HashMap<ConnId, Player>,
    /// Privé : insertion par [`Game::insert_animal`], déplacement par [`Game::move_animal`],
    /// retrait par [`Game::remove_animal`],
    /// pour garder `animal_index` cohérent. Lecture par [`Game::animals`].
    animals: HashMap<EntityId, Animal>,
    /// Tuile -> animal qui l'occupe (au plus un par tuile). Rend [`Game::animal_at`] O(1).
    animal_index: HashMap<Pos, EntityId>,
    /// Last known place, bag, home and departure time (Unix seconds) of players who are not connected, by name.
    pub offline: HashMap<String, (Pos, Dir, Inventory, Option<Pos>, u64)>,
    /// Messages privés pour les joueurs hors ligne : clé = nom exact de `offline`, valeur = (expéditeur, texte)
    /// dans l'ordre d'envoi, au plus [`MAX_MAIL`]. Sauvegardé depuis la v8 (`SaveData.mail`).
    pub mail: HashMap<String, Vec<(String, String)>>,
    pub next_id: EntityId,
    pub rng: Rng,
    /// Repousses en attente : échéance et tuile (voir `TileDef::regrow`). Non sauvegardé :
    /// `from_save` la reconstruit avec le délai complet.
    regrow: Vec<(Instant, Pos)>,
    /// Prochain envoi de `ServerMsg::Positions`.
    next_positions: Instant,
    /// Précipitations en cours. Non sauvegardé : temps clair au redémarrage.
    raining: bool,
    /// Prochain changement de météo.
    next_weather: Instant,
    /// Durée d'un jour du monde. Non sauvegardé : option du serveur (`--day-length`).
    pub day_len: Duration,
    /// Message d'accueil envoyé à chaque connexion, déjà nettoyé. Non sauvegardé : option du serveur (`--motd`).
    pub motd: Option<String>,
    /// Décalage de l'horloge du monde en ms (`/time`). Non sauvegardé : 0 au démarrage.
    time_offset_ms: u64,
    /// Prochain renvoi de `ServerMsg::Time` à tous.
    next_time: Instant,
    /// Prochaine vérification des rôdeurs (`prowl`).
    next_prowl: Instant,
}

impl Game {
    pub fn new(world: World) -> Self {
        let mut rng = Rng::new(world.seed ^ 0xA11CE);
        let next_weather = Instant::now() + weather_duration(&mut rng, false);
        Self {
            world,
            players: HashMap::new(),
            animals: HashMap::new(),
            animal_index: HashMap::new(),
            offline: HashMap::new(),
            mail: HashMap::new(),
            next_id: 1,
            rng,
            regrow: Vec::new(),
            next_positions: Instant::now(),
            raining: false,
            next_weather,
            day_len: DAY_LEN,
            motd: None,
            time_offset_ms: 0,
            next_time: Instant::now() + TIME_EVERY,
            next_prowl: Instant::now(),
        }
    }

    /// Millisecondes écoulées depuis minuit à l'instant `unix_ms` (ms Unix) : horloge Unix décalée de
    /// `time_offset_ms` (0 sauf après `/time`) modulo la durée du jour, identique pour tous.
    pub fn day_ms(&self, unix_ms: u64) -> u32 {
        ((unix_ms + self.time_offset_ms) % self.day_len.as_millis() as u64) as u32
    }

    /// Règle l'heure du monde sur `hour`:00 (décalage de l'horloge, non sauvegardé) et l'envoie à tous.
    pub fn set_hour(&mut self, hour: u32) {
        let len = self.day_len.as_millis() as u64;
        let target = u64::from(hour) * len / 24;
        self.time_offset_ms = 0;
        let current = u64::from(self.day_ms(unix_ms_now()));
        self.time_offset_ms = (target + len - current) % len;
        self.broadcast(self.time_msg());
    }

    /// Vrai entre 19:00 et 05:00 à l'instant `unix_ms` (mêmes bornes que `daylight` côté client).
    pub fn is_night(&self, unix_ms: u64) -> bool {
        let h = self.day_ms(unix_ms) as f32 * 24.0 / self.day_len.as_millis() as f32;
        !(5.0..19.0).contains(&h)
    }

    fn time_msg(&self) -> ServerMsg {
        ServerMsg::Time { day_ms: self.day_ms(unix_ms_now()), day_len_ms: self.day_len.as_millis() as u32 }
    }

    pub fn event(&mut self, event: Event, now: Instant) {
        match event {
            Event::Join { conn, name, tx } => self.join(conn, &name, tx, now),
            Event::Msg(conn, msg) => self.handle(conn, msg, now),
            Event::Leave(conn) => self.leave(conn),
            // `/save` écrit le monde, ce que `run` (lib.rs) fait avant d'arriver ici : ignoré par `Game`.
            Event::Console(line) => {
                commands::console(self, &line);
            }
        }
    }

    pub fn tick(&mut self, now: Instant) {
        // Le jour relève tout le monde.
        if !self.is_night(unix_ms_now()) {
            for p in self.players.values_mut() {
                p.asleep = false;
            }
        }
        let ready: Vec<(ConnId, Dir)> = self
            .players
            .iter()
            .filter(|(_, p)| now >= p.next_move)
            .filter_map(|(c, p)| p.pending_move.map(|d| (*c, d)))
            .collect();
        for (conn, dir) in ready {
            self.try_move(conn, dir, now);
        }
        self.grow_back(now);
        // Régénération : 1 PV toutes les `heal_every`.
        let healing: Vec<ConnId> = self
            .players
            .iter()
            .filter(|(_, p)| p.hp < MAX_HP && now >= p.next_heal)
            .map(|(c, _)| *c)
            .collect();
        for conn in healing {
            if let Some(p) = self.players.get_mut(&conn) {
                p.hp += 1;
                p.next_heal = now + heal_every(&p.inventory);
            }
            self.send_health(conn);
        }
        // Effets de potion échus.
        let mut faded = Vec::new();
        for (conn, p) in &mut self.players {
            faded.extend(p.buffs.extract_if(.., |(_, end)| *end <= now).map(|(buff, _)| (*conn, buff)));
        }
        for (conn, buff) in faded {
            self.tell(conn, LogKind::Info, buff.end_text());
        }
        // AFK automatique : sans action depuis `AFK_AFTER`.
        let idle: Vec<ConnId> = self
            .players
            .iter()
            .filter(|(_, p)| !p.away && now.saturating_duration_since(p.last_active) >= AFK_AFTER)
            .map(|(c, _)| *c)
            .collect();
        for conn in idle {
            self.set_away(conn);
        }
        self.prowl(now);
        crate::ai::step(self, now);
        let conns: Vec<ConnId> = self.players.keys().copied().collect();
        for conn in conns {
            self.stream_chunks(conn, now);
        }
        self.send_entities();
        if now >= self.next_positions {
            self.next_positions = now + POSITIONS_EVERY;
            self.broadcast_positions();
        }
        if now >= self.next_weather {
            self.raining = !self.raining;
            self.next_weather = now + weather_duration(&mut self.rng, self.raining);
            self.broadcast(ServerMsg::Weather(self.raining));
            let text = if self.raining { "It starts raining." } else { "The rain stops." };
            self.broadcast_log(LogKind::System, text);
        }
        if now >= self.next_time {
            self.next_time = now + TIME_EVERY;
            self.broadcast(self.time_msg());
        }
        let slow: Vec<ConnId> =
            self.players.iter().filter(|(_, p)| p.overflow.get()).map(|(c, _)| *c).collect();
        for conn in slow {
            tracing::warn!(name = %self.players[&conn].name, "send queue full, disconnecting");
            self.leave(conn);
        }
    }

    // --- connections ---

    fn join(&mut self, conn: ConnId, raw_name: &str, tx: Sender<ServerMsg>, now: Instant) {
        let mut name = idk_shared::protocol::clean_name(raw_name);
        // bob et Bob sont le même personnage : le joueur reprend son nom d'origine, donc son sac, ses animaux
        // et son courrier. Ordre : nom exact en ligne, en ligne à la casse près, puis hors ligne.
        if self.conn_of(&name).is_none() {
            let saved = self.offline.contains_key(&name);
            let online = self.players.values().find(|p| p.name.eq_ignore_ascii_case(&name));
            if let Some(other) = online {
                // Monde ancien avec deux personnages (bob hors ligne, Bob en ligne) : refus, sinon /msg serait
                // ambigu. La chute du tx ferme la connexion.
                if saved {
                    let text = format!("name {} is already online", other.name);
                    let _ = tx.try_send(ServerMsg::Rejected(text));
                    return;
                }
                name = other.name.clone();
            } else if !saved
                && let Some((original, _)) = self
                    .offline
                    .iter()
                    .filter(|(n, _)| n.eq_ignore_ascii_case(&name))
                    .max_by_key(|(_, (.., last_seen))| *last_seen)
            {
                name = original.clone();
            }
        }
        // Même nom déjà connecté (typiquement une session fantôme après coupure réseau) :
        // la nouvelle connexion remplace l'ancienne et reprend son identité, sa position et ses animaux.
        let old = self.conn_of(&name).and_then(|c| self.players.remove(&c));
        let replaced = old.is_some();
        let (id, pos, facing, inventory, home, hp) = match old {
            Some(old) => {
                // Un tx plein fait échouer l'envoi : l'ancienne connexion est fermée à la chute du tx.
                old.send(ServerMsg::Rejected(format!("name {name} used by a new connection")));
                (old.id, old.pos, old.facing, old.inventory, old.home, old.hp)
            }
            None => {
                let (pos, facing, inventory, home, _last_seen) = self
                    .offline
                    .remove(&name)
                    .unwrap_or_else(|| (self.world.spawn_point(), Dir::South, Inventory::new(), None, 0));
                (self.alloc_id(), pos, facing, inventory, home, MAX_HP)
            }
        };
        // Le monde a pu changer depuis (mur posé sur la position ou sur le point d'apparition).
        let pos = self.nearest_walkable(pos);
        let _ = tx.try_send(ServerMsg::Welcome { id, name: name.clone(), seed: self.world.seed });
        let _ = tx.try_send(ServerMsg::Weather(self.raining));
        let _ = tx.try_send(self.time_msg());
        let color = player_color_index(&name);
        let next_heal = now + heal_every(&inventory);
        let player = Player {
            id,
            name: name.clone(),
            color,
            pos,
            facing,
            inventory,
            hp,
            last_hurt: None,
            next_heal,
            home,
            back: None,
            last_msg_from: None,
            tx,
            overflow: Cell::new(false),
            sent: HashSet::new(),
            next_move: now,
            next_mark: now,
            next_fish: now,
            throw_item: Item::Stone,
            next_throw: now,
            asleep: false,
            away: false,
            pending_move: None,
            riding: None,
            buffs: Vec::new(),
            last_active: now,
        };
        self.players.insert(conn, player);
        self.send_inventory(conn);
        self.send_health(conn);
        if replaced {
            tracing::info!(%name, ?pos, "player reconnected, old session replaced");
            self.broadcast_log(LogKind::System, format!("{name} reconnected."));
        } else {
            tracing::info!(%name, ?pos, "player joined");
            self.broadcast_log(LogKind::System, format!("{name} joined the world."));
        }
        if let Some(motd) = &self.motd {
            self.tell(conn, LogKind::System, motd.as_str());
        }
        self.broadcast_online();
        self.stream_chunks(conn, now);
        // Courrier reçu hors ligne (même clé exacte que `offline`).
        if let Some(mail) = self.mail.remove(&name) {
            self.tell(conn, LogKind::Info, "While you were away:");
            for (from, text) in &mail {
                self.tell(conn, LogKind::Chat { from: format!("{from} -> {name}") }, text.as_str());
            }
            if let (Some((last, _)), Some(p)) = (mail.last(), self.players.get_mut(&conn)) {
                p.last_msg_from = Some(last.clone());
            }
        }
    }

    /// `pos` si la tuile est praticable dans le monde courant, sinon la plus proche (anneaux carrés croissants).
    pub(crate) fn nearest_walkable(&mut self, pos: Pos) -> Pos {
        for r in 0..=MAX_SPAWN_SEARCH {
            for dy in -r..=r {
                for dx in -r..=r {
                    if dx.abs().max(dy.abs()) != r {
                        continue;
                    }
                    let p = Pos::new(pos.x + dx, pos.y + dy);
                    if self.world.tile(p).def().walkable {
                        return p;
                    }
                }
            }
        }
        pos
    }

    /// `id` porte un cavalier.
    pub(crate) fn is_ridden(&self, id: EntityId) -> bool {
        self.players.values().any(|p| p.riding == Some(id))
    }

    /// Fait descendre `conn` s'il est monté : sa monture reste sur la tuile et suit à nouveau. Rend son id.
    pub(crate) fn dismount(&mut self, conn: ConnId) -> Option<EntityId> {
        let id = self.players.get_mut(&conn)?.riding.take()?;
        self.animal_mut(id).staying = false;
        Some(id)
    }

    pub(crate) fn leave(&mut self, conn: ConnId) {
        // La monture attend son maître là où il part.
        if let Some(id) = self.dismount(conn) {
            self.animal_mut(id).staying = true;
        }
        if let Some(p) = self.players.remove(&conn) {
            tracing::info!(name = %p.name, "player left");
            self.broadcast_log(LogKind::System, format!("{} left the world.", p.name));
            self.offline.insert(p.name, (p.pos, p.facing, p.inventory, p.home, unix_now()));
            self.broadcast_online();
            // Les restants dorment tous : le départ de celui qui veillait fait lever le matin.
            self.try_sleep();
        }
    }

    /// Passe `conn` absent, l'annonce à tous. Un joueur absent compte comme couché : il peut faire passer la nuit.
    pub fn set_away(&mut self, conn: ConnId) {
        let Some(p) = self.players.get_mut(&conn) else { return };
        p.away = true;
        let name = p.name.clone();
        self.broadcast_log(LogKind::Info, format!("* {name} is away."));
        self.try_sleep();
    }

    /// Remet `conn` présent s'il était `/afk` et l'annonce à tous.
    pub fn back_from_away(&mut self, conn: ConnId) {
        let Some(p) = self.players.get_mut(&conn) else { return };
        if p.away {
            p.away = false;
            let name = p.name.clone();
            self.broadcast_log(LogKind::Info, format!("* {name} is back."));
        }
    }

    /// La nuit, si au moins un joueur est couché et que tous sont couchés ou absents (`/afk`) :
    /// matin (7h), tous se lèvent. De jour, rien : `tick` relève les joueurs au lever du jour, mais
    /// un `leave` peut arriver avant le tick suivant.
    pub(crate) fn try_sleep(&mut self) -> bool {
        let total = self.players.len();
        if total == 0
            || !self.is_night(unix_ms_now())
            || !self.players.values().any(|p| p.asleep)
            || self.players.values().any(|p| !p.asleep && !p.away)
        {
            return false;
        }
        self.set_hour(7);
        for p in self.players.values_mut() {
            p.asleep = false;
        }
        self.broadcast_log(LogKind::System, "Everyone sleeps. Morning comes.");
        true
    }

    /// Console `/weather` : le prochain `tick` bascule la météo (pluie ↔ temps clair) et l'annonce.
    pub fn skip_weather(&mut self) {
        self.next_weather = Instant::now();
    }

    pub fn alloc_id(&mut self) -> EntityId {
        self.next_id += 1;
        self.next_id - 1
    }

    // --- actions ---

    fn handle(&mut self, conn: ConnId, msg: ClientMsg, now: Instant) {
        // Une action lit la position du joueur : un déplacement en attente (cooldown) reçu avant
        // elle est appliqué d'abord, pour respecter l'ordre d'envoi du client.
        if matches!(
            msg,
            ClientMsg::Interact(_) | ClientMsg::Build(..) | ClientMsg::Break(_) | ClientMsg::Throw(_)
        ) && let Some(dir) = self.players.get(&conn).and_then(|p| p.pending_move)
        {
            self.try_move(conn, dir, now);
        }
        let Some(p) = self.players.get_mut(&conn) else { return };
        if !matches!(msg, ClientMsg::Hello { .. } | ClientMsg::Ping) {
            p.last_active = now;
        }
        match msg {
            // Ping : sert seulement à réarmer le délai de lecture côté réseau.
            ClientMsg::Hello { .. } | ClientMsg::Ping => {}
            ClientMsg::Move(dir) => {
                p.facing = dir;
                if now >= p.next_move {
                    self.try_move(conn, dir, now);
                } else {
                    p.pending_move = Some(dir);
                }
            }
            ClientMsg::Interact(dir) => {
                p.facing = dir;
                let target = p.pos.step(dir);
                self.interact(conn, target, now);
            }
            ClientMsg::Build(dir, tile) => {
                p.facing = dir;
                let target = p.pos.step(dir);
                self.build(conn, target, tile, now);
            }
            ClientMsg::Break(dir) => {
                p.facing = dir;
                let target = p.pos.step(dir);
                self.break_tile(conn, target, now);
            }
            ClientMsg::Throw(dir) => {
                p.facing = dir;
                self.throw(conn, dir, now);
            }
            ClientMsg::Mark => {
                if now >= p.next_mark {
                    p.next_mark = now + MARK_COOLDOWN;
                    let (pos, name) = (p.pos, p.name.clone());
                    self.mark(conn, pos, &name);
                }
            }
            ClientMsg::Chat(text) => {
                if let Some(text) = clean_chat(&text) {
                    let from = p.name.clone();
                    // Un `/` en tête = commande, pas un message public.
                    if let Some(line) = text.strip_prefix('/') {
                        commands::run(self, conn, line);
                    } else {
                        self.back_from_away(conn);
                        self.broadcast(ServerMsg::Log(LogLine::new(LogKind::Chat { from }, text)));
                    }
                }
            }
        }
    }

    /// Signale la position de `conn` : effet sur sa tuile, puis log par joueur (distance et direction).
    fn mark(&self, conn: ConnId, pos: Pos, name: &str) {
        self.effect(pos, Effect::Marker);
        for (&id, p) in &self.players {
            let text = if id == conn {
                format!("You mark your position ({}, {}).", pos.x, pos.y)
            } else if p.pos.dist(pos) < 2 {
                format!("{name} is right here.")
            } else {
                let (dist, dir) = (p.pos.dist(pos), p.pos.compass(pos));
                format!("{name} is at ({}, {}), {dist} tiles {dir}.", pos.x, pos.y)
            };
            p.send(ServerMsg::Log(LogLine::new(LogKind::System, text)));
        }
    }

    fn try_move(&mut self, conn: ConnId, dir: Dir, now: Instant) {
        let Some(p) = self.players.get(&conn) else { return };
        let target = p.pos.step(dir);
        // Animals step aside: they never block players (a following dog would be a nuisance), except a foe:
        // le joueur se tourne vers lui, comme face à un mur, pour pouvoir le viser. À cheval, tout animal
        // bloque : la monture ne partage pas sa tuile.
        let mount = p.riding;
        let blocker = self
            .animal_at(target)
            .is_some_and(|id| mount.is_some() || self.animals[&id].species.def().ai.hp > 0);
        let tile = self.world.tile(target);
        // Sur l'eau avec une barque, ou si on y est déjà : sans elle (donnée, lancée), on rentre à la nage.
        let water = |t: Tile| matches!(t, Tile::Water | Tile::DeepWater);
        let sails = mount.is_none()
            && water(tile)
            && (p.inventory.iter().any(|&(i, _)| i == Item::Boat) || water(self.world.tile(p.pos)));
        let free = !blocker && (tile.def().walkable || sails);
        let p = self.players.get_mut(&conn).expect("checked above");
        p.facing = dir;
        p.pending_move = None;
        if free {
            p.pos = target;
            p.asleep = false;
            let fast = mount.is_some() || p.has_buff(Buff::Speed, now);
            p.next_move = now + if fast { RIDE_COOLDOWN } else { MOVE_COOLDOWN };
            if let Some(id) = mount {
                self.move_animal(id, target);
                self.animal_mut(id).facing = dir;
            }
            self.back_from_away(conn);
        } else if tile == Tile::Cactus {
            self.hurt(conn, 1, now, &[(conn, "Ouch! The cactus stings.".into())]);
        }
    }

    /// Lance 1 `throw_item` de `conn` vers `dir`, à `THROW_RANGE` tuiles au plus (`ARROW_RANGE` pour une
    /// flèche, refusée sans arc) : le premier joueur ou animal rencontré est touché, un obstacle autre que
    /// l'eau arrête le tir. L'objet ne reste jamais au sol. Ignoré pendant `THROW_COOLDOWN`.
    pub fn throw(&mut self, conn: ConnId, dir: Dir, now: Instant) {
        let Some(p) = self.players.get_mut(&conn) else { return };
        if now < p.next_throw {
            return;
        }
        p.next_throw = now + THROW_COOLDOWN;
        let (item, mut pos) = (p.throw_item, p.pos);
        let name = item.def().name;
        let arrow = item == Item::Arrow;
        if arrow && !p.inventory.iter().any(|(i, _)| *i == Item::Bow) {
            self.tell(conn, LogKind::Info, "You need a bow to shoot arrows.");
            return;
        }
        if !remove_items(&mut p.inventory, &[(item, 1)]) {
            self.tell(conn, LogKind::Info, format!("You have no {name} to throw."));
            return;
        }
        // Un lancer rend le joueur debout et présent : sinon il attaquerait sans pouvoir être chassé.
        p.asleep = false;
        // Un objet inoffensif (0) le reste.
        let mut damage = item.def().damage;
        if damage > 0 && p.has_buff(Buff::Strength, now) {
            damage += 1;
        }
        let hidden = p.has_buff(Buff::Stealth, now);
        p.buffs.retain(|&(b, _)| b != Buff::Stealth);
        self.back_from_away(conn);
        self.send_inventory(conn);
        if hidden {
            self.tell(conn, LogKind::Info, Buff::Stealth.end_text());
        }
        // L'effet précède l'impact : sa position est celle du choc même si la cible s'évanouit, et le
        // coeur d'un animal nourri le recouvre.
        for _ in 0..if arrow { ARROW_RANGE } else { THROW_RANGE } {
            pos = pos.step(dir);
            if let Some(target) = self.players.iter().find(|(_, p)| p.pos == pos).map(|(c, _)| *c) {
                self.effect(pos, Effect::Dust);
                self.throw_hits_player(conn, target, item, damage, now);
                return;
            }
            if let Some(id) = self.animal_at(pos) {
                self.effect(pos, Effect::Dust);
                self.throw_hits_animal(conn, id, item, damage, now);
                return;
            }
            let tile = self.world.tile(pos);
            if !tile.def().walkable && !matches!(tile, Tile::Water | Tile::DeepWater) {
                break;
            }
        }
        self.effect(pos, Effect::Dust);
        self.tell(conn, LogKind::Info, format!("Your {name} hits nothing."));
    }

    /// `item` atteint le joueur `target` : il retire `damage` PV, ou finit dans son sac si `damage` est 0.
    fn throw_hits_player(&mut self, conn: ConnId, target: ConnId, item: Item, damage: u8, now: Instant) {
        let name = item.def().name;
        let one = with_article(name);
        let thrower = self.players[&conn].name.clone();
        let other = self.players[&target].name.clone();
        if damage > 0 {
            let logs = [
                (conn, format!("You hit {other} with {one}.")),
                (target, format!("{thrower} hits you with {one}.")),
            ];
            if !self.hurt(target, damage, now, &logs) {
                self.tell(conn, LogKind::Info, format!("Your {name} misses {other}."));
            }
        } else if self.players.get_mut(&target).is_some_and(|p| add_item(&mut p.inventory, item)) {
            self.send_inventory(target);
            self.tell(conn, LogKind::Info, format!("You toss {one} to {other}."));
            self.tell(target, LogKind::Info, format!("{thrower} tosses you {one}."));
        } else {
            self.tell(conn, LogKind::Info, format!("{other}'s bag is full."));
        }
    }

    /// `item` atteint l'animal `id` : son aliment le nourrit (comme `ai::pet`). Sinon un objet qui blesse
    /// retire des PV à un adversaire (`Ai::hp`) et le détruit à 0, ou fait détaler un animal sauvage ; un
    /// animal apprivoisé l'esquive ; les autres n'ont pas d'effet.
    fn throw_hits_animal(&mut self, conn: ConnId, id: EntityId, item: Item, damage: u8, now: Instant) {
        let a = &self.animals[&id];
        let (def, pos, mut label) = (a.species.def(), a.pos, a.label());
        let (name, harmful) = (item.def().name, damage > 0);
        if Some(item) == def.food && a.can_eat(now) {
            self.animal_mut(id).fed_until = Some(now + crate::ai::FED_FOR);
            self.effect(pos, Effect::Heart);
            self.tell(conn, LogKind::Info, format!("{label} eats the {name}."));
        } else if harmful && a.tamed_by.is_some() {
            self.tell(conn, LogKind::Info, format!("{label} dodges the {name}."));
        } else {
            // « The cow » en milieu de phrase ; un nom donné garde sa casse.
            if a.name.is_none() {
                label[..1].make_ascii_lowercase();
            }
            if def.ai.hp == 0 {
                self.tell(conn, LogKind::Info, format!("Your {name} hits {label}."));
                if harmful {
                    let a = self.animal_mut(id);
                    a.scared_until = Some(now + crate::ai::SCARED_FOR);
                    a.next_step = now;
                }
            } else if harmful {
                let a = self.animal_mut(id);
                a.hp = a.hp.saturating_sub(damage);
                let hp = a.hp;
                let text = format!("Your {name} chips {label} ({hp}/{}).", def.ai.hp);
                self.tell(conn, LogKind::Info, text);
                if hp == 0 {
                    self.destroy_foe(conn, id);
                }
            } else {
                self.tell(conn, LogKind::Info, format!("Your {name} bounces off {label}."));
            }
        }
    }

    /// L'adversaire `id` tombe en poussière. Chaque joueur à `HEAR_RADIUS` tuiles ou moins, ni couché ni
    /// absent, et `conn`, auteur du dernier coup, où qu'il soit, trouvent tout le `SpeciesDef::loot`.
    fn destroy_foe(&mut self, conn: ConnId, id: EntityId) {
        let a = &self.animals[&id];
        let (pos, def) = (a.pos, a.species.def());
        self.remove_animal(id);
        self.effect(pos, Effect::Dust);
        let text = format!("The {} crumbles to dust.", def.name);
        self.log_near(pos, crate::ai::HEAR_RADIUS, LogKind::Info, text);
        let near = |p: &Player| p.pos.dist(pos) <= crate::ai::HEAR_RADIUS && !p.asleep && !p.away;
        let paid: Vec<ConnId> =
            self.players.iter().filter(|(c, p)| **c == conn || near(p)).map(|(c, _)| *c).collect();
        for conn in paid {
            self.find_loot(conn, def.loot);
        }
    }

    /// `conn` reçoit de `loot` ce qui tient dans les piles de son sac.
    fn find_loot(&mut self, conn: ConnId, loot: &[(Item, u16)]) {
        let Some(player) = self.players.get_mut(&conn) else { return };
        let found: Vec<(Item, u16)> = loot
            .iter()
            .map(|&(item, n)| (item, (0..n).filter(|_| add_item(&mut player.inventory, item)).count() as u16))
            .filter(|&(_, n)| n > 0)
            .collect();
        if found.is_empty() {
            let name = loot.first().map_or("", |(item, _)| item.def().name);
            self.tell(conn, LogKind::Info, format!("Your bag is full of {name}."));
            return;
        }
        self.send_inventory(conn);
        self.tell(conn, LogKind::Info, format!("You find {} in the rubble.", cost_text(&found)));
    }

    /// Retire `damage` points de vie à `conn`, moins le plus grand `ItemDef::armor` de son sac (au moins 1
    /// PV perdu), et le réveille ; à 0, il s'évanouit. `false`, sans effet,
    /// si le joueur est inconnu ou si le dernier coup date de moins de `HURT_COOLDOWN`. `logs` : messages
    /// du coup, envoyés seulement s'il porte, avant l'annonce d'un évanouissement.
    pub fn hurt(&mut self, conn: ConnId, damage: u8, now: Instant, logs: &[(ConnId, String)]) -> bool {
        let Some(p) = self.players.get_mut(&conn) else { return false };
        if p.last_hurt.is_some_and(|at| now.saturating_duration_since(at) < HURT_COOLDOWN) {
            return false;
        }
        p.last_hurt = Some(now);
        let armor = p.inventory.iter().map(|(item, _)| item.def().armor).max().unwrap_or(0);
        p.hp = p.hp.saturating_sub(damage.saturating_sub(armor).max(1));
        p.next_heal = now + heal_every(&p.inventory);
        p.asleep = false;
        let (pos, hp) = (p.pos, p.hp);
        self.effect(pos, Effect::Dust);
        self.send_health(conn);
        for (to, text) in logs {
            self.tell(*to, LogKind::Info, text);
        }
        if hp == 0 {
            self.pass_out(conn);
        }
        true
    }

    /// Évanouissement : réveil au home (sinon au point d'apparition), à côté si un autre joueur ou un
    /// animal y est, avec tous les PV ; le sac est intact.
    fn pass_out(&mut self, conn: ConnId) {
        let Some(p) = self.players.get(&conn) else { return };
        let (name, home) = (p.name.clone(), p.home);
        let target = home.unwrap_or_else(|| self.world.spawn_point());
        let mut pos = self.nearest_walkable(target);
        // Pas `ai::free` : le joueur évanoui sur son propre home y reste.
        let taken =
            self.animal_at(pos).is_some() || self.players.iter().any(|(c, p)| *c != conn && p.pos == pos);
        if taken {
            pos = self.free_spot_near(pos).unwrap_or(pos);
        }
        self.teleport_player(conn, pos);
        if let Some(p) = self.players.get_mut(&conn) {
            p.hp = MAX_HP;
        }
        self.send_health(conn);
        let place = if home.is_some() { "home" } else { "the spawn point" };
        self.broadcast_log(LogKind::System, format!("{name} passes out and wakes up at {place}."));
    }

    fn interact(&mut self, conn: ConnId, target: Pos, now: Instant) {
        // Joueur d'abord : un animal peut partager la tuile d'un joueur (les joueurs le traversent).
        if let Some(other) = self.players.values().find(|p| p.pos == target).map(|p| p.name.clone()) {
            let me = self.players[&conn].name.clone();
            self.tell(conn, LogKind::Info, format!("You wave at {other}."));
            if let Some(c) = self.conn_of(&other) {
                self.tell(c, LogKind::Info, format!("{me} waves at you."));
            }
            self.effect(target, Effect::Heart);
        } else if let Some(id) = self.animal_at(target) {
            crate::ai::pet(self, conn, id, now, unix_now());
        } else if let Some(t) = self.world.tile(target).def().toggles_to {
            let before = self.world.tile(target).def().name;
            self.set_tile(target, t);
            let text = if t.def().walkable {
                format!("You open the {before}.")
            } else {
                format!("You close the {}.", t.def().name)
            };
            self.tell(conn, LogKind::Info, text);
        } else if self.world.tile(target) == Tile::Sign {
            let text = match self.world.sign(target) {
                Some(t) => format!("Sign: \"{t}\""),
                None => "The sign is blank.".to_string(),
            };
            self.tell(conn, LogKind::Info, text);
        } else if self.world.tile(target) == Tile::Chest {
            let items: Vec<String> = self
                .world
                .chest(target)
                .into_iter()
                .flatten()
                .map(|&(item, n)| format!("{n} {}", item.def().name))
                .collect();
            let text = if items.is_empty() {
                "The chest is empty.".to_string()
            } else {
                format!("Chest: {}.", items.join(", "))
            };
            self.tell(conn, LogKind::Info, text);
        } else if self.world.tile(target) == Tile::Bed {
            if self.players[&conn].asleep {
                self.tell(conn, LogKind::Info, "You are already in bed.");
                self.try_sleep();
                return;
            }
            // Comme /sethome : home = position du joueur (le lit est un obstacle), jamais sur l'eau (barque).
            let pos = self.players[&conn].pos;
            if matches!(self.world.tile(pos), Tile::Water | Tile::DeepWater) {
                self.tell(conn, LogKind::Info, "You can't live on the water.");
                return;
            }
            let Some(player) = self.players.get_mut(&conn) else { return };
            player.home = Some(player.pos);
            let text = format!("Home set by the bed at {}, {}.", player.pos.x, player.pos.y);
            self.tell(conn, LogKind::Info, text);
            // La nuit, le joueur se couche ; si tous dorment, le matin se lève.
            if self.is_night(unix_ms_now()) {
                if let Some(p) = self.players.get_mut(&conn) {
                    p.asleep = true;
                }
                if !self.try_sleep() {
                    let total = self.players.len();
                    let n = self.players.values().filter(|p| p.asleep || p.away).count();
                    let name = self.players[&conn].name.clone();
                    self.broadcast_log(LogKind::System, format!("{name} goes to bed ({n}/{total} asleep)."));
                }
            }
        } else if self.world.tile(target) == Tile::HiveFull {
            let Some(player) = self.players.get_mut(&conn) else { return };
            if !add_item(&mut player.inventory, Item::Honey) {
                self.tell(conn, LogKind::Info, format!("Your bag is full of {}.", Item::Honey.def().name));
                return;
            }
            self.set_tile(target, Tile::Hive);
            self.schedule_regrow(target, now);
            self.send_inventory(conn);
            self.tell(conn, LogKind::Info, "You collect 1 honey.");
        } else if self.world.tile(target) == Tile::Hive {
            let text = if self.has_flowers(target) {
                "The hive is busy.".to_string()
            } else {
                format!("The bees need flowers within {HIVE_RADIUS} tiles.")
            };
            self.tell(conn, LogKind::Info, text);
        } else if self.world.tile(target) == Tile::FishTrapFull {
            let Some(player) = self.players.get_mut(&conn) else { return };
            if !add_item(&mut player.inventory, Item::Fish) {
                self.tell(conn, LogKind::Info, format!("Your bag is full of {}.", Item::Fish.def().name));
                return;
            }
            self.set_tile(target, Tile::FishTrap);
            self.schedule_regrow(target, now);
            self.send_inventory(conn);
            self.tell(conn, LogKind::Info, "You empty the trap: 1 fish.");
        } else if self.world.tile(target) == Tile::FishTrap {
            self.tell(conn, LogKind::Info, "The trap is empty.");
        } else if self.world.tile(target) == CAMPFIRE.tile {
            self.make(conn, &CAMPFIRE, target, None, 1);
        } else if let Some(station) =
            [&WORKBENCH, &STALL, &CAULDRON].into_iter().find(|s| s.tile == self.world.tile(target))
        {
            // Jamais de fabrication avec `e` : rien n'est consommé par erreur.
            self.list_recipes(conn, station);
        } else if matches!(self.world.tile(target), Tile::Water | Tile::DeepWater) {
            // Pêche : une tentative par interaction, limitée par FISH_COOLDOWN.
            let Some(player) = self.players.get_mut(&conn) else { return };
            if now < player.next_fish {
                return;
            }
            player.next_fish = now + FISH_COOLDOWN;
            // La pluie fait mordre : 1 chance sur 2 au lieu de 1 sur 3.
            let odds = if self.raining { 2 } else { 3 };
            if self.rng.below(odds) != 0 {
                self.tell(conn, LogKind::Info, "Nothing bites.");
                return;
            }
            let deep = self.world.tile(target) == Tile::DeepWater;
            let (item, text) = if deep && self.rng.below(IRON_CATCH_ODDS) == 0 {
                (Item::Iron, "You fish up 1 iron.")
            } else {
                (Item::Fish, "You catch a fish.")
            };
            let Some(player) = self.players.get_mut(&conn) else { return };
            if add_item(&mut player.inventory, item) {
                self.send_inventory(conn);
                self.tell(conn, LogKind::Info, text);
            } else {
                self.tell(conn, LogKind::Info, format!("Your bag is full of {}.", item.def().name));
            }
        } else {
            let tile = self.world.tile(target).def().name;
            let mut text = format!("{tile} ahead.");
            text[..1].make_ascii_uppercase();
            self.tell(conn, LogKind::Info, text);
        }
    }

    /// Fabrique à la `station` en `at` : la recette de `wanted`, ou à défaut la première de la table que le
    /// sac couvre. Jusqu'à `n` fois, en s'arrêtant au premier ingrédient manquant ou à la pile pleine.
    pub(crate) fn make(&mut self, conn: ConnId, station: &Station, at: Pos, wanted: Option<Item>, n: u16) {
        let verb = station.verb;
        let recipe = wanted.and_then(|w| station.recipes.iter().find(|r| r.1 == w));
        if let (Some(item), None) = (wanted, recipe) {
            self.tell(conn, LogKind::Info, format!("You can't {verb} {}.", item.def().name));
            return;
        }
        let candidates = recipe.map_or(station.recipes, std::slice::from_ref);
        let Some(player) = self.players.get_mut(&conn) else { return };
        let covered = candidates.iter().find(|(cost, _)| remove_items(&mut player.inventory.clone(), cost));
        let Some(&(cost, item)) = covered else {
            if let Some((cost, _)) = recipe {
                self.tell(conn, LogKind::Info, format!("You need {}.", cost_text(cost)));
                return;
            }
            self.list_recipes(conn, station);
            return;
        };
        let mut made = 0;
        while made < n {
            // Sur une copie du sac : rien n'est consommé si la pile du résultat est pleine.
            let mut bag = player.inventory.clone();
            if !remove_items(&mut bag, cost) || !add_item(&mut bag, item) {
                break;
            }
            player.inventory = bag;
            made += 1;
        }
        if made == 0 {
            self.tell(conn, LogKind::Info, format!("Your bag is full of {}.", item.def().name));
            return;
        }
        self.send_inventory(conn);
        self.effect(at, Effect::Dust);
        self.tell(conn, LogKind::Info, format!("{} {made} {}.", station.done, item.def().name));
    }

    fn list_recipes(&self, conn: ConnId, station: &Station) {
        let list: Vec<String> = station
            .recipes
            .iter()
            .map(|&(cost, item)| format!("{} ({})", cost_text(cost), item.def().name))
            .collect();
        self.tell(conn, LogKind::Info, format!("{}: {}.", station.header, list.join(", ")));
    }

    fn build(&mut self, conn: ConnId, target: Pos, tile: Tile, now: Instant) {
        let cost = tile.def().cost;
        // Coût vide = tuile non constructible.
        if cost.is_empty() {
            self.tell(conn, LogKind::Info, "You can't build that.");
            return;
        }
        // Le pont et la nasse se posent uniquement sur l'eau peu profonde, la pousse sur l'herbe, la terre ou le sable
        // irrigué ; le reste, sur un terrain praticable.
        let ground = self.world.tile(target);
        let bad_ground = match tile {
            Tile::Bridge | Tile::FishTrap => ground != Tile::Water,
            Tile::Sprout => match ground {
                Tile::Grass | Tile::TallGrass | Tile::Dirt => false,
                Tile::Sand => !self.near_water(target),
                _ => true,
            },
            _ => !ground.def().walkable,
        };
        let blocked =
            bad_ground || self.animal_at(target).is_some() || self.players.values().any(|p| p.pos == target);
        if blocked {
            let text = if bad_ground && tile == Tile::Sprout {
                "Seeds need grass, dirt or sand near water."
            } else {
                "You can't build there."
            };
            self.tell(conn, LogKind::Info, text);
            return;
        }
        let Some(player) = self.players.get_mut(&conn) else { return };
        if remove_items(&mut player.inventory, cost) {
            // La tuile remplacée rend son objet, comme si elle avait été cassée d'abord.
            let refund = self.world.tile(target).def().drops;
            let lost = refund.filter(|&item| !add_item(&mut player.inventory, item));
            self.set_tile(target, tile);
            self.schedule_regrow(target, now);
            self.send_inventory(conn);
            if let Some(item) = lost {
                self.tell(conn, LogKind::Info, format!("Your bag is full of {}.", item.def().name));
            }
        } else {
            self.tell(conn, LogKind::Info, format!("You need {}.", cost_text(cost)));
        }
    }

    fn break_tile(&mut self, conn: ConnId, target: Pos, now: Instant) {
        if let Some(id) = self.animal_at(target) {
            let species = self.animals[&id].species;
            if let Some(shear) = species.def().shear {
                self.shear(conn, id, shear, now);
                return;
            }
        }
        let def = self.world.tile(target).def();
        if self.world.tile(target) == Tile::Chest
            && self.world.chest(target).is_some_and(|inv| !inv.is_empty())
        {
            self.tell(conn, LogKind::Info, "The chest is not empty.".to_string());
            return;
        }
        match def.breaks_into {
            Some(into) => {
                // Lit cassé : les voisins en ligne droite se relèvent.
                if self.world.tile(target) == Tile::Bed {
                    for p in self.players.values_mut() {
                        if Dir::ALL.iter().any(|&d| p.pos.step(d) == target) {
                            p.asleep = false;
                        }
                    }
                }
                self.set_tile(target, into);
                self.schedule_regrow(target, now);
                let Some(player) = self.players.get_mut(&conn) else { return };
                let has_tool = def.tool.is_some_and(|tool| player.inventory.iter().any(|&(i, _)| i == tool));
                match def.drops {
                    Some(item) if add_item(&mut player.inventory, item) => {
                        // Avec l'outil : un objet de plus, s'il tient dans la pile.
                        let extra = has_tool && add_item(&mut player.inventory, item);
                        let n = 1 + u16::from(extra);
                        self.send_inventory(conn);
                        let text = format!("You break the {} and get {n} {}.", def.name, item.def().name);
                        self.tell(conn, LogKind::Info, text);
                    }
                    drops => {
                        self.tell(conn, LogKind::Info, format!("You break the {}.", def.name));
                        if let Some(item) = drops {
                            self.tell(
                                conn,
                                LogKind::Info,
                                format!("Your bag is full of {}.", item.def().name),
                            );
                        }
                    }
                }
                let tool_bonus = def.tool_bonus.filter(|_| has_tool);
                for (item, n) in def.bonus.into_iter().chain(tool_bonus) {
                    if self.rng.below(n as usize) != 0 {
                        continue;
                    }
                    let Some(player) = self.players.get_mut(&conn) else { return };
                    if add_item(&mut player.inventory, item) {
                        self.send_inventory(conn);
                        self.tell(conn, LogKind::Info, format!("You also find 1 {}.", item.def().name));
                    } else {
                        self.tell(conn, LogKind::Info, format!("Your bag is full of {}.", item.def().name));
                    }
                }
            }
            // Sol nu : avec une carte dans le sac, on peut le creuser.
            None if def.walkable && self.carries(conn, Item::Map) => self.dig(conn, target),
            None => self.nothing_to_break(conn, def.name),
        }
    }

    fn nothing_to_break(&self, conn: ConnId, tile_name: &str) {
        self.tell(conn, LogKind::Info, format!("Nothing to break here ({tile_name})."));
    }

    fn carries(&self, conn: ConnId, item: Item) -> bool {
        self.players.get(&conn).is_some_and(|p| p.inventory.iter().any(|&(i, _)| i == item))
    }

    /// `x` sur le sol nu `target` par un porteur de carte. Sur le trésor, avec une pelle : une carte est
    /// consommée, il reste un trou et `TREASURE` va dans le sac (ce qui dépasse `MAX_STACK` est perdu).
    fn dig(&mut self, conn: ConnId, target: Pos) {
        let cross = self.world.is_treasure(target);
        if !self.carries(conn, Item::Shovel) {
            if cross {
                self.tell(conn, LogKind::Info, "You need a shovel to dig here.");
            } else {
                let name = self.world.tile(target).def().name;
                self.nothing_to_break(conn, name);
            }
            return;
        }
        if !cross {
            self.tell(conn, LogKind::Info, "You dig and find nothing.");
            return;
        }
        // Comme `build` : le trou est un obstacle, personne ne doit rester dessous.
        if self.animal_at(target).is_some() || self.player_at(target) {
            self.tell(conn, LogKind::Info, "You can't dig there.");
            return;
        }
        let Some(player) = self.players.get_mut(&conn) else { return };
        if !remove_items(&mut player.inventory, &[(Item::Map, 1)]) {
            return;
        }
        for &(item, n) in TREASURE {
            for _ in 0..n {
                add_item(&mut player.inventory, item);
            }
        }
        self.set_tile(target, Tile::Hole);
        self.send_inventory(conn);
        self.tell(conn, LogKind::Info, format!("You dig up {}!", cost_text(TREASURE)));
    }

    /// Tond, trait ou prend l'œuf de l'animal `id` (`x` face à lui) : donne `shear.item` au joueur,
    /// puis `SHEAR_COOLDOWN` avant la fois suivante.
    fn shear(&mut self, conn: ConnId, id: EntityId, shear: Shear, now: Instant) {
        let Shear { item, done, wait } = shear;
        if now < self.animals[&id].next_shear {
            self.tell(conn, LogKind::Info, wait.to_string());
            return;
        }
        let Some(player) = self.players.get_mut(&conn) else { return };
        if add_item(&mut player.inventory, item) {
            self.animal_mut(id).next_shear = now + SHEAR_COOLDOWN;
            self.send_inventory(conn);
            self.tell(conn, LogKind::Info, format!("You {done} and get 1 {}.", item.def().name));
        } else {
            self.tell(conn, LogKind::Info, format!("Your bag is full of {}.", item.def().name));
        }
    }

    /// Si la tuile en `pos` repousse (`TileDef::regrow`), planifie sa repousse à `now` + délai.
    /// Une pousse irriguée (voir [`Game::near_water`]) mûrit deux fois plus vite.
    /// L'échéance de la tuile précédente en `pos` est oubliée.
    pub fn schedule_regrow(&mut self, pos: Pos, now: Instant) {
        self.regrow.retain(|&(_, p)| p != pos);
        let tile = self.world.tile(pos);
        if let Some((_, secs)) = tile.def().regrow {
            let mut delay = Duration::from_secs(secs.into());
            if tile == Tile::Sprout && self.near_water(pos) {
                delay /= 2;
            }
            self.regrow.push((now + delay, pos));
        }
    }

    /// De l'eau (peu profonde ou non, ou sous une nasse) dans le carré de rayon `IRRIGATION_RADIUS` autour de `pos`.
    fn near_water(&mut self, pos: Pos) -> bool {
        self.any_tile_within(pos, IRRIGATION_RADIUS, |t| {
            matches!(t, Tile::Water | Tile::DeepWater | Tile::FishTrap | Tile::FishTrapFull)
        })
    }

    /// Des fleurs se trouvent dans le carré de rayon `HIVE_RADIUS` autour de `pos`.
    fn has_flowers(&mut self, pos: Pos) -> bool {
        self.any_tile_within(pos, HIVE_RADIUS, |t| t == Tile::Flowers)
    }

    /// Une tuile qui vérifie `wanted` se trouve dans le carré de rayon `radius` autour de `pos`.
    pub(crate) fn any_tile_within(&mut self, pos: Pos, radius: i32, wanted: fn(Tile) -> bool) -> bool {
        (-radius..=radius)
            .any(|dy| (-radius..=radius).any(|dx| wanted(self.world.tile(Pos::new(pos.x + dx, pos.y + dy)))))
    }

    /// Fait repousser les tuiles échues. Une tuile changée entre-temps (mur posé, cassée) est oubliée.
    /// Un joueur ou un animal sur la tuile reporte la repousse si la tuile cible est un obstacle ; une ruche
    /// sans fleurs proches la reporte aussi.
    fn grow_back(&mut self, now: Instant) {
        let mut due = Vec::new();
        self.regrow.retain(|&(at, pos)| {
            let is_due = at <= now;
            if is_due {
                due.push(pos);
            }
            !is_due
        });
        for pos in due {
            let Some((into, _)) = self.world.tile(pos).def().regrow else { continue };
            let occupied = !into.def().walkable && (self.player_at(pos) || self.animal_at(pos).is_some());
            if occupied || (self.world.tile(pos) == Tile::Hive && !self.has_flowers(pos)) {
                self.regrow.push((now + REGROW_RETRY, pos));
                continue;
            }
            self.set_tile(pos, into);
        }
    }

    /// La nuit, fait apparaître des rôdeurs (`BiomeDef::prowler`) dans le noir autour des joueurs ni
    /// couchés ni absents ; le jour, retire les rôdeurs sans maître. Cadence : `PROWL_EVERY`.
    fn prowl(&mut self, now: Instant) {
        if now < self.next_prowl {
            return;
        }
        self.next_prowl = now + PROWL_EVERY;
        let wild = |a: &&Animal| a.tamed_by.is_none() && is_prowler(a.species);
        if !self.is_night(unix_ms_now()) {
            let gone: Vec<EntityId> = self.animals.values().filter(wild).map(|a| a.id).collect();
            for id in gone {
                self.remove_animal(id);
            }
            return;
        }
        let targets: Vec<Pos> =
            self.players.values().filter(|p| !p.asleep && !p.away).map(|p| p.pos).collect();
        for center in targets {
            let near = self
                .animals
                .values()
                .filter(wild)
                .filter(|a| a.pos.dist(center) <= PROWL_COUNT_RADIUS)
                .count();
            if near < MAX_PROWLERS {
                self.spawn_prowler(center, now);
            }
        }
    }

    /// Tire `PROWL_TRIES` positions autour de `center` et fait apparaître un rôdeur sur la première
    /// qui convient : libre, à l'écart de tous les joueurs, dans le noir, dans un biome à rôdeur.
    fn spawn_prowler(&mut self, center: Pos, now: Instant) {
        let (min, max) = PROWL_DIST;
        for _ in 0..PROWL_TRIES {
            // Point du carré de rayon `d` : un côté, puis une place sur ce côté (coins comptés une fois).
            let d = min + self.rng.below((max - min + 1) as usize) as i32;
            let t = self.rng.below(2 * d as usize) as i32 - d;
            let (dx, dy) = match self.rng.below(4) {
                0 => (t, -d),
                1 => (d, t),
                2 => (-t, d),
                _ => (-d, -t),
            };
            let pos = Pos::new(center.x + dx, center.y + dy);
            if !crate::ai::free(self, pos) || self.players.values().any(|p| p.pos.dist(pos) < min) {
                continue;
            }
            let Some(species) = self.world.biome(pos).def().prowler else { continue };
            if self.is_lit(pos) {
                continue;
            }
            self.insert_animal(species, pos, None, false, now);
            return;
        }
    }

    /// Une source lumineuse (`TileDef::light`) éclaire `pos`. Même règle que `is_lit` de la carte du
    /// client, sans le rayon autour du joueur.
    pub fn is_lit(&mut self, pos: Pos) -> bool {
        let r = TILES.iter().map(|t| i32::from(t.light)).max().unwrap_or(0);
        (-r..=r).any(|dy| {
            (-r..=r).any(|dx| {
                let source = Pos::new(pos.x + dx, pos.y + dy);
                let light = i32::from(self.world.tile(source).def().light);
                light > 0 && pos.dist(source) <= light
            })
        })
    }

    pub(crate) fn set_tile(&mut self, pos: Pos, tile: Tile) {
        self.world.set_tile(pos, tile);
        let cp = pos.chunk();
        for p in self.players.values().filter(|p| p.sent.contains(&cp)) {
            p.send(ServerMsg::TileChanged { pos, tile });
        }
        self.effect(pos, Effect::Dust);
    }

    // --- queries ---

    pub fn animal_at(&self, pos: Pos) -> Option<EntityId> {
        self.animal_index.get(&pos).copied()
    }

    pub fn animals(&self) -> &HashMap<EntityId, Animal> {
        &self.animals
    }

    pub fn animal_mut(&mut self, id: EntityId) -> &mut Animal {
        self.animals.get_mut(&id).expect("animal exists")
    }

    /// Crée un animal en `pos`. `None` (rien n'est créé) si une autre bête occupe déjà la tuile :
    /// le générateur et `free` l'évitent, mais une vieille save ou un animal arrivé dans un chunk
    /// pas encore peuplé peuvent la produire. Un animal par tuile garde l'index exact.
    pub fn insert_animal(
        &mut self,
        species: Species,
        pos: Pos,
        tamed_by: Option<String>,
        staying: bool,
        now: Instant,
    ) -> Option<EntityId> {
        if self.animal_index.contains_key(&pos) {
            return None;
        }
        let id = self.alloc_id();
        self.animals.insert(
            id,
            Animal {
                id,
                species,
                pos,
                facing: Dir::South,
                tamed_by,
                staying,
                name: None,
                next_step: now,
                fed_until: None,
                next_breed: now,
                next_shear: now,
                scared_until: None,
                hp: species.def().ai.hp,
            },
        );
        self.animal_index.insert(pos, id);
        Some(id)
    }

    /// Seul point de mutation de `Animal::pos`. L'appelant a vérifié que `pos` est libre.
    pub fn move_animal(&mut self, id: EntityId, pos: Pos) {
        debug_assert!(self.animal_at(pos).is_none_or(|o| o == id), "tile {pos:?} already holds an animal");
        let a = self.animals.get_mut(&id).expect("animal exists");
        self.animal_index.remove(&a.pos);
        a.pos = pos;
        self.animal_index.insert(pos, id);
    }

    /// Seul point de retrait : l'animal quitte `animals` et `animal_index` ensemble. Les clients
    /// suivent avec le `ServerMsg::Entities` du tick.
    pub fn remove_animal(&mut self, id: EntityId) {
        if let Some(a) = self.animals.remove(&id) {
            self.animal_index.remove(&a.pos);
        }
    }

    /// Test : retire tous les animaux (ceux du chunk de départ gênent les scénarios).
    #[cfg(test)]
    pub fn clear_animals(&mut self) {
        self.animals.clear();
        self.animal_index.clear();
    }

    /// Test : l'index doit être exactement le recalcul complet depuis `animals`.
    #[cfg(test)]
    pub fn assert_animal_index(&self) {
        let rebuilt: HashMap<Pos, EntityId> = self.animals.values().map(|a| (a.pos, a.id)).collect();
        assert_eq!(rebuilt.len(), self.animals.len(), "two animals share a tile");
        assert_eq!(self.animal_index, rebuilt);
    }

    pub fn player_at(&self, pos: Pos) -> bool {
        self.players.values().any(|p| p.pos == pos)
    }

    /// Première tuile voisine de `pos` marchable, sans joueur ni animal.
    pub fn free_spot_near(&mut self, pos: Pos) -> Option<Pos> {
        Dir::ALL.into_iter().map(|d| pos.step(d)).find(|p| crate::ai::free(self, *p))
    }

    /// Téléporte un joueur (mémorise l'ancienne position pour `/back`) : annule son déplacement en attente. Le streaming des chunks et la
    /// diffusion aux autres suivent au prochain tick. L'appelant a vérifié que `pos` est libre.
    pub fn teleport_player(&mut self, conn: ConnId, pos: Pos) {
        self.dismount(conn);
        if let Some(p) = self.players.get_mut(&conn) {
            p.back = Some(p.pos);
            p.pos = pos;
            p.asleep = false;
            p.pending_move = None;
        }
    }

    pub fn conn_of(&self, name: &str) -> Option<ConnId> {
        self.players.iter().find(|(_, p)| p.name == name).map(|(c, _)| *c)
    }

    // --- outgoing ---

    pub fn tell(&self, conn: ConnId, kind: LogKind, text: impl Into<String>) {
        if let Some(p) = self.players.get(&conn) {
            p.send(ServerMsg::Log(LogLine::new(kind, text)));
        }
    }

    /// Envoie au joueur son inventaire complet.
    pub(crate) fn send_inventory(&self, conn: ConnId) {
        if let Some(p) = self.players.get(&conn) {
            p.send(ServerMsg::Inventory(p.inventory.clone()));
        }
    }

    /// Envoie au joueur ses points de vie.
    pub(crate) fn send_health(&self, conn: ConnId) {
        if let Some(p) = self.players.get(&conn) {
            p.send(ServerMsg::Health(p.hp));
        }
    }

    fn broadcast(&self, msg: ServerMsg) {
        for p in self.players.values() {
            p.send(msg.clone());
        }
    }

    fn broadcast_positions(&self) {
        let mut positions: Vec<(String, Pos)> =
            self.players.values().map(|p| (p.name.clone(), p.pos)).collect();
        if positions.is_empty() {
            return;
        }
        positions.sort_by(|a, b| a.0.cmp(&b.0));
        self.broadcast(ServerMsg::Positions(positions));
    }

    fn broadcast_online(&self) {
        let mut online: Vec<(String, u8)> =
            self.players.values().map(|p| (p.name.clone(), p.color)).collect();
        online.sort();
        self.broadcast(ServerMsg::Online(online));
    }

    pub fn broadcast_log(&self, kind: LogKind, text: impl Into<String>) {
        self.broadcast(ServerMsg::Log(LogLine::new(kind, text)));
    }

    /// Log line for every player within `radius` tiles of `pos`.
    pub fn log_near(&self, pos: Pos, radius: i32, kind: LogKind, text: impl Into<String>) {
        let line = LogLine::new(kind, text);
        for p in self.players.values().filter(|p| p.pos.dist(pos) <= radius) {
            p.send(ServerMsg::Log(line.clone()));
        }
    }

    pub fn effect(&self, pos: Pos, effect: Effect) {
        for p in self.players.values().filter(|p| p.pos.dist(pos) <= VIEW_TILES) {
            p.send(ServerMsg::Effect { pos, effect });
        }
    }

    /// Sends chunks entering the player's view, and forgets those far behind (the client drops them too).
    fn stream_chunks(&mut self, conn: ConnId, now: Instant) {
        let Some(p) = self.players.get(&conn) else { return };
        let center = p.pos.chunk();
        let entering: Vec<ChunkPos> = center.around(VIEW_CHUNKS).filter(|cp| !p.sent.contains(cp)).collect();
        for cp in entering {
            for (species, pos) in self.world.load(cp) {
                self.place_spawned_animal(species, pos, now);
            }
            let data = self.world.chunk_data(cp);
            let p = self.players.get_mut(&conn).expect("checked above");
            p.send(ServerMsg::Chunk(data));
            p.sent.insert(cp);
        }
        let p = self.players.get_mut(&conn).expect("checked above");
        p.sent.retain(|c| c.dist(center) <= KEEP_CHUNKS);
    }

    /// Place un animal prévu par la génération. Le chunk est déjà marqué peuplé : si la tuile n'est
    /// pas libre (`ai::free` : animal, joueur ou tuile non praticable), on prend la tuile libre la
    /// plus proche (rayon `SPAWN_SLIDE`), sinon l'animal est perdu.
    fn place_spawned_animal(&mut self, species: Species, pos: Pos, now: Instant) {
        if crate::ai::free(self, pos) && self.insert_animal(species, pos, None, false, now).is_some() {
            return;
        }
        for r in 1..=SPAWN_SLIDE {
            for dy in -r..=r {
                for dx in -r..=r {
                    let p = Pos::new(pos.x + dx, pos.y + dy);
                    if dx.abs().max(dy.abs()) == r
                        && crate::ai::free(self, p)
                        && self.insert_animal(species, p, None, false, now).is_some()
                    {
                        return;
                    }
                }
            }
        }
        tracing::debug!(?species, ?pos, "spawned animal dropped: no free tile nearby");
    }

    /// Sends each player the entities in its view; only those are cloned.
    fn send_entities(&self) {
        for p in self.players.values() {
            let near = |pos: Pos| pos.dist(p.pos) <= VIEW_TILES;
            let players = self.players.values().filter(|o| near(o.pos)).map(|o| EntityView {
                id: o.id,
                pos: o.pos,
                facing: o.facing,
                look: Look::Player { name: o.name.clone(), color: o.color },
            });
            let animals = self.animals.values().filter(|a| near(a.pos)).map(|a| EntityView {
                id: a.id,
                pos: a.pos,
                facing: a.facing,
                look: Look::Animal {
                    species: a.species,
                    tamed_by: a.tamed_by.clone(),
                    staying: a.staying,
                    name: a.name.clone(),
                },
            });
            p.send(ServerMsg::Entities(players.chain(animals).collect()));
        }
    }
}

/// Message de chat : sans caractères de contrôle ni de format Unicode (`strip_hidden`), sans espaces aux bords, au plus `MAX_CHAT`
/// caractères. `None` si rien ne reste.
pub(crate) fn clean_chat(raw: &str) -> Option<String> {
    let filtered = strip_hidden(raw);
    let text: String = filtered.trim().chars().take(MAX_CHAT).collect();
    let text = text.trim_end();
    if has_visible_char(text) { Some(text.to_string()) } else { None }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tokio::sync::mpsc::Receiver;

    fn join(g: &mut Game, conn: ConnId, name: &str, now: Instant) {
        join_rx(g, conn, name, now);
    }

    /// Like [`join`], but keeps the receiving end of the player's send queue.
    pub(crate) fn join_rx(g: &mut Game, conn: ConnId, name: &str, now: Instant) -> Receiver<ServerMsg> {
        let (tx, rx) = tokio::sync::mpsc::channel(SEND_QUEUE);
        g.event(Event::Join { conn, name: name.into(), tx }, now);
        rx
    }

    pub(crate) fn drain(rx: &mut Receiver<ServerMsg>) -> Vec<ServerMsg> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    /// Place alice sur une prairie dégagée ; renvoie sa position de départ.
    fn grass_field(g: &mut Game) -> Pos {
        let o = g.players[&1].pos;
        for y in -5..=5 {
            for x in -5..=8 {
                g.world.set_tile(Pos::new(o.x + x, o.y + y), Tile::Grass);
            }
        }
        o
    }

    fn log_texts(msgs: &[ServerMsg]) -> Vec<&str> {
        msgs.iter()
            .filter_map(|m| match m {
                ServerMsg::Log(l) => Some(l.text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn positions_sent_every_second_to_everyone() {
        let mut g = Game::new(World::new(1));
        let now = Instant::now();
        let mut a = join_rx(&mut g, 1, "alice", now);
        let mut b = join_rx(&mut g, 2, "bob", now);
        let later = now + Duration::from_secs(1);
        g.tick(later);
        let expected = vec![("alice".to_string(), g.players[&1].pos), ("bob".to_string(), g.players[&2].pos)];
        for rx in [&mut a, &mut b] {
            let got: Vec<_> = drain(rx)
                .into_iter()
                .filter_map(|m| if let ServerMsg::Positions(p) = m { Some(p) } else { None })
                .collect();
            assert_eq!(got, vec![expected.clone()]);
        }
        g.tick(later + Duration::from_millis(100));
        assert!(!drain(&mut a).iter().any(|m| matches!(m, ServerMsg::Positions(_))));
    }

    #[test]
    fn mark_tells_everyone_with_distance_and_direction() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx1 = join_rx(&mut g, 1, "alice", now);
        let mut rx2 = join_rx(&mut g, 2, "bob", now);
        let o = g.players[&1].pos;
        g.players.get_mut(&2).unwrap().pos = Pos::new(o.x - 3, o.y + 3);
        drain(&mut rx1);
        drain(&mut rx2);

        g.event(Event::Msg(1, ClientMsg::Mark), now);
        let (m1, m2) = (drain(&mut rx1), drain(&mut rx2));
        assert_eq!(log_texts(&m1), [format!("You mark your position ({}, {}).", o.x, o.y)]);
        assert_eq!(log_texts(&m2), [format!("alice is at ({}, {}), 3 tiles NE.", o.x, o.y)]);
        assert!(
            m1.iter()
                .chain(&m2)
                .any(|m| matches!(m, ServerMsg::Effect { pos, effect: Effect::Marker } if *pos == o))
        );

        // Joueur tout proche : « right here ».
        g.players.get_mut(&2).unwrap().pos = Pos::new(o.x + 1, o.y);
        g.event(Event::Msg(1, ClientMsg::Mark), now + Duration::from_secs(3));
        assert_eq!(log_texts(&drain(&mut rx2)), ["alice is right here."]);
    }

    #[test]
    fn mark_respects_cooldown() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx1 = join_rx(&mut g, 1, "alice", now);
        drain(&mut rx1);
        g.event(Event::Msg(1, ClientMsg::Mark), now);
        assert_eq!(drain(&mut rx1).len(), 2, "effet + log");
        g.event(Event::Msg(1, ClientMsg::Mark), now + Duration::from_millis(500));
        assert!(drain(&mut rx1).is_empty(), "ignoré dans le cooldown");
        g.event(Event::Msg(1, ClientMsg::Mark), now + Duration::from_millis(2100));
        assert_eq!(drain(&mut rx1).len(), 2, "accepté après 2 s");
    }

    #[test]
    fn action_applies_pending_move_first() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 1)];
        let o = grass_field(&mut g);
        let ms = Duration::from_millis;
        g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now);
        g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now + ms(10));
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Wall)), now + ms(20));
        assert_eq!(g.players[&1].pos, Pos::new(o.x + 2, o.y));
        assert_eq!(g.world.tile(Pos::new(o.x + 3, o.y)), Tile::Wall);
        assert_eq!(g.world.tile(Pos::new(o.x + 2, o.y)), Tile::Grass);
        assert_eq!(g.players[&1].pending_move, None);
    }

    #[test]
    fn wave_hits_player_sharing_tile_with_animal() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        let mut bob_rx = join_rx(&mut g, 2, "bob", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        let spot = Pos::new(o.x + 1, o.y);
        g.players.get_mut(&2).unwrap().pos = spot;
        let dog = g.insert_animal(Species::Dog, spot, None, false, now).unwrap();
        drain(&mut bob_rx);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(g.animals()[&dog].tamed_by, None, "animal not tamed");
        let logs = drain(&mut bob_rx);
        assert!(logs.iter().any(|m| format!("{m:?}").contains("alice waves at you")), "{logs:?}");
    }

    #[test]
    fn interact_toggles_door() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        let door = Pos::new(o.x + 1, o.y);
        g.world.set_tile(door, Tile::Door);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(g.world.tile(door), Tile::OpenDoor);
        let logs = drain(&mut rx);
        assert!(logs.iter().any(|m| format!("{m:?}").contains("You open the door.")), "{logs:?}");
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(g.world.tile(door), Tile::Door);
        let logs = drain(&mut rx);
        assert!(logs.iter().any(|m| format!("{m:?}").contains("You close the door.")), "{logs:?}");
    }

    #[test]
    fn interact_with_bed_sets_home() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Bed);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(g.players[&1].home, Some(o));
        let logs = drain(&mut rx);
        let expected = format!("Home set by the bed at {}, {}.", o.x, o.y);
        assert!(logs.iter().any(|m| format!("{m:?}").contains(&expected)), "{logs:?}");
    }

    #[test]
    fn a_bed_reached_from_the_water_sets_no_home_and_no_sleep() {
        let now = Instant::now();
        for water in [Tile::Water, Tile::DeepWater] {
            let mut g = Game::new(World::new(5));
            let (o, mut rx) = bed_setup(&mut g, now);
            g.world.set_tile(o, water);
            drain(&mut rx);
            g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
            assert_eq!(g.players[&1].home, None);
            assert!(!g.players[&1].asleep);
            assert!(g.is_night(unix_ms_now()), "la nuit ne passe pas");
            assert_eq!(log_texts(&drain(&mut rx)), ["You can't live on the water."]);
        }
    }

    /// Deux joueurs au même endroit, lit à l'est, nuit (21h) ; renvoie la position de départ.
    fn bed_setup(g: &mut Game, now: Instant) -> (Pos, Receiver<ServerMsg>) {
        let rx = join_rx(g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Bed);
        g.set_hour(21);
        (o, rx)
    }

    fn has_log(logs: &[ServerMsg], text: &str) -> bool {
        logs.iter().any(|m| format!("{m:?}").contains(text))
    }

    #[test]
    fn sleeping_alone_at_night_brings_morning() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut rx) = bed_setup(&mut g, now);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert!(!g.is_night(unix_ms_now()));
        assert!(!g.players[&1].asleep);
        assert!(has_log(&drain(&mut rx), "Everyone sleeps. Morning comes."));
    }

    #[test]
    fn sleeping_with_others_awake_keeps_night() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut rx) = bed_setup(&mut g, now);
        join(&mut g, 2, "bob", now);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert!(g.is_night(unix_ms_now()));
        assert!(g.players[&1].asleep);
        assert!(has_log(&drain(&mut rx), "alice goes to bed (1/2 asleep)."));
    }

    #[test]
    fn repeated_interact_on_a_bed_announces_once() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, mut rx) = bed_setup(&mut g, now);
        let mut rx2 = join_rx(&mut g, 2, "bob", now);
        drain(&mut rx2);
        let announces = |rx: &mut Receiver<ServerMsg>| {
            drain(rx).iter().filter(|m| format!("{m:?}").contains("alice goes to bed")).count()
        };
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(announces(&mut rx2), 1);
        let logs = drain(&mut rx);
        assert!(has_log(&logs, "You are already in bed.") && !has_log(&logs, "Home set"), "{logs:?}");
        // Levé puis recouché : nouvelle annonce.
        g.event(Event::Msg(1, ClientMsg::Move(Dir::North)), now);
        assert!(!g.players[&1].asleep);
        g.players.get_mut(&1).unwrap().pos = o;
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(announces(&mut rx2), 1);
    }

    #[test]
    fn afk_player_counts_as_asleep_when_other_goes_to_bed() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, mut rx) = bed_setup(&mut g, now);
        join(&mut g, 2, "bob", now);
        g.players.get_mut(&2).unwrap().pos = o;
        crate::commands::run(&mut g, 2, "afk");
        assert!(g.is_night(unix_ms_now()), "personne n'est couché : toujours la nuit");
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert!(!g.is_night(unix_ms_now()));
        assert!(has_log(&drain(&mut rx), "Everyone sleeps. Morning comes."));
    }

    #[test]
    fn going_afk_completes_sleep() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, mut rx) = bed_setup(&mut g, now);
        join(&mut g, 2, "bob", now);
        g.players.get_mut(&2).unwrap().pos = o;
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert!(g.is_night(unix_ms_now()));
        drain(&mut rx);
        crate::commands::run(&mut g, 2, "afk");
        assert!(!g.is_night(unix_ms_now()));
        assert!(has_log(&drain(&mut rx), "Everyone sleeps. Morning comes."));
    }

    #[test]
    fn everyone_afk_without_bed_keeps_night() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, _rx) = bed_setup(&mut g, now);
        join(&mut g, 2, "bob", now);
        crate::commands::run(&mut g, 1, "afk");
        crate::commands::run(&mut g, 2, "afk");
        assert!(g.is_night(unix_ms_now()));
    }

    #[test]
    fn who_shows_asleep() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, _rx) = bed_setup(&mut g, now);
        let mut rx2 = join_rx(&mut g, 2, "bob", now);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert!(g.players[&1].asleep);
        drain(&mut rx2);
        crate::commands::run(&mut g, 2, "who");
        assert!(has_log(&drain(&mut rx2), "alice (asleep)"));
    }

    #[test]
    fn moving_wakes_sleeper() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, _rx) = bed_setup(&mut g, now);
        join(&mut g, 2, "bob", now);
        g.players.get_mut(&2).unwrap().pos = o;
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert!(g.players[&1].asleep);
        g.event(Event::Msg(1, ClientMsg::Move(Dir::North)), now);
        assert!(!g.players[&1].asleep);
        g.event(Event::Msg(2, ClientMsg::Interact(Dir::East)), now);
        assert!(g.is_night(unix_ms_now()), "alice got up, not everyone sleeps");
        assert!(g.players[&2].asleep);
    }

    #[test]
    fn last_awake_player_leaving_brings_morning() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut rx) = bed_setup(&mut g, now);
        join(&mut g, 2, "bob", now);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert!(g.is_night(unix_ms_now()));
        drain(&mut rx);
        g.event(Event::Leave(2), now);
        assert!(!g.is_night(unix_ms_now()));
        assert!(!g.players[&1].asleep);
        assert!(has_log(&drain(&mut rx), "Everyone sleeps. Morning comes."));
    }

    #[test]
    fn leave_by_day_does_not_rewind_clock() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut rx) = bed_setup(&mut g, now);
        join(&mut g, 2, "bob", now);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert!(g.players[&1].asleep);
        g.set_hour(12);
        drain(&mut rx);
        g.event(Event::Leave(2), now);
        assert!(!g.is_night(unix_ms_now()));
        let h = g.day_ms(unix_ms_now()) as u64 * 24 / DAY_LEN.as_millis() as u64;
        assert_eq!(h, 12);
        assert!(!has_log(&drain(&mut rx), "Everyone sleeps. Morning comes."));
    }

    #[test]
    fn breaking_bed_wakes_sleeper() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, _rx) = bed_setup(&mut g, now);
        join(&mut g, 2, "bob", now);
        g.players.get_mut(&2).unwrap().pos = o;
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert!(g.players[&1].asleep);
        g.event(Event::Msg(2, ClientMsg::Break(Dir::East)), now);
        assert!(!g.players[&1].asleep);
        crate::commands::run(&mut g, 2, "afk");
        assert!(g.is_night(unix_ms_now()), "plus de lit : la nuit continue");
    }

    #[test]
    fn daylight_wakes_everyone() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, _rx) = bed_setup(&mut g, now);
        join(&mut g, 2, "bob", now);
        g.players.get_mut(&2).unwrap().pos = o;
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert!(g.players[&1].asleep);
        g.set_hour(12);
        g.tick(now);
        assert!(!g.players[&1].asleep);
        g.set_hour(21);
        crate::commands::run(&mut g, 2, "afk");
        assert!(g.is_night(unix_ms_now()), "alice ne s'est pas recouchée");
    }

    #[test]
    fn bed_by_day_only_sets_home() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, _rx) = bed_setup(&mut g, now);
        g.set_hour(12);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(g.players[&1].home, Some(o));
        assert!(!g.players[&1].asleep);
        assert!(!g.is_night(unix_ms_now()));
        let h = g.day_ms(unix_ms_now()) as u64 * 24 / DAY_LEN.as_millis() as u64;
        assert_eq!(h, 12);
    }

    #[test]
    fn interact_toggles_gate() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        let gate = Pos::new(o.x + 1, o.y);
        g.world.set_tile(gate, Tile::Gate);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(g.world.tile(gate), Tile::OpenGate);
        let logs = drain(&mut rx);
        assert!(logs.iter().any(|m| format!("{m:?}").contains("You open the gate.")), "{logs:?}");
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(g.world.tile(gate), Tile::Gate);
        let logs = drain(&mut rx);
        assert!(logs.iter().any(|m| format!("{m:?}").contains("You close the gate.")), "{logs:?}");
    }

    #[test]
    fn fishing_catches_sometimes() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Water);
        g.rng = Rng::new(42);
        drain(&mut rx);
        for i in 0..30 {
            g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now + i * FISH_COOLDOWN);
        }
        let logs: Vec<String> = drain(&mut rx).iter().map(|m| format!("{m:?}")).collect();
        let catches = logs.iter().filter(|l| l.contains("You catch a fish.")).count();
        assert!(catches > 0, "{logs:?}");
        assert!(logs.iter().any(|l| l.contains("Nothing bites.")), "{logs:?}");
        assert_eq!(g.players[&1].inventory, vec![(Item::Fish, catches as u16)]);
    }

    #[test]
    fn fishing_rain_raises_odds() {
        let catches = |raining: bool| {
            let now = Instant::now();
            let mut g = Game::new(World::new(5));
            let mut rx = join_rx(&mut g, 1, "alice", now);
            g.clear_animals();
            let o = grass_field(&mut g);
            g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Water);
            g.rng = Rng::new(42);
            g.raining = raining;
            drain(&mut rx);
            for i in 0..60 {
                g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now + i * FISH_COOLDOWN);
            }
            drain(&mut rx).iter().filter(|m| format!("{m:?}").contains("You catch a fish.")).count()
        };
        let (rain, dry) = (catches(true), catches(false));
        assert!(rain > dry, "pluie {rain} prises, sec {dry} prises");
    }

    /// Sac et journal après 300 prises face à `water`, avec `bag` au départ.
    fn catch_300(water: Tile, bag: Inventory) -> (Inventory, Vec<ServerMsg>) {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), water);
        g.players.get_mut(&1).unwrap().inventory = bag;
        g.rng = Rng::new(42);
        drain(&mut rx);
        let (mut catches, mut logs, mut i) = (0, Vec::new(), 0);
        while catches < 300 {
            g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now + i * FISH_COOLDOWN);
            i += 1;
            let msgs = drain(&mut rx);
            catches += usize::from(!has_log(&msgs, "Nothing bites."));
            logs.extend(msgs);
        }
        (g.players[&1].inventory.clone(), logs)
    }

    #[test]
    fn deep_water_sometimes_gives_iron() {
        let count = |bag: &Inventory, item| bag.iter().find(|e| e.0 == item).map_or(0, |e| e.1);
        let (bag, _) = catch_300(Tile::Water, vec![]);
        assert_eq!(bag, [(Item::Fish, 300)]);
        let (bag, logs) = catch_300(Tile::DeepWater, vec![]);
        let iron = count(&bag, Item::Iron);
        assert!((25..=80).contains(&iron), "environ 1 prise sur 6 : {iron}");
        assert_eq!(count(&bag, Item::Fish), 300 - iron);
        assert!(has_log(&logs, "You fish up 1 iron."));
        let (bag, logs) = catch_300(Tile::DeepWater, vec![(Item::Iron, MAX_STACK)]);
        assert_eq!(count(&bag, Item::Iron), MAX_STACK);
        assert!(has_log(&logs, "Your bag is full of iron.") && !has_log(&logs, "You fish up"));
    }

    #[test]
    fn a_boat_opens_the_water_and_losing_it_leaves_a_way_back() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        let at = |dx| Pos::new(o.x + dx, o.y);
        for (dx, tile) in [(1, Tile::Water), (2, Tile::DeepWater), (3, Tile::Water)] {
            g.world.set_tile(at(dx), tile);
        }
        let step = |g: &mut Game, dir| {
            g.try_move(1, dir, now);
            g.players[&1].pos
        };
        assert_eq!(step(&mut g, Dir::East), o, "sans barque, l'eau bloque");
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Boat, 1)];
        assert_eq!(step(&mut g, Dir::East), at(1));
        assert_eq!(step(&mut g, Dir::East), at(2));
        // Barque perdue au milieu : encore sur l'eau, puis à terre, sans retour possible.
        g.players.get_mut(&1).unwrap().inventory.clear();
        assert_eq!(step(&mut g, Dir::West), at(1));
        assert_eq!(step(&mut g, Dir::West), o);
        assert_eq!(step(&mut g, Dir::East), o);
    }

    #[test]
    fn leaving_on_the_water_comes_back_ashore() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.clear_animals();
        let lake = Pos::new(grass_field(&mut g).x + 1, g.players[&1].pos.y);
        g.world.set_tile(lake, Tile::DeepWater);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Boat, 1)];
        g.try_move(1, Dir::East, now);
        assert_eq!(g.players[&1].pos, lake);
        g.event(Event::Leave(1), now);
        join(&mut g, 2, "alice", now);
        let pos = g.players[&2].pos;
        assert!(g.world.tile(pos).def().walkable && pos.dist(lake) <= 2, "{pos:?}");
    }

    #[test]
    fn fishing_with_full_stack_adds_nothing() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Water);
        g.rng = Rng::new(42);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Fish, MAX_STACK)];
        drain(&mut rx);
        for i in 0..30 {
            g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now + i * FISH_COOLDOWN);
        }
        let logs: Vec<String> = drain(&mut rx).iter().map(|m| format!("{m:?}")).collect();
        assert!(logs.iter().any(|l| l.contains("Your bag is full of fish.")), "{logs:?}");
        assert!(!logs.iter().any(|l| l.contains("You catch a fish.")), "{logs:?}");
        assert_eq!(g.players[&1].inventory, vec![(Item::Fish, MAX_STACK)]);
    }

    /// Alice face à un feu de camp avec `bag` dans son sac.
    fn campfire_setup(bag: Inventory) -> (Game, Receiver<ServerMsg>, Pos) {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        let fire = Pos::new(o.x + 1, o.y);
        g.world.set_tile(fire, Tile::Campfire);
        g.players.get_mut(&1).unwrap().inventory = bag;
        drain(&mut rx);
        (g, rx, fire)
    }

    fn cook(g: &mut Game, rx: &mut Receiver<ServerMsg>) -> Vec<ServerMsg> {
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), Instant::now());
        drain(rx)
    }

    #[test]
    fn campfire_cooks_two_wheat_into_bread() {
        let (mut g, mut rx, fire) = campfire_setup(vec![(Item::Wheat, 2)]);
        let msgs = cook(&mut g, &mut rx);
        assert_eq!(log_texts(&msgs), ["You cook 1 bread."]);
        assert_eq!(g.players[&1].inventory, vec![(Item::Bread, 1)]);
        assert!(msgs.contains(&ServerMsg::Inventory(vec![(Item::Bread, 1)])), "{msgs:?}");
        assert!(msgs.contains(&ServerMsg::Effect { pos: fire, effect: Effect::Dust }), "{msgs:?}");
    }

    #[test]
    fn campfire_without_enough_ingredients_lists_the_recipes() {
        let (mut g, mut rx, _) = campfire_setup(vec![(Item::Wheat, 1)]);
        let msgs = cook(&mut g, &mut rx);
        assert_eq!(
            log_texts(&msgs),
            [
                "Cook here: 2 wheat and 1 milk and 1 egg (cake), 2 wheat (bread), 1 fish (grilled-fish), 1 egg (fried-egg)."
            ]
        );
        assert_eq!(g.players[&1].inventory, vec![(Item::Wheat, 1)]);
    }

    #[test]
    fn campfire_follows_recipe_order() {
        let bag = vec![(Item::Egg, 2), (Item::Fish, 1), (Item::Wheat, 4), (Item::Milk, 1)];
        let (mut g, mut rx, _) = campfire_setup(bag);
        for dish in ["cake", "bread", "grilled-fish", "fried-egg"] {
            assert_eq!(log_texts(&cook(&mut g, &mut rx)), [format!("You cook 1 {dish}.")]);
        }
        let dishes = [Item::Cake, Item::Bread, Item::GrilledFish, Item::FriedEgg];
        assert_eq!(g.players[&1].inventory, dishes.map(|d| (d, 1)));
    }

    #[test]
    fn campfire_with_full_result_stack_consumes_nothing() {
        let bag = vec![(Item::Wheat, 2), (Item::Fish, 1), (Item::Bread, MAX_STACK)];
        let (mut g, mut rx, _) = campfire_setup(bag.clone());
        assert_eq!(log_texts(&cook(&mut g, &mut rx)), ["Your bag is full of bread."]);
        assert_eq!(g.players[&1].inventory, bag);
    }

    #[test]
    fn interact_with_workbench_lists_the_recipes_and_consumes_nothing() {
        let bag = vec![(Item::Wood, 5), (Item::Stone, 6)];
        let (mut g, mut rx, fire) = campfire_setup(bag.clone());
        g.world.set_tile(fire, Tile::Workbench);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), Instant::now());
        assert_eq!(
            log_texts(&drain(&mut rx)),
            ["Craft here: 2 wood and 3 stone (axe), 3 wood and 3 stone (pickaxe), \
                 3 iron and 2 wood (shield), \
                 2 iron and 1 fiber (lantern), 8 wood and 4 fiber (boat), 6 fiber and 1 iron (saddle), 3 wood and 2 iron (shovel), 4 wood and 6 fiber (bow), 1 wood and 1 fiber (arrow)."]
        );
        assert_eq!(g.players[&1].inventory, bag);
    }

    #[test]
    fn interact_with_cauldron_lists_the_recipes_and_consumes_nothing() {
        let bag = vec![(Item::Berry, 3), (Item::Honey, 1)];
        let (mut g, mut rx, fire) = campfire_setup(bag.clone());
        g.world.set_tile(fire, Tile::Cauldron);
        let msgs = cook(&mut g, &mut rx);
        assert_eq!(g.players[&1].inventory, bag);
        assert_eq!(
            log_texts(&msgs),
            ["Brew here: 3 berry and 1 honey (speed-potion), 3 mushroom and 1 honey (strength-potion), \
              4 flower and 2 mushroom (stealth-potion)."]
        );
    }

    #[test]
    fn interact_with_stall_lists_the_trades_and_consumes_nothing() {
        let bag = vec![(Item::Bread, 3)];
        let (mut g, mut rx, fire) = campfire_setup(bag.clone());
        g.world.set_tile(fire, Tile::Stall);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), Instant::now());
        assert_eq!(
            log_texts(&drain(&mut rx)),
            [
                "Trade here: 3 berry (seed), 12 flower (cake), 3 bread (iron), 4 grilled-fish (lantern), 3 relic (amulet), 5 honey (map)."
            ]
        );
        assert_eq!(g.players[&1].inventory, bag);
    }

    #[test]
    fn fishing_has_cooldown() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Water);
        g.rng = Rng::new(42);
        drain(&mut rx);
        let fish_logs = |rx: &mut _| {
            drain(rx)
                .iter()
                .map(|m| format!("{m:?}"))
                .filter(|l| l.contains("You catch a fish.") || l.contains("Nothing bites."))
                .count()
        };
        for _ in 0..30 {
            g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        }
        assert_eq!(fish_logs(&mut rx), 1);
        let fish: u16 = g.players[&1].inventory.iter().map(|(_, n)| *n).sum();
        assert!(fish <= 1);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now + FISH_COOLDOWN);
        assert_eq!(fish_logs(&mut rx), 1);
    }

    #[test]
    fn door_blocks_until_opened() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        let door = Pos::new(o.x + 1, o.y);
        g.world.set_tile(door, Tile::Door);
        g.try_move(1, Dir::East, now);
        assert_eq!(g.players[&1].pos, o, "closed door blocks");
        g.world.set_tile(door, Tile::OpenDoor);
        g.try_move(1, Dir::East, now);
        assert_eq!(g.players[&1].pos, door, "open door lets through");
    }

    #[test]
    fn online_name_with_another_case_takes_over_the_session() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut old = join_rx(&mut g, 1, "Alice", now);
        let o = grass_field(&mut g);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 7)];
        let id = g.players[&1].id;
        drain(&mut old);
        let msgs = drain(&mut join_rx(&mut g, 2, "alice", now));
        assert!(matches!(&msgs[0], ServerMsg::Welcome { name, .. } if name == "Alice"), "{msgs:?}");
        assert!(has_log(&msgs, "Alice reconnected."));
        assert_eq!(g.players.len(), 1);
        let p = &g.players[&2];
        assert_eq!((p.id, p.name.as_str(), p.pos), (id, "Alice", o));
        assert_eq!(p.inventory, [(Item::Stone, 7)]);
        assert_eq!(drain(&mut old), [ServerMsg::Rejected("name Alice used by a new connection".into())]);
        assert!(old.is_closed(), "l'ancienne connexion est fermée");
    }

    #[test]
    fn second_character_of_another_case_is_rejected_while_the_first_is_online() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        g.offline.insert("bob".into(), (Pos::new(0, 0), Dir::South, Inventory::new(), None, 1));
        g.offline.insert("Bob".into(), (Pos::new(0, 0), Dir::South, Inventory::new(), None, 1));
        join(&mut g, 1, "Bob", now);
        let mut rx = join_rx(&mut g, 2, "bob", now);
        assert_eq!(drain(&mut rx), [ServerMsg::Rejected("name Bob is already online".into())]);
        assert!(g.offline.contains_key("bob"));
        // Même nom exact : remplacement de session.
        join(&mut g, 3, "Bob", now);
        assert_eq!(g.players.keys().collect::<Vec<_>>(), [&3]);
    }

    #[test]
    fn returning_with_another_case_restores_the_original_player() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "Alice", now);
        g.clear_animals();
        let (id, _) = animal_east(&mut g, Species::Dog, now);
        g.animal_mut(id).tamed_by = Some("Alice".into());
        let h = Pos::new(12, -3);
        let p = g.players.get_mut(&1).unwrap();
        p.home = Some(h);
        p.inventory = vec![(Item::Stone, 7)];
        g.event(Event::Leave(1), now);
        g.mail.insert("Alice".into(), vec![("bob".into(), "hello".into())]);

        let mut rx = join_rx(&mut g, 2, "alice", now);
        let msgs = drain(&mut rx);
        assert!(matches!(&msgs[0], ServerMsg::Welcome { name, .. } if name == "Alice"), "{msgs:?}");
        assert!(has_log(&msgs, "hello"));
        let p = &g.players[&2];
        assert_eq!((p.name.as_str(), p.home), ("Alice", Some(h)));
        assert_eq!(p.inventory, [(Item::Stone, 7)]);
        assert!(g.offline.is_empty());
        drain(&mut rx);
        crate::commands::run(&mut g, 2, "pets");
        assert!(!has_log(&drain(&mut rx), "You have no animals."));
    }

    #[test]
    fn exact_name_wins_over_another_case_then_the_latest() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let saved = |last_seen| (Pos::new(0, 0), Dir::South, Inventory::new(), None, last_seen);
        g.offline.insert("bob".into(), saved(1));
        g.offline.insert("Bob".into(), saved(3));
        g.offline.insert("BOB".into(), saved(2));
        join(&mut g, 1, "bob", now);
        assert_eq!(g.players[&1].name, "bob");
        g.players.clear();
        join(&mut g, 2, "bOB", now);
        assert_eq!(g.players[&2].name, "Bob");
    }

    #[test]
    fn console_say_reaches_players() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        drain(&mut rx);
        g.event(Event::Console("/say hello\x07 all".into()), now);
        let logs: Vec<String> = drain(&mut rx)
            .into_iter()
            .filter_map(|m| if let ServerMsg::Log(l) = m { Some(l.text) } else { None })
            .collect();
        assert_eq!(logs, vec!["[host] hello all".to_string()]);
    }

    #[test]
    fn console_msg_reaches_only_target() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut alice = join_rx(&mut g, 1, "alice", now);
        let mut bob = join_rx(&mut g, 2, "bob", now);
        drain(&mut alice);
        drain(&mut bob);
        let texts = |rx: &mut _| -> Vec<String> {
            drain(rx)
                .into_iter()
                .filter_map(|m| if let ServerMsg::Log(l) = m { Some(l.text) } else { None })
                .collect()
        };
        g.event(Event::Console("/msg BOB hi there".into()), now);
        assert_eq!(texts(&mut bob), vec!["[host] (private) hi there".to_string()]);
        assert!(texts(&mut alice).is_empty());
        for line in ["/msg nobody hi", "/msg bob", "/msg bob \x07", "/msg"] {
            g.event(Event::Console(line.into()), now);
            assert!(texts(&mut bob).is_empty(), "{line}");
            assert!(texts(&mut alice).is_empty(), "{line}");
        }
    }

    #[test]
    fn console_kick_rejects_and_moves_player_offline() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        let mut rx = join_rx(&mut g, 2, "bob", now);
        drain(&mut rx);
        g.event(Event::Console("kick BOB".into()), now);
        assert_eq!(drain(&mut rx), vec![ServerMsg::Rejected("kicked by host".into())]);
        assert!(matches!(rx.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)));
        assert!(!g.players.contains_key(&2));
        assert!(g.players.contains_key(&1));
        assert!(g.offline.contains_key("bob"));
    }

    #[test]
    fn console_unknown_input_does_not_panic_nor_save() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        for line in ["/kick nobody", "/kick", "/say", "", "  ", "/nope", "list"] {
            g.event(Event::Console(line.into()), now);
        }
        assert!(g.players.contains_key(&1));
        assert!(commands::console(&mut g, "/save"));
        assert!(!commands::console(&mut g, "/list"));
    }

    #[test]
    fn same_name_replaces_old_session_and_keeps_state() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut old_rx = join_rx(&mut g, 1, "alice", now);
        let id = g.players[&1].id;
        g.players.get_mut(&1).unwrap().pos = Pos::new(40, 40);
        g.players.get_mut(&1).unwrap().facing = Dir::West;
        g.clear_animals();
        let dog = g.insert_animal(Species::Dog, Pos::new(41, 40), Some("alice".into()), false, now).unwrap();
        drain(&mut old_rx);

        let mut new_rx = join_rx(&mut g, 2, "alice", now);
        assert_eq!(g.players.len(), 1, "one player only");
        let p = &g.players[&2];
        assert_eq!((p.name.as_str(), p.id, p.facing), ("alice", id, Dir::West));
        assert!(p.pos.dist(Pos::new(40, 40)) <= 1, "position kept (nearest walkable)");
        assert_eq!(g.animals()[&dog].tamed_by.as_deref(), Some(p.name.as_str()));
        assert!(!g.offline.contains_key("alice"));
        let old_msgs = drain(&mut old_rx);
        assert_eq!(old_msgs, vec![ServerMsg::Rejected("name alice used by a new connection".into())]);
        assert!(matches!(old_rx.try_recv(), Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)));
        assert!(
            matches!(drain(&mut new_rx).first(), Some(ServerMsg::Welcome { name, .. }) if name == "alice")
        );

        // Le `Leave` tardif de l'ancienne connexion ne touche ni le nouveau joueur ni `offline`.
        g.event(Event::Leave(1), now);
        assert!(g.players.contains_key(&2));
        assert!(g.offline.is_empty());
        g.event(Event::Msg(1, ClientMsg::Chat("ghost".into())), now);
        assert!(drain(&mut new_rx).iter().all(|m| !matches!(m, ServerMsg::Log(l) if l.text == "ghost")));
    }

    #[test]
    fn full_send_queue_disconnects_player() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let _rx = join_rx(&mut g, 1, "slow", now);
        for i in 0..SEND_QUEUE as u64 + 5 {
            g.tick(now + Duration::from_millis(i * 50));
        }
        assert!(g.players.is_empty(), "slow client dropped");
        assert!(g.offline.contains_key("slow"), "position kept for its return");
    }

    #[test]
    fn animal_index_follows_spawn_and_ticks() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        assert!(!g.animals().is_empty(), "le chunk de départ a des animaux");
        g.assert_animal_index();
        for i in 0..400 {
            g.tick(now + Duration::from_millis(i * 50));
        }
        g.assert_animal_index();
        for a in g.animals().values() {
            assert_eq!(g.animal_at(a.pos()), Some(a.id));
        }
    }

    #[test]
    fn insert_refuses_occupied_tile_and_move_updates_index() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (a, b) = (Pos::new(0, 0), Pos::new(1, 0));
        let id = g.insert_animal(Species::Cow, a, None, false, now).unwrap();
        assert_eq!(g.insert_animal(Species::Dog, a, None, false, now), None);
        assert_eq!(g.animals().len(), 1);
        g.move_animal(id, b);
        assert_eq!((g.animal_at(a), g.animal_at(b)), (None, Some(id)));
        g.assert_animal_index();
    }

    #[test]
    fn chat_drops_format_chars_but_keeps_zwj() {
        assert_eq!(clean_chat("a\u{202E}b").as_deref(), Some("ab"));
        assert_eq!(clean_chat("\u{200B}\u{FEFF}"), None);
        assert_eq!(clean_chat("a\u{200D}b").as_deref(), Some("a\u{200D}b"));
        assert_eq!(clean_chat("\u{200D}"), None);
        assert_eq!(clean_chat(" \u{200D} "), None);
    }

    #[test]
    fn spawned_animal_does_not_land_on_player() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        let pos = g.players[&1].pos;
        g.place_spawned_animal(Species::Dog, pos, now);
        assert_eq!(g.animal_at(pos), None);
        g.assert_animal_index();
    }

    #[test]
    fn spawned_animal_slides_to_free_neighbour_tile() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let cp = ChunkPos { x: 40, y: 40 };
        // Chunk frais : on lit le spawn prévu sur un monde jumeau (même seed, génération pure).
        let planned = World::new(5).load(cp);
        let (species, pos) = planned[0];
        // Un errant occupe la tuile de spawn avant le chargement du chunk.
        let squatter = g.insert_animal(Species::Dog, pos, None, false, now).unwrap();
        for (s, p) in g.world.load(cp) {
            g.place_spawned_animal(s, p, now);
        }
        assert_eq!(g.animal_at(pos), Some(squatter));
        let near = g.animals().values().filter(|a| a.species == species && a.pos().dist(pos) <= SPAWN_SLIDE);
        assert!(near.count() >= 1, "l'espèce prévue existe à côté");
        g.assert_animal_index();
    }

    #[test]
    fn chat_is_cleaned() {
        assert_eq!(clean_chat("\x07 hi").as_deref(), Some("hi"));
        assert_eq!(clean_chat("hi \x07").as_deref(), Some("hi"));
        assert_eq!(clean_chat("\x07\x07 "), None);
        assert_eq!(clean_chat(&"é".repeat(300)).unwrap().chars().count(), MAX_CHAT);
    }

    #[test]
    fn walled_offline_player_reappears_on_walkable_tile() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        let pos = g.players[&1].pos;
        g.event(Event::Leave(1), now);
        g.world.set_tile(pos, Tile::Wall);
        join(&mut g, 2, "alice", now);
        let back = g.players[&2].pos;
        assert_ne!(back, pos);
        assert!(g.world.tile(back).def().walkable);
        assert!((back.x - pos.x).abs() <= 1 && (back.y - pos.y).abs() <= 1);
    }

    /// Joue sur une prairie dégagée avec `tile` posée à l'est d'alice ; renvoie les messages reçus après `Break`.
    fn break_east(g: &mut Game, rx: &mut Receiver<ServerMsg>, tile: Tile, now: Instant) -> Vec<String> {
        let o = grass_field(g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), tile);
        drain(rx);
        g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), now);
        drain(rx)
            .into_iter()
            .filter_map(|m| match m {
                ServerMsg::Log(l) => Some(l.text),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn breaking_a_tree_gives_wood() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let logs = break_east(&mut g, &mut rx, Tile::Tree, now);
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 1)]);
        assert_eq!(logs, vec!["You break the tree and get 1 wood.".to_string()]);
    }

    #[test]
    fn the_right_tool_in_the_bag_gives_one_more() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        for (tool, tile, item) in [
            (Item::Axe, Tile::Tree, Item::Wood),
            (Item::Axe, Tile::Pine, Item::Wood),
            (Item::Pickaxe, Tile::Rock, Item::Stone),
        ] {
            g.players.get_mut(&1).unwrap().inventory = vec![(tool, 1)];
            let logs = break_east(&mut g, &mut rx, tile, now);
            // Une trouvaille au hasard (`bonus`, `tool_bonus`) peut suivre.
            assert_eq!(g.players[&1].inventory[..2], [(tool, 1), (item, 2)], "{tile:?}");
            let log = format!("You break the {} and get 2 {}.", tile.def().name, item.def().name);
            assert_eq!(logs[0], log);
        }
    }

    #[test]
    fn a_tool_has_no_effect_on_other_tiles() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        for (tool, tile, item) in
            [(Item::Axe, Tile::Rock, Item::Stone), (Item::Pickaxe, Tile::Wall, Item::Stone)]
        {
            g.players.get_mut(&1).unwrap().inventory = vec![(tool, 1)];
            break_east(&mut g, &mut rx, tile, now);
            assert_eq!(g.players[&1].inventory, vec![(tool, 1), (item, 1)], "{tile:?}");
        }
    }

    #[test]
    fn rock_gives_iron_only_with_a_pickaxe() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        for _ in 0..200 {
            break_east(&mut g, &mut rx, Tile::Rock, now);
        }
        assert_eq!(g.players[&1].inventory, vec![(Item::Stone, 200)]);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Pickaxe, 1)];
        let mut finds = 0;
        for _ in 0..200 {
            let logs = break_east(&mut g, &mut rx, Tile::Rock, now);
            finds += logs.iter().filter(|l| *l == "You also find 1 iron.").count();
        }
        let iron = g.players[&1].inventory.iter().find(|(i, _)| *i == Item::Iron).map_or(0, |&(_, n)| n);
        assert!(iron > 0, "aucun fer en 200 roches");
        assert_eq!(usize::from(iron), finds);
    }

    #[test]
    fn a_tool_on_a_nearly_full_stack_gives_only_what_fits() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Axe, 1), (Item::Wood, MAX_STACK - 1)];
        let logs = break_east(&mut g, &mut rx, Tile::Tree, now);
        assert_eq!(logs, ["You break the tree and get 1 wood."]);
        assert_eq!(g.players[&1].inventory, vec![(Item::Axe, 1), (Item::Wood, MAX_STACK)]);
    }

    #[test]
    fn breaking_a_tree_leaves_a_regrowing_stump() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        break_east(&mut g, &mut rx, Tile::Tree, now);
        let p = g.players[&1].pos;
        assert_eq!(g.world.tile(Pos::new(p.x + 1, p.y)), Tile::Stump);
        assert_eq!(g.regrow.len(), 1);
    }

    #[test]
    fn weather_changes_at_deadline_and_is_announced() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        drain(&mut rx);
        g.next_weather = now + Duration::from_secs(10);
        g.tick(now);
        assert!(!drain(&mut rx).iter().any(|m| matches!(m, ServerMsg::Weather(_))));
        g.tick(now + Duration::from_secs(10));
        let msgs = drain(&mut rx);
        assert!(msgs.contains(&ServerMsg::Weather(true)));
        assert!(log_texts(&msgs).contains(&"It starts raining."));
        assert!(g.next_weather > now + Duration::from_secs(10));
    }

    #[test]
    fn skip_weather_toggles_on_next_tick() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        drain(&mut rx);
        g.skip_weather();
        g.tick(Instant::now());
        let msgs = drain(&mut rx);
        assert!(msgs.contains(&ServerMsg::Weather(true)));
        assert!(log_texts(&msgs).contains(&"It starts raining."));
        g.skip_weather();
        g.tick(Instant::now());
        let msgs = drain(&mut rx);
        assert!(msgs.contains(&ServerMsg::Weather(false)));
        assert!(log_texts(&msgs).contains(&"The rain stops."));
    }

    #[test]
    fn join_during_rain_receives_weather_after_welcome() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        g.raining = true;
        let mut rx = join_rx(&mut g, 1, "alice", now);
        let msgs = drain(&mut rx);
        assert!(matches!(msgs[0], ServerMsg::Welcome { .. }));
        assert_eq!(msgs[1], ServerMsg::Weather(true));
    }

    #[test]
    fn join_shows_motd_only_when_set() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        g.motd = Some("hi all".into());
        let mut rx = join_rx(&mut g, 1, "alice", now);
        let msgs = drain(&mut rx);
        assert!(
            msgs.iter()
                .any(|m| matches!(m, ServerMsg::Log(l) if l.kind == LogKind::System && l.text == "hi all"))
        );
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        assert!(!log_texts(&drain(&mut rx)).contains(&"hi all"));
    }

    #[test]
    fn join_receives_welcome_weather_time_in_order() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        let msgs = drain(&mut rx);
        assert!(matches!(msgs[0], ServerMsg::Welcome { .. }));
        assert!(matches!(msgs[1], ServerMsg::Weather(_)));
        let day_len_ms = DAY_LEN.as_millis() as u32;
        match msgs[2] {
            ServerMsg::Time { day_ms, day_len_ms: len } => {
                assert_eq!(len, day_len_ms);
                assert!(day_ms < day_len_ms);
            }
            ref other => panic!("expected Time, got {other:?}"),
        }
    }

    #[test]
    fn is_night_follows_daylight_bounds() {
        let g = Game::new(World::new(1));
        let len = DAY_LEN.as_millis() as f64;
        let at = |h: f64, m: f64| g.is_night((len * (h + m / 60.0) / 24.0) as u64 + 1);
        assert!(at(4.0, 59.0));
        assert!(!at(5.0, 0.0));
        assert!(!at(18.0, 59.0));
        assert!(at(19.0, 0.0));
        assert!(at(0.0, 0.0));
    }

    #[test]
    fn day_ms_is_unix_clock_modulo_day_length() {
        let g = Game::new(World::new(5));
        let len = DAY_LEN.as_millis() as u64;
        assert_eq!(g.day_ms(0), 0);
        assert_eq!(g.day_ms(len + 5), 5);
        assert_eq!(g.day_ms(len - 1), (len - 1) as u32);
    }

    #[test]
    fn set_hour_shifts_clock_and_notifies_players() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        drain(&mut rx);
        let len = DAY_LEN.as_millis() as u32;
        g.set_hour(21);
        assert!(g.is_night(unix_ms_now()));
        let msgs = drain(&mut rx);
        let ServerMsg::Time { day_ms, .. } =
            msgs.iter().find(|m| matches!(m, ServerMsg::Time { .. })).expect("Time sent")
        else {
            unreachable!()
        };
        let expected = len / 24 * 21;
        assert!(day_ms.abs_diff(expected) < 5000, "{day_ms} vs {expected}");
        g.set_hour(7);
        assert!(!g.is_night(unix_ms_now()));
    }

    #[test]
    fn time_is_rebroadcast_every_minute() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        drain(&mut rx);
        g.next_time = now + TIME_EVERY;
        g.tick(now + Duration::from_millis(100));
        assert!(!drain(&mut rx).iter().any(|m| matches!(m, ServerMsg::Time { .. })));
        g.tick(now + TIME_EVERY);
        assert!(drain(&mut rx).iter().any(|m| matches!(m, ServerMsg::Time { .. })));
        assert!(g.next_time > now + TIME_EVERY);
    }

    #[test]
    fn inventory_sent_after_welcome_and_after_change() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        let msgs = drain(&mut rx);
        assert!(matches!(msgs[0], ServerMsg::Welcome { .. }));
        let inv_pos = msgs.iter().position(|m| matches!(m, ServerMsg::Inventory(_))).expect("inventory sent");
        assert!(inv_pos > 0, "after Welcome");
        assert_eq!(msgs[inv_pos], ServerMsg::Inventory(vec![]));

        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, 1)];
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Tree);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), now);
        let invs: Vec<_> =
            drain(&mut rx).into_iter().filter(|m| matches!(m, ServerMsg::Inventory(_))).collect();
        assert_eq!(invs, vec![ServerMsg::Inventory(vec![(Item::Wood, 2)])]);
    }

    #[test]
    fn replacing_session_sends_inventory_to_new_connection() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let _old = join_rx(&mut g, 1, "alice", now);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 3)];
        let mut new_rx = join_rx(&mut g, 2, "alice", now);
        assert!(drain(&mut new_rx).contains(&ServerMsg::Inventory(vec![(Item::Stone, 3)])));
    }

    /// Alice sur une prairie, un `species` posé à l'est ; renvoie son id et la tuile sous lui.
    fn animal_east(g: &mut Game, species: Species, now: Instant) -> (EntityId, Pos) {
        let o = grass_field(g);
        let pos = Pos::new(o.x + 1, o.y);
        g.world.set_tile(pos, Tile::Tree);
        (g.insert_animal(species, pos, None, false, now).unwrap(), pos)
    }

    fn break_logs(g: &mut Game, rx: &mut Receiver<ServerMsg>, now: Instant) -> Vec<String> {
        drain(rx);
        g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), now);
        drain(rx)
            .into_iter()
            .filter_map(|m| match m {
                ServerMsg::Log(l) => Some(l.text),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn shearing_a_sheep_gives_fiber_then_waits() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let (id, pos) = animal_east(&mut g, Species::Sheep, now);
        let logs = break_logs(&mut g, &mut rx, now);
        assert_eq!(logs, vec!["You shear the sheep and get 1 fiber.".to_string()]);
        assert_eq!(g.players[&1].inventory, vec![(Item::Fiber, 1)]);
        assert_eq!(g.animals()[&id].next_shear, now + SHEAR_COOLDOWN);
        let logs = break_logs(&mut g, &mut rx, now);
        assert_eq!(logs, vec!["The sheep's wool has not grown back yet.".to_string()]);
        assert_eq!(g.players[&1].inventory, vec![(Item::Fiber, 1)]);
        assert_eq!(g.world.tile(pos), Tile::Tree);
        break_logs(&mut g, &mut rx, now + SHEAR_COOLDOWN);
        assert_eq!(g.players[&1].inventory, vec![(Item::Fiber, 2)]);
    }

    #[test]
    fn shearing_with_full_bag_sets_no_cooldown() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Fiber, MAX_STACK)];
        let (id, _) = animal_east(&mut g, Species::Sheep, now);
        let logs = break_logs(&mut g, &mut rx, now);
        assert_eq!(logs, vec!["Your bag is full of fiber.".to_string()]);
        assert_eq!(g.animals()[&id].next_shear, now);
    }

    #[test]
    fn milking_a_cow_gives_milk_then_waits() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let (_, pos) = animal_east(&mut g, Species::Cow, now);
        let logs = break_logs(&mut g, &mut rx, now);
        assert_eq!(logs, vec!["You milk the cow and get 1 milk.".to_string()]);
        let logs = break_logs(&mut g, &mut rx, now);
        assert_eq!(logs, vec!["The cow has no milk yet.".to_string()]);
        assert_eq!(g.players[&1].inventory, vec![(Item::Milk, 1)]);
        assert_eq!(g.world.tile(pos), Tile::Tree);
        break_logs(&mut g, &mut rx, now + SHEAR_COOLDOWN);
        assert_eq!(g.players[&1].inventory, vec![(Item::Milk, 2)]);
    }

    #[test]
    fn a_chicken_gives_an_egg_then_waits() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        animal_east(&mut g, Species::Chicken, now);
        let logs = break_logs(&mut g, &mut rx, now);
        assert_eq!(logs, vec!["You take an egg from the chicken and get 1 egg.".to_string()]);
        let logs = break_logs(&mut g, &mut rx, now);
        assert_eq!(logs, vec!["The chicken has no egg yet.".to_string()]);
        assert_eq!(g.players[&1].inventory, vec![(Item::Egg, 1)]);
    }

    #[test]
    fn breaking_under_a_pig_still_breaks_the_tile() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let (_, pos) = animal_east(&mut g, Species::Pig, now);
        break_logs(&mut g, &mut rx, now);
        assert_eq!(g.world.tile(pos), Tile::Stump);
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 1)]);
    }

    #[test]
    fn breaking_without_drop_gives_nothing() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let logs = break_east(&mut g, &mut rx, Tile::Grass, now);
        assert!(g.players[&1].inventory.is_empty());
        assert_eq!(logs, vec!["Nothing to break here (grass).".to_string()]);
    }

    #[test]
    fn breaking_tall_grass_gives_fiber() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        break_east(&mut g, &mut rx, Tile::TallGrass, now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Grass);
        assert_eq!(g.players[&1].inventory, vec![(Item::Fiber, 1)]);
    }

    #[test]
    fn breaking_a_non_empty_chest_is_refused() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        let chest = Pos::new(o.x + 1, o.y);
        g.world.set_tile(chest, Tile::Chest);
        g.world.chest_mut(chest).push((Item::Stone, 2));
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), now);
        let logs: Vec<String> = drain(&mut rx)
            .into_iter()
            .filter_map(|m| match m {
                ServerMsg::Log(l) => Some(l.text),
                _ => None,
            })
            .collect();
        assert_eq!(logs, vec!["The chest is not empty.".to_string()]);
        assert_eq!(g.world.tile(chest), Tile::Chest);
        assert_eq!(g.world.chest(chest), Some(&vec![(Item::Stone, 2)]));
        assert!(g.players[&1].inventory.is_empty());
        // Vidé, le coffre se casse et rend du bois.
        g.world.chest_mut(chest).clear();
        let logs = break_east(&mut g, &mut rx, Tile::Chest, now);
        assert_eq!(logs, vec!["You break the chest and get 1 wood.".to_string()]);
    }

    /// Casse un buisson à baies à l'est d'alice ; renvoie sa tuile, devenue `BushEmpty` et planifiée.
    fn break_bush(g: &mut Game, rx: &mut Receiver<ServerMsg>, now: Instant) -> Pos {
        let o = g.players[&1].pos;
        break_east(g, rx, Tile::BerryBush, now);
        let bush = Pos::new(o.x + 1, o.y);
        assert_eq!(g.world.tile(bush), Tile::BushEmpty);
        assert_eq!(g.regrow.len(), 1);
        bush
    }

    #[test]
    fn idle_player_goes_away() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        drain(&mut rx);
        g.tick(now + AFK_AFTER - Duration::from_secs(1));
        assert!(!g.players[&1].away);
        g.tick(now + AFK_AFTER);
        assert!(g.players[&1].away);
        assert!(log_texts(&drain(&mut rx)).contains(&"* alice is away."));
        g.tick(now + AFK_AFTER + Duration::from_secs(1));
        assert!(!log_texts(&drain(&mut rx)).iter().any(|t| t.contains("is away")), "pas de second message");
    }

    #[test]
    fn activity_resets_idle_timer() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now + Duration::from_secs(4 * 60));
        g.tick(now + AFK_AFTER);
        assert!(!g.players[&1].away);
    }

    #[test]
    fn ping_does_not_count_as_activity() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.event(Event::Msg(1, ClientMsg::Ping), now + Duration::from_secs(4 * 60));
        g.tick(now + AFK_AFTER);
        assert!(g.players[&1].away);
    }

    #[test]
    fn broken_bush_grows_back_after_delay() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let bush = break_bush(&mut g, &mut rx, now);
        drain(&mut rx);
        g.tick(now + Duration::from_secs(299));
        assert_eq!(g.world.tile(bush), Tile::BushEmpty);
        g.tick(now + Duration::from_secs(300));
        assert_eq!(g.world.tile(bush), Tile::BerryBush);
        assert!(g.regrow.is_empty());
        assert!(drain(&mut rx).contains(&ServerMsg::TileChanged { pos: bush, tile: Tile::BerryBush }));
    }

    /// Alice et une pousse d'arbre plantée à l'est.
    fn planted_sapling(now: Instant) -> (Game, Receiver<ServerMsg>, Pos) {
        let mut g = Game::new(World::new(5));
        let rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let spot = grass_field(&mut g).step(Dir::East);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Sapling, 1)];
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Sapling)), now);
        assert_eq!(g.world.tile(spot), Tile::Sapling);
        assert!(g.players[&1].inventory.is_empty());
        (g, rx, spot)
    }

    #[test]
    fn a_planted_sapling_becomes_a_tree_in_ten_minutes() {
        let now = Instant::now();
        let (mut g, _rx, spot) = planted_sapling(now);
        let due = now + Duration::from_secs(600);
        g.grow_back(due - Duration::from_secs(1));
        assert_eq!(g.world.tile(spot), Tile::Sapling);
        // Personne ne se retrouve dans l'arbre.
        g.players.get_mut(&1).unwrap().pos = spot;
        g.grow_back(due);
        assert_eq!(g.world.tile(spot), Tile::Sapling);
        g.players.get_mut(&1).unwrap().pos = spot.step(Dir::West);
        g.grow_back(due + REGROW_RETRY);
        assert_eq!(g.world.tile(spot), Tile::Tree);
    }

    #[test]
    fn a_broken_sapling_gives_itself_back() {
        let now = Instant::now();
        let (mut g, _rx, spot) = planted_sapling(now);
        g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), now);
        assert_eq!(g.world.tile(spot), Tile::Grass);
        assert_eq!(g.players[&1].inventory, [(Item::Sapling, 1)]);
    }

    #[test]
    fn bush_replaced_before_deadline_does_not_grow_back() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let bush = break_bush(&mut g, &mut rx, now);
        g.world.set_tile(bush, Tile::Wall);
        g.tick(now + Duration::from_secs(300));
        assert_eq!(g.world.tile(bush), Tile::Wall);
        assert!(g.regrow.is_empty(), "entry forgotten");
    }

    #[test]
    fn regrow_waits_while_player_stands_on_the_bush() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let bush = break_bush(&mut g, &mut rx, now);
        g.try_move(1, Dir::East, now);
        assert_eq!(g.players[&1].pos, bush, "a broken bush is walkable");
        let due = now + Duration::from_secs(300);
        g.tick(due);
        assert_eq!(g.world.tile(bush), Tile::BushEmpty, "player in the way");
        assert_eq!(g.regrow, vec![(due + REGROW_RETRY, bush)]);
        g.try_move(1, Dir::West, due);
        g.tick(due + REGROW_RETRY - Duration::from_secs(1));
        assert_eq!(g.world.tile(bush), Tile::BushEmpty, "retry not due yet");
        g.tick(due + REGROW_RETRY);
        assert_eq!(g.world.tile(bush), Tile::BerryBush);
    }

    #[test]
    fn regrow_waits_while_animal_stands_on_the_bush() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let bush = break_bush(&mut g, &mut rx, now);
        g.insert_animal(Species::Cow, bush, None, false, now).unwrap();
        g.tick(now + Duration::from_secs(300));
        assert_eq!(g.world.tile(bush), Tile::BushEmpty, "animal in the way");
        assert_eq!(g.regrow.len(), 1);
    }

    #[test]
    fn remove_items_is_all_or_nothing() {
        let mut inv: Inventory = vec![(Item::Stone, 2), (Item::Wood, 1)];
        assert!(!remove_items(&mut inv, &[(Item::Stone, 1), (Item::Wood, 2)]));
        assert_eq!(inv, vec![(Item::Stone, 2), (Item::Wood, 1)]);
        assert!(!remove_items(&mut inv, &[(Item::Fiber, 1)]));
        assert!(remove_items(&mut inv, &[(Item::Wood, 1), (Item::Stone, 1)]));
        assert_eq!(inv, vec![(Item::Stone, 1)]);
    }

    fn chat(g: &mut Game, conn: ConnId, line: &str, now: Instant) {
        g.event(Event::Msg(conn, ClientMsg::Chat(line.into())), now);
    }

    /// alice, selle dans le sac, face à son cheval sur un terrain d'herbe long de 100 tuiles vers l'est.
    fn horse_setup(now: Instant) -> (Game, Receiver<ServerMsg>, EntityId, Pos) {
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        for x in 0..100 {
            g.world.set_tile(Pos::new(o.x + x, o.y), Tile::Grass);
        }
        let alice = Some("alice".to_string());
        let horse = g.insert_animal(Species::Horse, o.step(Dir::East), alice, true, now).unwrap();
        let p = g.players.get_mut(&1).unwrap();
        (p.inventory, p.facing) = (vec![(Item::Saddle, 1)], Dir::East);
        drain(&mut rx);
        (g, rx, horse, o)
    }

    /// Comme `horse_setup`, déjà en selle (sur la tuile du cheval, renvoyée).
    fn mounted(now: Instant) -> (Game, Receiver<ServerMsg>, EntityId, Pos) {
        let (mut g, mut rx, horse, o) = horse_setup(now);
        chat(&mut g, 1, "/ride", now);
        assert_eq!(g.players[&1].riding, Some(horse));
        drain(&mut rx);
        (g, rx, horse, o.step(Dir::East))
    }

    /// Le cavalier et sa monture partagent la tuile, l'index des animaux est exact.
    fn assert_riding(g: &Game, horse: EntityId) {
        assert_eq!(g.players[&1].riding, Some(horse));
        assert_eq!(g.animals()[&horse].pos(), g.players[&1].pos);
        g.assert_animal_index();
    }

    #[test]
    fn ride_needs_your_own_horse_and_a_saddle() {
        let now = Instant::now();
        let (mut g, mut rx, horse, o) = horse_setup(now);
        let refused = |g: &mut Game, rx: &mut Receiver<ServerMsg>, text: &str| {
            chat(g, 1, "/ride", now);
            assert_eq!(log_texts(&drain(rx)), [text]);
            assert_eq!((g.players[&1].riding, g.players[&1].pos), (None, o));
        };
        g.players.get_mut(&1).unwrap().inventory.clear();
        refused(&mut g, &mut rx, "You need a saddle.");
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Saddle, 1)];
        for owner in [None, Some("bob".to_string())] {
            g.animal_mut(horse).tamed_by = owner;
            refused(&mut g, &mut rx, "Face your own horse.");
        }
        // Un animal à soi mais pas montable.
        g.remove_animal(horse);
        g.insert_animal(Species::Dog, o.step(Dir::East), Some("alice".into()), false, now).unwrap();
        refused(&mut g, &mut rx, "Face your own horse.");
    }

    #[test]
    fn ride_mounts_and_ride_again_gets_off() {
        let now = Instant::now();
        let (mut g, mut rx, horse, o) = horse_setup(now);
        chat(&mut g, 1, "/ride", now);
        assert_eq!(log_texts(&drain(&mut rx)), ["You ride the horse."]);
        assert_eq!(g.players[&1].pos, o.step(Dir::East));
        assert!(!g.animals()[&horse].staying);
        assert_riding(&g, horse);
        chat(&mut g, 1, "/ride", now);
        assert_eq!(log_texts(&drain(&mut rx)), ["You get off the horse."]);
        assert_eq!(g.players[&1].riding, None);
        assert_eq!(g.animals()[&horse].pos(), o.step(Dir::East));
        assert!(!g.animals()[&horse].staying);
        // Depuis la tuile du cheval, avec son nom.
        g.animal_mut(horse).name = Some("Jolly".into());
        chat(&mut g, 1, "/ride", now);
        assert_eq!(log_texts(&drain(&mut rx)), ["You ride Jolly."]);
        assert_riding(&g, horse);
    }

    /// Tuiles parcourues vers l'est en 3 s : un tick tous les `TICK`, et un `Move` tous les `repeat`
    /// (`None` : un seul `Move` en attente, réarmé à chaque tick).
    fn distance(g: &mut Game, start: Instant, repeat: Option<u64>) -> i32 {
        let from = g.players[&1].pos.x;
        for ms in 1..=3000u64 {
            let now = start + Duration::from_millis(ms);
            if repeat.is_some_and(|r| ms % r == 0) {
                g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now);
            }
            if ms % TICK.as_millis() as u64 == 0 {
                if repeat.is_none() {
                    g.players.get_mut(&1).unwrap().pending_move = Some(Dir::East);
                }
                g.tick(now);
            }
        }
        g.players[&1].pos.x - from
    }

    #[test]
    fn a_speed_potion_walks_as_fast_as_a_horse() {
        let now = Instant::now();
        let (mut g, _rx, _, _) = mounted(now);
        let ridden = distance(&mut g, now, None);
        // À cheval, la potion n'ajoute rien.
        let (mut g, _rx, _, _) = mounted(now);
        g.players.get_mut(&1).unwrap().add_buff(Buff::Speed, now);
        assert_eq!(distance(&mut g, now, None), ridden);
        let (mut g, _rx, _, _) = horse_setup(now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().add_buff(Buff::Speed, now);
        assert_eq!(distance(&mut g, now, None), ridden);
    }

    #[test]
    fn buffs_end_once_after_a_minute_and_survive_passing_out() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        let p = g.players.get_mut(&1).unwrap();
        for (_, buff) in DRINKS {
            p.add_buff(*buff, now);
        }
        // Bue de nouveau : 60 s à partir de là, sans cumul.
        let again = now + Duration::from_secs(20);
        p.add_buff(Buff::Speed, again);
        g.hurt(1, MAX_HP, now, &[]);
        assert_eq!(g.players[&1].buffs.len(), 3, "évanoui, effets gardés");
        drain(&mut rx);
        let mut ends = |g: &mut Game, at: Instant| -> Vec<String> {
            g.tick(at);
            let msgs = drain(&mut rx);
            let ended = |t: &&str| t.ends_with(" fades.") || *t == "You are visible again.";
            log_texts(&msgs).into_iter().filter(ended).map(String::from).collect()
        };
        assert!(ends(&mut g, now + BUFF_FOR - TICK).is_empty());
        assert_eq!(ends(&mut g, now + BUFF_FOR), ["Your strength fades.", "You are visible again."]);
        assert!(ends(&mut g, now + BUFF_FOR + TICK).is_empty(), "une seule annonce");
        assert_eq!(ends(&mut g, again + BUFF_FOR), ["Your speed fades."]);
    }

    #[test]
    fn a_new_session_has_no_buff() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.players.get_mut(&1).unwrap().add_buff(Buff::Speed, now);
        join(&mut g, 2, "alice", now);
        assert!(g.players[&2].buffs.is_empty());
    }

    #[test]
    fn strength_adds_one_damage_to_throws_that_hurt() {
        for (item, lost) in [(Item::Wood, 2), (Item::Stone, 3), (Item::Berry, 0)] {
            let now = Instant::now();
            let mut g = Game::new(World::new(5));
            let _rx = throw_setup(&mut g, 3, vec![(item, 1)], now);
            let p = g.players.get_mut(&1).unwrap();
            p.throw_item = item;
            p.add_buff(Buff::Strength, now);
            throw_east(&mut g, now);
            assert_eq!(g.players[&2].hp, MAX_HP - lost, "{item:?}");
        }
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (guardian, _, _rx) = throw_at_animal(&mut g, Species::Guardian, Item::Stone, now);
        g.players.get_mut(&1).unwrap().add_buff(Buff::Strength, now);
        throw_east(&mut g, now);
        assert_eq!(g.animals()[&guardian].hp, 13);
    }

    #[test]
    fn an_effective_throw_ends_stealth() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut alice, _bob) = throw_setup(&mut g, 3, vec![(Item::Berry, 1)], now);
        g.players.get_mut(&1).unwrap().add_buff(Buff::Stealth, now);
        throw_east(&mut g, now);
        assert_eq!(log_texts(&drain(&mut alice)), ["You have no stone to throw."]);
        assert!(g.players[&1].has_buff(Buff::Stealth, now), "un lancer refusé ne trahit pas");
        g.players.get_mut(&1).unwrap().throw_item = Item::Berry;
        throw_east(&mut g, now + THROW_COOLDOWN);
        assert_eq!(log_texts(&drain(&mut alice)), ["You are visible again.", "You toss a berry to bob."]);
        assert!(!g.players[&1].has_buff(Buff::Stealth, now));
    }

    #[test]
    fn riding_is_about_twice_as_fast_as_walking() {
        for repeat in [None, Some(30), Some(33)] {
            let now = Instant::now();
            let (mut g, _rx, _, _) = horse_setup(now);
            g.players.get_mut(&1).unwrap().inventory.clear();
            // Le cheval ne bouge pas de sa case pendant la mesure à pied.
            g.clear_animals();
            let walked = distance(&mut g, now, repeat);
            let (mut g, _rx, horse, _) = mounted(now);
            let ridden = distance(&mut g, now, repeat);
            assert_riding(&g, horse);
            let ratio = f64::from(ridden) / f64::from(walked);
            assert!((1.6..=2.2).contains(&ratio), "{repeat:?} : {ridden} contre {walked}");
        }
    }

    #[test]
    fn rider_is_blocked_by_water_even_with_a_boat_and_by_animals() {
        let now = Instant::now();
        let (mut g, _rx, horse, pos) = mounted(now);
        g.players.get_mut(&1).unwrap().inventory.push((Item::Boat, 1));
        let ahead = pos.step(Dir::East);
        for tile in [Tile::Water, Tile::DeepWater, Tile::Wall] {
            g.world.set_tile(ahead, tile);
            g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now + Duration::from_secs(1));
            assert_eq!(g.players[&1].pos, pos, "{tile:?}");
        }
        g.world.set_tile(ahead, Tile::Grass);
        let cow = g.insert_animal(Species::Cow, ahead, None, false, now).unwrap();
        g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now + Duration::from_secs(2));
        assert_eq!(g.players[&1].pos, pos);
        assert_eq!(g.animals()[&cow].pos(), ahead);
        assert_riding(&g, horse);
    }

    #[test]
    fn cactus_stings_a_rider() {
        let now = Instant::now();
        let (mut g, mut rx, horse, pos) = mounted(now);
        g.world.set_tile(pos.step(Dir::East), Tile::Cactus);
        g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now);
        assert_eq!(g.players[&1].hp, MAX_HP - 1);
        assert!(log_texts(&drain(&mut rx)).contains(&"Ouch! The cactus stings."));
        assert_riding(&g, horse);
    }

    #[test]
    fn home_and_passing_out_get_the_rider_off() {
        for way in ["/home", "/spawn", "pass out"] {
            let now = Instant::now();
            let (mut g, _rx, horse, pos) = mounted(now);
            g.players.get_mut(&1).unwrap().home = Some(Pos::new(pos.x + 20, pos.y));
            if way == "pass out" {
                g.hurt(1, MAX_HP, now, &[]);
            } else {
                chat(&mut g, 1, way, now);
            }
            assert_ne!(g.players[&1].pos, pos, "{way}");
            assert_eq!(g.players[&1].riding, None, "{way}");
            let a = &g.animals()[&horse];
            assert_eq!((a.pos(), a.staying), (pos, false), "{way}");
            g.assert_animal_index();
        }
    }

    #[test]
    fn leaving_on_horseback_makes_the_horse_wait() {
        let now = Instant::now();
        let (mut g, _rx, horse, pos) = mounted(now);
        g.event(Event::Leave(1), now);
        let a = &g.animals()[&horse];
        assert_eq!((a.pos(), a.staying), (pos, true));
        let _rx = join_rx(&mut g, 2, "alice", now);
        assert_eq!((g.players[&2].riding, g.players[&2].pos), (None, pos));
    }

    #[test]
    fn session_replacement_gets_the_rider_off() {
        let now = Instant::now();
        let (mut g, _rx, horse, pos) = mounted(now);
        // Sa tuile est devenue un mur : la nouvelle session est déplacée, le cheval reste.
        g.world.set_tile(pos, Tile::Wall);
        let _rx = join_rx(&mut g, 2, "alice", now);
        assert_eq!(g.players[&2].riding, None);
        assert_ne!(g.players[&2].pos, pos);
        let a = &g.animals()[&horse];
        assert_eq!((a.pos(), a.staying), (pos, false));
        g.assert_animal_index();
    }

    #[test]
    fn a_saved_rider_reloads_with_the_horse_under_him() {
        let now = Instant::now();
        let (mut g, _rx, _, _) = mounted(now);
        g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now);
        let pos = g.players[&1].pos;
        let back = Game::from_save(g.to_save(), now);
        assert_eq!(back.offline["alice"].0, pos);
        let id = back.animal_at(pos).expect("cheval rechargé");
        assert_eq!(back.animals()[&id].species, Species::Horse);
        back.assert_animal_index();
    }

    #[test]
    fn others_and_commands_cannot_disturb_a_ridden_horse() {
        let now = Instant::now();
        let (mut g, mut rx, horse, pos) = mounted(now);
        let mut bob = join_rx(&mut g, 2, "bob", now);
        g.players.get_mut(&2).unwrap().pos = Pos::new(pos.x - 1, pos.y);
        drain(&mut bob);
        g.event(Event::Msg(2, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(log_texts(&drain(&mut bob)), ["You wave at alice."]);
        drain(&mut rx);
        chat(&mut g, 1, "/release", now);
        assert_eq!(log_texts(&drain(&mut rx)), ["Face one of your animals."]);
        assert_eq!(g.animals()[&horse].tamed_by.as_deref(), Some("alice"));
        assert!(!g.animals()[&horse].staying);
        assert_riding(&g, horse);
    }

    #[test]
    fn ridden_horse_does_not_move_eat_or_breed() {
        let now = Instant::now();
        let (mut g, _rx, horse, pos) = mounted(now);
        g.world.set_tile(pos, Tile::Wheat);
        let mate = g.insert_animal(Species::Horse, pos.step(Dir::South), None, true, now).unwrap();
        for id in [horse, mate] {
            g.animal_mut(id).fed_until = Some(now + Duration::from_secs(3600));
        }
        for i in 1..200 {
            g.tick(now + TICK * i);
        }
        assert_eq!(g.world.tile(pos), Tile::Wheat);
        assert_eq!(g.animals().len(), 2);
        assert_riding(&g, horse);
    }

    #[test]
    fn a_hole_can_neither_be_built_over_nor_broken() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 1)];
        let o = grass_field(&mut g);
        let hole = Pos::new(o.x + 1, o.y);
        g.world.set_tile(hole, Tile::Hole);
        drain(&mut rx);
        for (msg, text) in [
            (ClientMsg::Build(Dir::East, Tile::Wall), "You can't build there."),
            (ClientMsg::Break(Dir::East), "Nothing to break here (hole)."),
        ] {
            g.event(Event::Msg(1, msg), now);
            assert_eq!(log_texts(&drain(&mut rx)), [text]);
            assert_eq!(g.world.tile(hole), Tile::Hole);
            assert_eq!(g.players[&1].inventory, [(Item::Stone, 1)]);
        }
    }

    /// alice face à un trésor (graine 5), sur de l'herbe, avec `bag`.
    fn treasure_setup(bag: Inventory) -> (Game, Receiver<ServerMsg>, Pos) {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let cross = g.world.treasure_near(g.players[&1].pos).expect("un trésor à portée");
        g.world.set_tile(cross, Tile::Grass);
        let west = Pos::new(cross.x - 1, cross.y);
        g.world.set_tile(west, Tile::Grass);
        g.teleport_player(1, west);
        g.players.get_mut(&1).unwrap().inventory = bag;
        drain(&mut rx);
        (g, rx, cross)
    }

    fn dig_east(g: &mut Game, rx: &mut Receiver<ServerMsg>) -> Vec<String> {
        g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), Instant::now());
        log_texts(&drain(rx)).into_iter().map(String::from).collect()
    }

    #[test]
    fn digging_needs_a_map_a_shovel_and_the_cross() {
        let (map, shovel) = ((Item::Map, 1), (Item::Shovel, 1));
        for (bag, on_cross, text) in [
            (vec![shovel], true, "Nothing to break here (grass)."),
            (vec![map], true, "You need a shovel to dig here."),
            (vec![map], false, "Nothing to break here (grass)."),
            (vec![map, shovel], false, "You dig and find nothing."),
        ] {
            let (mut g, mut rx, cross) = treasure_setup(bag.clone());
            let target = if on_cross { cross } else { Pos::new(cross.x - 2, cross.y) };
            g.world.set_tile(target, Tile::Grass);
            g.players.get_mut(&1).unwrap().pos = Pos::new(cross.x - 1, cross.y);
            let dir = if on_cross { Dir::East } else { Dir::West };
            g.event(Event::Msg(1, ClientMsg::Break(dir)), Instant::now());
            assert_eq!(log_texts(&drain(&mut rx)), [text], "{bag:?} {on_cross}");
            assert_eq!(g.world.tile(target), Tile::Grass);
            assert_eq!(g.players[&1].inventory, bag);
        }
    }

    #[test]
    fn digging_the_cross_leaves_a_hole_and_gives_the_treasure() {
        let bag = vec![(Item::Map, 2), (Item::Shovel, 1), (Item::Iron, MAX_STACK - 1)];
        let (mut g, mut rx, cross) = treasure_setup(bag);
        assert_eq!(dig_east(&mut g, &mut rx), ["You dig up 5 iron and 2 cake and 1 relic!"]);
        assert_eq!(g.world.tile(cross), Tile::Hole);
        assert_eq!(
            g.players[&1].inventory,
            [(Item::Map, 1), (Item::Shovel, 1), (Item::Iron, MAX_STACK), (Item::Cake, 2), (Item::Relic, 1)]
        );
        let here = g.players[&1].pos;
        let next = g.world.treasure_near(here).expect("un autre trésor");
        assert_ne!(next, cross);
        let mut back = Game::from_save(g.to_save(), Instant::now());
        assert_eq!(back.world.tile(cross), Tile::Hole);
        assert_eq!(back.world.treasure_near(here), Some(next));
    }

    #[test]
    fn a_tree_on_the_cross_is_cut_before_digging() {
        let (mut g, mut rx, cross) = treasure_setup(vec![(Item::Map, 1), (Item::Shovel, 1)]);
        g.world.set_tile(cross, Tile::Tree);
        for expected in [Tile::Stump, Tile::Grass, Tile::Hole] {
            dig_east(&mut g, &mut rx);
            assert_eq!(g.world.tile(cross), expected);
        }
    }

    #[test]
    fn nobody_gets_buried_under_the_hole() {
        let (mut g, mut rx, cross) = treasure_setup(vec![(Item::Map, 1), (Item::Shovel, 1)]);
        let now = Instant::now();
        let horse = g.insert_animal(Species::Horse, cross, None, true, now).unwrap();
        assert_eq!(dig_east(&mut g, &mut rx), ["You can't dig there."]);
        g.remove_animal(horse);
        let _bob = join_rx(&mut g, 2, "bob", now);
        g.players.get_mut(&2).unwrap().pos = cross;
        drain(&mut rx);
        assert_eq!(dig_east(&mut g, &mut rx), ["You can't dig there."]);
        assert_eq!(g.world.tile(cross), Tile::Grass);
        assert_eq!(g.players[&1].inventory, [(Item::Map, 1), (Item::Shovel, 1)]);
    }

    #[test]
    fn build_without_stone_is_refused() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Wall)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Grass);
        assert!(g.players[&1].inventory.is_empty());
        let msgs = drain(&mut rx);
        assert!(format!("{msgs:?}").contains("You need 1 stone."), "{msgs:?}");
    }

    #[test]
    fn build_refuses_tile_without_cost() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 2)];
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Sand);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Grass)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Sand);
        assert_eq!(g.players[&1].inventory, vec![(Item::Stone, 2)]);
        assert!(format!("{:?}", drain(&mut rx)).contains("You can't build that."));
    }

    #[test]
    fn build_bridge_on_water() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, 3)];
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Water);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Bridge)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Bridge);
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 1)]);
    }

    #[test]
    fn build_bridge_refused_on_grass_and_deep_water() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, 2)];
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x, o.y + 1), Tile::DeepWater);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Bridge)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Grass);
        assert!(format!("{:?}", drain(&mut rx)).contains("You can't build there."));
        g.event(Event::Msg(1, ClientMsg::Build(Dir::South, Tile::Bridge)), now);
        assert_eq!(g.world.tile(Pos::new(o.x, o.y + 1)), Tile::DeepWater);
        assert!(format!("{:?}", drain(&mut rx)).contains("You can't build there."));
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 2)]);
    }

    #[test]
    fn build_wall_refused_on_water() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 2)];
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Water);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Wall)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Water);
        assert_eq!(g.players[&1].inventory, vec![(Item::Stone, 2)]);
        assert!(format!("{:?}", drain(&mut rx)).contains("You can't build there."));
    }

    /// Alice et une nasse posée à `now` sur l'eau à l'est.
    fn placed_trap(now: Instant) -> (Game, Receiver<ServerMsg>, Pos) {
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let spot = grass_field(&mut g).step(Dir::East);
        g.world.set_tile(spot, Tile::Water);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, 3), (Item::Fiber, 2)];
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::FishTrap)), now);
        assert_eq!(g.world.tile(spot), Tile::FishTrap);
        assert!(g.players[&1].inventory.is_empty());
        drain(&mut rx);
        (g, rx, spot)
    }

    #[test]
    fn fish_trap_needs_shallow_water() {
        let now = Instant::now();
        for ground in [Tile::Grass, Tile::DeepWater] {
            let mut g = Game::new(World::new(5));
            let mut rx = join_rx(&mut g, 1, "alice", now);
            g.clear_animals();
            let spot = grass_field(&mut g).step(Dir::East);
            g.world.set_tile(spot, ground);
            let bag = vec![(Item::Wood, 3), (Item::Fiber, 2)];
            g.players.get_mut(&1).unwrap().inventory = bag.clone();
            g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::FishTrap)), now);
            assert_eq!((g.world.tile(spot), &g.players[&1].inventory), (ground, &bag));
            assert!(has_log(&drain(&mut rx), "You can't build there."));
        }
    }

    #[test]
    fn fish_trap_fills_in_five_minutes_and_again_after_each_catch() {
        let now = Instant::now();
        let (mut g, mut rx, spot) = placed_trap(now);
        let interact = |g: &mut Game, at| g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), at);
        interact(&mut g, now);
        assert_eq!(log_texts(&drain(&mut rx)), ["The trap is empty."]);
        let delay = Duration::from_secs(300);
        g.grow_back(now + delay - Duration::from_secs(1));
        assert_eq!(g.world.tile(spot), Tile::FishTrap);
        g.grow_back(now + delay);
        assert_eq!(g.world.tile(spot), Tile::FishTrapFull);
        // Pile pleine : elle reste pleine.
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Fish, MAX_STACK)];
        drain(&mut rx);
        interact(&mut g, now + delay);
        assert_eq!(log_texts(&drain(&mut rx)), ["Your bag is full of fish."]);
        assert_eq!(g.world.tile(spot), Tile::FishTrapFull);
        g.players.get_mut(&1).unwrap().inventory.clear();
        let emptied = now + delay * 2;
        interact(&mut g, emptied);
        assert_eq!(log_texts(&drain(&mut rx)), ["You empty the trap: 1 fish."]);
        assert_eq!((g.world.tile(spot), &g.players[&1].inventory), (Tile::FishTrap, &vec![(Item::Fish, 1)]));
        g.grow_back(emptied + delay - Duration::from_secs(1));
        assert_eq!(g.world.tile(spot), Tile::FishTrap);
        g.grow_back(emptied + delay);
        assert_eq!(g.world.tile(spot), Tile::FishTrapFull);
    }

    #[test]
    fn a_broken_fish_trap_gives_the_water_back() {
        let now = Instant::now();
        for (trap, item) in [(Tile::FishTrap, Item::Wood), (Tile::FishTrapFull, Item::Fish)] {
            let (mut g, _rx, spot) = placed_trap(now);
            g.world.set_tile(spot, trap);
            g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), now);
            assert_eq!((g.world.tile(spot), &g.players[&1].inventory), (Tile::Water, &vec![(item, 1)]));
        }
    }

    #[test]
    fn a_fish_trap_still_irrigates() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        let o = grass_field(&mut g);
        // Champ assez loin de toute eau naturelle.
        for y in -8..=8 {
            for x in -8..=8 {
                g.world.set_tile(Pos::new(o.x + x, o.y + y), Tile::Grass);
            }
        }
        assert!(!g.near_water(o));
        for trap in [Tile::FishTrap, Tile::FishTrapFull] {
            g.world.set_tile(Pos::new(o.x + 3, o.y), trap);
            assert!(g.near_water(o), "{trap:?}");
        }
    }

    #[test]
    fn break_bridge_gives_water_and_wood() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Bridge);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Water);
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 1)]);
    }

    #[test]
    fn build_path_on_grass_then_break_gives_gravel_and_stone() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 1)];
        let o = grass_field(&mut g);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Path)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Path);
        assert!(g.players[&1].inventory.is_empty());
        g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Gravel);
        assert_eq!(g.players[&1].inventory, vec![(Item::Stone, 1)]);
    }

    #[test]
    fn build_consumes_stone_and_sends_inventory() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 2)];
        let o = grass_field(&mut g);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Wall)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Wall);
        assert_eq!(g.players[&1].inventory, vec![(Item::Stone, 1)]);
        assert!(drain(&mut rx).contains(&ServerMsg::Inventory(vec![(Item::Stone, 1)])));
    }

    /// Alice, sac `inventory`, construit `tile` sur `ground` : sac et tuile obtenus, messages reçus.
    fn build_over(ground: Tile, inventory: Inventory, tile: Tile) -> (Inventory, Tile, Vec<ServerMsg>) {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = inventory;
        let o = grass_field(&mut g);
        let target = Pos::new(o.x + 1, o.y);
        g.world.set_tile(target, ground);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, tile)), now);
        (g.players[&1].inventory.clone(), g.world.tile(target), drain(&mut rx))
    }

    #[test]
    fn build_over_a_tile_gives_its_item_back() {
        let stone = vec![(Item::Stone, 1)];
        for ground in [Tile::OpenGate, Tile::OpenDoor, Tile::Bridge, Tile::Planks] {
            let (bag, tile, _) = build_over(ground, stone.clone(), Tile::Wall);
            assert_eq!((bag, tile), (vec![(Item::Wood, 1)], Tile::Wall), "{ground:?}");
        }
        // L'herbe ne rend rien.
        assert_eq!(build_over(Tile::Grass, stone, Tile::Wall).0, vec![]);
        // Même tuile par-dessus : stock inchangé.
        let wood = vec![(Item::Wood, 3)];
        assert_eq!(build_over(Tile::Planks, wood.clone(), Tile::Planks).0, wood);
    }

    #[test]
    fn build_over_a_tile_without_the_cost_changes_nothing() {
        let (bag, tile, _) = build_over(Tile::OpenGate, vec![], Tile::Wall);
        assert_eq!((bag, tile), (vec![], Tile::OpenGate));
    }

    #[test]
    fn build_over_a_tile_with_a_full_stack_loses_its_item() {
        let full = vec![(Item::Stone, 1), (Item::Wood, MAX_STACK)];
        let (bag, tile, msgs) = build_over(Tile::OpenGate, full, Tile::Wall);
        assert_eq!((bag, tile), (vec![(Item::Wood, MAX_STACK)], Tile::Wall));
        assert!(has_log(&msgs, "Your bag is full of wood."));
    }

    /// alice face à une ruche posée par elle à `now`, sur un terrain sans fleurs.
    fn built_hive(now: Instant) -> (Game, Receiver<ServerMsg>, Pos) {
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, 4), (Item::Flower, 1)];
        let o = grass_field(&mut g);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Hive)), now);
        let hive = Pos::new(o.x + 1, o.y);
        assert_eq!(g.world.tile(hive), Tile::Hive);
        assert!(g.players[&1].inventory.is_empty());
        drain(&mut rx);
        (g, rx, hive)
    }

    #[test]
    fn hive_fills_only_with_flowers_within_three_tiles() {
        for (dx, after, text) in [
            (3, Tile::HiveFull, "You collect 1 honey."),
            (4, Tile::Hive, "The bees need flowers within 3 tiles."),
        ] {
            let now = Instant::now();
            let (mut g, mut rx, hive) = built_hive(now);
            g.world.set_tile(Pos::new(hive.x + dx, hive.y - 3), Tile::Flowers);
            g.tick(now + Duration::from_secs(599));
            assert_eq!(g.world.tile(hive), Tile::Hive, "pas encore échue");
            g.tick(now + Duration::from_secs(600));
            assert_eq!(g.world.tile(hive), after, "fleur à {dx}");
            drain(&mut rx);
            g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now + Duration::from_secs(600));
            assert_eq!(log_texts(&drain(&mut rx)), [text]);
        }
    }

    #[test]
    fn busy_hive_fills_after_flowers_are_planted() {
        let now = Instant::now();
        let (mut g, mut rx, hive) = built_hive(now);
        let due = now + Duration::from_secs(600);
        g.tick(due);
        assert_eq!(g.regrow, [(due + REGROW_RETRY, hive)]);
        g.world.set_tile(Pos::new(hive.x, hive.y + 1), Tile::Flowers);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), due);
        assert_eq!(log_texts(&drain(&mut rx)), ["The hive is busy."]);
        g.tick(due + REGROW_RETRY);
        assert_eq!(g.world.tile(hive), Tile::HiveFull);
    }

    #[test]
    fn collecting_honey_empties_the_hive_and_restarts_the_delay() {
        let now = Instant::now();
        let (mut g, mut rx, hive) = built_hive(now);
        g.world.set_tile(Pos::new(hive.x, hive.y + 1), Tile::Flowers);
        let due = now + Duration::from_secs(600);
        g.tick(due);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), due);
        assert_eq!(g.world.tile(hive), Tile::Hive);
        assert_eq!(g.players[&1].inventory, [(Item::Honey, 1)]);
        assert_eq!(log_texts(&drain(&mut rx)), ["You collect 1 honey."]);
        assert_eq!(g.regrow, [(due + Duration::from_secs(600), hive)]);
    }

    #[test]
    fn full_honey_stack_leaves_the_hive_full() {
        let now = Instant::now();
        let (mut g, mut rx, hive) = built_hive(now);
        g.world.set_tile(hive, Tile::HiveFull);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Honey, MAX_STACK)];
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(g.world.tile(hive), Tile::HiveFull);
        assert_eq!(g.players[&1].inventory, [(Item::Honey, MAX_STACK)]);
        assert_eq!(log_texts(&drain(&mut rx)), ["Your bag is full of honey."]);
    }

    #[test]
    fn broken_hive_leaves_dirt_and_gives_its_drop() {
        for (tile, item) in [(Tile::Hive, Item::Wood), (Tile::HiveFull, Item::Honey)] {
            let now = Instant::now();
            let (mut g, _rx, hive) = built_hive(now);
            g.world.set_tile(hive, tile);
            g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), now);
            assert_eq!(g.world.tile(hive), Tile::Dirt);
            assert_eq!(g.players[&1].inventory, [(item, 1)]);
            assert!(g.regrow.is_empty(), "{tile:?}");
        }
    }

    #[test]
    fn build_bare_bush_costs_a_berry_and_schedules_regrow() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Berry, 1)];
        let o = grass_field(&mut g);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::BushEmpty)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::BushEmpty);
        assert!(g.players[&1].inventory.is_empty());
        assert_eq!(g.regrow.len(), 1);
    }

    #[test]
    fn build_wall_schedules_no_regrow() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 1)];
        grass_field(&mut g);
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Wall)), now);
        assert!(g.regrow.is_empty());
    }

    #[test]
    fn breaking_tall_grass_sometimes_gives_a_seed() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        for _ in 0..100 {
            break_east(&mut g, &mut rx, Tile::TallGrass, now);
        }
        let count = |item| g.players[&1].inventory.iter().find(|(i, _)| *i == item).map_or(0, |&(_, n)| n);
        assert_eq!(count(Item::Fiber), 100);
        assert!((15..=55).contains(&count(Item::Seed)), "{} graines", count(Item::Seed));
    }

    #[test]
    fn breaking_wheat_gives_wheat_and_a_seed() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        let logs = break_east(&mut g, &mut rx, Tile::Wheat, now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Dirt);
        assert_eq!(g.players[&1].inventory, vec![(Item::Wheat, 1), (Item::Seed, 1)]);
        assert_eq!(logs, ["You break the ripe wheat and get 1 wheat.", "You also find 1 seed."]);
    }

    #[test]
    fn bonus_and_drops_stacks_fill_up_independently() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Seed, MAX_STACK)];
        let logs = break_east(&mut g, &mut rx, Tile::Wheat, now);
        assert_eq!(logs, ["You break the ripe wheat and get 1 wheat.", "Your bag is full of seed."]);
        assert_eq!(g.players[&1].inventory, vec![(Item::Seed, MAX_STACK), (Item::Wheat, 1)]);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wheat, MAX_STACK)];
        let logs = break_east(&mut g, &mut rx, Tile::Wheat, now);
        assert_eq!(
            logs,
            ["You break the ripe wheat.", "Your bag is full of wheat.", "You also find 1 seed."]
        );
        assert_eq!(g.players[&1].inventory, vec![(Item::Wheat, MAX_STACK), (Item::Seed, 1)]);
    }

    #[test]
    fn sprout_needs_grass_or_dirt() {
        let seed = vec![(Item::Seed, 1)];
        for ground in [Tile::Sand, Tile::Planks, Tile::Water] {
            let (bag, tile, msgs) = build_over(ground, seed.clone(), Tile::Sprout);
            assert_eq!((bag, tile), (seed.clone(), ground), "{ground:?}");
            assert!(has_log(&msgs, "Seeds need grass, dirt or sand near water."), "{ground:?} {msgs:?}");
        }
        for ground in [Tile::Grass, Tile::Dirt] {
            let (bag, tile, _) = build_over(ground, seed.clone(), Tile::Sprout);
            assert_eq!((bag, tile), (vec![], Tile::Sprout), "{ground:?}");
        }
        // Sur des hautes herbes : semée, et la fibre de la tuile remplacée est rendue (pas la graine bonus).
        let (bag, tile, _) = build_over(Tile::TallGrass, seed, Tile::Sprout);
        assert_eq!((bag, tile), (vec![(Item::Fiber, 1)], Tile::Sprout));
    }

    #[test]
    fn sprout_on_an_occupied_tile_keeps_the_generic_refusal() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Seed, 1)];
        let o = grass_field(&mut g);
        g.insert_animal(Species::Cow, Pos::new(o.x + 1, o.y), None, false, now).unwrap();
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Sprout)), now);
        assert_eq!(g.players[&1].inventory, vec![(Item::Seed, 1)]);
        assert!(has_log(&drain(&mut rx), "You can't build there."));
    }

    /// `first` posé à l'est d'alice à t0 (échéance planifiée), cassé à t0+500 s puis semé : seule compte
    /// l'échéance du semis.
    fn sown_again_ripens_from_the_new_deadline(first: Tile) {
        let now = Instant::now();
        let later = |secs| now + Duration::from_secs(secs);
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Seed, 1)];
        let o = grass_field(&mut g);
        let pos = Pos::new(o.x + 1, o.y);
        g.world.set_tile(pos, first);
        g.schedule_regrow(pos, now);
        g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), later(500));
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Sprout)), later(500));
        drain(&mut rx);
        g.tick(later(601));
        assert_eq!(g.world.tile(pos), Tile::Sprout, "{first:?}");
        g.tick(later(1101));
        assert_eq!(g.world.tile(pos), Tile::Wheat, "{first:?}");
        assert!(g.regrow.is_empty());
    }

    #[test]
    fn sprout_sown_again_ripens_from_the_new_deadline() {
        sown_again_ripens_from_the_new_deadline(Tile::Sprout);
    }

    #[test]
    fn sprout_sown_after_a_stump_ripens_from_the_new_deadline() {
        sown_again_ripens_from_the_new_deadline(Tile::Stump);
    }

    #[test]
    fn sprout_on_sand_needs_water_within_three_tiles() {
        for (dx, planted) in [(3, true), (4, false)] {
            let now = Instant::now();
            let mut g = Game::new(World::new(5));
            let mut rx = join_rx(&mut g, 1, "alice", now);
            g.clear_animals();
            g.players.get_mut(&1).unwrap().inventory = vec![(Item::Seed, 1)];
            let o = grass_field(&mut g);
            let target = Pos::new(o.x + 1, o.y);
            g.world.set_tile(target, Tile::Sand);
            g.world.set_tile(Pos::new(target.x + dx, target.y), Tile::Water);
            drain(&mut rx);
            g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Sprout)), now);
            if !planted {
                assert_eq!(g.world.tile(target), Tile::Sand);
                assert_eq!(g.players[&1].inventory, vec![(Item::Seed, 1)], "graine gardée");
                assert!(has_log(&drain(&mut rx), "Seeds need grass, dirt or sand near water."));
                continue;
            }
            assert!(!g.players[&1].inventory.iter().any(|&(i, _)| i == Item::Seed));
            g.tick(now + Duration::from_secs(299));
            assert_eq!(g.world.tile(target), Tile::Sprout);
            g.tick(now + Duration::from_secs(300));
            assert_eq!(g.world.tile(target), Tile::Wheat);
        }
    }

    /// Alice sème à l'est d'elle, avec `water` (tuile, décalage depuis la pousse) : la pousse ne doit pas
    /// être mûre à `secs - 1` ; renvoie la tuile à `secs`.
    fn sprout_after(water: Option<(Tile, i32, i32)>, secs: u64) -> Tile {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Seed, 1)];
        let o = grass_field(&mut g);
        let sprout = Pos::new(o.x + 1, o.y);
        if let Some((tile, dx, dy)) = water {
            g.world.set_tile(Pos::new(sprout.x + dx, sprout.y + dy), tile);
        }
        drain(&mut rx);
        g.event(Event::Msg(1, ClientMsg::Build(Dir::East, Tile::Sprout)), now);
        g.tick(now + Duration::from_secs(secs - 1));
        assert_eq!(g.world.tile(sprout), Tile::Sprout, "trop tôt : {water:?}");
        g.tick(now + Duration::from_secs(secs));
        g.world.tile(sprout)
    }

    #[test]
    fn sprout_ripens_twice_as_fast_near_water() {
        assert_eq!(sprout_after(None, 600), Tile::Wheat);
        assert_eq!(sprout_after(Some((Tile::Water, 3, 0)), 300), Tile::Wheat);
        assert_eq!(sprout_after(Some((Tile::DeepWater, -3, -3)), 300), Tile::Wheat);
        assert_eq!(sprout_after(Some((Tile::Water, 4, 0)), 300), Tile::Sprout);
        assert_eq!(sprout_after(Some((Tile::Water, 0, 4)), 300), Tile::Sprout);
    }

    #[test]
    fn full_stack_loses_the_item() {
        let mut inv: Inventory = vec![(Item::Stone, 5), (Item::Wood, MAX_STACK - 1)];
        assert!(add_item(&mut inv, Item::Wood));
        assert!(!add_item(&mut inv, Item::Wood));
        assert_eq!(inv, vec![(Item::Stone, 5), (Item::Wood, MAX_STACK)]);

        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, MAX_STACK)];
        let logs = break_east(&mut g, &mut rx, Tile::Tree, now);
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, MAX_STACK)]);
        assert!(logs.contains(&"Your bag is full of wood.".to_string()), "{logs:?}");
        assert_eq!(g.world.tile(Pos::new(g.players[&1].pos.x + 1, g.players[&1].pos.y)), Tile::Stump);
    }

    #[test]
    fn inventory_survives_leave_and_join() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 3), (Item::Wood, 2)];
        g.event(Event::Leave(1), now);
        assert!(g.players.is_empty());
        join(&mut g, 2, "alice", now);
        assert_eq!(g.players[&2].inventory, vec![(Item::Stone, 3), (Item::Wood, 2)]);
        assert!(g.offline.is_empty());
    }

    #[test]
    fn inventory_survives_session_replacement() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Fiber, 4)];
        join(&mut g, 2, "alice", now);
        assert_eq!(g.players[&2].inventory, vec![(Item::Fiber, 4)]);
    }

    #[test]
    fn home_survives_leave_join_and_session_replacement() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        let h = Pos::new(12, -3);
        g.players.get_mut(&1).unwrap().home = Some(h);
        g.event(Event::Leave(1), now);
        assert_eq!(g.offline["alice"].3, Some(h));
        join(&mut g, 2, "alice", now);
        assert_eq!(g.players[&2].home, Some(h));
        join(&mut g, 3, "alice", now);
        assert_eq!(g.players[&3].home, Some(h));
    }

    #[test]
    fn walled_spawn_does_not_trap_new_player() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let spawn = g.world.spawn_point();
        g.world.set_tile(spawn, Tile::Wall);
        join(&mut g, 1, "bob", now);
        let pos = g.players[&1].pos;
        assert_ne!(pos, spawn);
        assert!(g.world.tile(pos).def().walkable);
    }

    /// Alice sur une prairie, un cactus à l'est ; renvoie sa position et sa file de réception vidée.
    fn cactus_setup(g: &mut Game, now: Instant) -> (Pos, Receiver<ServerMsg>) {
        let mut rx = join_rx(g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(g);
        g.world.set_tile(Pos::new(o.x + 1, o.y), Tile::Cactus);
        drain(&mut rx);
        (o, rx)
    }

    fn bump_east(g: &mut Game, now: Instant) {
        g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now);
    }

    fn healths(msgs: &[ServerMsg]) -> Vec<u8> {
        msgs.iter().filter_map(|m| if let ServerMsg::Health(hp) = m { Some(*hp) } else { None }).collect()
    }

    #[test]
    fn health_sent_after_inventory_on_join() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let msgs = drain(&mut join_rx(&mut g, 1, "alice", now));
        let inv = msgs.iter().position(|m| matches!(m, ServerMsg::Inventory(_))).unwrap();
        assert_eq!(msgs[inv + 1], ServerMsg::Health(MAX_HP));
    }

    #[test]
    fn cactus_stings_one_hp() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, mut rx) = cactus_setup(&mut g, now);
        bump_east(&mut g, now);
        assert_eq!(g.players[&1].hp, MAX_HP - 1);
        assert_eq!(g.players[&1].pos, o);
        let msgs = drain(&mut rx);
        assert_eq!(healths(&msgs), [MAX_HP - 1]);
        assert_eq!(log_texts(&msgs), ["Ouch! The cactus stings."]);
        assert!(msgs.contains(&ServerMsg::Effect { pos: o, effect: Effect::Dust }));
    }

    #[test]
    fn hurt_has_a_cooldown() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut rx) = cactus_setup(&mut g, now);
        bump_east(&mut g, now);
        drain(&mut rx);
        bump_east(&mut g, now + Duration::from_millis(999));
        assert_eq!(g.players[&1].hp, MAX_HP - 1);
        assert!(drain(&mut rx).is_empty(), "ni message ni effet pendant l'invulnérabilité");
        bump_east(&mut g, now + HURT_COOLDOWN);
        assert_eq!(g.players[&1].hp, MAX_HP - 2);
    }

    #[test]
    fn a_shield_softens_each_hit_without_stacking() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        for (shields, damage, lost) in [(0, 2, 2), (1, 2, 1), (1, 1, 1), (0, 3, 3), (1, 3, 2), (2, 3, 2)] {
            let p = g.players.get_mut(&1).unwrap();
            p.inventory = if shields == 0 { vec![] } else { vec![(Item::Shield, shields)] };
            p.hp = MAX_HP;
            p.last_hurt = None;
            assert!(g.hurt(1, damage, now, &[]));
            assert_eq!(g.players[&1].hp, MAX_HP - lost, "{shields} bouclier(s), coup de {damage}");
        }
    }

    #[test]
    fn the_stoneplate_softens_more_and_does_not_stack_with_a_shield() {
        let both = vec![(Item::Shield, 1), (Item::Stoneplate, 1)];
        for (bag, bite, lost) in
            [(vec![(Item::Stoneplate, 1)], 4, 2), (vec![(Item::Stoneplate, 1)], 3, 1), (both, 4, 2)]
        {
            let now = Instant::now();
            let mut g = Game::new(World::new(5));
            join(&mut g, 1, "alice", now);
            g.players.get_mut(&1).unwrap().inventory = bag;
            g.hurt(1, bite, now, &[]);
            assert_eq!(g.players[&1].hp, MAX_HP - lost);
        }
    }

    #[test]
    fn hurt_wakes_the_sleeper() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.players.get_mut(&1).unwrap().asleep = true;
        assert!(g.hurt(1, 3, now, &[]));
        assert_eq!(g.players[&1].hp, MAX_HP - 3);
        assert!(!g.players[&1].asleep);
        assert!(!g.hurt(1, 3, now, &[]), "invulnérable après un coup");
        assert!(!g.hurt(99, 3, now, &[]), "joueur inconnu");
    }

    #[test]
    fn health_regenerates_every_ten_seconds_up_to_max() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rx = join_rx(&mut g, 1, "alice", now);
        g.clear_animals();
        g.hurt(1, 2, now, &[]);
        drain(&mut rx);
        let ms = Duration::from_millis;
        for (at, hp, sent) in [
            (ms(9_999), MAX_HP - 2, vec![]),
            (HEAL_EVERY, MAX_HP - 1, vec![MAX_HP - 1]),
            (ms(19_999), MAX_HP - 1, vec![]),
            (HEAL_EVERY * 2, MAX_HP, vec![MAX_HP]),
            (HEAL_EVERY * 3, MAX_HP, vec![]),
        ] {
            g.tick(now + at);
            assert_eq!(g.players[&1].hp, hp, "à {at:?}");
            assert_eq!(healths(&drain(&mut rx)), sent, "à {at:?}");
        }
    }

    #[test]
    fn amulet_halves_the_regeneration_delay_and_does_not_stack() {
        let cases = [
            (vec![], HEAL_EVERY),
            (vec![(Item::Amulet, 1)], AMULET_HEAL_EVERY),
            (vec![(Item::Amulet, 2)], AMULET_HEAL_EVERY),
        ];
        for (bag, every) in cases {
            let now = Instant::now();
            let mut g = Game::new(World::new(5));
            let _rx = join_rx(&mut g, 1, "alice", now);
            g.clear_animals();
            g.players.get_mut(&1).unwrap().inventory = bag.clone();
            g.hurt(1, 2, now, &[]);
            let early = Duration::from_millis(1);
            // Après le coup, puis entre deux PV.
            for (at, hp) in [
                (every - early, MAX_HP - 2),
                (every, MAX_HP - 1),
                (every * 2 - early, MAX_HP - 1),
                (every * 2, MAX_HP),
            ] {
                g.tick(now + at);
                assert_eq!(g.players[&1].hp, hp, "{bag:?} à {at:?}");
            }
        }
    }

    #[test]
    fn passing_out_wakes_at_home_with_full_health_and_bag() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, mut rx) = cactus_setup(&mut g, now);
        let mut bob = join_rx(&mut g, 2, "bob", now);
        let home = Pos::new(o.x - 3, o.y);
        let p = g.players.get_mut(&1).unwrap();
        p.home = Some(home);
        p.hp = 1;
        p.inventory = vec![(Item::Wood, 2)];
        drain(&mut rx);
        drain(&mut bob);
        bump_east(&mut g, now);
        let p = &g.players[&1];
        assert_eq!((p.pos, p.back, p.hp), (home, Some(o), MAX_HP));
        assert_eq!(p.inventory, vec![(Item::Wood, 2)]);
        let msgs = drain(&mut rx);
        assert_eq!(healths(&msgs), [0, MAX_HP]);
        let text = "alice passes out and wakes up at home.";
        assert!(log_texts(&msgs).contains(&text));
        assert!(log_texts(&drain(&mut bob)).contains(&text));
    }

    #[test]
    fn passing_out_without_home_goes_to_spawn() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        let spawn = g.world.spawn_point();
        let away = Pos::new(spawn.x + 20, spawn.y);
        g.players.get_mut(&1).unwrap().pos = away;
        assert!(g.hurt(1, u8::MAX, now, &[]));
        let p = &g.players[&1];
        assert_eq!((p.pos, p.back, p.hp), (spawn, Some(away), MAX_HP));
    }

    #[test]
    fn passing_out_with_taken_home_lands_on_a_free_tile() {
        for by_player in [true, false] {
            let now = Instant::now();
            let mut g = Game::new(World::new(5));
            join(&mut g, 1, "alice", now);
            join(&mut g, 2, "bob", now);
            g.clear_animals();
            let o = grass_field(&mut g);
            let home = Pos::new(o.x + 3, o.y);
            g.players.get_mut(&1).unwrap().home = Some(home);
            if by_player {
                g.players.get_mut(&2).unwrap().pos = home;
            } else {
                g.insert_animal(Species::Cow, home, None, false, now).unwrap();
            }
            g.hurt(1, MAX_HP, now, &[]);
            assert_eq!(g.players[&1].pos.dist(home), 1, "home pris par un joueur : {by_player}");
        }
    }

    #[test]
    fn passing_out_on_own_home_stays_there() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(&mut g);
        g.players.get_mut(&1).unwrap().home = Some(o);
        g.hurt(1, MAX_HP, now, &[]);
        assert_eq!(g.players[&1].pos, o);
    }

    #[test]
    fn fatal_hit_is_told_before_passing_out() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut rx) = cactus_setup(&mut g, now);
        g.players.get_mut(&1).unwrap().hp = 1;
        bump_east(&mut g, now);
        let out = "alice passes out and wakes up at the spawn point.";
        assert_eq!(log_texts(&drain(&mut rx)), ["Ouch! The cactus stings.", out]);

        let mut g = Game::new(World::new(5));
        let (_, mut alice, mut bob) = throw_setup(&mut g, 3, vec![(Item::Stone, 2)], now);
        g.players.get_mut(&2).unwrap().hp = 1;
        throw_east(&mut g, now);
        let out = "bob passes out and wakes up at the spawn point.";
        assert_eq!(log_texts(&drain(&mut alice)), ["You hit bob with a stone.", out]);
        assert_eq!(log_texts(&drain(&mut bob)), ["alice hits you with a stone.", out]);
    }

    #[test]
    fn hit_during_invulnerability_is_not_told() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut rx) = cactus_setup(&mut g, now);
        g.hurt(1, 1, now, &[]);
        drain(&mut rx);
        bump_east(&mut g, now);
        assert!(log_texts(&drain(&mut rx)).is_empty());
    }

    #[test]
    fn passing_out_with_walled_home_lands_next_to_it() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        let o = grass_field(&mut g);
        let home = Pos::new(o.x + 3, o.y);
        g.world.set_tile(home, Tile::Wall);
        g.players.get_mut(&1).unwrap().home = Some(home);
        g.hurt(1, MAX_HP, now, &[]);
        let pos = g.players[&1].pos;
        assert_ne!(pos, home);
        assert!(g.world.tile(pos).def().walkable);
        assert!((pos.x - home.x).abs() <= 1 && (pos.y - home.y).abs() <= 1);
    }

    #[test]
    fn breaking_a_cactus_does_not_hurt() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, mut rx) = cactus_setup(&mut g, now);
        g.event(Event::Msg(1, ClientMsg::Break(Dir::East)), now);
        assert_eq!(g.world.tile(Pos::new(o.x + 1, o.y)), Tile::Sand);
        assert_eq!(g.players[&1].hp, MAX_HP);
        assert!(healths(&drain(&mut rx)).is_empty());
    }

    #[test]
    fn health_survives_session_replacement() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.hurt(1, 4, now, &[]);
        let msgs = drain(&mut join_rx(&mut g, 2, "alice", now));
        assert_eq!(g.players[&2].hp, MAX_HP - 4);
        assert_eq!(healths(&msgs), [MAX_HP - 4]);
    }

    /// Alice (avec `inventory`) sur une prairie dégagée, bob à `dist` tuiles à l'est ; renvoie la
    /// position d'alice et les files de réception vidées.
    fn throw_setup(
        g: &mut Game,
        dist: i32,
        inventory: Inventory,
        now: Instant,
    ) -> (Pos, Receiver<ServerMsg>, Receiver<ServerMsg>) {
        let mut alice = join_rx(g, 1, "alice", now);
        let mut bob = join_rx(g, 2, "bob", now);
        g.clear_animals();
        let o = grass_field(g);
        g.players.get_mut(&1).unwrap().inventory = inventory;
        g.players.get_mut(&2).unwrap().pos = Pos::new(o.x + dist, o.y);
        drain(&mut alice);
        drain(&mut bob);
        (o, alice, bob)
    }

    fn throw_east(g: &mut Game, now: Instant) {
        g.event(Event::Msg(1, ClientMsg::Throw(Dir::East)), now);
    }

    fn dusts(msgs: &[ServerMsg]) -> Vec<Pos> {
        msgs.iter()
            .filter_map(|m| match m {
                ServerMsg::Effect { pos, effect: Effect::Dust } => Some(*pos),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn throw_without_stone_is_refused() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut alice, mut bob) = throw_setup(&mut g, 2, vec![(Item::Wood, 1)], now);
        throw_east(&mut g, now);
        let msgs = drain(&mut alice);
        assert_eq!(log_texts(&msgs), ["You have no stone to throw."]);
        assert_eq!(msgs.len(), 1, "ni effet ni inventaire : {msgs:?}");
        assert!(drain(&mut bob).is_empty());
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 1)]);
        assert_eq!(g.players[&2].hp, MAX_HP);
    }

    #[test]
    fn thrown_stone_hurts_a_player_six_tiles_away() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, mut alice, mut bob) = throw_setup(&mut g, 6, vec![(Item::Stone, 2)], now);
        throw_east(&mut g, now);
        assert_eq!(g.players[&2].hp, MAX_HP - 2);
        assert_eq!(g.players[&1].facing, Dir::East);
        let msgs = drain(&mut alice);
        assert!(msgs.contains(&ServerMsg::Inventory(vec![(Item::Stone, 1)])));
        assert_eq!(log_texts(&msgs), ["You hit bob with a stone."]);
        assert!(dusts(&msgs).contains(&Pos::new(o.x + 6, o.y)));
        assert_eq!(log_texts(&drain(&mut bob)), ["alice hits you with a stone."]);
    }

    #[test]
    fn thrown_stone_falls_short_of_a_player_seven_tiles_away() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, mut alice, mut bob) = throw_setup(&mut g, 7, vec![(Item::Stone, 1)], now);
        throw_east(&mut g, now);
        assert_eq!(g.players[&2].hp, MAX_HP);
        assert!(g.players[&1].inventory.is_empty(), "l'objet est perdu");
        let msgs = drain(&mut alice);
        assert_eq!(log_texts(&msgs), ["Your stone hits nothing."]);
        assert_eq!(dusts(&msgs), [Pos::new(o.x + 6, o.y)]);
        assert!(log_texts(&drain(&mut bob)).is_empty());
    }

    /// Alice, avec `bag`, tire une flèche sur bob à `dist` tuiles à l'est, sur une bande d'herbe.
    fn shoot_bob(dist: i32, bag: Inventory, bob_bag: Inventory) -> (Game, Vec<String>) {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, mut alice, _bob) = throw_setup(&mut g, dist, bag, now);
        for x in 0..=ARROW_RANGE + 2 {
            g.world.set_tile(Pos::new(o.x + x, o.y), Tile::Grass);
        }
        let p = g.players.get_mut(&1).unwrap();
        (p.throw_item, p.away, p.asleep) = (Item::Arrow, true, true);
        g.players.get_mut(&2).unwrap().inventory = bob_bag;
        throw_east(&mut g, now);
        let texts = log_texts(&drain(&mut alice)).iter().map(|t| t.to_string()).collect();
        (g, texts)
    }

    #[test]
    fn an_arrow_flies_twelve_tiles() {
        let bag = || vec![(Item::Bow, 1), (Item::Arrow, 2)];
        let (g, texts) = shoot_bob(ARROW_RANGE, bag(), vec![]);
        assert_eq!(g.players[&2].hp, MAX_HP - 3);
        assert_eq!(g.players[&1].inventory, [(Item::Bow, 1), (Item::Arrow, 1)]);
        assert!(!g.players[&1].away && !g.players[&1].asleep);
        assert!(texts.contains(&"You hit bob with an arrow.".to_string()), "{texts:?}");
        let (g, texts) = shoot_bob(ARROW_RANGE + 1, bag(), vec![]);
        assert_eq!(g.players[&2].hp, MAX_HP);
        assert!(texts.contains(&"Your arrow hits nothing.".to_string()), "{texts:?}");
        let (g, _) = shoot_bob(3, bag(), vec![(Item::Shield, 1)]);
        assert_eq!(g.players[&2].hp, MAX_HP - 2);
    }

    #[test]
    fn an_arrow_without_a_bow_stays_in_the_bag() {
        let (g, texts) = shoot_bob(3, vec![(Item::Arrow, 2)], vec![]);
        assert_eq!(texts, ["You need a bow to shoot arrows."]);
        assert_eq!(g.players[&1].inventory, [(Item::Arrow, 2)]);
        assert!(g.players[&1].away && g.players[&1].asleep);
        assert_eq!(g.players[&2].hp, MAX_HP);
    }

    #[test]
    fn an_arrow_takes_three_hp_from_a_guardian() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (guardian, _, mut rx) = throw_at_animal(&mut g, Species::Guardian, Item::Arrow, now);
        g.players.get_mut(&1).unwrap().inventory.push((Item::Bow, 1));
        throw_east(&mut g, now);
        assert_eq!(g.animals()[&guardian].hp, 13);
        assert_eq!(log_texts(&drain(&mut rx)), ["Your arrow chips the guardian (13/16)."]);
    }

    #[test]
    fn wall_stops_a_throw_but_water_does_not() {
        let now = Instant::now();
        for (tile, hp) in [(Tile::Wall, MAX_HP), (Tile::Water, MAX_HP - 2), (Tile::DeepWater, MAX_HP - 2)] {
            let mut g = Game::new(World::new(5));
            let (o, mut alice, _bob) = throw_setup(&mut g, 4, vec![(Item::Stone, 1)], now);
            let between = Pos::new(o.x + 2, o.y);
            g.world.set_tile(between, tile);
            throw_east(&mut g, now);
            assert_eq!(g.players[&2].hp, hp, "{tile:?}");
            if tile == Tile::Wall {
                let msgs = drain(&mut alice);
                assert_eq!(log_texts(&msgs), ["Your stone hits nothing."]);
                assert_eq!(dusts(&msgs), [between]);
            }
        }
    }

    #[test]
    fn thrown_stone_misses_an_invulnerable_player() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut alice, mut bob) = throw_setup(&mut g, 3, vec![(Item::Stone, 1)], now);
        g.hurt(2, 1, now, &[]);
        drain(&mut alice);
        drain(&mut bob);
        throw_east(&mut g, now);
        assert_eq!(g.players[&2].hp, MAX_HP - 1);
        assert!(g.players[&1].inventory.is_empty());
        assert_eq!(log_texts(&drain(&mut alice)), ["Your stone misses bob."]);
        assert!(log_texts(&drain(&mut bob)).is_empty());
    }

    #[test]
    fn thrown_stone_knocking_out_raises_dust_where_it_landed() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, mut alice, mut bob) = throw_setup(&mut g, 3, vec![(Item::Stone, 1)], now);
        let (spot, home) = (Pos::new(o.x + 3, o.y), Pos::new(o.x - 3, o.y));
        let p = g.players.get_mut(&2).unwrap();
        p.home = Some(home);
        p.hp = 2;
        throw_east(&mut g, now);
        assert_eq!((g.players[&2].pos, g.players[&2].hp), (home, MAX_HP));
        let msgs = drain(&mut alice);
        assert!(dusts(&msgs).iter().all(|&p| p == spot), "{msgs:?}");
        let out = "bob passes out and wakes up at home.";
        assert_eq!(log_texts(&msgs), ["You hit bob with a stone.", out]);
        let msgs = drain(&mut bob);
        assert!(dusts(&msgs).contains(&spot));
        assert_eq!(log_texts(&msgs), ["alice hits you with a stone.", out]);
    }

    #[test]
    fn thrown_berry_lands_in_the_receivers_bag() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut alice, mut bob) = throw_setup(&mut g, 3, vec![(Item::Berry, 1)], now);
        g.players.get_mut(&1).unwrap().throw_item = Item::Berry;
        throw_east(&mut g, now);
        assert!(g.players[&1].inventory.is_empty());
        assert_eq!(g.players[&2].inventory, vec![(Item::Berry, 1)]);
        assert_eq!(g.players[&2].hp, MAX_HP);
        assert_eq!(log_texts(&drain(&mut alice)), ["You toss a berry to bob."]);
        let msgs = drain(&mut bob);
        assert!(msgs.contains(&ServerMsg::Inventory(vec![(Item::Berry, 1)])));
        assert_eq!(log_texts(&msgs), ["alice tosses you a berry."]);
    }

    #[test]
    fn throw_messages_use_the_right_article() {
        for (item, sent, received) in [
            (Item::Egg, "You toss an egg to bob.", "alice tosses you an egg."),
            (Item::Stone, "You hit bob with a stone.", "alice hits you with a stone."),
        ] {
            let now = Instant::now();
            let mut g = Game::new(World::new(5));
            let (_, mut alice, mut bob) = throw_setup(&mut g, 3, vec![(item, 1)], now);
            g.players.get_mut(&1).unwrap().throw_item = item;
            throw_east(&mut g, now);
            assert_eq!(log_texts(&drain(&mut alice)), [sent]);
            assert_eq!(log_texts(&drain(&mut bob)), [received]);
        }
    }

    #[test]
    fn thrown_berry_is_lost_on_a_full_stack() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut alice, mut bob) = throw_setup(&mut g, 3, vec![(Item::Berry, 1)], now);
        g.players.get_mut(&1).unwrap().throw_item = Item::Berry;
        g.players.get_mut(&2).unwrap().inventory = vec![(Item::Berry, MAX_STACK)];
        throw_east(&mut g, now);
        assert!(g.players[&1].inventory.is_empty());
        assert_eq!(g.players[&2].inventory, vec![(Item::Berry, MAX_STACK)]);
        assert_eq!(log_texts(&drain(&mut alice)), ["bob's bag is full."]);
        assert!(drain(&mut bob).iter().all(|m| matches!(m, ServerMsg::Effect { .. })));
    }

    /// Alice (avec 1 `item`, choisi pour le lancer) et un `species` à 2 tuiles à l'est.
    fn throw_at_animal(
        g: &mut Game,
        species: Species,
        item: Item,
        now: Instant,
    ) -> (EntityId, Pos, Receiver<ServerMsg>) {
        let mut rx = join_rx(g, 1, "alice", now);
        g.clear_animals();
        let o = grass_field(g);
        let pos = Pos::new(o.x + 2, o.y);
        let id = g.insert_animal(species, pos, None, false, now).unwrap();
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = vec![(item, 1)];
        p.throw_item = item;
        drain(&mut rx);
        (id, pos, rx)
    }

    #[test]
    fn thrown_food_feeds_the_animal() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (cow, pos, mut rx) = throw_at_animal(&mut g, Species::Cow, Item::Flower, now);
        throw_east(&mut g, now);
        assert_eq!(g.animals()[&cow].fed_until, Some(now + crate::ai::FED_FOR));
        assert!(g.players[&1].inventory.is_empty());
        let msgs = drain(&mut rx);
        assert_eq!(log_texts(&msgs), ["The cow eats the flower."]);
        let last = msgs.iter().rev().find_map(|m| match m {
            ServerMsg::Effect { pos, effect } => Some((*pos, *effect)),
            _ => None,
        });
        assert_eq!(last, Some((pos, Effect::Heart)), "le coeur recouvre la poussière");
    }

    #[test]
    fn thrown_item_that_cannot_be_eaten_only_hits() {
        let now = Instant::now();
        for (item, fed) in [(Item::Stone, false), (Item::Flower, true)] {
            let mut g = Game::new(World::new(5));
            let (cow, _, mut rx) = throw_at_animal(&mut g, Species::Cow, item, now);
            let until = fed.then(|| now + Duration::from_secs(1));
            g.animal_mut(cow).fed_until = until;
            throw_east(&mut g, now);
            assert_eq!(g.animals()[&cow].fed_until, until);
            assert!(g.players[&1].inventory.is_empty());
            let msgs = drain(&mut rx);
            assert_eq!(log_texts(&msgs), [format!("Your {} hits the cow.", item.def().name)]);
            assert!(!msgs.iter().any(|m| matches!(m, ServerMsg::Effect { effect: Effect::Heart, .. })));
        }
    }

    #[test]
    fn thrown_stone_keeps_the_name_of_a_named_animal() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (cow, _, mut rx) = throw_at_animal(&mut g, Species::Cow, Item::Stone, now);
        g.animal_mut(cow).name = Some("Rose".into());
        throw_east(&mut g, now);
        assert_eq!(log_texts(&drain(&mut rx)), ["Your stone hits Rose."]);
    }

    #[test]
    fn thrown_stone_scares_a_wild_animal_at_once() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (cow, _, _rx) = throw_at_animal(&mut g, Species::Cow, Item::Stone, now);
        g.animal_mut(cow).next_step = now + Duration::from_secs(5);
        throw_east(&mut g, now);
        let a = &g.animals()[&cow];
        assert_eq!((a.scared_until, a.next_step), (Some(now + crate::ai::SCARED_FOR), now));
    }

    #[test]
    fn thrown_berry_does_not_scare() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (cow, _, _rx) = throw_at_animal(&mut g, Species::Cow, Item::Berry, now);
        throw_east(&mut g, now);
        assert_eq!(g.animals()[&cow].scared_until, None);
    }

    #[test]
    fn tamed_animal_dodges_a_stone() {
        for (owner, name, text) in
            [("alice", Some("Rex"), "Rex dodges the stone."), ("bob", None, "The dog dodges the stone.")]
        {
            let now = Instant::now();
            let mut g = Game::new(World::new(5));
            let (dog, _, mut rx) = throw_at_animal(&mut g, Species::Dog, Item::Stone, now);
            let next = now + Duration::from_secs(5);
            let a = g.animal_mut(dog);
            a.tamed_by = Some(owner.into());
            a.name = name.map(Into::into);
            a.next_step = next;
            throw_east(&mut g, now);
            let a = &g.animals()[&dog];
            assert_eq!((a.scared_until, a.next_step), (None, next));
            assert_eq!(log_texts(&drain(&mut rx)), [text]);
        }
    }

    /// Lance `n` pierres vers l'est avec `conn`, chacune après le délai de la précédente.
    fn stone_volley(g: &mut Game, conn: ConnId, from: Instant, n: u32) {
        for i in 0..n {
            g.event(Event::Msg(conn, ClientMsg::Throw(Dir::East)), from + THROW_COOLDOWN * i);
        }
    }

    #[test]
    fn seven_stones_do_not_destroy_the_guardian() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (guardian, _, mut rx) = throw_at_animal(&mut g, Species::Guardian, Item::Stone, now);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 7)];
        stone_volley(&mut g, 1, now, 7);
        let a = &g.animals()[&guardian];
        assert_eq!((a.hp, a.scared_until), (2, None));
        let msgs = drain(&mut rx);
        assert_eq!(log_texts(&msgs)[0], "Your stone chips the guardian (14/16).");
        assert_eq!(log_texts(&msgs)[6], "Your stone chips the guardian (2/16).");
    }

    #[test]
    fn eighth_stone_destroys_the_guardian_and_pays_both_players() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (guardian, pos, mut alice) = throw_at_animal(&mut g, Species::Guardian, Item::Stone, now);
        let mut bob = join_rx(&mut g, 2, "bob", now);
        let o = g.players[&1].pos;
        let p = g.players.get_mut(&2).unwrap();
        (p.pos, p.inventory) = (o, vec![(Item::Stone, 1)]);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 7)];
        stone_volley(&mut g, 1, now, 7);
        drain(&mut alice);
        drain(&mut bob);
        stone_volley(&mut g, 2, now, 1);
        assert!(!g.animals().contains_key(&guardian));
        g.assert_animal_index();
        for conn in [1, 2] {
            assert_eq!(g.players[&conn].inventory, [(Item::Iron, 2), (Item::Relic, 1)]);
        }
        let msgs = drain(&mut bob);
        assert!(dusts(&msgs).contains(&pos));
        assert!(
            msgs.iter()
                .any(|m| matches!(m, ServerMsg::Inventory(i) if *i == [(Item::Iron, 2), (Item::Relic, 1)]))
        );
        assert_eq!(
            log_texts(&msgs),
            [
                "Your stone chips the guardian (0/16).",
                "The guardian crumbles to dust.",
                "You find 2 iron and 1 relic in the rubble."
            ]
        );
        let expected = ["The guardian crumbles to dust.", "You find 2 iron and 1 relic in the rubble."];
        assert_eq!(log_texts(&drain(&mut alice)), expected);
    }

    #[test]
    fn colossus_loot_goes_to_awake_players_nearby_and_to_the_shooter() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (colossus, pos, _alice) = throw_at_animal(&mut g, Species::Colossus, Item::Arrow, now);
        g.animal_mut(colossus).hp = 1;
        for x in 0..=12 {
            g.world.set_tile(Pos::new(pos.x - x, pos.y), Tile::Grass);
        }
        // Alice tire de 12 tuiles, hors de portée du partage.
        let p = g.players.get_mut(&1).unwrap();
        (p.pos, p.inventory) = (Pos::new(pos.x - 12, pos.y), vec![(Item::Bow, 1), (Item::Arrow, 1)]);
        // (distance, absent, couché)
        let others = [(2, 10, false, false), (3, 11, false, false), (4, 3, true, false), (5, 3, false, true)];
        for (conn, dist, away, asleep) in others {
            join(&mut g, conn, &format!("p{conn}"), now);
            let p = g.players.get_mut(&conn).unwrap();
            (p.pos, p.away, p.asleep) = (Pos::new(pos.x, pos.y + dist), away, asleep);
        }
        throw_east(&mut g, now);
        assert!(!g.animals().contains_key(&colossus));
        let loot = [(Item::Stoneplate, 1), (Item::Relic, 3)];
        assert_eq!(g.players[&1].inventory, [(Item::Bow, 1), loot[0], loot[1]]);
        assert_eq!(g.players[&2].inventory, loot, "à 10 tuiles");
        for conn in 3..=5 {
            assert!(g.players[&conn].inventory.is_empty(), "p{conn}");
        }
    }

    #[test]
    fn guardian_rubble_respects_the_stacks() {
        for (iron, relic, text) in [
            (MAX_STACK - 1, 0, "You find 1 iron and 1 relic in the rubble."),
            (MAX_STACK, 0, "You find 1 relic in the rubble."),
            (0, MAX_STACK, "You find 2 iron in the rubble."),
            (MAX_STACK, MAX_STACK, "Your bag is full of iron."),
        ] {
            let now = Instant::now();
            let mut g = Game::new(World::new(5));
            let (guardian, _, mut rx) = throw_at_animal(&mut g, Species::Guardian, Item::Stone, now);
            g.animal_mut(guardian).hp = 1;
            let held = [(Item::Iron, iron), (Item::Relic, relic)];
            g.players.get_mut(&1).unwrap().inventory.extend(held.into_iter().filter(|&(_, n)| n > 0));
            throw_east(&mut g, now);
            let count = |item| g.players[&1].inventory.iter().find(|(i, _)| *i == item).map_or(0, |s| s.1);
            assert_eq!(count(Item::Iron), MAX_STACK.min(iron + 2));
            assert_eq!(count(Item::Relic), MAX_STACK.min(relic + 1));
            assert_eq!(log_texts(&drain(&mut rx)).last(), Some(&text));
        }
    }

    #[test]
    fn walking_into_a_guardian_only_faces_it() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (guardian, _, mut rx) = throw_at_animal(&mut g, Species::Guardian, Item::Stone, now);
        let o = g.players[&1].pos;
        g.move_animal(guardian, o.step(Dir::East));
        g.players.get_mut(&1).unwrap().facing = Dir::North;
        g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now);
        assert_eq!((g.players[&1].pos, g.players[&1].facing), (o, Dir::East));
        throw_east(&mut g, now);
        assert_eq!(log_texts(&drain(&mut rx)), ["Your stone chips the guardian (14/16)."]);
        // Déjà sur sa case : on peut en sortir.
        g.move_animal(guardian, o);
        g.try_move(1, Dir::West, now);
        assert_eq!(g.players[&1].pos, o.step(Dir::West));
    }

    #[test]
    fn walking_into_a_cow_goes_through() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (cow, _, _rx) = throw_at_animal(&mut g, Species::Cow, Item::Stone, now);
        let target = g.players[&1].pos.step(Dir::East);
        g.move_animal(cow, target);
        g.try_move(1, Dir::East, now);
        assert_eq!(g.players[&1].pos, target);
    }

    #[test]
    fn throwing_ends_away_and_sleep() {
        let now = Instant::now();
        for (away, texts) in [
            (true, vec!["* alice is back.", "Your stone chips the guardian (14/16)."]),
            (false, vec!["Your stone chips the guardian (14/16)."]),
        ] {
            let mut g = Game::new(World::new(5));
            let (guardian, _, mut alice) = throw_at_animal(&mut g, Species::Guardian, Item::Stone, now);
            let mut bob = join_rx(&mut g, 2, "bob", now);
            g.players.get_mut(&2).unwrap().pos = Pos::new(200, 200);
            let p = g.players.get_mut(&1).unwrap();
            (p.away, p.asleep) = (away, !away);
            drain(&mut alice);
            drain(&mut bob);
            throw_east(&mut g, now);
            let p = &g.players[&1];
            assert_eq!((p.away, p.asleep), (false, false));
            assert_eq!(log_texts(&drain(&mut alice)), texts);
            assert_eq!(has_log(&drain(&mut bob), "* alice is back."), away);
            // Le gardien, à 2 tuiles, prend le lanceur en chasse et le frappe.
            for i in 0..40 {
                crate::ai::step(&mut g, now + TICK * i);
            }
            assert!(g.players[&1].hp < MAX_HP);
            assert!(g.animals().contains_key(&guardian));
        }
    }

    #[test]
    fn refused_throw_keeps_away_and_sleep() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, _alice, _bob) = throw_setup(&mut g, 2, vec![], now);
        let p = g.players.get_mut(&1).unwrap();
        (p.away, p.asleep) = (true, true);
        throw_east(&mut g, now);
        assert_eq!((g.players[&1].away, g.players[&1].asleep), (true, true));
    }

    #[test]
    fn harmless_item_bounces_off_the_guardian() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (guardian, _, mut rx) = throw_at_animal(&mut g, Species::Guardian, Item::Berry, now);
        throw_east(&mut g, now);
        let a = &g.animals()[&guardian];
        assert_eq!((a.hp, a.scared_until, a.fed_until), (16, None, None));
        assert_eq!(log_texts(&drain(&mut rx)), ["Your berry bounces off the guardian."]);
    }

    #[test]
    fn throw_has_a_cooldown() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (_, mut alice, _bob) = throw_setup(&mut g, 3, vec![(Item::Stone, 3)], now);
        throw_east(&mut g, now);
        drain(&mut alice);
        throw_east(&mut g, now + Duration::from_millis(499));
        assert_eq!(g.players[&1].inventory, vec![(Item::Stone, 2)]);
        assert!(drain(&mut alice).is_empty(), "lancer ignoré sans message");
        throw_east(&mut g, now + THROW_COOLDOWN);
        assert_eq!(g.players[&1].inventory, vec![(Item::Stone, 1)]);
    }

    #[test]
    fn throw_applies_pending_move_first() {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (o, _alice, _bob) = throw_setup(&mut g, 8, vec![(Item::Stone, 1)], now);
        let ms = Duration::from_millis;
        g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now);
        g.event(Event::Msg(1, ClientMsg::Move(Dir::East)), now + ms(10));
        throw_east(&mut g, now + ms(20));
        assert_eq!(g.players[&1].pos, Pos::new(o.x + 2, o.y));
        assert_eq!(g.players[&2].hp, MAX_HP - 2, "bob est à 6 tuiles après le déplacement");
    }

    /// Alice seule dans la nuit, au centre d'un carré d'herbe de `biome` qui couvre la couronne d'apparition.
    fn prowl_setup(biome: Biome, now: Instant) -> (Game, Pos) {
        let mut g = Game::new(World::new(5));
        join(&mut g, 1, "alice", now);
        g.clear_animals();
        g.set_hour(21);
        let o = g.players[&1].pos;
        for y in -PROWL_DIST.1..=PROWL_DIST.1 {
            for x in -PROWL_DIST.1..=PROWL_DIST.1 {
                let p = Pos::new(o.x + x, o.y + y);
                g.world.set_tile(p, Tile::Grass);
                g.world.set_biome(p, biome);
            }
        }
        (g, o)
    }

    /// Joue `n` vérifications d'apparition, espacées de `PROWL_EVERY`.
    fn prowls(g: &mut Game, now: Instant, n: u32) {
        for i in 1..=n {
            g.prowl(now + PROWL_EVERY * i);
        }
    }

    #[test]
    fn wolf_appears_in_the_forest_at_night() {
        let now = Instant::now();
        let (mut g, o) = prowl_setup(Biome::Forest, now);
        prowls(&mut g, now, 1);
        assert_eq!(g.animals().len(), 1);
        let wolf = g.animals().values().next().unwrap();
        assert_eq!((wolf.species, wolf.tamed_by.as_deref()), (Species::Wolf, None));
        assert!((PROWL_DIST.0..=PROWL_DIST.1).contains(&wolf.pos().dist(o)), "{:?}", wolf.pos());
        g.assert_animal_index();
    }

    #[test]
    fn no_wolf_in_the_plains_by_day_or_for_a_sleeper() {
        let now = Instant::now();
        let (mut g, _) = prowl_setup(Biome::Plains, now);
        prowls(&mut g, now, 5);
        assert!(g.animals().is_empty(), "plaine");

        let (mut g, _) = prowl_setup(Biome::Forest, now);
        g.set_hour(12);
        prowls(&mut g, now, 5);
        assert!(g.animals().is_empty(), "jour");

        let (mut g, _) = prowl_setup(Biome::Forest, now);
        g.players.get_mut(&1).unwrap().asleep = true;
        prowls(&mut g, now, 5);
        assert!(g.animals().is_empty(), "joueur couché");

        let (mut g, _) = prowl_setup(Biome::Forest, now);
        g.players.get_mut(&1).unwrap().away = true;
        prowls(&mut g, now, 5);
        assert!(g.animals().is_empty(), "joueur absent");
    }

    #[test]
    fn no_wolf_on_a_lit_tile() {
        let now = Instant::now();
        let (mut g, o) = prowl_setup(Biome::Forest, now);
        // Des feux (rayon 8) tous les 16 : toute la couronne est éclairée.
        for y in [-16, 0, 16] {
            for x in [-16, 0, 16] {
                g.world.set_tile(Pos::new(o.x + x, o.y + y), Tile::Campfire);
            }
        }
        prowls(&mut g, now, 10);
        assert!(g.animals().is_empty());
    }

    #[test]
    fn no_more_than_two_wolves_around_a_lone_player() {
        let now = Instant::now();
        let (mut g, _) = prowl_setup(Biome::Taiga, now);
        prowls(&mut g, now, 10);
        assert_eq!(g.animals().len(), MAX_PROWLERS);
        g.assert_animal_index();
    }

    #[test]
    fn wolves_leave_in_the_morning() {
        let now = Instant::now();
        let (mut g, o) = prowl_setup(Biome::Tundra, now);
        let cow = g.insert_animal(Species::Cow, o.step(Dir::East), None, false, now).unwrap();
        // Par `tick`, pour vérifier le branchement.
        g.tick(now + PROWL_EVERY);
        g.tick(now + PROWL_EVERY * 2);
        let wolves = |g: &Game| g.animals().values().filter(|a| a.species == Species::Wolf).count();
        assert_eq!(wolves(&g), 2);
        g.set_hour(7);
        g.tick(now + PROWL_EVERY * 3);
        assert_eq!(wolves(&g), 0);
        assert!(g.animals().contains_key(&cow), "les autres animaux restent");
        g.assert_animal_index();
    }

    #[test]
    fn light_stops_at_the_source_radius() {
        let mut g = Game::new(World::new(5));
        let o = Pos::new(0, 0);
        for y in -12..=12 {
            for x in -12..=12 {
                g.world.set_tile(Pos::new(x, y), Tile::Grass);
            }
        }
        assert!(!g.is_lit(o));
        g.world.set_tile(o, Tile::Torch);
        assert!(g.is_lit(Pos::new(5, 0)));
        assert!(g.is_lit(Pos::new(-5, 5)));
        assert!(!g.is_lit(Pos::new(6, 0)));
        assert!(!g.is_lit(Pos::new(0, -6)));
    }
}
