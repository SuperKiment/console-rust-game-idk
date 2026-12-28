//! Animal behaviour: one generic routine driven by each species' [`Ai`] parameters.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use idk_shared::content::{Effect, Tile};
use idk_shared::geo::{Dir, Pos};
use idk_shared::protocol::{EntityId, LogKind};

use crate::game::{Animal, Buff, ConnId, Game, VIEW_TILES, remove_items, with_article};

/// Animals farther than this from every player are frozen (except tamed ones whose owner is online). Equal to the streaming radius (96 tiles),
/// already about 2 times the width and 6 times the height a 120x40 terminal shows (±43 to ±58 tiles
/// wide, ±14 to ±15 high depending on the layout): simulating farther would only animate animals in
/// chunks no client holds.
const ACTIVE_RADIUS: i32 = VIEW_TILES;
/// A follower farther than this from its owner catches up instantly.
const TELEPORT_DIST: i32 = 40;
/// A follower stops when this close to its owner.
const FOLLOW_DIST: i32 = 2;
/// Un animal sauvage s'approche d'un joueur qui porte son aliment à cette distance ou moins.
const LURE_RADIUS: i32 = 6;
/// Radius within which animal sounds appear in the log (they are always shown as effects).
pub(crate) const HEAR_RADIUS: i32 = 10;
/// Une bête dont le maître est hors ligne depuis au moins ce délai (secondes réelles, 7 jours) peut être apprivoisée par un autre.
const TAME_EXPIRY_SECS: u64 = 7 * 24 * 3600;
/// Durée pendant laquelle un animal nourri est prêt à se reproduire.
pub(crate) const FED_FOR: Duration = Duration::from_secs(60);
/// Durée pendant laquelle un animal sauvage touché par un projectile qui blesse détale.
pub(crate) const SCARED_FOR: Duration = Duration::from_secs(8);
/// Délai, après une naissance, avant que les parents puissent être nourris de nouveau.
const BREED_COOLDOWN: Duration = Duration::from_secs(300);
/// Distance maximale entre deux animaux nourris de la même espèce pour qu'un petit naisse.
const BREED_RANGE: i32 = 3;
/// Un chunk qui compte déjà autant d'animaux n'en accueille plus de nouveau-né.
const MAX_ANIMALS_PER_CHUNK: usize = 8;

/// Le blé mûr à cette distance ou moins d'un épouvantail n'est pas brouté.
const SCARECROW_RADIUS: i32 = 5;
/// Un gardien (`Ai::guards`) fait détaler les chasseurs sauvages à cette distance ou moins.
const GUARD_RADIUS: i32 = 5;
/// Délai entre une morsure et l'action suivante de l'animal, en millisecondes.
const BITE_DELAY_MS: u32 = 1500;
/// Durée pendant laquelle un chasseur qui a volé son aliment à sa proie détale.
const SNATCH_CALM: Duration = Duration::from_secs(30);

/// Immobilité minimale de l'errance d'un animal sauvage la nuit (il dort).
const SLEEP_IDLE: f32 = 0.95;

/// Advances every active animal whose next step is due.
pub fn step(game: &mut Game, now: Instant) {
    let players: Vec<(String, Pos)> = game.players.values().map(|p| (p.name.clone(), p.pos)).collect();
    let night = game.is_night(crate::game::unix_ms_now());
    let due: Vec<EntityId> = game
        .animals()
        .values()
        .filter(|a| {
            // Un animal dont le maître est en ligne reste actif à toute distance : `act` le téléporte.
            let owner_online = a.tamed_by.as_ref().is_some_and(|n| players.iter().any(|(p, _)| p == n));
            // Une monture ne fait rien d'elle-même.
            now >= a.next_step
                && !game.is_ridden(a.id)
                && (owner_online || players.iter().any(|(_, p)| p.dist(a.pos()) <= ACTIVE_RADIUS))
        })
        .map(|a| a.id)
        .collect();
    for id in due {
        act(game, id, &players, now, night);
    }
    breed(game, now);
}

/// Son dernier repas dure encore.
fn is_fed(a: &Animal, now: Instant) -> bool {
    a.fed_until.is_some_and(|t| t > now)
}

/// Pour chaque paire d'animaux nourris de même espèce à portée, fait naître un petit à côté du premier parent.
/// Les chasseurs (`Ai::hunt_radius`) ne se reproduisent pas : le petit naîtrait sauvage et mordrait.
/// Parcours par ids triés (déterministe) ; un animal fait au plus une paire par appel.
fn breed(game: &mut Game, now: Instant) {
    let mut fed: Vec<EntityId> = game
        .animals()
        .values()
        .filter(|a| is_fed(a, now) && a.species.def().ai.hunt_radius == 0 && !game.is_ridden(a.id))
        .map(|a| a.id)
        .collect();
    fed.sort_unstable();
    let mut done = HashSet::new();
    for (i, &a) in fed.iter().enumerate() {
        if done.contains(&a) {
            continue;
        }
        let (species, pos) = (game.animals()[&a].species, game.animals()[&a].pos());
        let mate = fed[i + 1..].iter().copied().find(|b| {
            let o = &game.animals()[b];
            !done.contains(b) && o.species == species && o.pos().dist(pos) <= BREED_RANGE
        });
        let Some(b) = mate else { continue };
        let crowded = game.animals().values().filter(|o| o.pos().chunk() == pos.chunk()).count()
            >= MAX_ANIMALS_PER_CHUNK;
        if crowded {
            continue;
        }
        let Some(spot) = game.free_spot_near(pos) else { continue };
        if game.insert_animal(species, spot, None, false, now).is_none() {
            continue;
        }
        game.effect(spot, Effect::Heart);
        for parent in [a, b] {
            let p = game.animal_mut(parent);
            p.fed_until = None;
            p.next_breed = now + BREED_COOLDOWN;
            done.insert(parent);
        }
    }
}

fn act(game: &mut Game, id: EntityId, players: &[(String, Pos)], now: Instant, night: bool) {
    let a = &game.animals()[&id];
    let (pos, def) = (a.pos(), a.species.def());
    let ai = def.ai;
    let owner = a.tamed_by.as_ref().and_then(|n| players.iter().find(|(p, _)| p == n)).map(|(_, p)| *p);
    // Maître déconnecté : l'animal reste à lui, il ne retombe pas dans les comportements sauvages.
    let owner_offline = a.tamed_by.is_some() && owner.is_none();
    let staying = a.staying;
    let scared = a.scared_until.is_some_and(|t| t > now);
    // Chasseur, ou bête à apprivoiser, sauvage et en train de manger : immobile, ne chasse, ne vole ni ne fuit.
    let eating = a.tamed_by.is_none() && (ai.hunt_radius > 0 || ai.tame_fed) && is_fed(a, now);
    let nearest = players.iter().map(|(_, p)| *p).min_by_key(|p| p.dist(pos));
    let threat = game
        .players
        .values()
        .filter(|p| !p.inventory.iter().any(|&(i, c)| Some(i) == def.food && c > 0))
        .map(|p| p.pos)
        .min_by_key(|p| p.dist(pos));
    let lure = game
        .players
        .values()
        .filter(|p| p.inventory.iter().any(|&(i, c)| Some(i) == def.food && c > 0))
        .map(|p| p.pos)
        .min_by_key(|p| p.dist(pos));
    let mut delay = ai.step_ms;
    // Un adversaire (`Ai::hp`) chasse à toute heure, sans rester dans le noir.
    let hunts = (night || ai.hp > 0) && a.tamed_by.is_none() && !scared && ai.hunt_radius > 0;
    let keeps_dark = ai.hp == 0;
    let hunted = if hunts { prey(game, pos, ai.hunt_radius, keeps_dark, now) } else { None };

    let intent = match (owner, nearest) {
        // Reste demandé par le maître : aucun mouvement, ni errance ni téléportation.
        _ if staying => None,
        (Some(o), _) if o.dist(pos) > TELEPORT_DIST => {
            teleport_near(game, id, o);
            None
        }
        (Some(o), _) if o.dist(pos) > FOLLOW_DIST => {
            delay = (ai.step_ms / 2).min(200);
            pos.dir_to(o)
        }
        (Some(_), _) => wander(game, 0.85),
        (None, _) if owner_offline => wander(game, 0.85),
        _ if eating => None,
        // touché par un projectile : détale, même d'un joueur qui porte son aliment
        (None, _) if scared => {
            delay = ai.step_ms / 2;
            nearest.and_then(|n| n.dir_to(pos)).or_else(|| wander(game, 0.0))
        }
        // chasse : approche (dans le noir si `keeps_dark`) ; au contact, vole son aliment et détale, sinon mord
        _ if let Some((conn, target)) = hunted => {
            if (target.x - pos.x).abs() + (target.y - pos.y).abs() <= 1 {
                let label = game.animals()[&id].label();
                let inventory = &mut game.players.get_mut(&conn).expect("player exists").inventory;
                if let Some(food) = def.food
                    && remove_items(inventory, &[(food, 1)])
                {
                    game.send_inventory(conn);
                    let food = with_article(food.def().name);
                    game.tell(
                        conn,
                        LogKind::Info,
                        format!("{label} snatches {food} from your bag and runs off."),
                    );
                    game.animal_mut(id).scared_until = Some(now + SNATCH_CALM);
                } else if ai.slam > 0 {
                    delay = BITE_DELAY_MS;
                    slam(game, pos, &label, ai.slam, ai.bite, now);
                } else {
                    delay = BITE_DELAY_MS;
                    let verb = if ai.hp > 0 { "strikes" } else { "bites" };
                    game.hurt(conn, ai.bite, now, &[(conn, format!("{label} {verb} you!"))]);
                }
                None
            } else {
                path_dir(game, pos, target, ai.hunt_radius, keeps_dark)
            }
        }
        // rayon 0 = jamais, même joueur sur la tuile de l'animal (les joueurs le traversent)
        // ne fuit pas un joueur qui porte son aliment (sinon impossible à nourrir)
        _ if threat.is_some_and(|t| ai.flee_radius > 0 && t.dist(pos) <= ai.flee_radius) => {
            delay = ai.step_ms / 2;
            threat.and_then(|t| t.dir_to(pos)).or_else(|| wander(game, 0.0))
        }
        // attiré par un joueur qui porte son aliment (de jour comme de nuit), sans tirage aléatoire
        (None, _) if lure.is_some_and(|l| l.dist(pos) <= LURE_RADIUS && l.dist(pos) > FOLLOW_DIST) => {
            lure.and_then(|l| pos.dir_to(l))
        }
        (None, Some(n))
            if ai.curious_radius > 0
                && n.dist(pos) <= ai.curious_radius
                && n.dist(pos) > FOLLOW_DIST
                && game.rng.chance(0.5) =>
        {
            pos.dir_to(n)
        }
        _ => wander(game, wander_idle(ai.idle, night)),
    };
    if let Some(dir) = intent {
        try_step(game, id, dir, hunted.is_some() && keeps_dark);
    }

    if ai.slam > 0 && hunted.is_none() {
        let a = game.animal_mut(id);
        a.hp = (a.hp + 1).min(ai.hp);
    }

    let a = &game.animals()[&id];
    let (pos, label, wild) = (a.pos(), a.label(), a.tamed_by.is_none());
    if ai.guards && owner.is_some() {
        guard(game, pos, &label, now);
    }
    if ai.grazes
        && wild
        && game.world.tile(pos) == Tile::Wheat
        && !game.any_tile_within(pos, SCARECROW_RADIUS, |t| t == Tile::Scarecrow)
    {
        game.set_tile(pos, Tile::Sprout);
        game.schedule_regrow(pos, now);
        game.log_near(pos, HEAR_RADIUS, LogKind::Animal, format!("{label} eats the wheat."));
    }

    if game.rng.chance(ai.sound_chance)
        && let Some(sound) = game.rng.pick(def.sounds)
    {
        let (pos, label) = (game.animals()[&id].pos(), game.animals()[&id].label());
        game.log_near(pos, HEAR_RADIUS, LogKind::Animal, format!("{label} goes \"{sound}\""));
        game.effect(pos, Effect::Sound);
    }

    // ±25 % jitter so herds do not move in lockstep.
    let jitter = 0.75 + game.rng.below(51) as f32 / 100.0;
    game.animal_mut(id).next_step = now + Duration::from_millis((delay as f32 * jitter) as u64);
}

/// `label`, en `pos`, frappe le sol : chaque joueur à `radius` tuiles ou moins, ni couché ni absent, perd
/// `damage` PV.
fn slam(game: &mut Game, pos: Pos, label: &str, radius: i32, damage: u8, now: Instant) {
    // Relevé avant de frapper : `hurt` téléporte un joueur évanoui, peut-être dans la zone.
    let targets: Vec<ConnId> = game
        .players
        .iter()
        .filter(|(_, p)| p.pos.dist(pos) <= radius && !p.asleep && !p.away)
        .map(|(c, _)| *c)
        .collect();
    game.effect(pos, Effect::Dust);
    for conn in targets {
        game.hurt(conn, damage, now, &[(conn, format!("{label} slams the ground!"))]);
    }
}

/// Le gardien `label`, en `pos`, effraie les chasseurs sauvages proches. Un chasseur déjà effrayé est
/// ignoré : la durée de l'effroi (`SCARED_FOR`) sert de délai entre deux aboiements.
fn guard(game: &mut Game, pos: Pos, label: &str, now: Instant) {
    let near: Vec<(EntityId, &str)> = game
        .animals()
        .values()
        // Un adversaire (`Ai::hp`) ne s'effraie pas.
        .filter(|a| a.tamed_by.is_none() && a.species.def().ai.hunt_radius > 0 && a.species.def().ai.hp == 0)
        .filter(|a| a.pos().dist(pos) <= GUARD_RADIUS && a.scared_until.is_none_or(|t| t <= now))
        .map(|a| (a.id, a.species.def().name))
        .collect();
    let Some(&(_, name)) = near.first() else { return };
    for (id, _) in near {
        let a = game.animal_mut(id);
        a.scared_until = Some(now + SCARED_FOR);
        a.next_step = now;
    }
    game.effect(pos, Effect::Sound);
    game.log_near(pos, HEAR_RADIUS, LogKind::Animal, format!("{label} barks at the {name}."));
}

/// Proie d'un chasseur en `pos` : le joueur le plus proche à `radius` ou moins, ni couché, ni absent, ni
/// discret (`Buff::Stealth`). Avec
/// `keeps_dark`, il faut aussi qu'il soit sans lumière dans son sac (`ItemDef::light`) et dans le noir, et
/// `None` si le chasseur est lui-même éclairé.
fn prey(game: &mut Game, pos: Pos, radius: i32, keeps_dark: bool, now: Instant) -> Option<(ConnId, Pos)> {
    let mut near: Vec<(ConnId, Pos)> = game
        .players
        .iter()
        .filter(|(_, p)| p.pos.dist(pos) <= radius && !p.asleep && !p.away)
        .filter(|(_, p)| !p.has_buff(Buff::Stealth, now))
        .filter(|(_, p)| !keeps_dark || !p.inventory.iter().any(|(i, _)| i.def().light > 0))
        .map(|(c, p)| (*c, p.pos))
        .collect();
    if near.is_empty() || (keeps_dark && game.is_lit(pos)) {
        return None;
    }
    near.sort_by_key(|(_, p)| p.dist(pos));
    near.into_iter().find(|(_, p)| !(keeps_dark && game.is_lit(*p)))
}

/// Première direction d'un plus court chemin de `from` à `to` (parcours en largeur), par des cases libres à
/// `radius` ou moins de `from`, et dans le noir avec `keeps_dark`. `to` est l'arrivée même si elle est
/// occupée. `None` sans chemin.
fn path_dir(game: &mut Game, from: Pos, to: Pos, radius: i32, keeps_dark: bool) -> Option<Dir> {
    let mut seen = HashSet::from([from]);
    let mut queue = VecDeque::from([(from, None)]);
    while let Some((pos, first)) = queue.pop_front() {
        for d in Dir::ALL {
            let next = pos.step(d);
            let first = first.unwrap_or(d);
            if next == to {
                return Some(first);
            }
            // `free` avant `is_lit`, bien plus coûteux (il lit tout le voisinage).
            if next.dist(from) <= radius
                && seen.insert(next)
                && free(game, next)
                && !(keeps_dark && game.is_lit(next))
            {
                queue.push_back((next, Some(first)));
            }
        }
    }
    None
}

/// Immobilité d'errance d'un animal sauvage : au moins `SLEEP_IDLE` la nuit.
fn wander_idle(idle: f32, night: bool) -> f32 {
    if night { idle.max(SLEEP_IDLE) } else { idle }
}

fn wander(game: &mut Game, idle: f32) -> Option<Dir> {
    if game.rng.chance(idle) { None } else { game.rng.pick(&Dir::ALL).copied() }
}

pub(crate) fn free(game: &mut Game, pos: Pos) -> bool {
    game.world.tile(pos).def().walkable && game.animal_at(pos).is_none() && !game.player_at(pos)
}

/// Steps in `dir`, or sidesteps when blocked. `in_dark` : n'entre pas sur une tuile éclairée.
fn try_step(game: &mut Game, id: EntityId, dir: Dir, in_dark: bool) {
    let pos = game.animals()[&id].pos();
    // Côtés perpendiculaires à `dir`, dans un ordre aléatoire pour ne pas biaiser le contournement.
    let [l, r] = match dir {
        Dir::North | Dir::South => [Dir::East, Dir::West],
        Dir::East | Dir::West => [Dir::North, Dir::South],
    };
    let side = if game.rng.chance(0.5) { [l, r] } else { [r, l] };
    let options = [dir, side[0], side[1]];
    let swims = game.animals()[&id].species.def().ai.swims;
    // Les nageurs entrent aussi sur l'eau peu profonde (jamais `DeepWater`), si personne n'y est.
    let can_enter = |game: &mut Game, p: Pos| {
        free(game, p)
            || (swims
                && game.world.tile(p) == Tile::Water
                && game.animal_at(p).is_none()
                && !game.player_at(p))
    };
    if let Some(d) =
        options.into_iter().find(|d| can_enter(game, pos.step(*d)) && !(in_dark && game.is_lit(pos.step(*d))))
    {
        game.move_animal(id, pos.step(d));
        game.animal_mut(id).facing = d;
    }
}

fn teleport_near(game: &mut Game, id: EntityId, target: Pos) {
    if let Some(p) = game.free_spot_near(target) {
        game.move_animal(id, p);
    }
}

/// A player pets an animal: a reaction; tameable animals start following them, and the owner's pets toggle follow / stay.
/// An animal whose owner has been offline for [`TAME_EXPIRY_SECS`] (or is unknown) is taken over by the petter.
/// Une espèce `tame_fed` ne s'apprivoise que pendant qu'elle est nourrie.
/// Si le joueur a l'aliment de l'espèce dans son sac et que l'animal n'est ni déjà nourri ni en délai après une naissance,
/// il le nourrit à la place (pas de caresse) : voir [`breed`].
/// `now` et `unix_now`: temps courant (paramètres pour que les tests simulent l'horloge).
pub fn pet(game: &mut Game, conn: ConnId, id: EntityId, now: Instant, unix_now: u64) {
    let me = game.players[&conn].name.clone();
    let a = &game.animals()[&id];
    let (def, pos, tamed_by, label) = (a.species.def(), a.pos(), a.tamed_by.clone(), a.label());
    let (can_eat, fed) = (a.can_eat(now), is_fed(a, now));
    if can_eat
        && let Some(food) = def.food
        && remove_items(&mut game.players.get_mut(&conn).expect("player exists").inventory, &[(food, 1)])
    {
        game.animal_mut(id).fed_until = Some(now + FED_FOR);
        game.send_inventory(conn);
        game.effect(pos, Effect::Heart);
        game.tell(conn, LogKind::Info, format!("{label} eats the {}.", food.def().name));
        return;
    }
    if let Some(line) = game.rng.pick(def.pet) {
        // Les réactions de la table commencent par « The <espèce> » : remplacé par le nom s'il y en a un.
        let text = match line.strip_prefix(&format!("The {}", def.name)) {
            Some(rest) => format!("{label}{rest}"),
            None => line.to_string(),
        };
        game.tell(conn, LogKind::Animal, text);
    }
    game.effect(pos, Effect::Heart);
    if !(def.ai.tameable || tamed_by.is_some() || (def.ai.tame_fed && fed)) {
        return;
    }
    let msg = match tamed_by {
        Some(owner) if owner == me => {
            let a = game.animal_mut(id);
            a.staying = !a.staying;
            if a.staying { format!("{label} stays here.") } else { format!("{label} follows you again.") }
        }
        Some(owner) => {
            let owner_online = game.players.values().any(|p| p.name == owner);
            let expired = game
                .offline
                .get(&owner)
                .is_none_or(|(.., last_seen)| last_seen.saturating_add(TAME_EXPIRY_SECS) <= unix_now);
            if !owner_online && expired {
                let a = game.animal_mut(id);
                a.tamed_by = Some(me);
                a.staying = false;
                format!("{label} will follow you now.")
            } else {
                format!("{label} is loyal to {owner}.")
            }
        }
        None => {
            game.animal_mut(id).tamed_by = Some(me);
            format!("{label} will follow you now.")
        }
    };
    game.tell(conn, LogKind::Info, msg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{Event, unix_now};
    use crate::world::World;
    use idk_shared::content::{Item, Species};
    use idk_shared::protocol::{ClientMsg, MAX_HP, ServerMsg};
    use tokio::sync::mpsc::Receiver;

    /// A game with one player on a cleared 41x41 grass field, and one animal at `offset`.
    fn setup(species: Species, offset: (i32, i32)) -> (Game, EntityId, Receiver<ServerMsg>, Instant) {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let (tx, rx) = tokio::sync::mpsc::channel(crate::game::SEND_QUEUE);
        g.event(Event::Join { conn: 1, name: "alice".into(), tx }, now);
        g.clear_animals();
        let o = g.players[&1].pos;
        for y in -20..=20 {
            for x in -20..=20 {
                g.world.set_tile(Pos::new(o.x + x, o.y + y), Tile::Grass);
            }
        }
        let pos = Pos::new(o.x + offset.0, o.y + offset.1);
        let id = g.insert_animal(species, pos, None, false, now).unwrap();
        (g, id, rx, now)
    }

    fn run(g: &mut Game, from: Instant, secs: u64) {
        for i in 0..secs * 20 {
            step(g, from + Duration::from_millis(i * 50));
        }
    }

    /// Entoure l'animal de `around` sur trois côtés (nord, est, ouest) et d'un arbre au sud.
    fn surround(g: &mut Game, id: EntityId, around: Tile) -> Pos {
        let p = g.animals()[&id].pos();
        for d in [Dir::North, Dir::East, Dir::West] {
            g.world.set_tile(p.step(d), around);
        }
        g.world.set_tile(p.step(Dir::South), Tile::Tree);
        p
    }

    #[test]
    fn duck_steps_onto_shallow_water() {
        let (mut g, duck, _rx, _now) = setup(Species::Duck, (5, 5));
        surround(&mut g, duck, Tile::Water);
        // Un seul pas : une fois sur l'eau, la berge d'herbe voisine est aussi libre.
        try_step(&mut g, duck, Dir::North, false);
        let p = g.animals()[&duck].pos();
        assert_eq!(g.world.tile(p), Tile::Water);
        g.assert_animal_index();
    }

    #[test]
    fn cow_does_not_enter_water() {
        let (mut g, cow, _rx, _now) = setup(Species::Cow, (5, 5));
        let start = surround(&mut g, cow, Tile::Water);
        for d in [Dir::North, Dir::East, Dir::South, Dir::West] {
            try_step(&mut g, cow, d, false);
        }
        assert_eq!(g.animals()[&cow].pos(), start);
    }

    #[test]
    fn duck_does_not_enter_deep_water() {
        let (mut g, duck, _rx, _now) = setup(Species::Duck, (5, 5));
        let start = surround(&mut g, duck, Tile::DeepWater);
        for d in [Dir::North, Dir::East, Dir::South, Dir::West] {
            try_step(&mut g, duck, d, false);
        }
        assert_eq!(g.animals()[&duck].pos(), start);
    }

    #[test]
    fn petting_a_dog_tames_it_and_it_follows() {
        let (mut g, dog, _rx, now) = setup(Species::Dog, (1, 0));
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(g.animals()[&dog].tamed_by.as_deref(), Some("alice"));

        let p = g.animals()[&dog].pos();
        g.move_animal(dog, Pos::new(p.x + 12, p.y));
        run(&mut g, now, 10);
        assert!(g.animals()[&dog].pos().dist(g.players[&1].pos) <= FOLLOW_DIST + 1);
        g.assert_animal_index();

        pet(&mut g, 1, dog, now, unix_now());
        assert_eq!(g.animals()[&dog].tamed_by.as_deref(), Some("alice"), "petting again keeps the owner");
        assert!(g.animals()[&dog].staying, "petting again makes it stay");
    }

    #[test]
    fn staying_animal_does_not_move_until_petted_again() {
        let (mut g, dog, _rx, now) = setup(Species::Dog, (1, 0));
        pet(&mut g, 1, dog, now, unix_now());
        pet(&mut g, 1, dog, now, unix_now());
        assert!(g.animals()[&dog].staying);
        // Maître très loin : ni errance ni téléportation.
        let player = g.players[&1].pos;
        let far = Pos::new(player.x + TELEPORT_DIST + 5, player.y);
        g.move_animal(dog, far);
        run(&mut g, now, 10);
        assert_eq!(g.animals()[&dog].pos(), far);
        g.assert_animal_index();

        pet(&mut g, 1, dog, now, unix_now());
        assert!(!g.animals()[&dog].staying);
        run(&mut g, now + Duration::from_secs(10), 2);
        assert!(g.animals()[&dog].pos().dist(player) <= 1, "follows again (teleport)");
    }

    /// Chien de "bob" caressé par "alice" à l'instant `now` ; bob hors ligne depuis `away_secs` (`None` : inconnu).
    fn pet_by_other(away_secs: Option<u64>, owner_online: bool) -> (Game, EntityId) {
        let (mut g, dog, _rx, now) = setup(Species::Dog, (1, 0));
        let unix = 10_000_000;
        g.animal_mut(dog).tamed_by = Some("bob".into());
        g.animal_mut(dog).staying = true;
        let (tx, _rx2) = tokio::sync::mpsc::channel(crate::game::SEND_QUEUE);
        if owner_online {
            g.event(Event::Join { conn: 2, name: "bob".into(), tx }, now);
        }
        // Après la connexion (qui retire l'entrée) : l'entrée `offline` reste donc en plus du joueur en ligne.
        if let Some(away) = away_secs {
            g.offline.insert("bob".into(), (Pos::new(0, 0), Dir::South, vec![], None, unix - away));
        }
        pet(&mut g, 1, dog, now, unix);
        (g, dog)
    }

    #[test]
    fn pet_by_other_is_refused_before_seven_days_offline() {
        let (g, dog) = pet_by_other(Some(TAME_EXPIRY_SECS - 24 * 3600), false);
        assert_eq!(g.animals()[&dog].tamed_by.as_deref(), Some("bob"));
        assert!(g.animals()[&dog].staying);
    }

    #[test]
    fn pet_by_other_takes_over_after_seven_days_offline() {
        let (g, dog) = pet_by_other(Some(TAME_EXPIRY_SECS), false);
        assert_eq!(g.animals()[&dog].tamed_by.as_deref(), Some("alice"));
        assert!(!g.animals()[&dog].staying, "the new owner's pet follows");
    }

    #[test]
    fn pet_by_other_takes_over_when_owner_unknown() {
        let (g, dog) = pet_by_other(None, false);
        assert_eq!(g.animals()[&dog].tamed_by.as_deref(), Some("alice"));
        assert!(!g.animals()[&dog].staying);
    }

    #[test]
    fn pet_named_animal_uses_its_name() {
        let (mut g, dog, mut rx, now) = setup(Species::Dog, (1, 0));
        g.animal_mut(dog).name = Some("Rex".into());
        drain_msgs(&mut rx);
        pet(&mut g, 1, dog, now, unix_now());
        let msgs = drain_msgs(&mut rx);
        assert!(msgs.iter().any(|m| matches!(m, ServerMsg::Log(l) if l.text == "Rex will follow you now.")));
        // La réaction de caresse (table de contenu) commence aussi par le nom.
        let first =
            msgs.iter().find_map(|m| if let ServerMsg::Log(l) = m { Some(l.text.clone()) } else { None });
        assert!(first.is_some_and(|t| t.starts_with("Rex ")));
    }

    #[test]
    fn pet_by_other_is_refused_when_owner_online() {
        // Même avec une vieille entrée `offline` oubliée : le maître en ligne prime.
        let (g, dog) = pet_by_other(Some(TAME_EXPIRY_SECS * 2), true);
        assert_eq!(g.animals()[&dog].tamed_by.as_deref(), Some("bob"));
    }

    #[test]
    fn wander_idle_only_raises_idle_at_night() {
        assert_eq!(wander_idle(0.6, false), 0.6);
        assert_eq!(wander_idle(0.6, true), SLEEP_IDLE);
        assert_eq!(wander_idle(0.97, true), 0.97);
    }

    #[test]
    fn staying_animal_near_owner_does_not_wander() {
        let (mut g, dog, _rx, now) = setup(Species::Dog, (1, 0));
        pet(&mut g, 1, dog, now, unix_now());
        pet(&mut g, 1, dog, now, unix_now());
        let pos = g.animals()[&dog].pos();
        run(&mut g, now, 20);
        assert_eq!(g.animals()[&dog].pos(), pos);
    }

    #[test]
    fn teleport_and_wandering_keep_animal_index_consistent() {
        let (mut g, dog, _rx, now) = setup(Species::Dog, (1, 0));
        g.animal_mut(dog).tamed_by = Some("alice".into());
        let player = g.players[&1].pos;
        // Plus loin que TELEPORT_DIST : le chien est ramené à côté de sa maîtresse.
        g.move_animal(dog, Pos::new(player.x + TELEPORT_DIST + 5, player.y));
        g.assert_animal_index();
        act(&mut g, dog, &[("alice".to_string(), player)], now, false);
        assert!(g.animals()[&dog].pos().dist(player) <= 1);
        g.assert_animal_index();
        run(&mut g, now, 20);
        g.assert_animal_index();
    }

    #[test]
    fn tamed_animal_follows_owner_beyond_active_radius() {
        let (mut g, dog, _rx, now) = setup(Species::Dog, (1, 0));
        g.animal_mut(dog).tamed_by = Some("alice".into());
        let player = g.players[&1].pos;
        g.move_animal(dog, Pos::new(player.x + 200, player.y));
        g.animal_mut(dog).next_step = now;
        step(&mut g, now);
        assert!(g.animals()[&dog].pos().dist(player) <= 1);
        g.assert_animal_index();
    }

    #[test]
    fn blocked_animal_sidesteps_around_a_wall() {
        for seed_offset in 0..20 {
            let (mut g, cow, _rx, _now) = setup(Species::Cow, (5, 5));
            g.rng = crate::rng::Rng::new(seed_offset);
            let pos = g.animals()[&cow].pos();
            g.world.set_tile(pos.step(Dir::North), Tile::Wall);
            g.world.set_tile(pos.step(Dir::West), Tile::Wall);
            try_step(&mut g, cow, Dir::North, false);
            assert_eq!(g.animals()[&cow].pos(), pos.step(Dir::East), "seed {seed_offset}");
        }
    }

    #[test]
    fn zero_flee_radius_never_flees() {
        for seed in 0..20 {
            let (mut g, cow, _rx, now) = setup(Species::Cow, (0, 0));
            g.rng = crate::rng::Rng::new(seed);
            step(&mut g, now);
            // pas normal ≥ 900 ms × 0,75 ; une fuite le diviserait par 2
            let delay = g.animals()[&cow].next_step - now;
            assert!(delay >= Duration::from_millis(675), "seed {seed}: {delay:?}");
        }
    }

    /// Compte, sur 200 pas, ceux où l'animal d'alice (hors ligne) se rapproche de bob, et ceux au délai de fuite.
    fn offline_owner_stats(species: Species) -> (u32, u32) {
        let (mut g, id, _rx, now) = setup(species, (0, 0));
        g.animal_mut(id).tamed_by = Some("alice".into());
        let start = g.animals()[&id].pos();
        let bob = Pos::new(start.x + 4, start.y);
        let players = [("bob".to_string(), bob)];
        let (mut closer, mut fled) = (0, 0);
        for i in 0..200 {
            g.rng = crate::rng::Rng::new(i);
            g.move_animal(id, start);
            act(&mut g, id, &players, now, false);
            closer += (g.animals()[&id].pos().dist(bob) < start.dist(bob)) as u32;
            // pas normal ≥ 0,75 × step_ms ; une fuite le diviserait par 2
            let delay = g.animals()[&id].next_step - now;
            fled += (delay < Duration::from_millis((species.def().ai.step_ms as f32 * 0.75) as u64)) as u32;
        }
        (closer, fled)
    }

    #[test]
    fn tamed_animal_with_offline_owner_ignores_other_players() {
        // chien (curious_radius 6) : curieux, il se rapprocherait de bob ~50 % du temps ; en errance ~4 %
        let (closer, _) = offline_owner_stats(Species::Dog);
        assert!(closer < 50, "dog approached bob {closer}/200");
        // lapin (flee_radius 5) : bob à 4 tuiles le ferait fuir à chaque pas
        let (_, fled) = offline_owner_stats(Species::Rabbit);
        assert_eq!(fled, 0, "rabbit fled {fled}/200");
    }

    /// Lance une pierre sur la vache à 2 tuiles à l'est : elle détale 8 s, puis reprend son pas normal.
    fn stoned_cow_bolts(inventory: Vec<(Item, u16)>) {
        let (mut g, cow, _rx, now) = setup(Species::Cow, (2, 0));
        g.players.get_mut(&1).unwrap().inventory = inventory;
        g.event(Event::Msg(1, ClientMsg::Throw(Dir::East)), now);
        run(&mut g, now, 8);
        assert!(g.animals()[&cow].pos().dist(g.players[&1].pos) > 12);
        let normal = Duration::from_millis((Species::Cow.def().ai.step_ms as f32 * 0.75) as u64);
        let player = [("alice".to_string(), g.players[&1].pos)];
        for (after, bolting) in [(Duration::from_millis(7999), true), (SCARED_FOR, false)] {
            act(&mut g, cow, &player, now + after, false);
            assert_eq!(g.animals()[&cow].next_step - (now + after) < normal, bolting, "{after:?}");
        }
    }

    #[test]
    fn cow_hit_by_a_stone_bolts_then_calms_down() {
        stoned_cow_bolts(vec![(Item::Stone, 1)]);
    }

    #[test]
    fn scared_cow_ignores_the_lure_of_a_flower() {
        stoned_cow_bolts(vec![(Item::Stone, 1), (Item::Flower, 1)]);
    }

    #[test]
    fn rabbits_flee() {
        let (mut g, rabbit, _rx, now) = setup(Species::Rabbit, (2, 0));
        run(&mut g, now, 3);
        assert!(g.animals()[&rabbit].pos().dist(g.players[&1].pos) > 2);
    }

    #[test]
    fn rabbit_does_not_flee_player_carrying_its_food() {
        let (mut g, rabbit, _rx, now) = setup(Species::Rabbit, (2, 0));
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Flower, 1)];
        run(&mut g, now, 3);
        assert!(g.animals()[&rabbit].pos().dist(g.players[&1].pos) <= 2);
    }

    #[test]
    fn rabbit_flees_player_carrying_other_item() {
        let (mut g, rabbit, _rx, now) = setup(Species::Rabbit, (2, 0));
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, 1)];
        run(&mut g, now, 3);
        assert!(g.animals()[&rabbit].pos().dist(g.players[&1].pos) > 2);
    }

    #[test]
    fn cow_approaches_player_carrying_its_food() {
        let (mut g, cow, _rx, now) = setup(Species::Cow, (5, 0));
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Flower, 1)];
        run(&mut g, now, 20);
        assert!(g.animals()[&cow].pos().dist(g.players[&1].pos) <= FOLLOW_DIST);
    }

    #[test]
    fn tamed_dog_is_not_lured() {
        let (mut g, dog, _rx, now) = setup(Species::Dog, (4, 0));
        g.animal_mut(dog).tamed_by = Some("bob".into());
        g.animal_mut(dog).staying = true;
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Berry, 1)];
        let before = g.animals()[&dog].pos();
        run(&mut g, now, 10);
        assert_eq!(g.animals()[&dog].pos(), before);
    }

    #[test]
    fn cows_cannot_be_tamed() {
        let (mut g, cow, _rx, now) = setup(Species::Cow, (0, 1));
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::South)), now);
        assert_eq!(g.animals()[&cow].tamed_by, None);
    }

    /// Fait agir une fois l'animal, immobilisé par des murs sur une tuile `under`. Renvoie sa position.
    fn act_walled_on(g: &mut Game, id: EntityId, under: Tile, now: Instant) -> Pos {
        let pos = surround(g, id, Tile::Wall);
        g.world.set_tile(pos, under);
        let players = [("alice".to_string(), g.players[&1].pos)];
        act(g, id, &players, now, false);
        pos
    }

    #[test]
    fn wild_grazer_eats_the_ripe_wheat_which_grows_back() {
        for species in [Species::Cow, Species::Sheep, Species::Goat, Species::Rabbit, Species::Chicken] {
            let (mut g, id, mut rx, now) = setup(species, (5, 5));
            drain_msgs(&mut rx);
            let pos = act_walled_on(&mut g, id, Tile::Wheat, now);
            assert_eq!(g.world.tile(pos), Tile::Sprout, "{species:?}");
            let text = format!("The {} eats the wheat.", species.def().name);
            let msgs = drain_msgs(&mut rx);
            assert!(
                msgs.iter()
                    .any(|m| matches!(m, ServerMsg::Log(l) if l.kind == LogKind::Animal && l.text == text)),
                "{msgs:?}"
            );
            // Sans l'animal, qui brouterait de nouveau au même tick.
            g.clear_animals();
            g.tick(now + Duration::from_secs(599));
            assert_eq!(g.world.tile(pos), Tile::Sprout);
            g.tick(now + Duration::from_secs(600));
            assert_eq!(g.world.tile(pos), Tile::Wheat);
        }
    }

    #[test]
    fn tamed_cow_and_wild_dog_leave_the_wheat() {
        for (species, owner) in
            [(Species::Cow, Some("alice")), (Species::Cow, Some("bob")), (Species::Dog, None)]
        {
            let (mut g, id, _rx, now) = setup(species, (5, 5));
            g.animal_mut(id).tamed_by = owner.map(str::to_string);
            let pos = act_walled_on(&mut g, id, Tile::Wheat, now);
            assert_eq!(g.world.tile(pos), Tile::Wheat, "{species:?} {owner:?}");
        }
    }

    #[test]
    fn scarecrow_protects_the_wheat_within_five_tiles() {
        for (dx, dy, after) in
            [(5, 0, Tile::Wheat), (-5, 5, Tile::Wheat), (6, 0, Tile::Sprout), (0, -6, Tile::Sprout)]
        {
            let (mut g, cow, _rx, now) = setup(Species::Cow, (5, 5));
            let p = g.animals()[&cow].pos();
            let scarecrow = Pos::new(p.x + dx, p.y + dy);
            g.world.set_tile(scarecrow, Tile::Scarecrow);
            let pos = act_walled_on(&mut g, cow, Tile::Wheat, now);
            assert_eq!(g.world.tile(pos), after, "épouvantail à {dx},{dy}");
            // Épouvantail cassé : le blé n'est plus protégé.
            g.world.set_tile(scarecrow, Tile::Dirt);
            act_walled_on(&mut g, cow, Tile::Wheat, now);
            assert_eq!(g.world.tile(pos), Tile::Sprout, "épouvantail cassé");
        }
    }

    #[test]
    fn cow_leaves_the_sprout() {
        let (mut g, cow, _rx, now) = setup(Species::Cow, (5, 5));
        let pos = act_walled_on(&mut g, cow, Tile::Sprout, now);
        assert_eq!(g.world.tile(pos), Tile::Sprout);
    }

    #[test]
    fn entities_outside_view_are_not_sent() {
        let (mut g, far, mut rx, now) = setup(Species::Cow, (VIEW_TILES + 5, 0));
        let pos = g.players[&1].pos.step(Dir::East);
        let near = g.insert_animal(Species::Cow, pos, None, false, now).unwrap();
        g.tick(now);
        let mut last = None;
        while let Ok(msg) = rx.try_recv() {
            if let ServerMsg::Entities(e) = msg {
                last = Some(e);
            }
        }
        let ids: Vec<EntityId> = last.expect("entities sent").iter().map(|e| e.id).collect();
        assert!(ids.contains(&near) && !ids.contains(&far));
    }

    /// Deux vaches (à `(1, 0)` et `(1 + gap, 0)` du joueur) ; le joueur a `flowers` fleurs, son inventaire est vidé du reste.
    fn two_cows(gap: i32, flowers: u16) -> (Game, EntityId, EntityId, Receiver<ServerMsg>, Instant) {
        let (mut g, a, rx, now) = setup(Species::Cow, (1, 0));
        let o = g.players[&1].pos;
        let b = g.insert_animal(Species::Cow, Pos::new(o.x + 1 + gap, o.y), None, false, now).unwrap();
        let inv = &mut g.players.get_mut(&1).unwrap().inventory;
        inv.clear();
        if flowers > 0 {
            inv.push((Item::Flower, flowers));
        }
        (g, a, b, rx, now)
    }

    fn flowers(g: &Game) -> u16 {
        g.players[&1].inventory.iter().find(|(i, _)| *i == Item::Flower).map_or(0, |&(_, c)| c)
    }

    /// Le joueur 1 "interagit" avec l'animal `id` (nourrit ou caresse).
    fn feed(g: &mut Game, id: EntityId, now: Instant) {
        pet(g, 1, id, now, unix_now());
    }

    fn drain_msgs(rx: &mut Receiver<ServerMsg>) -> Vec<ServerMsg> {
        let mut v = vec![];
        while let Ok(m) = rx.try_recv() {
            v.push(m);
        }
        v
    }

    #[test]
    fn feeding_takes_one_food_and_sends_inventory() {
        let (mut g, a, _b, mut rx, now) = two_cows(2, 3);
        drain_msgs(&mut rx);
        feed(&mut g, a, now);
        assert_eq!(flowers(&g), 2);
        assert!(g.animals()[&a].fed_until.is_some_and(|t| t > now));
        let msgs = drain_msgs(&mut rx);
        assert!(
            msgs.iter().any(|m| matches!(m, ServerMsg::Inventory(inv) if inv == &vec![(Item::Flower, 2)]))
        );
        assert!(msgs.iter().any(|m| matches!(m, ServerMsg::Log(l) if l.text == "The cow eats the flower.")));
    }

    #[test]
    fn without_food_petting_is_the_usual_caress() {
        let (mut g, a, _b, mut rx, now) = two_cows(2, 0);
        drain_msgs(&mut rx);
        feed(&mut g, a, now);
        assert_eq!(g.animals()[&a].fed_until, None);
        let msgs = drain_msgs(&mut rx);
        assert!(!msgs.iter().any(|m| matches!(m, ServerMsg::Inventory(_))));
        assert!(msgs.iter().any(|m| matches!(m, ServerMsg::Log(l) if l.kind == LogKind::Animal)));
    }

    #[test]
    fn two_fed_animals_in_range_make_a_baby() {
        let (mut g, a, b, _rx, now) = two_cows(2, 2);
        feed(&mut g, a, now);
        feed(&mut g, b, now);
        breed(&mut g, now);
        assert_eq!(g.animals().len(), 3);
        for parent in [a, b] {
            assert_eq!(g.animals()[&parent].fed_until, None);
            assert_eq!(g.animals()[&parent].next_breed, now + BREED_COOLDOWN);
        }
        g.assert_animal_index();
        // Une seule naissance : plus personne n'est nourri.
        breed(&mut g, now);
        assert_eq!(g.animals().len(), 3);
    }

    #[test]
    fn fed_animals_out_of_range_make_no_baby() {
        let (mut g, a, b, _rx, now) = two_cows(BREED_RANGE + 2, 2);
        feed(&mut g, a, now);
        feed(&mut g, b, now);
        breed(&mut g, now);
        assert_eq!(g.animals().len(), 2);
    }

    #[test]
    fn expired_meal_makes_no_baby() {
        let (mut g, a, b, _rx, now) = two_cows(2, 2);
        feed(&mut g, a, now);
        feed(&mut g, b, now);
        breed(&mut g, now + FED_FOR);
        assert_eq!(g.animals().len(), 2);
    }

    #[test]
    fn cannot_feed_again_during_breed_cooldown() {
        let (mut g, a, b, _rx, now) = two_cows(2, 3);
        feed(&mut g, a, now);
        feed(&mut g, b, now);
        step(&mut g, now);
        assert_eq!(g.animals().len(), 3);
        assert_eq!(flowers(&g), 1);
        feed(&mut g, a, now + Duration::from_secs(10));
        assert_eq!(flowers(&g), 1, "caress, no food taken");
        assert_eq!(g.animals()[&a].fed_until, None);
        feed(&mut g, a, now + BREED_COOLDOWN);
        assert_eq!(flowers(&g), 0, "fed again once the cooldown is over");
    }

    #[test]
    fn full_chunk_blocks_births() {
        let (mut g, a, b, _rx, now) = two_cows(2, 2);
        let pos = g.animals()[&a].pos();
        let mut spots = (-3..=3).flat_map(|dx| (-3..=3).map(move |dy| Pos::new(pos.x + dx, pos.y + 4 + dy)));
        while g.animals().values().filter(|o| o.pos().chunk() == pos.chunk()).count() < MAX_ANIMALS_PER_CHUNK
        {
            let spot = spots.next().expect("room for filler animals");
            if spot.chunk() == pos.chunk() {
                g.insert_animal(Species::Sheep, spot, None, false, now);
            }
        }
        let total = g.animals().len();
        feed(&mut g, a, now);
        feed(&mut g, b, now);
        breed(&mut g, now);
        assert_eq!(g.animals().len(), total);
        assert!(g.animals()[&a].fed_until.is_some(), "parents stay fed");
    }

    /// La nuit, un loup à `dx` tuiles à l'est d'alice.
    fn wolf_night(dx: i32) -> (Game, EntityId, Receiver<ServerMsg>, Instant) {
        let (mut g, id, rx, now) = setup(Species::Wolf, (dx, 0));
        g.set_hour(21);
        (g, id, rx, now)
    }

    fn wolf_dist(g: &Game, id: EntityId) -> i32 {
        g.animals()[&id].pos().dist(g.players[&1].pos)
    }

    #[test]
    fn wolf_approaches_then_bites_in_the_dark() {
        let (mut g, id, mut rx, now) = wolf_night(8);
        while rx.try_recv().is_ok() {}
        let mut at = now;
        while g.players[&1].hp == MAX_HP {
            assert!(at < now + Duration::from_secs(10), "jamais mordu, loup à {}", wolf_dist(&g, id));
            step(&mut g, at);
            at += Duration::from_millis(50);
        }
        assert_eq!(g.players[&1].hp, MAX_HP - 2);
        assert_eq!(wolf_dist(&g, id), 1);
        let bitten = std::iter::from_fn(|| rx.try_recv().ok())
            .any(|m| matches!(m, ServerMsg::Log(l) if l.text == "The wolf bites you!"));
        assert!(bitten);
        // Pas de seconde morsure avant le délai (1500 ms, gigue de -25 %).
        for i in 0..20 {
            step(&mut g, at + Duration::from_millis(i * 50));
        }
        assert_eq!(g.players[&1].hp, MAX_HP - 2);
    }

    #[test]
    fn wolf_does_not_bite_an_ineligible_player() {
        type Prepare = fn(&mut Game);
        let cases: [(&str, Prepare); 5] = [
            ("de jour", |g| g.set_hour(12)),
            ("éclairé", |g| {
                let p = g.players[&1].pos.step(Dir::West);
                g.world.set_tile(p, Tile::Torch);
            }),
            ("couché", |g| g.players.get_mut(&1).unwrap().asleep = true),
            ("absent", |g| g.players.get_mut(&1).unwrap().away = true),
            ("porte une lanterne", |g| g.players.get_mut(&1).unwrap().inventory = vec![(Item::Lantern, 1)]),
        ];
        for (case, prepare) in cases {
            for dx in [1, 8] {
                let (mut g, _, _rx, now) = wolf_night(dx);
                prepare(&mut g);
                run(&mut g, now, 30);
                assert_eq!(g.players[&1].hp, MAX_HP, "{case}, départ à {dx}");
            }
        }
    }

    #[test]
    fn wolf_snatches_one_fish_and_runs_off() {
        let (mut g, id, mut rx, now) = wolf_night(8);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Fish, 2)];
        while rx.try_recv().is_ok() {}
        let mut at = now;
        while g.players[&1].inventory == [(Item::Fish, 2)] {
            assert!(at < now + Duration::from_secs(10), "rien de volé, loup à {}", wolf_dist(&g, id));
            step(&mut g, at);
            at += Duration::from_millis(50);
        }
        let msgs: Vec<ServerMsg> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(msgs.iter().any(|m| matches!(m, ServerMsg::Inventory(inv) if *inv == [(Item::Fish, 1)])));
        let text = "The wolf snatches a fish from your bag and runs off.";
        assert!(msgs.iter().any(|m| matches!(m, ServerMsg::Log(l) if l.text == text)));
        // Il détale pendant `SNATCH_CALM` sans revenir voler ni mordre.
        for i in 0..200 {
            step(&mut g, at + Duration::from_millis(i * 50));
        }
        assert_eq!(g.players[&1].inventory, [(Item::Fish, 1)]);
        assert_eq!(g.players[&1].hp, MAX_HP);
        assert!(wolf_dist(&g, id) > 16, "{}", wolf_dist(&g, id));
        // Un vol ne nourrit pas : la caresse n'apprivoise pas.
        assert_eq!(g.animals()[&id].fed_until, None);
        g.players.get_mut(&1).unwrap().inventory.clear();
        pet(&mut g, 1, id, at, unix_now());
        assert_eq!(g.animals()[&id].tamed_by, None);
    }

    /// La nuit, un loup à `dx` tuiles à l'est d'alice, à qui elle vient de lancer son seul poisson.
    fn fed_wolf(dx: i32) -> (Game, EntityId, Receiver<ServerMsg>, Instant) {
        let (mut g, id, rx, now) = wolf_night(dx);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Fish, 1)];
        g.players.get_mut(&1).unwrap().throw_item = Item::Fish;
        g.event(Event::Msg(1, ClientMsg::Throw(Dir::East)), now);
        assert!(g.animals()[&id].fed_until.is_some());
        (g, id, rx, now)
    }

    fn logged(rx: &mut Receiver<ServerMsg>, text: &str) -> bool {
        drain_msgs(rx).iter().any(|m| matches!(m, ServerMsg::Log(l) if l.text == text))
    }

    #[test]
    fn petting_a_wolf_eating_a_thrown_fish_tames_it() {
        let (mut g, id, mut rx, now) = fed_wolf(1);
        g.event(Event::Msg(1, ClientMsg::Interact(Dir::East)), now);
        assert_eq!(g.animals()[&id].tamed_by.as_deref(), Some("alice"));
        assert!(logged(&mut rx, "The wolf will follow you now."));
        // Une fois apprivoisé, plus besoin qu'il mange pour basculer suit / reste.
        pet(&mut g, 1, id, now + FED_FOR, unix_now());
        assert!(g.animals()[&id].staying);
        assert!(logged(&mut rx, "The wolf stays here."));
    }

    #[test]
    fn petting_an_unfed_horse_does_not_tame_it() {
        let (mut g, horse, _rx, now) = setup(Species::Horse, (1, 0));
        pet(&mut g, 1, horse, now, unix_now());
        assert_eq!(g.animals()[&horse].tamed_by, None);
    }

    #[test]
    fn horse_fed_wheat_then_petted_follows() {
        let (mut g, horse, mut rx, now) = setup(Species::Horse, (1, 0));
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wheat, 1)];
        pet(&mut g, 1, horse, now, unix_now());
        assert!(g.players[&1].inventory.is_empty());
        assert_eq!(g.animals()[&horse].tamed_by, None, "le premier geste nourrit");
        pet(&mut g, 1, horse, now, unix_now());
        assert_eq!(g.animals()[&horse].tamed_by.as_deref(), Some("alice"));
        assert!(logged(&mut rx, "The horse will follow you now."));
        let p = g.animals()[&horse].pos();
        g.move_animal(horse, Pos::new(p.x + 12, p.y));
        run(&mut g, now, 10);
        assert!(g.animals()[&horse].pos().dist(g.players[&1].pos) <= FOLLOW_DIST + 1);
    }

    #[test]
    fn horse_fed_the_last_wheat_waits_to_be_petted() {
        let (mut g, horse, _rx, now) = setup(Species::Horse, (1, 0));
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wheat, 1)];
        let pos = g.animals()[&horse].pos();
        pet(&mut g, 1, horse, now, unix_now());
        assert!(g.players[&1].inventory.is_empty());
        run(&mut g, now, 10);
        assert_eq!(g.animals()[&horse].pos(), pos);
        pet(&mut g, 1, horse, now + Duration::from_secs(10), unix_now());
        assert_eq!(g.animals()[&horse].tamed_by.as_deref(), Some("alice"));
    }

    #[test]
    fn two_fed_horses_make_a_foal() {
        let (mut g, horse, _rx, now) = setup(Species::Horse, (1, 0));
        let o = g.players[&1].pos;
        let other = g.insert_animal(Species::Horse, o.step(Dir::West), None, false, now).unwrap();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wheat, 2)];
        for parent in [horse, other] {
            pet(&mut g, 1, parent, now, unix_now());
        }
        breed(&mut g, now);
        assert_eq!(g.animals().len(), 3);
        assert!(g.animals().values().all(|a| a.species == Species::Horse));
    }

    #[test]
    fn a_wolf_that_has_finished_eating_cannot_be_tamed() {
        let (mut g, id, _rx, now) = fed_wolf(1);
        pet(&mut g, 1, id, now + FED_FOR, unix_now());
        assert_eq!(g.animals()[&id].tamed_by, None);
    }

    #[test]
    fn fed_wild_wolf_stays_still_and_does_not_bite() {
        // Au contact (mordrait), proche (fuirait en plein jour), et effrayé (détalerait).
        for (dx, hour, scared) in [(1, 21, false), (3, 21, false), (2, 12, false), (2, 21, true)] {
            let (mut g, id, _rx, now) = fed_wolf(dx);
            g.set_hour(hour);
            g.animal_mut(id).scared_until = scared.then_some(now + SCARED_FOR);
            let pos = g.animals()[&id].pos();
            run(&mut g, now, 30);
            assert_eq!(g.players[&1].hp, MAX_HP, "{dx} {hour} {scared}");
            assert_eq!(g.animals()[&id].pos(), pos, "{dx} {hour} {scared}");
        }
    }

    #[test]
    fn two_fed_wolves_make_no_cub() {
        let (mut g, id, _rx, now) = setup(Species::Wolf, (1, 0));
        let o = g.players[&1].pos;
        let other = g.insert_animal(Species::Wolf, o.step(Dir::West), None, false, now).unwrap();
        for wolf in [id, other] {
            g.animal_mut(wolf).fed_until = Some(now + FED_FOR);
        }
        breed(&mut g, now);
        assert_eq!(g.animals().len(), 2);
    }

    #[test]
    fn tamed_wolf_scares_a_wild_wolf() {
        let (mut g, id, mut rx, now) = wolf_night(1);
        g.animal_mut(id).tamed_by = Some("alice".into());
        let o = g.players[&1].pos;
        let wild = g.insert_animal(Species::Wolf, Pos::new(o.x - 3, o.y), None, false, now).unwrap();
        run(&mut g, now, 2);
        assert!(g.animals()[&wild].scared_until.is_some());
        assert_eq!(g.players[&1].hp, MAX_HP);
        assert!(logged(&mut rx, "The wolf barks at the wolf."));
    }

    #[test]
    fn tamed_wolf_stays_in_the_morning_until_released() {
        let (mut g, id, _rx, now) = wolf_night(1);
        g.animal_mut(id).tamed_by = Some("alice".into());
        g.set_hour(12);
        // Chaque tick espacé d'une minute passe par `Game::prowl`.
        g.tick(now + Duration::from_secs(60));
        assert!(g.animals().contains_key(&id), "apprivoisé : reste au matin");
        g.move_animal(id, g.players[&1].pos.step(Dir::East));
        g.players.get_mut(&1).unwrap().facing = Dir::East;
        g.event(Event::Msg(1, ClientMsg::Chat("/release".into())), now + Duration::from_secs(61));
        assert_eq!(g.animals()[&id].tamed_by, None);
        g.tick(now + Duration::from_secs(120));
        assert!(!g.animals().contains_key(&id), "relâché de jour : disparaît");
    }

    #[test]
    fn hunting_wolf_walks_around_a_wall() {
        // Mur de 7 tuiles entre le loup et alice, passage aux deux bouts.
        let (mut g, id, _rx, now) = wolf_night(5);
        let o = g.players[&1].pos;
        for dy in -3..=3 {
            g.world.set_tile(Pos::new(o.x + 2, o.y + dy), Tile::Wall);
        }
        run(&mut g, now, 20);
        assert!(g.players[&1].hp < MAX_HP, "jamais mordu, loup à {}", wolf_dist(&g, id));
    }

    #[test]
    fn walled_in_player_is_never_bitten() {
        let (mut g, _, _rx, now) = wolf_night(5);
        let o = g.players[&1].pos;
        for (dx, dy) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy))) {
            if (dx, dy) != (0, 0) {
                g.world.set_tile(Pos::new(o.x + dx, o.y + dy), Tile::Wall);
            }
        }
        run(&mut g, now, 30);
        assert_eq!(g.players[&1].hp, MAX_HP);
    }

    #[test]
    fn hunting_wolf_stays_out_of_the_light() {
        // Torche entre le loup et alice, qui reste dans le noir (à 6 tuiles de la torche).
        let (mut g, id, _rx, now) = wolf_night(10);
        let o = g.players[&1].pos;
        let torch = Pos::new(o.x + 6, o.y);
        g.world.set_tile(torch, Tile::Torch);
        // Loup dans le noir juste au nord de la lumière : il la contourne sans y entrer.
        g.move_animal(id, Pos::new(o.x + 6, o.y - 6));
        for i in 0..400 {
            step(&mut g, now + Duration::from_millis(i * 50));
            let p = g.animals()[&id].pos();
            assert!(!g.is_lit(p), "loup éclairé en {p:?}");
        }
    }

    #[test]
    fn scared_wolf_runs_from_its_prey() {
        let (mut g, id, _rx, now) = wolf_night(2);
        g.animal_mut(id).scared_until = Some(now + SCARED_FOR);
        run(&mut g, now, 3);
        assert_eq!(g.players[&1].hp, MAX_HP);
        assert!(wolf_dist(&g, id) > 6, "{}", wolf_dist(&g, id));
    }

    #[test]
    fn two_wolves_bite_at_most_once_per_second() {
        let (mut g, _, _rx, now) = wolf_night(1);
        let o = g.players[&1].pos;
        g.insert_animal(Species::Wolf, o.step(Dir::West), None, false, now).unwrap();
        let (mut hp, mut last) = (MAX_HP, None::<Instant>);
        for i in 0..80 {
            let at = now + Duration::from_millis(i * 50);
            step(&mut g, at);
            let new = g.players[&1].hp;
            if new != hp {
                assert_eq!(hp - new, 2);
                assert!(last.is_none_or(|t| at - t >= Duration::from_secs(1)));
                (hp, last) = (new, Some(at));
            }
        }
        assert!(hp <= MAX_HP - 4, "deux morsures au moins : {hp}");
    }

    #[test]
    fn cow_at_night_does_not_hunt() {
        let (mut g, id, _rx, now) = setup(Species::Cow, (3, 0));
        g.set_hour(21);
        run(&mut g, now, 30);
        assert_eq!(g.players[&1].hp, MAX_HP);
        assert!(g.animals().contains_key(&id));
    }

    /// Chien d'alice (`owner`) à 1 tuile au sud d'elle, prié de rester ou non, loup à `dx` tuiles à l'est du chien, la nuit.
    fn dog_and_wolf(
        dx: i32,
        owner: Option<&str>,
        staying: bool,
    ) -> (Game, EntityId, Receiver<ServerMsg>, Instant) {
        let (mut g, dog, mut rx, now) = setup(Species::Dog, (0, 1));
        g.set_hour(21);
        let d = g.animal_mut(dog);
        d.tamed_by = owner.map(str::to_string);
        d.staying = staying;
        let p = g.animals()[&dog].pos();
        let wolf = g.insert_animal(Species::Wolf, Pos::new(p.x + dx, p.y), None, false, now).unwrap();
        // Seul le chien agit au premier pas.
        g.animal_mut(wolf).next_step = now + Duration::from_secs(60);
        while rx.try_recv().is_ok() {}
        (g, wolf, rx, now)
    }

    fn barks(rx: &mut Receiver<ServerMsg>) -> usize {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|m| matches!(m, ServerMsg::Log(l) if l.text == "The dog barks at the wolf."))
            .count()
    }

    #[test]
    fn tamed_dog_scares_wolves_within_five_tiles() {
        // `staying` : le chien ne bouge pas, la distance est exacte.
        for (case, dx, owner, scared) in [
            ("à 5", 5, Some("alice"), true),
            ("à 6", 6, Some("alice"), false),
            ("maître hors ligne", 5, Some("bob"), false),
            ("sauvage", 5, None, false),
        ] {
            let (mut g, wolf, mut rx, now) = dog_and_wolf(dx, owner, true);
            step(&mut g, now);
            assert_eq!(g.animals()[&wolf].scared_until, scared.then(|| now + SCARED_FOR), "{case}");
            assert_eq!(barks(&mut rx), usize::from(scared), "{case}");
        }
    }

    #[test]
    fn following_dog_guards_and_barks_once_per_scare() {
        let (mut g, wolf, mut rx, now) = dog_and_wolf(3, Some("alice"), false);
        step(&mut g, now);
        assert!(g.animals()[&wolf].scared_until.is_some());
        // Loup enfermé à portée : un seul aboiement tant qu'il est effrayé, un autre ensuite.
        surround(&mut g, wolf, Tile::Wall);
        run(&mut g, now, 7);
        assert_eq!(barks(&mut rx), 1);
        run(&mut g, now + SCARED_FOR, 2);
        assert_eq!(barks(&mut rx), 1);
    }

    #[test]
    fn dog_protects_its_owner_from_a_wolf() {
        let (mut g, wolf, _rx, now) = dog_and_wolf(4, Some("alice"), false);
        g.animal_mut(wolf).next_step = now;
        run(&mut g, now, 8);
        assert_eq!(g.players[&1].hp, MAX_HP);
    }

    #[test]
    fn guardian_strikes_by_day_in_the_light_and_despite_a_lantern() {
        type Prepare = fn(&mut Game);
        let cases: [(&str, Prepare); 4] = [
            ("de jour", |g| g.set_hour(12)),
            ("de nuit", |g| g.set_hour(21)),
            ("éclairé", |g| {
                g.set_hour(21);
                // Feu (rayon 8) entre les deux : joueur, gardien et chemin sont éclairés.
                let p = g.players[&1].pos;
                g.world.set_tile(Pos::new(p.x + 2, p.y - 1), Tile::Campfire);
            }),
            ("porte une lanterne", |g| {
                g.set_hour(21);
                g.players.get_mut(&1).unwrap().inventory = vec![(Item::Lantern, 1)];
            }),
        ];
        for (case, prepare) in cases {
            let (mut g, id, mut rx, now) = setup(Species::Guardian, (5, 0));
            prepare(&mut g);
            drain_msgs(&mut rx);
            let mut at = now;
            while g.players[&1].hp == MAX_HP {
                assert!(at < now + Duration::from_secs(10), "{case} : jamais frappé");
                step(&mut g, at);
                at += Duration::from_millis(50);
            }
            assert_eq!(g.players[&1].hp, MAX_HP - 3, "{case}");
            assert_eq!(g.animals()[&id].pos().dist(g.players[&1].pos), 1, "{case}");
            assert!(logged(&mut rx, "The guardian strikes you!"), "{case}");
        }
    }

    #[test]
    fn guardian_ignores_a_sleeping_or_away_player() {
        for (case, asleep, away) in [("couché", true, false), ("absent", false, true)] {
            let (mut g, id, _rx, now) = setup(Species::Guardian, (3, 0));
            let p = g.players.get_mut(&1).unwrap();
            (p.asleep, p.away) = (asleep, away);
            let pos = g.animals()[&id].pos();
            run(&mut g, now, 10);
            assert_eq!(g.animals()[&id].pos(), pos, "{case}");
            assert_eq!(g.players[&1].hp, MAX_HP, "{case}");
        }
    }

    #[test]
    fn guardian_stands_still_without_prey_in_range() {
        let (mut g, id, _rx, now) = setup(Species::Guardian, (9, 0));
        let pos = g.animals()[&id].pos();
        run(&mut g, now, 30);
        assert_eq!(g.animals()[&id].pos(), pos);
        assert_eq!(g.players[&1].hp, MAX_HP);
    }

    #[test]
    fn tamed_dog_does_not_scare_the_guardian() {
        let (mut g, dog, mut rx, now) = setup(Species::Dog, (0, 1));
        let d = g.animal_mut(dog);
        d.tamed_by = Some("alice".into());
        d.staying = true;
        let p = g.animals()[&dog].pos();
        let guardian = g.insert_animal(Species::Guardian, Pos::new(p.x + 3, p.y), None, false, now).unwrap();
        drain_msgs(&mut rx);
        run(&mut g, now, 5);
        assert_eq!(g.animals()[&guardian].scared_until, None);
        assert!(
            !drain_msgs(&mut rx).iter().any(|m| matches!(m, ServerMsg::Log(l) if l.text.contains("barks")))
        );
        assert!(g.players[&1].hp < MAX_HP, "le gardien attaque malgré le chien");
    }

    #[test]
    fn guardian_stays_in_the_morning() {
        let (mut g, id, _rx, now) = setup(Species::Guardian, (9, 0));
        g.set_hour(12);
        // Chaque tick espacé d'une minute passe par `Game::prowl`.
        g.tick(now + Duration::from_secs(60));
        assert!(g.animals().contains_key(&id));
    }

    /// Un colosse à l'est d'alice, au contact, et un joueur de plus par décalage de `others` depuis lui.
    fn colossus_and(others: &[(i32, i32)]) -> (Game, EntityId, Receiver<ServerMsg>, Instant) {
        let (mut g, id, rx, now) = setup(Species::Colossus, (1, 0));
        let pos = g.animals()[&id].pos();
        for (conn, (dx, dy)) in (2..).zip(others) {
            let (tx, _) = tokio::sync::mpsc::channel(crate::game::SEND_QUEUE);
            g.event(Event::Join { conn, name: format!("p{conn}"), tx }, now);
            g.players.get_mut(&conn).unwrap().pos = Pos::new(pos.x + dx, pos.y + dy);
        }
        (g, id, rx, now)
    }

    #[test]
    fn the_colossus_slam_hits_every_player_within_two_tiles() {
        let (mut g, _, mut rx, now) = colossus_and(&[(2, 0), (3, 0), (0, 2), (0, -2)]);
        g.players.get_mut(&4).unwrap().asleep = true;
        g.players.get_mut(&5).unwrap().away = true;
        step(&mut g, now);
        let hp = |c: ConnId| g.players[&c].hp;
        assert_eq!([hp(1), hp(2)], [MAX_HP - 4; 2]);
        assert_eq!([hp(3), hp(4), hp(5)], [MAX_HP; 3], "trop loin, couché, absent");
        assert!(logged(&mut rx, "The colossus slams the ground!"));
    }

    #[test]
    fn a_player_passing_out_does_not_stop_the_slam() {
        let (mut g, id, _rx, now) = colossus_and(&[(2, 0)]);
        let pos = g.animals()[&id].pos();
        for conn in [1, 2] {
            let p = g.players.get_mut(&conn).unwrap();
            // Réveil dans la zone : pas de second coup.
            (p.hp, p.home) = (1, Some(pos.step(Dir::North)));
        }
        step(&mut g, now);
        assert_eq!([g.players[&1].hp, g.players[&2].hp], [MAX_HP; 2], "évanouis tous les deux, une fois");
    }

    #[test]
    fn a_colossus_without_prey_mends_up_to_its_full_hp() {
        for (species, start, mends) in [(Species::Colossus, 50, true), (Species::Guardian, 5, false)] {
            let (mut g, id, _rx, now) = setup(species, (15, 0));
            g.animal_mut(id).hp = start;
            step(&mut g, now);
            assert_eq!(g.animals()[&id].hp, start + u8::from(mends));
            run(&mut g, now, 30);
            assert_eq!(g.animals()[&id].hp, if mends { species.def().ai.hp } else { start });
        }
    }

    #[test]
    fn a_colossus_with_a_prey_does_not_mend() {
        let (mut g, id, _rx, now) = setup(Species::Colossus, (8, 0));
        g.animal_mut(id).hp = 50;
        step(&mut g, now);
        assert_eq!(g.animals()[&id].hp, 50);
    }

    #[test]
    fn the_guardian_still_strikes_one_player() {
        let (mut g, id, mut rx, now) = setup(Species::Guardian, (1, 0));
        let pos = g.animals()[&id].pos();
        let (tx, _bob) = tokio::sync::mpsc::channel(crate::game::SEND_QUEUE);
        g.event(Event::Join { conn: 2, name: "bob".into(), tx }, now);
        g.players.get_mut(&2).unwrap().pos = Pos::new(pos.x + 2, pos.y);
        step(&mut g, now);
        assert_eq!([g.players[&1].hp, g.players[&2].hp], [MAX_HP - 3, MAX_HP]);
        assert!(logged(&mut rx, "The guardian strikes you!"));
    }

    #[test]
    fn a_stealthy_player_is_no_prey_until_a_throw() {
        let (mut g, id, _rx, now) = setup(Species::Guardian, (3, 0));
        let pos = g.animals()[&id].pos();
        let p = g.players.get_mut(&1).unwrap();
        p.add_buff(Buff::Stealth, now);
        p.inventory = vec![(Item::Stone, 1)];
        run(&mut g, now, 10);
        assert_eq!((g.animals()[&id].pos(), g.players[&1].hp), (pos, MAX_HP));
        let after = now + Duration::from_secs(10);
        g.event(Event::Msg(1, ClientMsg::Throw(Dir::West)), after);
        run(&mut g, after, 5);
        assert!(g.players[&1].hp < MAX_HP);
    }

    #[test]
    fn a_slam_still_hits_a_stealthy_player() {
        let (mut g, _, _rx, now) = colossus_and(&[(2, 0)]);
        g.players.get_mut(&2).unwrap().add_buff(Buff::Stealth, now);
        step(&mut g, now);
        assert_eq!(g.players[&2].hp, MAX_HP - 4);
    }
}
