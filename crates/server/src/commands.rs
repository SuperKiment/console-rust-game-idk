//! Commandes de chat (`/help`, `/who`, `/seen`, `/afk`, `/me`, `/roll`, `/msg`, `/r`, `/tp`, `/sethome`, `/home`, `/spawn`, `/back`, `/ride`, `/read`, `/release`, `/pets`, `/name`, `/sign`, `/throw`, `/cook`, `/craft`, `/brew`, `/trade`, `/eat`, `/drink`, `/give`, `/put`, `/take`) : un message commençant par `/` n'est pas diffusé.
//! Ajouter une commande = une entrée dans [`COMMANDS`] et sa fonction.
//! [`console`] : commandes de l'hôte sur l'entrée standard du serveur (`/save`, `/say`, `/list`, `/kick`, `/weather`, `/time`, `/give`, `/msg`, `/tp`).

use std::time::Instant;

use idk_shared::content::{Effect, Item, Tile};
use idk_shared::geo::Pos;
use idk_shared::protocol::{EntityId, LogKind, MAX_HP, ServerMsg};

use crate::game::{
    CAMPFIRE, CAULDRON, ConnId, DRINKS, Game, Inventory, MAX_MAIL, MAX_STACK, STALL, Station, WORKBENCH,
    clean_chat, remove_items, unix_now,
};

pub struct Command {
    pub name: &'static str,
    /// Forme affichée : nom puis arguments, sans le `/` (ex. `msg <name> <text>`).
    pub usage: &'static str,
    pub help: &'static str,
    /// Reçoit les arguments déjà trimés (peuvent être vides).
    pub run: fn(&mut Game, ConnId, &str),
}

pub const COMMANDS: &[Command] = &[
    Command { name: "help", usage: "help", help: "list the commands", run: help },
    Command { name: "who", usage: "who", help: "players online, distance and direction", run: who },
    Command { name: "seen", usage: "seen <name>", help: "when a player was last online", run: seen },
    Command { name: "afk", usage: "afk", help: "tell everyone you are away", run: afk },
    Command { name: "me", usage: "me <action>", help: "describe an action to everyone", run: me },
    Command {
        name: "roll",
        usage: "roll [n]",
        help: "roll a die (1-n, default 6), seen by everyone",
        run: roll,
    },
    Command { name: "msg", usage: "msg <name> <text>", help: "private message", run: msg },
    Command { name: "r", usage: "r <text>", help: "reply to your last private message", run: reply },
    Command { name: "tp", usage: "tp <name>", help: "teleport next to a player", run: tp },
    Command { name: "sethome", usage: "sethome", help: "remember this spot as your home", run: sethome },
    Command { name: "home", usage: "home", help: "teleport to your home (or spawn)", run: home },
    Command { name: "spawn", usage: "spawn", help: "teleport to the spawn point", run: spawn },
    Command {
        name: "back",
        usage: "back",
        help: "return to where you were before your last teleport",
        run: back,
    },
    Command { name: "ride", usage: "ride", help: "ride your horse, again to get off", run: ride },
    Command { name: "read", usage: "read", help: "read your treasure map", run: read },
    Command { name: "release", usage: "release", help: "set free the animal you face", run: release },
    Command { name: "pets", usage: "pets", help: "your animals, distance and direction", run: pets },
    Command { name: "name", usage: "name <name>", help: "name the animal you face", run: name },
    Command { name: "sign", usage: "sign <text>", help: "write on the sign you face", run: sign },
    Command {
        name: "throw",
        usage: "throw <item>",
        help: "throw an item ahead, f throws it again",
        run: throw,
    },
    Command {
        name: "cook",
        usage: "cook <dish> [n]",
        help: "cook dishes at the campfire you face",
        run: cook,
    },
    Command {
        name: "craft",
        usage: "craft <item> [n]",
        help: "craft items at the workbench you face",
        run: craft,
    },
    Command {
        name: "brew",
        usage: "brew <potion> [n]",
        help: "brew potions at the cauldron you face",
        run: brew,
    },
    Command {
        name: "trade",
        usage: "trade <item> [n]",
        help: "trade for items at the stall you face",
        run: trade,
    },
    Command { name: "eat", usage: "eat [item]", help: "eat to recover health", run: eat },
    Command {
        name: "drink",
        usage: "drink <potion>",
        help: "drink a potion, its effect lasts 60 s",
        run: drink,
    },
    Command {
        name: "give",
        usage: "give <item> [n]",
        help: "give items to the player you face or stand on",
        run: give,
    },
    Command { name: "put", usage: "put <item> [n]", help: "put items in the chest you face", run: put },
    Command { name: "take", usage: "take <item> [n]", help: "take items from the chest you face", run: take },
];

/// Exécute une commande. `line` est le texte du chat sans le `/` initial.
pub fn run(game: &mut Game, conn: ConnId, line: &str) {
    let line = line.trim();
    let (name, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    // `/` seul : aide.
    let name = if name.is_empty() { "help" } else { name };
    match COMMANDS.iter().find(|c| c.name.eq_ignore_ascii_case(name)) {
        Some(c) => (c.run)(game, conn, args.trim()),
        None => game.tell(conn, LogKind::Info, format!("Unknown command /{name}, try /help.")),
    }
}

/// Commande de la console de l'hôte (entrée standard du serveur). Table à part de [`COMMANDS`] :
/// jamais accessible aux joueurs. `line` peut commencer par `/` (optionnel). Renvoie `true` pour
/// `/save` : l'écriture du monde est faite par l'appelant (`run`), pas par `Game`.
pub fn console(game: &mut Game, line: &str) -> bool {
    let line = line.trim();
    let line = line.strip_prefix('/').unwrap_or(line);
    if line.is_empty() {
        return false;
    }
    let (name, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let args = args.trim();
    match name.to_ascii_lowercase().as_str() {
        "save" => return true,
        "say" => match clean_chat(args) {
            Some(text) => game.broadcast_log(LogKind::System, format!("[host] {text}")),
            None => tracing::warn!("usage: /say <text>"),
        },
        "msg" => console_msg(game, args),
        "list" => console_list(game),
        "kick" => console_kick(game, args),
        "give" => console_give(game, args),
        "tp" => console_tp(game, args),
        "weather" => {
            game.skip_weather();
            tracing::info!("weather will change on next tick");
        }
        "time" => match args.to_ascii_lowercase().as_str() {
            "day" => {
                game.set_hour(7);
                tracing::info!("time set to 07:00");
            }
            "night" => {
                game.set_hour(21);
                tracing::info!("time set to 21:00");
            }
            _ => tracing::warn!("usage: /time day|night"),
        },
        _ => {
            tracing::warn!(
                "unknown console command /{name}, try /save /say /msg /list /kick /weather /time /give /tp"
            )
        }
    }
    false
}

fn console_list(game: &Game) {
    if game.players.is_empty() {
        return tracing::info!("no player online");
    }
    let mut players: Vec<_> = game.players.values().collect();
    players.sort_by(|a, b| a.name.cmp(&b.name));
    for p in players {
        tracing::info!("{} {},{}", p.name, p.pos.x, p.pos.y);
    }
}

/// `/msg <nom> <texte>` : message privé de l'hôte à un joueur en ligne (nom à espaces possible, casse ASCII ignorée).
fn console_msg(game: &mut Game, args: &str) {
    const USAGE: &str = "usage: /msg <name> <text>";
    let Some(name) =
        longest_name_prefix(game.players.values().map(|p| p.name.as_str()), args).map(str::to_owned)
    else {
        // Pas d'espace : nom seul sans texte (ou rien du tout).
        if !args.contains(' ') {
            return tracing::warn!("{USAGE}");
        }
        let first = args.split(' ').next().unwrap_or(args);
        return tracing::warn!("no player named {first} online");
    };
    let Some(text) = clean_chat(&args[name.len()..]) else { return tracing::warn!("{USAGE}") };
    let Some((&conn, _)) = game.players.iter().find(|(_, p)| p.name == name) else { return };
    game.tell(conn, LogKind::System, format!("[host] (private) {text}"));
    tracing::info!("sent to {name}");
}

fn console_kick(game: &mut Game, name: &str) {
    if name.is_empty() {
        return tracing::warn!("usage: /kick <name>");
    }
    // Comme `/tp` : tout l'argument est le nom, casse ASCII ignorée.
    let Some((&conn, p)) = game.players.iter().find(|(_, p)| p.name.eq_ignore_ascii_case(name)) else {
        return tracing::warn!("no player named {name} online");
    };
    p.send(ServerMsg::Rejected("kicked by host".into()));
    // La chute du `tx` (retrait de `players`) ferme la connexion ; le `Leave` tardif de la tâche réseau est sans effet.
    game.leave(conn);
}

/// Quantité de `/give` : un mot fait de chiffres qui déborde `i64` est saturé ; `None` si ce n'est pas un nombre.
fn parse_give_count(word: &str) -> Option<i64> {
    word.parse().ok().or_else(|| {
        let digits = word.strip_prefix('-').unwrap_or(word);
        let number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        number.then_some(if digits.len() < word.len() { i64::MIN } else { i64::MAX })
    })
}

/// `/give <nom> <objet> [n]` : analyse depuis la droite (le nom peut contenir des espaces).
fn console_give(game: &mut Game, args: &str) {
    const USAGE: &str = "usage: /give <name> <item> [n]";
    let (rest, last) = args.rsplit_once(char::is_whitespace).unwrap_or(("", args));
    // `n` lu en i64 (0 et négatifs reconnus comme nombres) puis ramené à u32 : « pile pleine » refuse proprement un grand n.
    let (rest, word, n) = match parse_give_count(last) {
        Some(n) if n >= 1 => match rest.trim_end().rsplit_once(char::is_whitespace) {
            Some((name, word)) => (name, word, u32::try_from(n).unwrap_or(u32::MAX)),
            None => return tracing::warn!("{USAGE}"),
        },
        Some(_) => return tracing::warn!("n must be at least 1"),
        None => (rest, last, 1),
    };
    let name = rest.trim();
    if name.is_empty() || word.is_empty() {
        return tracing::warn!("{USAGE}");
    }
    let Some(&item) = Item::ALL.iter().find(|i| i.def().name.eq_ignore_ascii_case(word)) else {
        return tracing::warn!("unknown item {word}");
    };
    let Some((&conn, p)) = game.players.iter().find(|(_, p)| p.name.eq_ignore_ascii_case(name)) else {
        return tracing::warn!("no player named {name} online");
    };
    let held = u32::from(count_of(&p.inventory, item));
    if held.saturating_add(n) > u32::from(MAX_STACK) {
        return tracing::warn!("{}'s bag is full", p.name);
    }
    let (player_name, item_name) = (p.name.clone(), item.def().name);
    let n = n as u16; // <= MAX_STACK vérifié ci-dessus
    add_items(&mut game.players.get_mut(&conn).expect("player found above").inventory, item, n);
    game.send_inventory(conn);
    game.tell(conn, LogKind::Info, format!("The host gives you {n} {item_name}."));
    tracing::info!("gave {n} {item_name} to {player_name}");
}

/// Valeur absolue maximale des coordonnées de `/tp` (au-delà, les calculs de distance débordent).
const MAX_COORD: i32 = 1_000_000;

/// `/tp <nom> <x> <y>` : téléporte un joueur en ligne (analyse depuis la droite, le nom peut contenir des espaces).
fn console_tp(game: &mut Game, args: &str) {
    const USAGE: &str = "usage: /tp <name> <x> <y>";
    let Some((rest, y)) = args.rsplit_once(char::is_whitespace) else { return tracing::warn!("{USAGE}") };
    let Some((name, x)) = rest.trim_end().rsplit_once(char::is_whitespace) else {
        return tracing::warn!("{USAGE}");
    };
    let (Ok(x), Ok(y)) = (x.parse::<i32>(), y.parse::<i32>()) else { return tracing::warn!("{USAGE}") };
    if x.unsigned_abs().max(y.unsigned_abs()) > MAX_COORD.unsigned_abs() {
        return tracing::warn!("x and y must be between -{MAX_COORD} and {MAX_COORD}");
    }
    let name = name.trim();
    if name.is_empty() {
        return tracing::warn!("{USAGE}");
    }
    let Some((&conn, p)) = game.players.iter().find(|(_, p)| p.name.eq_ignore_ascii_case(name)) else {
        return tracing::warn!("no player named {name} online");
    };
    let name = p.name.clone();
    let target = Pos::new(x, y);
    let spot = if crate::ai::free(game, target) { Some(target) } else { game.free_spot_near(target) };
    let Some(spot) = spot else { return tracing::warn!("spot {x},{y} is blocked") };
    game.teleport_player(conn, spot);
    game.effect(spot, Effect::Dust);
    game.tell(conn, LogKind::System, format!("[host] teleported you to {}, {}.", spot.x, spot.y));
    tracing::info!("{name} teleported to {},{}", spot.x, spot.y);
}

fn usage(game: &Game, conn: ConnId, name: &str) {
    if let Some(c) = COMMANDS.iter().find(|c| c.name == name) {
        game.tell(conn, LogKind::Info, format!("Usage: /{}", c.usage));
    }
}

fn help(game: &mut Game, conn: ConnId, _args: &str) {
    for c in COMMANDS {
        game.tell(conn, LogKind::Info, format!("/{} — {}", c.usage, c.help));
    }
}

fn who(game: &mut Game, conn: ConnId, _args: &str) {
    let Some(me) = game.players.get(&conn).map(|p| p.pos) else { return };
    let mut lines: Vec<(String, String)> = game
        .players
        .iter()
        .map(|(c, p)| {
            let mut label = if *c == conn { format!("{} (you)", p.name) } else { p.name.clone() };
            if p.away {
                label.push_str(" (away)");
            }
            if p.asleep {
                label.push_str(" (asleep)");
            }
            let place = if p.pos.dist(me) < 2 {
                "here".to_string()
            } else {
                format!("{} tiles {}", p.pos.dist(me), me.compass(p.pos))
            };
            (p.name.clone(), format!("{label} — {place}"))
        })
        .collect();
    lines.sort();
    for (_, line) in lines {
        game.tell(conn, LogKind::Info, line);
    }
}

fn seen(game: &mut Game, conn: ConnId, args: &str) {
    if args.is_empty() {
        return usage(game, conn, "seen");
    }
    // Tout l'argument est le nom (qui peut contenir des espaces), casse ASCII ignorée.
    let text = if let Some(p) = game.players.values().find(|p| p.name.eq_ignore_ascii_case(args)) {
        format!("{} is online.", p.name)
    } else if let Some((name, left)) =
        // Le nom écrit exactement gagne (monde ancien avec bob et Bob).
        game
            .offline
            .get_key_value(args)
            .or_else(|| game.offline.iter().find(|(n, _)| n.eq_ignore_ascii_case(args)))
            .map(|(n, v)| (n, v.4))
    {
        let secs = unix_now().saturating_sub(left);
        if secs < 60 {
            format!("{name} left just now.")
        } else {
            format!("{name} was last seen {} ago.", ago(secs))
        }
    } else {
        format!("Nobody named {args} has played here.")
    };
    game.tell(conn, LogKind::Info, text);
}

/// Durée lisible (appelant : 60 s et plus) : minutes sous 1 h, heures sous 1 jour, sinon jours.
fn ago(secs: u64) -> String {
    match secs {
        0..3600 => format!("{} min", secs / 60),
        3600..86400 => format!("{} h", secs / 3600),
        _ => match secs / 86400 {
            1 => "1 day".to_string(),
            d => format!("{d} days"),
        },
    }
}

/// `/afk` : bascule absent/présent, annoncé à tous.
fn afk(game: &mut Game, conn: ConnId, _args: &str) {
    let Some(p) = game.players.get(&conn) else { return };
    if p.away {
        return game.back_from_away(conn);
    }
    game.set_away(conn);
}

fn me(game: &mut Game, conn: ConnId, args: &str) {
    if args.is_empty() {
        return usage(game, conn, "me");
    }
    let Some(name) = game.players.get(&conn).map(|p| p.name.clone()) else { return };
    game.broadcast_log(LogKind::Info, format!("* {name} {args}"));
}

/// `/roll [n]` : dé de 1 à n (6 par défaut, n de 2 à 1000), résultat diffusé à tous.
fn roll(game: &mut Game, conn: ConnId, args: &str) {
    let n = if args.is_empty() {
        Some(6)
    } else {
        args.trim().parse::<u32>().ok().filter(|n| (2..=1000).contains(n))
    };
    let Some(n) = n else { return usage(game, conn, "roll") };
    let Some(name) = game.players.get(&conn).map(|p| p.name.clone()) else { return };
    let v = 1 + game.rng.below(n as usize);
    game.broadcast_log(LogKind::Info, format!("* {name} rolls {v} (1-{n})"));
}

/// Les noms peuvent contenir des espaces : le plus long nom (casse ASCII ignorée) suivi d'un espace dans `args`.
/// À longueur égale (monde ancien avec bob et Bob), le nom écrit exactement gagne.
fn longest_name_prefix<'a>(names: impl Iterator<Item = &'a str>, args: &str) -> Option<&'a str> {
    names
        .filter(|n| {
            args.get(..n.len()).is_some_and(|h| h.eq_ignore_ascii_case(n)) && args[n.len()..].starts_with(' ')
        })
        .max_by_key(|n| (n.len(), args.starts_with(n)))
}

fn msg(game: &mut Game, conn: ConnId, args: &str) {
    let Some(from) = game.players.get(&conn).map(|p| p.name.clone()) else { return };
    let online = longest_name_prefix(game.players.values().map(|p| p.name.as_str()), args).map(str::to_owned);
    let Some(to_name) = online else {
        // Hors ligne : le message est remis à sa prochaine connexion.
        let offline = longest_name_prefix(game.offline.keys().map(String::as_str), args).map(str::to_owned);
        if let Some(to_name) = offline {
            let text = args[to_name.len()..].trim();
            if !text.is_empty() {
                let queue = game.mail.entry(to_name.clone()).or_default();
                queue.push((from, text.to_owned()));
                if queue.len() > MAX_MAIL {
                    queue.remove(0);
                }
                return game.tell(
                    conn,
                    LogKind::Info,
                    format!("{to_name} is offline, they will get your message when they join."),
                );
            }
        }
        // Un seul mot (ou rien) : arguments manquants ; sinon le nom donné n'existe pas.
        return match args.split_once(char::is_whitespace) {
            Some((name, text)) if !text.trim().is_empty() => {
                game.tell(conn, LogKind::Info, format!("No player named {name} online."));
            }
            _ => usage(game, conn, "msg"),
        };
    };
    let Some(to_conn) = game.conn_of(&to_name) else { return };
    let text = args[to_name.len()..].trim();
    if text.is_empty() {
        return usage(game, conn, "msg");
    }
    let kind = LogKind::Chat { from: format!("{from} -> {to_name}") };
    game.tell(conn, kind.clone(), text);
    if to_conn != conn {
        game.tell(to_conn, kind, text);
        if let Some(p) = game.players.get_mut(&to_conn) {
            p.last_msg_from = Some(from);
        }
    }
}

fn reply(game: &mut Game, conn: ConnId, args: &str) {
    if args.is_empty() {
        return usage(game, conn, "r");
    }
    let Some(name) = game.players.get(&conn).and_then(|p| p.last_msg_from.clone()) else {
        return game.tell(conn, LogKind::Info, "Nobody sent you a private message.");
    };
    msg(game, conn, &format!("{name} {args}"));
}

fn tp(game: &mut Game, conn: ConnId, args: &str) {
    if args.is_empty() {
        return usage(game, conn, "tp");
    }
    // Tout l'argument est le nom (qui peut contenir des espaces), casse ASCII ignorée.
    let Some((&to_conn, to)) = game.players.iter().find(|(_, p)| p.name.eq_ignore_ascii_case(args)) else {
        return game.tell(conn, LogKind::Info, format!("No player named {args} online."));
    };
    if to_conn == conn {
        return game.tell(conn, LogKind::Info, "You are already here.");
    }
    let (to_name, to_pos) = (to.name.clone(), to.pos);
    let Some(from) = game.players.get(&conn).map(|p| p.name.clone()) else { return };
    let Some(spot) = game.free_spot_near(to_pos) else {
        return game.tell(conn, LogKind::Info, format!("No room next to {to_name}."));
    };
    game.teleport_player(conn, spot);
    game.effect(spot, Effect::Dust);
    game.tell(conn, LogKind::Info, format!("You teleport to {to_name}."));
    game.tell(to_conn, LogKind::Info, format!("{from} teleported next to you."));
}

fn sethome(game: &mut Game, conn: ConnId, _args: &str) {
    let Some(pos) = game.players.get(&conn).map(|p| p.pos) else { return };
    if is_water(game, pos) {
        return game.tell(conn, LogKind::Info, "You can't live on the water.");
    }
    let Some(p) = game.players.get_mut(&conn) else { return };
    p.home = Some(pos);
    game.tell(conn, LogKind::Info, format!("Home set at {}, {}.", pos.x, pos.y));
}

fn home(game: &mut Game, conn: ConnId, _args: &str) {
    let Some(home) = game.players.get(&conn).map(|p| p.home) else { return };
    match home {
        Some(h) => go_to(game, conn, h, "Your home is blocked.", "You are already home.", "You go home."),
        None => {
            let spawn = game.world.spawn_point();
            go_to(
                game,
                conn,
                spawn,
                "The spawn point is blocked.",
                "You are already at the spawn point.",
                "No home set, back to spawn.",
            );
        }
    }
}

fn spawn(game: &mut Game, conn: ConnId, _args: &str) {
    let target = game.world.spawn_point();
    go_to(
        game,
        conn,
        target,
        "The spawn point is blocked.",
        "You are already at the spawn point.",
        "You go to the spawn point.",
    );
}

fn is_water(game: &mut Game, pos: Pos) -> bool {
    matches!(game.world.tile(pos), Tile::Water | Tile::DeepWater)
}

/// Où arrive un téléport vers `target` : la tuile si elle est libre, sinon sa première voisine libre (même
/// règle que `/tp`). Depuis un point sur l'eau (atteint en barque), la recherche part de la rive.
fn landing(game: &mut Game, mut target: Pos) -> Option<Pos> {
    if is_water(game, target) {
        target = game.nearest_walkable(target);
    }
    if crate::ai::free(game, target) { Some(target) } else { game.free_spot_near(target) }
}

/// Téléporte le joueur au plus près de `target` (`landing`), avec les messages donnés.
fn go_to(game: &mut Game, conn: ConnId, target: Pos, blocked: &str, already: &str, done: &str) {
    let Some(pos) = game.players.get(&conn).map(|p| p.pos) else { return };
    // Déjà sur place : la tuile n'est pas `free` (on l'occupe), on ne bouge pas.
    if pos == target {
        return game.tell(conn, LogKind::Info, already);
    }
    let Some(spot) = landing(game, target) else {
        return game.tell(conn, LogKind::Info, blocked);
    };
    game.teleport_player(conn, spot);
    game.effect(spot, Effect::Dust);
    game.tell(conn, LogKind::Info, done);
}

fn back(game: &mut Game, conn: ConnId, _args: &str) {
    let Some(p) = game.players.get(&conn) else { return };
    let Some(target) = p.back else {
        return game.tell(conn, LogKind::Info, "Nowhere to go back to.");
    };
    let Some(spot) = landing(game, target) else {
        return game.tell(conn, LogKind::Info, "That spot is blocked.");
    };
    game.teleport_player(conn, spot);
    game.effect(spot, Effect::Dust);
    game.tell(conn, LogKind::Info, "You go back.");
}

/// Nom de la monture au milieu d'une phrase : son nom donné, sinon « the horse ».
fn mount_name(game: &Game, id: EntityId) -> String {
    let a = &game.animals()[&id];
    a.name.clone().unwrap_or_else(|| a.label().to_lowercase())
}

/// `/ride` : monte son cheval, regardé ou sur sa tuile ; monté, en descend.
fn ride(game: &mut Game, conn: ConnId, _args: &str) {
    if let Some(id) = game.dismount(conn) {
        let text = format!("You get off {}.", mount_name(game, id));
        return game.tell(conn, LogKind::Info, text);
    }
    let Some(p) = game.players.get(&conn) else { return };
    let mount = [p.pos.step(p.facing), p.pos].into_iter().filter_map(|pos| game.animal_at(pos)).find(|id| {
        let a = &game.animals()[id];
        a.species.def().ai.rideable && a.tamed_by.as_deref() == Some(p.name.as_str())
    });
    let Some(id) = mount else {
        return game.tell(conn, LogKind::Info, "Face your own horse.");
    };
    if !p.inventory.iter().any(|&(i, _)| i == Item::Saddle) {
        return game.tell(conn, LogKind::Info, "You need a saddle.");
    }
    let pos = game.animals()[&id].pos();
    game.animal_mut(id).staying = false;
    let Some(p) = game.players.get_mut(&conn) else { return };
    p.riding = Some(id);
    p.pos = pos;
    p.asleep = false;
    let text = format!("You ride {}.", mount_name(game, id));
    game.tell(conn, LogKind::Info, text);
}

/// `/read` : distance et direction du trésor le plus proche. La carte n'est pas consommée.
fn read(game: &mut Game, conn: ConnId, _args: &str) {
    let Some(p) = game.players.get(&conn) else { return };
    if !p.inventory.iter().any(|&(i, _)| i == Item::Map) {
        return game.tell(conn, LogKind::Info, "You have no map.");
    }
    let pos = p.pos;
    let text = match game.world.treasure_near(pos) {
        None => "The map shows nothing around here.".to_string(),
        Some(t) if t == pos => "You stand on the cross. Step aside and dig.".to_string(),
        Some(t) => format!("The cross lies {} tiles {}.", pos.dist(t), pos.compass(t)),
    };
    game.tell(conn, LogKind::Info, text);
}

fn release(game: &mut Game, conn: ConnId, _args: &str) {
    let Some((name, target)) = game.players.get(&conn).map(|p| (p.name.clone(), p.pos.step(p.facing))) else {
        return;
    };
    let mine =
        game.animal_at(target).filter(|id| game.animals()[id].tamed_by.as_deref() == Some(name.as_str()));
    let Some(id) = mine else {
        return game.tell(conn, LogKind::Info, "Face one of your animals.");
    };
    let a = game.animal_mut(id);
    a.tamed_by = None;
    a.staying = false;
    let label = a.label();
    // Un animal sauvage n'a pas de nom.
    a.name = None;
    game.tell(conn, LogKind::Info, format!("{label} is free now."));
}

fn pets(game: &mut Game, conn: ConnId, _args: &str) {
    let Some((name, me)) = game.players.get(&conn).map(|p| (p.name.clone(), p.pos)) else { return };
    let mut lines: Vec<String> = game
        .animals()
        .values()
        .filter(|a| a.tamed_by.as_deref() == Some(name.as_str()))
        .map(|a| {
            let pos = a.pos();
            let place = if pos.dist(me) < 2 {
                "here".to_string()
            } else {
                format!("{} tiles {}", pos.dist(me), me.compass(pos))
            };
            let state = if a.staying { ", stays" } else { "" };
            format!("{} — {place}{state}", a.label())
        })
        .collect();
    if lines.is_empty() {
        return game.tell(conn, LogKind::Info, "You have no animals.");
    }
    lines.sort();
    for line in lines {
        game.tell(conn, LogKind::Info, line);
    }
}

fn name(game: &mut Game, conn: ConnId, args: &str) {
    if args.trim().is_empty() {
        return usage(game, conn, "name");
    }
    let Some((me, target)) = game.players.get(&conn).map(|p| (p.name.clone(), p.pos.step(p.facing))) else {
        return;
    };
    let mine =
        game.animal_at(target).filter(|id| game.animals()[id].tamed_by.as_deref() == Some(me.as_str()));
    let Some(id) = mine else {
        return game.tell(conn, LogKind::Info, "Face one of your animals.");
    };
    let new = idk_shared::protocol::clean_name(args);
    let a = game.animal_mut(id);
    let old = a.label();
    a.name = Some(new.clone());
    let pos = a.pos();
    game.effect(pos, Effect::Heart);
    game.tell(conn, LogKind::Info, format!("{old} is now called {new}."));
}

fn sign(game: &mut Game, conn: ConnId, args: &str) {
    let Some(text) = clean_chat(args) else {
        return usage(game, conn, "sign");
    };
    let Some(target) = game.players.get(&conn).map(|p| p.pos.step(p.facing)) else { return };
    if game.world.tile(target) != Tile::Sign {
        return game.tell(conn, LogKind::Info, "Face a sign.");
    }
    game.world.set_sign(target, text);
    game.effect(target, Effect::Dust);
    game.tell(conn, LogKind::Info, "You write on the sign.");
}

/// Parse `<item> [n]` (commun à `give`, `put`, `take`) ; répond à `conn` et renvoie `None` si invalide.
fn parse_item_count(game: &Game, conn: ConnId, args: &str, cmd: &str) -> Option<(Item, u16)> {
    let mut words = args.split_whitespace();
    let (Some(word), count, None) = (words.next(), words.next(), words.next()) else {
        usage(game, conn, cmd);
        return None;
    };
    let n = match count {
        None => 1,
        Some(c) => match c.parse::<u16>() {
            Ok(n) if n >= 1 => n,
            _ => {
                usage(game, conn, cmd);
                return None;
            }
        },
    };
    parse_item(game, conn, word).map(|item| (item, n))
}

/// Objet nommé `word` (casse ASCII ignorée) ; répond à `conn` et renvoie `None` s'il est inconnu.
fn parse_item(game: &Game, conn: ConnId, word: &str) -> Option<Item> {
    let found = Item::ALL.iter().find(|i| i.def().name.eq_ignore_ascii_case(word));
    if found.is_none() {
        game.tell(conn, LogKind::Info, format!("Unknown item {word}."));
    }
    found.copied()
}

fn throw(game: &mut Game, conn: ConnId, args: &str) {
    let mut words = args.split_whitespace();
    let (Some(word), None) = (words.next(), words.next()) else { return usage(game, conn, "throw") };
    let Some(item) = parse_item(game, conn, word) else { return };
    let Some(p) = game.players.get_mut(&conn) else { return };
    if count_of(&p.inventory, item) == 0 {
        let item_name = item.def().name;
        return game.tell(conn, LogKind::Info, format!("You don't have 1 {item_name}."));
    }
    p.throw_item = item;
    let facing = p.facing;
    game.throw(conn, facing, Instant::now());
}

/// `/cook <plat> [n]` : cuisine ce plat au feu de camp regardé (touche `e` : première recette possible).
fn cook(game: &mut Game, conn: ConnId, args: &str) {
    make_at(game, conn, args, &CAMPFIRE);
}

/// `/craft <objet> [n]` : fabrique cet objet à l'établi regardé.
fn craft(game: &mut Game, conn: ConnId, args: &str) {
    make_at(game, conn, args, &WORKBENCH);
}

/// `/brew <potion> [n]` : prépare cette potion au chaudron regardé.
fn brew(game: &mut Game, conn: ConnId, args: &str) {
    make_at(game, conn, args, &CAULDRON);
}

/// `/trade <objet> [n]` : échange contre cet objet à l'étal regardé.
fn trade(game: &mut Game, conn: ConnId, args: &str) {
    make_at(game, conn, args, &STALL);
}

fn make_at(game: &mut Game, conn: ConnId, args: &str, station: &Station) {
    let Some((item, n)) = parse_item_count(game, conn, args, station.verb) else { return };
    let Some(at) = game.players.get(&conn).map(|p| p.pos.step(p.facing)) else { return };
    if game.world.tile(at) != station.tile {
        let text = format!("Face a {} to {}.", station.tile.def().name, station.verb);
        return game.tell(conn, LogKind::Info, text);
    }
    game.make(conn, station, at, Some(item), n);
}

/// `/eat [objet]` : sans argument, l'aliment du sac qui rend le plus de PV.
fn eat(game: &mut Game, conn: ConnId, args: &str) {
    let mut words = args.split_whitespace();
    let (word, None) = (words.next(), words.next()) else { return usage(game, conn, "eat") };
    let item = match word {
        Some(word) => {
            let Some(item) = parse_item(game, conn, word) else { return };
            item
        }
        None => {
            let Some(p) = game.players.get(&conn) else { return };
            let food = p.inventory.iter().map(|&(i, _)| i).filter(|i| i.def().heal > 0);
            let Some(item) = food.max_by_key(|i| i.def().heal) else {
                return game.tell(conn, LogKind::Info, "You have nothing to eat.");
            };
            item
        }
    };
    let (item_name, heal) = (item.def().name, item.def().heal);
    if heal == 0 {
        return game.tell(conn, LogKind::Info, format!("You can't eat {item_name}."));
    }
    let Some(p) = game.players.get_mut(&conn) else { return };
    if p.hp >= MAX_HP {
        return game.tell(conn, LogKind::Info, "You are not hungry.");
    }
    if !remove_items(&mut p.inventory, &[(item, 1)]) {
        return game.tell(conn, LogKind::Info, format!("You don't have 1 {item_name}."));
    }
    let gain = heal.min(MAX_HP - p.hp);
    p.hp += gain;
    game.send_inventory(conn);
    game.send_health(conn);
    game.tell(conn, LogKind::Info, format!("You eat the {item_name} (+{gain} health)."));
}

/// `/drink <potion>` : boit 1 potion du sac, son effet dure `BUFF_FOR`.
fn drink(game: &mut Game, conn: ConnId, args: &str) {
    let mut words = args.split_whitespace();
    let (Some(word), None) = (words.next(), words.next()) else { return usage(game, conn, "drink") };
    let Some(item) = parse_item(game, conn, word) else { return };
    let item_name = item.def().name;
    let Some(&(_, buff)) = DRINKS.iter().find(|(potion, _)| *potion == item) else {
        return game.tell(conn, LogKind::Info, format!("You can't drink {item_name}."));
    };
    let Some(p) = game.players.get_mut(&conn) else { return };
    if !remove_items(&mut p.inventory, &[(item, 1)]) {
        return game.tell(conn, LogKind::Info, format!("You don't have 1 {item_name}."));
    }
    p.add_buff(buff, Instant::now());
    game.send_inventory(conn);
    game.tell(conn, LogKind::Info, buff.start_text());
}

/// Nombre de `item` dans `inv`.
fn count_of(inv: &Inventory, item: Item) -> u16 {
    inv.iter().find(|(i, _)| *i == item).map_or(0, |&(_, c)| c)
}

/// Ajoute `n` `item` à `inv` (l'appelant a vérifié que la pile ne dépasse pas `MAX_STACK`).
fn add_items(inv: &mut Inventory, item: Item, n: u16) {
    match inv.iter_mut().find(|(i, _)| *i == item) {
        Some((_, c)) => *c += n,
        None => inv.push((item, n)),
    }
}

fn give(game: &mut Game, conn: ConnId, args: &str) {
    let Some((item, n)) = parse_item_count(game, conn, args, "give") else { return };
    let Some((me, here, target)) =
        game.players.get(&conn).map(|p| (p.name.clone(), p.pos, p.pos.step(p.facing)))
    else {
        return;
    };
    // Les joueurs se traversent : le receveur peut être sur la tuile regardée, sinon sur celle du donneur.
    let other_at = |pos| game.players.iter().find(|(c, p)| **c != conn && p.pos == pos).map(|(&c, _)| c);
    let Some(to_conn) = other_at(target).or_else(|| other_at(here)) else {
        return game.tell(conn, LogKind::Info, "Face a player.");
    };
    let item_name = item.def().name;
    if count_of(&game.players[&conn].inventory, item) < n {
        return game.tell(conn, LogKind::Info, format!("You don't have {n} {item_name}."));
    }
    let to = &game.players[&to_conn];
    let to_name = to.name.clone();
    let held = count_of(&to.inventory, item);
    if u32::from(held) + u32::from(n) > u32::from(MAX_STACK) {
        return game.tell(conn, LogKind::Info, format!("{to_name}'s bag is full."));
    }
    let from = game.players.get_mut(&conn).expect("giver checked above");
    if !remove_items(&mut from.inventory, &[(item, n)]) {
        return game.tell(conn, LogKind::Info, format!("You don't have {n} {item_name}."));
    }
    let to = game.players.get_mut(&to_conn).expect("receiver checked above");
    add_items(&mut to.inventory, item, n);
    game.send_inventory(conn);
    game.send_inventory(to_conn);
    game.tell(conn, LogKind::Info, format!("You give {n} {item_name} to {to_name}."));
    game.tell(to_conn, LogKind::Info, format!("{me} gives you {n} {item_name}."));
}

/// Position du coffre regardé par `conn`, ou « Face a chest. ».
fn faced_chest(game: &mut Game, conn: ConnId) -> Option<Pos> {
    let target = game.players.get(&conn).map(|p| p.pos.step(p.facing))?;
    if game.world.tile(target) != Tile::Chest {
        game.tell(conn, LogKind::Info, "Face a chest.");
        return None;
    }
    Some(target)
}

fn put(game: &mut Game, conn: ConnId, args: &str) {
    let Some((item, n)) = parse_item_count(game, conn, args, "put") else { return };
    let Some(chest) = faced_chest(game, conn) else { return };
    let item_name = item.def().name;
    let held = count_of(game.world.chest(chest).unwrap_or(&Vec::new()), item);
    if count_of(&game.players[&conn].inventory, item) < n {
        return game.tell(conn, LogKind::Info, format!("You don't have {n} {item_name}."));
    }
    if u32::from(held) + u32::from(n) > u32::from(MAX_STACK) {
        return game.tell(conn, LogKind::Info, format!("The chest is full of {item_name}."));
    }
    let me = game.players.get_mut(&conn).expect("player checked above");
    remove_items(&mut me.inventory, &[(item, n)]);
    add_items(game.world.chest_mut(chest), item, n);
    game.send_inventory(conn);
    game.tell(conn, LogKind::Info, format!("You put {n} {item_name} in the chest."));
}

fn take(game: &mut Game, conn: ConnId, args: &str) {
    let Some((item, n)) = parse_item_count(game, conn, args, "take") else { return };
    let Some(chest) = faced_chest(game, conn) else { return };
    let item_name = item.def().name;
    if count_of(game.world.chest(chest).unwrap_or(&Vec::new()), item) < n {
        return game.tell(conn, LogKind::Info, format!("The chest doesn't have {n} {item_name}."));
    }
    if u32::from(count_of(&game.players[&conn].inventory, item)) + u32::from(n) > u32::from(MAX_STACK) {
        return game.tell(conn, LogKind::Info, format!("Your bag is full of {item_name}."));
    }
    remove_items(game.world.chest_mut(chest), &[(item, n)]);
    let me = game.players.get_mut(&conn).expect("player checked above");
    add_items(&mut me.inventory, item, n);
    game.send_inventory(conn);
    game.tell(conn, LogKind::Info, format!("You take {n} {item_name} from the chest."));
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use idk_shared::content::Tile;
    use idk_shared::geo::{Dir, Pos};
    use idk_shared::protocol::{LogLine, ServerMsg};

    use super::*;
    use crate::game::tests::{drain, join_rx};
    use crate::world::World;

    fn logs(rx: &mut tokio::sync::mpsc::Receiver<ServerMsg>) -> Vec<LogLine> {
        drain(rx).into_iter().filter_map(|m| if let ServerMsg::Log(l) = m { Some(l) } else { None }).collect()
    }

    fn setup() -> (Game, [tokio::sync::mpsc::Receiver<ServerMsg>; 3]) {
        let now = Instant::now();
        let mut g = Game::new(World::new(5));
        let mut rxs = [
            join_rx(&mut g, 1, "alice", now),
            join_rx(&mut g, 2, "bob smith", now),
            join_rx(&mut g, 3, "carol", now),
        ];
        for rx in &mut rxs {
            drain(rx);
        }
        (g, rxs)
    }

    #[test]
    fn console_weather_toggles_on_next_tick() {
        let (mut g, mut rxs) = setup();
        assert!(!console(&mut g, "/weather"));
        g.tick(Instant::now());
        let msgs = drain(&mut rxs[0]);
        assert!(msgs.contains(&ServerMsg::Weather(true)));
    }

    #[test]
    fn console_time_night_sets_clock_and_notifies() {
        let (mut g, mut rxs) = setup();
        assert!(!console(&mut g, "/time night"));
        assert!(g.is_night(crate::game::unix_ms_now()));
        assert!(drain(&mut rxs[0]).iter().any(|m| matches!(m, ServerMsg::Time { .. })));
        assert!(!console(&mut g, "/time day"));
        assert!(!g.is_night(crate::game::unix_ms_now()));
    }

    #[test]
    fn console_give_adds_items_and_notifies() {
        let (mut g, mut rxs) = setup();
        assert!(!console(&mut g, "/give alice wood 3"));
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 3)]);
        let msgs = drain(&mut rxs[0]);
        assert!(msgs.iter().any(|m| matches!(m, ServerMsg::Inventory(_))));
        assert!(
            msgs.iter().any(|m| matches!(m, ServerMsg::Log(l) if l.text == "The host gives you 3 wood."))
        );
        // Nom à espace, n par défaut = 1, casse ignorée.
        console(&mut g, "give BOB smith STONE");
        assert_eq!(g.players[&2].inventory, vec![(Item::Stone, 1)]);
        assert_eq!(logs(&mut rxs[1])[0].text, "The host gives you 1 stone.");
    }

    #[test]
    fn console_give_refuses_bad_input() {
        let (mut g, mut rxs) = setup();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, MAX_STACK - 1)];
        for line in [
            "give alice nothing 2",
            "give dave wood 1",
            "give alice wood 2",
            "give alice wood 99999999999",
            "give alice wood 99999999999999999999",
            "give alice wood -99999999999999999999",
            "give alice wood 0",
            "give alice wood -5",
            "give alice",
            "give wood 0",
            "give",
        ] {
            console(&mut g, line);
        }
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, MAX_STACK - 1)]);
        assert!(g.players.values().filter(|p| p.name != "alice").all(|p| p.inventory.is_empty()));
        for rx in &mut rxs {
            assert!(drain(rx).is_empty());
        }
    }

    #[test]
    fn console_tp_moves_player_and_notifies() {
        let (mut g, mut rxs) = setup();
        let target = Pos::new(500, -300);
        g.world.set_tile(target, Tile::Grass);
        console(&mut g, "/tp alice 500 -300");
        let p = g.players[&1].pos;
        assert!((p.x - 500).abs() <= 1 && (p.y + 300).abs() <= 1);
        let texts: Vec<_> = logs(&mut rxs[0]).into_iter().map(|l| l.text).collect();
        assert!(texts.iter().any(|t| t.starts_with("[host] teleported you to ")));
        // Nom à espace, casse ignorée.
        console(&mut g, "tp BOB smith 10 10");
        let p = g.players[&2].pos;
        assert!((p.x - 10).abs() <= 1 && (p.y - 10).abs() <= 1);
    }

    #[test]
    fn console_tp_refuses_bad_input() {
        let (mut g, mut rxs) = setup();
        let before = g.players[&1].pos;
        for line in ["tp alice 5", "tp alice x 3", "tp zed 1 2", "tp 1 2", "tp"] {
            console(&mut g, line);
        }
        assert_eq!(g.players[&1].pos, before);
        for rx in &mut rxs {
            assert!(drain(rx).is_empty());
        }
    }

    #[test]
    fn console_tp_accepts_coordinates_at_the_limit() {
        let (mut g, _rxs) = setup();
        for (x, y) in [(1_000_000, 1_000_000), (-1_000_000, -1_000_000)] {
            g.world.set_tile(Pos::new(x, y), Tile::Grass);
            console(&mut g, &format!("tp alice {x} {y}"));
            assert_eq!(g.players[&1].pos, Pos::new(x, y));
        }
    }

    #[test]
    fn console_tp_refuses_out_of_range_coordinates() {
        let (mut g, mut rxs) = setup();
        let before = g.players[&1].pos;
        for n in [1_000_001, -1_000_001, i32::MAX, i32::MIN] {
            // Cibles libres : seul le contrôle de borne peut refuser.
            g.world.set_tile(Pos::new(n, 0), Tile::Grass);
            g.world.set_tile(Pos::new(0, n), Tile::Grass);
            console(&mut g, &format!("tp alice {n} 0"));
            console(&mut g, &format!("tp alice 0 {n}"));
            assert_eq!(g.players[&1].pos, before, "{n}");
        }
        assert!(drain(&mut rxs[0]).is_empty());
    }

    #[test]
    fn give_count_saturates_beyond_i64() {
        assert_eq!(parse_give_count("99999999999999999999"), Some(i64::MAX));
        assert_eq!(parse_give_count("-99999999999999999999"), Some(i64::MIN));
        assert_eq!(parse_give_count("-5"), Some(-5));
        for word in ["wood", "-", "", "9a"] {
            assert_eq!(parse_give_count(word), None, "{word}");
        }
    }

    #[test]
    fn unknown_command() {
        let (mut g, mut rxs) = setup();
        run(&mut g, 1, "dance now");
        assert_eq!(logs(&mut rxs[0])[0].text, "Unknown command /dance, try /help.");
        assert!(logs(&mut rxs[1]).is_empty());
    }

    #[test]
    fn help_lists_all_commands() {
        let (mut g, mut rxs) = setup();
        run(&mut g, 1, "HELP");
        let lines = logs(&mut rxs[0]);
        assert_eq!(lines.len(), COMMANDS.len());
        for c in COMMANDS {
            assert!(lines.iter().any(|l| l.text.starts_with(&format!("/{} — ", c.usage))), "{}", c.name);
        }
        run(&mut g, 1, "");
        assert_eq!(logs(&mut rxs[0]).len(), COMMANDS.len(), "`/` seul = aide");
    }

    #[test]
    fn me_broadcasts_and_checks_args() {
        let (mut g, mut rxs) = setup();
        run(&mut g, 1, "me waves");
        for rx in &mut rxs {
            assert_eq!(logs(rx)[0].text, "* alice waves");
        }
        run(&mut g, 1, "me");
        assert_eq!(logs(&mut rxs[0])[0].text, "Usage: /me <action>");
        assert!(logs(&mut rxs[1]).is_empty());
    }

    #[test]
    fn roll_broadcasts_and_checks_args() {
        let (mut g, mut rxs) = setup();
        let value = |text: &str, n: u32| -> u32 {
            let v = text.strip_prefix("* alice rolls ").and_then(|t| t.strip_suffix(&format!(" (1-{n})")));
            v.expect(text).parse().unwrap()
        };
        for (cmd, n) in [("roll", 6), ("roll 20", 20), ("roll 2", 2), ("roll 1000", 1000)] {
            run(&mut g, 1, cmd);
            for rx in &mut rxs {
                let v = value(&logs(rx)[0].text, n);
                assert!((1..=n).contains(&v), "{cmd}: {v}");
            }
        }
        for cmd in ["roll 1", "roll 0", "roll x", "roll 1001", "roll -3"] {
            run(&mut g, 1, cmd);
            assert_eq!(logs(&mut rxs[0])[0].text, "Usage: /roll [n]", "{cmd}");
            assert!(logs(&mut rxs[1]).is_empty(), "{cmd}");
        }
    }

    #[test]
    fn msg_to_name_with_space() {
        let (mut g, mut rxs) = setup();
        run(&mut g, 1, "msg bob smith hello there");
        for i in [0, 1] {
            let l = logs(&mut rxs[i]);
            assert_eq!(l.len(), 1);
            assert_eq!(l[0].text, "hello there");
            assert!(matches!(&l[0].kind, LogKind::Chat { from } if from == "alice -> bob smith"));
        }
        assert!(logs(&mut rxs[2]).is_empty());

        run(&mut g, 1, "msg alice note");
        assert_eq!(logs(&mut rxs[0]).len(), 1, "une seule copie à soi-même");

        run(&mut g, 1, "msg BOB SMITH salut");
        assert_eq!(logs(&mut rxs[1])[0].text, "salut");
        drain(&mut rxs[0]);
        run(&mut g, 1, "msg zed hi");
        assert_eq!(logs(&mut rxs[0])[0].text, "No player named zed online.");
        run(&mut g, 1, "msg carol");
        assert_eq!(logs(&mut rxs[0])[0].text, "Usage: /msg <name> <text>");
        assert!(logs(&mut rxs[2]).is_empty());
    }

    #[test]
    fn msg_to_offline_player_is_delivered_on_join() {
        let (mut g, mut rxs) = setup();
        g.leave(2);
        drain(&mut rxs[0]);
        run(&mut g, 1, "msg bob smith hi");
        let l = logs(&mut rxs[0]);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].text, "bob smith is offline, they will get your message when they join.");

        let mut bob = join_rx(&mut g, 2, "bob smith", Instant::now());
        let l = logs(&mut bob);
        let pos = l.iter().position(|x| x.text == "While you were away:").expect("header");
        assert_eq!(l[pos + 1].text, "hi");
        assert!(matches!(&l[pos + 1].kind, LogKind::Chat { from } if from == "alice -> bob smith"));
        assert!(g.mail.is_empty());

        drain(&mut rxs[0]);
        run(&mut g, 2, "r yo");
        assert_eq!(logs(&mut rxs[0])[0].text, "yo");
    }

    #[test]
    fn exact_case_wins_between_two_offline_homonyms() {
        for names in [["bob", "Bob"], ["Bob", "bob"]] {
            let (mut g, mut rxs) = setup();
            for (i, name) in names.into_iter().enumerate() {
                let left = unix_now() - 7200 * (i as u64 + 1);
                g.offline.insert(name.into(), (Pos::new(0, 0), Dir::South, Vec::new(), None, left));
            }
            for (i, name) in names.into_iter().enumerate() {
                run(&mut g, 1, &format!("msg {name} salut {name}"));
                assert_eq!(g.mail[name], [("alice".to_string(), format!("salut {name}"))]);
                drain(&mut rxs[0]);
                run(&mut g, 1, &format!("seen {name}"));
                let text = format!("{name} was last seen {} h ago.", 2 * (i + 1));
                assert_eq!(logs(&mut rxs[0])[0].text, text);
            }
        }
        // L'ordre des candidats ne compte pas.
        for names in [["bob", "Bob"], ["Bob", "bob"]] {
            assert_eq!(longest_name_prefix(names.into_iter(), "Bob hi"), Some("Bob"));
            assert_eq!(longest_name_prefix(names.into_iter(), "bob hi"), Some("bob"));
        }
    }

    #[test]
    fn offline_mail_is_capped_and_unknown_names_refused() {
        let (mut g, mut rxs) = setup();
        g.leave(2);
        for i in 0..=MAX_MAIL {
            run(&mut g, 1, &format!("msg bob smith m{i}"));
        }
        assert_eq!(g.mail["bob smith"].len(), MAX_MAIL);
        let mut bob = join_rx(&mut g, 2, "bob smith", Instant::now());
        let texts: Vec<String> = logs(&mut bob).into_iter().map(|l| l.text).collect();
        assert!(!texts.contains(&"m0".to_string()), "le plus ancien est perdu");
        assert!(texts.contains(&format!("m{MAX_MAIL}")));
        assert_eq!(texts.iter().filter(|t| t.starts_with('m')).count(), MAX_MAIL);

        drain(&mut rxs[0]);
        run(&mut g, 1, "msg nobody hi");
        assert_eq!(logs(&mut rxs[0])[0].text, "No player named nobody online.");
    }

    #[test]
    fn reply_to_last_private_message() {
        let (mut g, mut rxs) = setup();
        run(&mut g, 1, "msg bob smith hi");
        drain(&mut rxs[0]);
        drain(&mut rxs[1]);
        run(&mut g, 2, "r yo");
        let l = logs(&mut rxs[0]);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].text, "yo");
        assert!(matches!(&l[0].kind, LogKind::Chat { from } if from == "bob smith -> alice"));
        assert_eq!(logs(&mut rxs[1]).len(), 1);

        run(&mut g, 3, "r x");
        assert_eq!(logs(&mut rxs[2])[0].text, "Nobody sent you a private message.");
        run(&mut g, 2, "r");
        assert_eq!(logs(&mut rxs[1])[0].text, "Usage: /r <text>");
    }

    #[test]
    fn tp_next_to_target() {
        let (mut g, mut rxs) = setup();
        let t = g.players[&2].pos;
        for d in Dir::ALL {
            g.world.set_tile(t.step(d), Tile::Grass);
        }
        g.clear_animals();
        g.players.get_mut(&1).unwrap().pos = Pos::new(t.x + 200, t.y);
        run(&mut g, 1, "tp BOB smith");
        assert_eq!(g.players[&1].pos.dist(t), 1);
        assert_eq!(logs(&mut rxs[0])[0].text, "You teleport to bob smith.");
        assert_eq!(logs(&mut rxs[1])[0].text, "alice teleported next to you.");
    }

    #[test]
    fn tp_refused_when_surrounded() {
        let (mut g, mut rxs) = setup();
        let t = g.players[&2].pos;
        for d in Dir::ALL {
            g.world.set_tile(t.step(d), Tile::Wall);
        }
        let far = Pos::new(t.x + 200, t.y);
        g.players.get_mut(&1).unwrap().pos = far;
        run(&mut g, 1, "tp bob smith");
        assert_eq!(g.players[&1].pos, far);
        assert_eq!(logs(&mut rxs[0])[0].text, "No room next to bob smith.");
        assert!(logs(&mut rxs[1]).is_empty());
    }

    #[test]
    fn sethome_then_home_after_moving() {
        let (mut g, mut rxs) = setup();
        let h = g.players[&1].pos;
        // Les autres joueurs apparaissent sur la même tuile : on les écarte pour que le home soit libre.
        g.players.get_mut(&2).unwrap().pos = Pos::new(h.x + 100, h.y);
        g.players.get_mut(&3).unwrap().pos = Pos::new(h.x + 101, h.y);
        run(&mut g, 1, "sethome");
        assert_eq!(logs(&mut rxs[0])[0].text, format!("Home set at {}, {}.", h.x, h.y));
        g.players.get_mut(&1).unwrap().pos = Pos::new(h.x + 200, h.y);
        run(&mut g, 1, "home");
        assert_eq!(g.players[&1].pos, h);
        assert_eq!(logs(&mut rxs[0])[0].text, "You go home.");
    }

    #[test]
    fn back_without_teleport_refuses() {
        let (mut g, mut rxs) = setup();
        let before = g.players[&1].pos;
        run(&mut g, 1, "back");
        assert_eq!(g.players[&1].pos, before);
        assert_eq!(logs(&mut rxs[0])[0].text, "Nowhere to go back to.");
    }

    #[test]
    fn back_after_home_returns_to_origin() {
        let (mut g, mut rxs) = setup();
        let spawn = g.world.spawn_point();
        let origin = Pos::new(spawn.x + 200, spawn.y);
        g.players.get_mut(&1).unwrap().pos = origin;
        run(&mut g, 1, "home");
        drain(&mut rxs[0]);
        run(&mut g, 1, "back");
        assert_eq!(g.players[&1].pos, origin);
        assert_eq!(logs(&mut rxs[0])[0].text, "You go back.");
    }

    #[test]
    fn back_twice_round_trips() {
        let (mut g, _rxs) = setup();
        let spawn = g.world.spawn_point();
        let origin = Pos::new(spawn.x + 200, spawn.y);
        g.players.get_mut(&1).unwrap().pos = origin;
        run(&mut g, 1, "home");
        let home_pos = g.players[&1].pos;
        run(&mut g, 1, "back");
        assert_eq!(g.players[&1].pos, origin);
        run(&mut g, 1, "back");
        assert_eq!(g.players[&1].pos, home_pos);
    }

    #[test]
    fn home_without_sethome_goes_to_spawn() {
        let (mut g, mut rxs) = setup();
        let spawn = g.world.spawn_point();
        g.players.get_mut(&1).unwrap().pos = Pos::new(spawn.x + 200, spawn.y);
        run(&mut g, 1, "home");
        assert!(g.players[&1].pos.dist(spawn) <= 1);
        assert_eq!(logs(&mut rxs[0])[0].text, "No home set, back to spawn.");
    }

    #[test]
    fn home_twice_stays_put() {
        let (mut g, mut rxs) = setup();
        let h = g.players[&1].pos;
        g.players.get_mut(&2).unwrap().pos = Pos::new(h.x + 100, h.y);
        g.players.get_mut(&3).unwrap().pos = Pos::new(h.x + 101, h.y);
        run(&mut g, 1, "sethome");
        drain(&mut rxs[0]);
        for _ in 0..2 {
            run(&mut g, 1, "home");
            assert_eq!(g.players[&1].pos, h);
            let msgs = drain(&mut rxs[0]);
            assert!(!msgs.iter().any(|m| matches!(m, ServerMsg::Effect { .. })));
            let l: Vec<_> = msgs
                .into_iter()
                .filter_map(|m| if let ServerMsg::Log(l) = m { Some(l) } else { None })
                .collect();
            assert_eq!(l.len(), 1);
            assert_eq!(l[0].text, "You are already home.");
        }
    }

    #[test]
    fn home_at_spawn_without_sethome_stays_put() {
        let (mut g, mut rxs) = setup();
        let spawn = g.world.spawn_point();
        g.players.get_mut(&1).unwrap().pos = spawn;
        run(&mut g, 1, "home");
        assert_eq!(g.players[&1].pos, spawn);
        let msgs = drain(&mut rxs[0]);
        assert!(!msgs.iter().any(|m| matches!(m, ServerMsg::Effect { .. })));
        assert!(
            msgs.iter()
                .any(|m| matches!(m, ServerMsg::Log(l) if l.text == "You are already at the spawn point."))
        );
    }

    #[test]
    fn spawn_goes_to_spawn_and_back_returns() {
        let (mut g, mut rxs) = setup();
        let spawn = g.world.spawn_point();
        let h = Pos::new(spawn.x + 200, spawn.y);
        g.players.get_mut(&1).unwrap().pos = h;
        run(&mut g, 1, "sethome");
        drain(&mut rxs[0]);
        run(&mut g, 1, "spawn");
        assert!(g.players[&1].pos.dist(spawn) <= 1);
        assert_eq!(logs(&mut rxs[0])[0].text, "You go to the spawn point.");
        run(&mut g, 1, "back");
        assert_eq!(g.players[&1].pos, h);
    }

    #[test]
    fn spawn_at_spawn_stays_put() {
        let (mut g, mut rxs) = setup();
        let spawn = g.world.spawn_point();
        g.players.get_mut(&1).unwrap().pos = spawn;
        run(&mut g, 1, "spawn");
        assert_eq!(g.players[&1].pos, spawn);
        assert_eq!(logs(&mut rxs[0])[0].text, "You are already at the spawn point.");
    }

    #[test]
    fn home_blocked_uses_neighbour_then_refuses() {
        let (mut g, mut rxs) = setup();
        let far = Pos::new(1000, 1000);
        g.world.set_tile(far, Tile::Wall);
        for d in Dir::ALL {
            g.world.set_tile(far.step(d), Tile::Grass);
        }
        g.clear_animals();
        g.players.get_mut(&1).unwrap().home = Some(far);
        run(&mut g, 1, "home");
        assert_eq!(g.players[&1].pos.dist(far), 1);
        for d in Dir::ALL {
            g.world.set_tile(far.step(d), Tile::Wall);
        }
        let here = Pos::new(far.x + 200, far.y);
        g.players.get_mut(&1).unwrap().pos = here;
        drain(&mut rxs[0]);
        run(&mut g, 1, "home");
        assert_eq!(g.players[&1].pos, here);
        assert_eq!(logs(&mut rxs[0])[0].text, "Your home is blocked.");
    }

    /// Lac carré de 7 cases de côté autour de `c`, bordé d'herbe.
    fn lake(g: &mut Game, c: Pos) {
        for y in -5i32..=5 {
            for x in -5i32..=5 {
                let tile = if x.abs().max(y.abs()) <= 3 { Tile::DeepWater } else { Tile::Grass };
                g.world.set_tile(Pos::new(c.x + x, c.y + y), tile);
            }
        }
        g.clear_animals();
    }

    #[test]
    fn back_and_home_to_water_land_on_the_shore() {
        let c = Pos::new(1000, 1000);
        for (cmd, text) in [("back", "You go back."), ("home", "You go home.")] {
            let (mut g, mut rxs) = setup();
            lake(&mut g, c);
            let p = g.players.get_mut(&1).unwrap();
            (p.back, p.home) = (Some(c), Some(c));
            run(&mut g, 1, cmd);
            let pos = g.players[&1].pos;
            assert_eq!(pos.dist(c), 4, "{cmd}");
            assert_eq!(g.world.tile(pos), Tile::Grass, "{cmd}");
            assert_eq!(logs(&mut rxs[0])[0].text, text);
        }
    }

    #[test]
    fn sethome_on_water_is_refused() {
        let (mut g, mut rxs) = setup();
        let c = Pos::new(1000, 1000);
        lake(&mut g, c);
        let old = Some(Pos::new(3, 4));
        let p = g.players.get_mut(&1).unwrap();
        (p.pos, p.home) = (c, old);
        run(&mut g, 1, "sethome");
        assert_eq!(g.players[&1].home, old);
        assert_eq!(logs(&mut rxs[0])[0].text, "You can't live on the water.");
    }

    #[test]
    fn tp_unknown_self_and_usage() {
        let (mut g, mut rxs) = setup();
        let before = g.players[&1].pos;
        run(&mut g, 1, "tp zed");
        assert_eq!(logs(&mut rxs[0])[0].text, "No player named zed online.");
        run(&mut g, 1, "tp alice");
        assert_eq!(logs(&mut rxs[0])[0].text, "You are already here.");
        run(&mut g, 1, "tp");
        assert_eq!(logs(&mut rxs[0])[0].text, "Usage: /tp <name>");
        assert_eq!(g.players[&1].pos, before);
        assert!(logs(&mut rxs[1]).is_empty());
    }

    #[test]
    fn release_frees_faced_animal_only_if_yours() {
        use idk_shared::content::Species;
        let (mut g, mut rxs) = setup();
        let now = Instant::now();
        g.clear_animals();
        let p = g.players[&1].pos;
        let facing = g.players[&1].facing;
        let spot = p.step(facing);
        let dog = g.insert_animal(Species::Dog, spot, Some("alice".into()), false, now).unwrap();
        g.animal_mut(dog).staying = true;
        run(&mut g, 2, "release");
        assert_eq!(logs(&mut rxs[1])[0].text, "Face one of your animals.");
        assert_eq!(g.animals()[&dog].tamed_by.as_deref(), Some("alice"));
        run(&mut g, 1, "release");
        assert_eq!(logs(&mut rxs[0])[0].text, "The dog is free now.");
        assert_eq!(g.animals()[&dog].tamed_by, None);
        assert!(!g.animals()[&dog].staying);
        run(&mut g, 1, "release");
        assert_eq!(logs(&mut rxs[0])[0].text, "Face one of your animals.");
    }

    #[test]
    fn pets_lists_own_animals() {
        use idk_shared::content::Species;
        let (mut g, mut rxs) = setup();
        let now = Instant::now();
        g.clear_animals();
        let o = g.players[&1].pos;
        let alice = || Some("alice".to_string());
        g.insert_animal(Species::Dog, o, alice(), false, now).unwrap();
        g.insert_animal(Species::Cat, Pos::new(o.x + 30, o.y), alice(), true, now).unwrap();
        g.insert_animal(Species::Pig, Pos::new(o.x + 5, o.y), Some("bob smith".into()), false, now).unwrap();
        run(&mut g, 1, "pets");
        let texts: Vec<String> = logs(&mut rxs[0]).into_iter().map(|l| l.text).collect();
        assert_eq!(texts, ["The cat — 30 tiles E, stays", "The dog — here"]);
    }

    #[test]
    fn pets_without_animals() {
        let (mut g, mut rxs) = setup();
        g.clear_animals();
        run(&mut g, 1, "pets");
        assert_eq!(logs(&mut rxs[0])[0].text, "You have no animals.");
    }

    #[test]
    fn name_names_own_animal_and_release_clears_it() {
        use idk_shared::content::Species;
        let (mut g, mut rxs) = setup();
        g.clear_animals();
        let spot = g.players[&1].pos.step(g.players[&1].facing);
        let dog = g.insert_animal(Species::Dog, spot, Some("alice".into()), false, Instant::now()).unwrap();
        run(&mut g, 1, "name Rex");
        assert_eq!(logs(&mut rxs[0])[0].text, "The dog is now called Rex.");
        assert_eq!(g.animals()[&dog].name.as_deref(), Some("Rex"));
        run(&mut g, 1, "release");
        assert_eq!(logs(&mut rxs[0])[0].text, "Rex is free now.");
        assert_eq!(g.animals()[&dog].name, None);
    }

    #[test]
    fn name_refused_on_other_players_animal_and_without_arg() {
        use idk_shared::content::Species;
        let (mut g, mut rxs) = setup();
        g.clear_animals();
        let spot = g.players[&1].pos.step(g.players[&1].facing);
        let dog = g.insert_animal(Species::Dog, spot, Some("carol".into()), false, Instant::now()).unwrap();
        run(&mut g, 1, "name Rex");
        assert_eq!(logs(&mut rxs[0])[0].text, "Face one of your animals.");
        assert_eq!(g.animals()[&dog].name, None);
        run(&mut g, 1, "name");
        assert_eq!(logs(&mut rxs[0])[0].text, "Usage: /name <name>");
    }

    fn face_sign(g: &mut Game) -> Pos {
        let p = &g.players[&1];
        let spot = p.pos.step(p.facing);
        g.world.set_tile(spot, Tile::Sign);
        spot
    }

    #[test]
    fn sign_writes_and_interact_reads() {
        let (mut g, mut rxs) = setup();
        let spot = face_sign(&mut g);
        drain(&mut rxs[0]);
        run(&mut g, 1, "sign hello");
        assert_eq!(logs(&mut rxs[0])[0].text, "You write on the sign.");
        assert_eq!(g.world.sign(spot), Some("hello"));
        let facing = g.players[&1].facing;
        g.event(
            crate::game::Event::Msg(1, idk_shared::protocol::ClientMsg::Interact(facing)),
            Instant::now(),
        );
        assert_eq!(logs(&mut rxs[0])[0].text, "Sign: \"hello\"");
    }

    #[test]
    fn blank_sign_says_so() {
        let (mut g, mut rxs) = setup();
        face_sign(&mut g);
        drain(&mut rxs[0]);
        let facing = g.players[&1].facing;
        g.event(
            crate::game::Event::Msg(1, idk_shared::protocol::ClientMsg::Interact(facing)),
            Instant::now(),
        );
        assert_eq!(logs(&mut rxs[0])[0].text, "The sign is blank.");
    }

    #[test]
    fn sign_refused_without_sign_or_text() {
        let (mut g, mut rxs) = setup();
        let spot = g.players[&1].pos.step(g.players[&1].facing);
        g.world.set_tile(spot, Tile::Grass);
        drain(&mut rxs[0]);
        run(&mut g, 1, "sign hi");
        assert_eq!(logs(&mut rxs[0])[0].text, "Face a sign.");
        assert_eq!(g.world.sign(spot), None);
        face_sign(&mut g);
        run(&mut g, 1, "sign");
        assert_eq!(logs(&mut rxs[0])[0].text, "Usage: /sign <text>");
    }

    #[test]
    fn sign_text_is_truncated() {
        let (mut g, _rxs) = setup();
        let spot = face_sign(&mut g);
        run(&mut g, 1, &format!("sign {}", "x".repeat(200)));
        assert_eq!(g.world.sign(spot).unwrap().chars().count(), crate::world::MAX_SIGN);
    }

    #[test]
    fn name_is_truncated() {
        use idk_shared::content::Species;
        let (mut g, _rxs) = setup();
        g.clear_animals();
        let spot = g.players[&1].pos.step(g.players[&1].facing);
        let dog = g.insert_animal(Species::Dog, spot, Some("alice".into()), false, Instant::now()).unwrap();
        run(&mut g, 1, &format!("name {}", "x".repeat(40)));
        assert_eq!(g.animals()[&dog].name.as_deref(), Some("x".repeat(16).as_str()));
    }

    #[test]
    fn release_refused_on_other_players_animal() {
        use idk_shared::content::Species;
        let (mut g, mut rxs) = setup();
        let now = Instant::now();
        g.clear_animals();
        let spot = g.players[&1].pos.step(g.players[&1].facing);
        let dog = g.insert_animal(Species::Dog, spot, Some("carol".into()), false, now).unwrap();
        run(&mut g, 1, "release");
        assert_eq!(logs(&mut rxs[0])[0].text, "Face one of your animals.");
        assert_eq!(g.animals()[&dog].tamed_by.as_deref(), Some("carol"));
    }

    #[test]
    fn ago_formats_units() {
        for (secs, want) in [
            (59, "0 min"),
            (60, "1 min"),
            (3599, "59 min"),
            (3600, "1 h"),
            (86399, "23 h"),
            (86400, "1 day"),
            (172800, "2 days"),
        ] {
            assert_eq!(ago(secs), want, "{secs}");
        }
    }

    #[test]
    fn seen_online_offline_unknown_and_usage() {
        let (mut g, mut rxs) = setup();
        let mut first = |g: &mut Game, line: &str| {
            run(g, 1, line);
            logs(&mut rxs[0])[0].text.clone()
        };
        assert_eq!(first(&mut g, "seen BOB smith"), "bob smith is online.");
        let p = &g.players[&3];
        let (pos, dir, inv, home) = (p.pos, p.facing, p.inventory.clone(), p.home);
        g.offline.insert("dave".into(), (pos, dir, inv.clone(), home, unix_now() - 7200));
        assert_eq!(first(&mut g, "seen dave"), "dave was last seen 2 h ago.");
        assert_eq!(first(&mut g, "seen DAVE"), "dave was last seen 2 h ago.");
        g.offline.insert("dave".into(), (pos, dir, inv, home, unix_now()));
        assert_eq!(first(&mut g, "seen dave"), "dave left just now.");
        assert_eq!(first(&mut g, "seen zed"), "Nobody named zed has played here.");
        assert_eq!(first(&mut g, "seen"), "Usage: /seen <name>");
    }

    #[test]
    fn who_gives_distance_and_direction() {
        let (mut g, mut rxs) = setup();
        let o = g.players[&1].pos;
        g.players.get_mut(&2).unwrap().pos = Pos::new(o.x + 42, o.y);
        g.players.get_mut(&3).unwrap().pos = o;
        run(&mut g, 1, "who");
        let texts: Vec<String> = logs(&mut rxs[0]).into_iter().map(|l| l.text).collect();
        assert_eq!(texts, ["alice (you) — here", "bob smith — 42 tiles E", "carol — here"]);
    }

    #[test]
    fn normal_chat_still_broadcast_and_slash_is_not() {
        let (mut g, mut rxs) = setup();
        let now = Instant::now();
        g.event(crate::game::Event::Msg(1, idk_shared::protocol::ClientMsg::Chat("hi all".into())), now);
        assert!(matches!(&logs(&mut rxs[2])[0].kind, LogKind::Chat { from } if from == "alice"));
        g.event(crate::game::Event::Msg(1, idk_shared::protocol::ClientMsg::Chat("/who".into())), now);
        assert!(logs(&mut rxs[2]).is_empty());
        assert_eq!(logs(&mut rxs[0]).len(), 4, "message public + 3 lignes /who");
    }

    #[test]
    fn afk_toggles_and_shows_in_who() {
        let (mut g, mut rxs) = setup();
        run(&mut g, 1, "afk");
        assert!(g.players[&1].away);
        assert_eq!(logs(&mut rxs[1])[0].text, "* alice is away.");
        run(&mut g, 2, "who");
        let texts: Vec<String> = logs(&mut rxs[1]).into_iter().map(|l| l.text).collect();
        assert!(texts.iter().any(|t| t.starts_with("alice (away)")), "{texts:?}");
        run(&mut g, 1, "afk");
        assert!(!g.players[&1].away);
        assert_eq!(logs(&mut rxs[1])[0].text, "* alice is back.");
    }

    #[test]
    fn afk_cleared_by_move_and_public_chat_not_by_command() {
        use idk_shared::protocol::ClientMsg;
        let (mut g, mut rxs) = setup();
        let now = Instant::now();
        run(&mut g, 1, "afk");
        logs(&mut rxs[1]);
        g.event(crate::game::Event::Msg(1, ClientMsg::Chat("/who".into())), now);
        assert!(g.players[&1].away);
        // Un déplacement vers une tuile libre : on essaie chaque direction.
        for dir in Dir::ALL {
            g.event(crate::game::Event::Msg(1, ClientMsg::Move(dir)), now);
            if !g.players[&1].away {
                break;
            }
        }
        assert!(!g.players[&1].away);
        assert!(logs(&mut rxs[1]).iter().any(|l| l.text == "* alice is back."));
        run(&mut g, 1, "afk");
        g.event(crate::game::Event::Msg(1, ClientMsg::Chat("hello".into())), now);
        assert!(!g.players[&1].away);
        assert!(logs(&mut rxs[1]).iter().any(|l| l.text == "* alice is back."));
    }

    /// Place bob sur la tuile regardée par alice et donne `inv` à alice.
    fn face_bob(g: &mut Game, inv: Vec<(Item, u16)>) {
        let p = &g.players[&1];
        let spot = p.pos.step(p.facing);
        g.players.get_mut(&2).unwrap().pos = spot;
        g.players.get_mut(&1).unwrap().inventory = inv;
    }

    #[test]
    fn throw_command_throws_and_remembers_item() {
        let (mut g, mut rxs) = setup();
        face_bob(&mut g, vec![(Item::Berry, 2)]);
        run(&mut g, 1, "throw BERRY");
        assert_eq!(g.players[&1].throw_item, Item::Berry);
        assert_eq!(g.players[&1].inventory, vec![(Item::Berry, 1)]);
        assert_eq!(g.players[&2].inventory, vec![(Item::Berry, 1)]);
        assert_eq!(logs(&mut rxs[0])[0].text, "You toss a berry to bob smith.");
    }

    #[test]
    fn throw_command_refused_keeps_item() {
        let (mut g, mut rxs) = setup();
        face_bob(&mut g, vec![(Item::Wood, 1)]);
        for (line, expected) in [
            ("throw berry", "You don't have 1 berry."),
            ("throw zzz", "Unknown item zzz."),
            ("throw", "Usage: /throw <item>"),
            ("throw wood 2", "Usage: /throw <item>"),
        ] {
            run(&mut g, 1, line);
            assert_eq!(logs(&mut rxs[0])[0].text, expected, "{line}");
        }
        assert_eq!(g.players[&1].throw_item, Item::Stone);
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 1)]);
    }

    #[test]
    fn cook_makes_the_chosen_dish_only() {
        let (mut g, mut rxs) = setup();
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = vec![(Item::Wheat, 2), (Item::Milk, 1), (Item::Egg, 1)];
        let fire = p.pos.step(p.facing);
        g.world.set_tile(fire, Tile::Campfire);
        run(&mut g, 1, "cook BREAD");
        assert_eq!(logs(&mut rxs[0])[0].text, "You cook 1 bread.");
        assert_eq!(g.players[&1].inventory, vec![(Item::Milk, 1), (Item::Egg, 1), (Item::Bread, 1)]);
    }

    #[test]
    fn cook_several_makes_what_the_bag_allows() {
        for (wheat, bread, line, text, left) in [
            (10, 0, "cook bread 3", "You cook 3 bread.", vec![(Item::Wheat, 4), (Item::Bread, 3)]),
            (5, 0, "cook bread 5", "You cook 2 bread.", vec![(Item::Wheat, 1), (Item::Bread, 2)]),
            (10, 998, "cook bread 5", "You cook 1 bread.", vec![(Item::Wheat, 8), (Item::Bread, 999)]),
            (
                10,
                999,
                "cook bread 5",
                "Your bag is full of bread.",
                vec![(Item::Wheat, 10), (Item::Bread, 999)],
            ),
            (1, 0, "cook bread 5", "You need 2 wheat.", vec![(Item::Wheat, 1)]),
            (10, 0, "cook bread", "You cook 1 bread.", vec![(Item::Wheat, 8), (Item::Bread, 1)]),
            (10, 0, "cook bread 0", "Usage: /cook <dish> [n]", vec![(Item::Wheat, 10)]),
            (10, 0, "cook bread abc", "Usage: /cook <dish> [n]", vec![(Item::Wheat, 10)]),
        ] {
            let (mut g, mut rxs) = setup();
            let p = g.players.get_mut(&1).unwrap();
            p.inventory = vec![(Item::Wheat, wheat), (Item::Bread, bread)];
            p.inventory.retain(|&(_, n)| n > 0);
            let fire = p.pos.step(p.facing);
            g.world.set_tile(fire, Tile::Campfire);
            while rxs[0].try_recv().is_ok() {}
            run(&mut g, 1, line);
            let msgs: Vec<ServerMsg> = std::iter::from_fn(|| rxs[0].try_recv().ok()).collect();
            let texts: Vec<&str> = msgs
                .iter()
                .filter_map(|m| if let ServerMsg::Log(l) = m { Some(l.text.as_str()) } else { None })
                .collect();
            assert_eq!(texts, [text], "{line}");
            let made = text.starts_with("You cook");
            let count = |wanted: fn(&ServerMsg) -> bool| msgs.iter().filter(|m| wanted(m)).count();
            assert_eq!(count(|m| matches!(m, ServerMsg::Inventory(_))), usize::from(made), "{line}");
            assert_eq!(count(|m| matches!(m, ServerMsg::Effect { .. })), usize::from(made), "{line}");
            assert_eq!(g.players[&1].inventory, left, "{line}");
        }
    }

    #[test]
    fn cook_refused_consumes_nothing() {
        let (mut g, mut rxs) = setup();
        let bag = vec![(Item::Wheat, 2), (Item::Egg, 1), (Item::Fish, 1)];
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = bag.clone();
        let faced = p.pos.step(p.facing);
        for (tile, line, expected) in [
            (Tile::Campfire, "cook cake", "You need 2 wheat and 1 milk and 1 egg."),
            (Tile::Campfire, "cook wheat", "You can't cook wheat."),
            (Tile::Campfire, "cook zzz", "Unknown item zzz."),
            (Tile::Campfire, "cook", "Usage: /cook <dish> [n]"),
            (Tile::Grass, "cook bread", "Face a campfire to cook."),
        ] {
            g.world.set_tile(faced, tile);
            run(&mut g, 1, line);
            assert_eq!(logs(&mut rxs[0])[0].text, expected, "{line}");
            assert_eq!(g.players[&1].inventory, bag, "{line}");
        }
    }

    #[test]
    fn craft_makes_the_chosen_tool() {
        let (mut g, mut rxs) = setup();
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = vec![(Item::Wood, 15), (Item::Stone, 6), (Item::Iron, 3), (Item::Fiber, 4)];
        let bench = p.pos.step(p.facing);
        g.world.set_tile(bench, Tile::Workbench);
        for (line, expected) in [
            ("craft AXE", "You craft 1 axe."),
            ("craft pickaxe", "You craft 1 pickaxe."),
            ("craft shield", "You craft 1 shield."),
            ("craft boat", "You craft 1 boat."),
        ] {
            run(&mut g, 1, line);
            assert_eq!(logs(&mut rxs[0])[0].text, expected, "{line}");
        }
        let tools = [Item::Axe, Item::Pickaxe, Item::Shield, Item::Boat];
        assert_eq!(g.players[&1].inventory, tools.map(|t| (t, 1)));
    }

    #[test]
    fn craft_saddle_takes_fiber_and_iron() {
        let (mut g, mut rxs) = setup();
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = vec![(Item::Fiber, 6), (Item::Iron, 1)];
        let bench = p.pos.step(p.facing);
        g.world.set_tile(bench, Tile::Workbench);
        run(&mut g, 1, "craft saddle");
        assert_eq!(logs(&mut rxs[0])[0].text, "You craft 1 saddle.");
        assert_eq!(g.players[&1].inventory, [(Item::Saddle, 1)]);
    }

    #[test]
    fn craft_shovel_takes_wood_and_iron() {
        let (mut g, mut rxs) = setup();
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = vec![(Item::Wood, 3), (Item::Iron, 2)];
        let bench = p.pos.step(p.facing);
        g.world.set_tile(bench, Tile::Workbench);
        run(&mut g, 1, "craft shovel");
        assert_eq!(logs(&mut rxs[0])[0].text, "You craft 1 shovel.");
        assert_eq!(g.players[&1].inventory, [(Item::Shovel, 1)]);
    }

    #[test]
    fn read_points_to_the_nearest_treasure_and_keeps_the_map() {
        let (mut g, mut rxs) = setup();
        g.players.get_mut(&1).unwrap().inventory.clear();
        run(&mut g, 1, "read");
        assert_eq!(logs(&mut rxs[0])[0].text, "You have no map.");
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Map, 1)];
        let pos = g.players[&1].pos;
        let cross = g.world.treasure_near(pos).expect("un trésor à portée");
        run(&mut g, 1, "read");
        let expected = format!("The cross lies {} tiles {}.", pos.dist(cross), pos.compass(cross));
        assert_eq!(logs(&mut rxs[0])[0].text, expected);
        g.players.get_mut(&1).unwrap().pos = cross;
        run(&mut g, 1, "read");
        assert_eq!(logs(&mut rxs[0])[0].text, "You stand on the cross. Step aside and dig.");
        assert_eq!(g.players[&1].inventory, [(Item::Map, 1)]);
    }

    #[test]
    fn brew_makes_each_potion_and_refuses_the_rest() {
        let (mut g, mut rxs) = setup();
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = vec![(Item::Berry, 6), (Item::Mushroom, 5), (Item::Flower, 4), (Item::Honey, 3)];
        let faced = p.pos.step(p.facing);
        for (tile, line, expected) in [
            (Tile::Cauldron, "brew speed-potion 2", "You brew 2 speed-potion."),
            (Tile::Cauldron, "brew strength-potion", "You brew 1 strength-potion."),
            (Tile::Cauldron, "brew stealth-potion", "You brew 1 stealth-potion."),
            (Tile::Cauldron, "brew speed-potion", "You need 3 berry and 1 honey."),
            (Tile::Cauldron, "brew bread", "You can't brew bread."),
            (Tile::Cauldron, "brew", "Usage: /brew <potion> [n]"),
            (Tile::Campfire, "brew speed-potion", "Face a cauldron to brew."),
        ] {
            g.world.set_tile(faced, tile);
            run(&mut g, 1, line);
            assert_eq!(logs(&mut rxs[0])[0].text, expected, "{line}");
        }
        let left = [(Item::SpeedPotion, 2), (Item::StrengthPotion, 1), (Item::StealthPotion, 1)];
        assert_eq!(g.players[&1].inventory, left);
    }

    #[test]
    fn drink_consumes_one_potion_and_gives_its_buff() {
        let (mut g, mut rxs) = setup();
        let potions = [Item::SpeedPotion, Item::StrengthPotion, Item::StealthPotion];
        g.players.get_mut(&1).unwrap().inventory = potions.map(|p| (p, 1)).to_vec();
        for (line, expected) in [
            ("drink", "Usage: /drink <potion>"),
            ("drink speed-potion 2", "Usage: /drink <potion>"),
            ("drink zzz", "Unknown item zzz."),
            ("drink wood", "You can't drink wood."),
            ("drink SPEED-potion", "You feel swift."),
            ("drink strength-potion", "You feel strong."),
            ("drink stealth-potion", "You fade from sight."),
            ("drink speed-potion", "You don't have 1 speed-potion."),
        ] {
            run(&mut g, 1, line);
            assert_eq!(logs(&mut rxs[0])[0].text, expected, "{line}");
        }
        let p = &g.players[&1];
        assert!(p.inventory.is_empty());
        assert!(
            DRINKS.iter().all(|(_, buff)| p.has_buff(*buff, Instant::now())),
            "effets différents ensemble"
        );
    }

    #[test]
    fn craft_refused_consumes_nothing() {
        let (mut g, mut rxs) = setup();
        let bag = vec![(Item::Wood, 1), (Item::Stone, 3), (Item::Wheat, 2)];
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = bag.clone();
        let faced = p.pos.step(p.facing);
        for (tile, line, expected) in [
            (Tile::Workbench, "craft axe", "You need 2 wood and 3 stone."),
            (Tile::Workbench, "craft bread", "You can't craft bread."),
            (Tile::Workbench, "craft zzz", "Unknown item zzz."),
            (Tile::Workbench, "craft", "Usage: /craft <item> [n]"),
            (Tile::Campfire, "craft axe", "Face a workbench to craft."),
            (Tile::Workbench, "cook bread", "Face a campfire to cook."),
        ] {
            g.world.set_tile(faced, tile);
            run(&mut g, 1, line);
            assert_eq!(logs(&mut rxs[0])[0].text, expected, "{line}");
            assert_eq!(g.players[&1].inventory, bag, "{line}");
        }
    }

    #[test]
    fn trade_gives_the_item_for_its_price() {
        let (mut g, mut rxs) = setup();
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = vec![(Item::Bread, 4)];
        let stall = p.pos.step(p.facing);
        g.world.set_tile(stall, Tile::Stall);
        run(&mut g, 1, "trade iron");
        assert_eq!(logs(&mut rxs[0])[0].text, "You trade for 1 iron.");
        assert_eq!(g.players[&1].inventory, vec![(Item::Bread, 1), (Item::Iron, 1)]);
    }

    #[test]
    fn trade_swaps_three_relics_for_an_amulet() {
        let (mut g, mut rxs) = setup();
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = vec![(Item::Relic, 3)];
        let stall = p.pos.step(p.facing);
        g.world.set_tile(stall, Tile::Stall);
        run(&mut g, 1, "trade amulet");
        assert_eq!(logs(&mut rxs[0])[0].text, "You trade for 1 amulet.");
        assert_eq!(g.players[&1].inventory, [(Item::Amulet, 1)]);
    }

    #[test]
    fn trade_gives_a_map_for_five_honey() {
        let (mut g, mut rxs) = setup();
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = vec![(Item::Honey, 9)];
        let stall = p.pos.step(p.facing);
        g.world.set_tile(stall, Tile::Stall);
        for text in ["You trade for 1 map.", "You need 5 honey."] {
            run(&mut g, 1, "trade map");
            assert_eq!(logs(&mut rxs[0])[0].text, text);
            assert_eq!(g.players[&1].inventory, [(Item::Honey, 4), (Item::Map, 1)]);
        }
    }

    #[test]
    fn trade_refused_consumes_nothing() {
        let (mut g, mut rxs) = setup();
        let bag = vec![(Item::Bread, 2), (Item::Berry, 3), (Item::Seed, MAX_STACK)];
        let p = g.players.get_mut(&1).unwrap();
        p.inventory = bag.clone();
        let faced = p.pos.step(p.facing);
        for (tile, line, expected) in [
            (Tile::Stall, "trade iron", "You need 3 bread."),
            (Tile::Stall, "trade wood", "You can't trade wood."),
            (Tile::Stall, "trade seed", "Your bag is full of seed."),
            (Tile::Stall, "trade", "Usage: /trade <item> [n]"),
            (Tile::Workbench, "trade iron", "Face a stall to trade."),
        ] {
            g.world.set_tile(faced, tile);
            run(&mut g, 1, line);
            assert_eq!(logs(&mut rxs[0])[0].text, expected, "{line}");
            assert_eq!(g.players[&1].inventory, bag, "{line}");
        }
    }

    #[test]
    fn eat_restores_health_capped_and_consumes() {
        let (mut g, mut rxs) = setup();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Bread, 2)];
        for (hp, after, gain) in [(3, 8, 5), (8, MAX_HP, 2)] {
            g.players.get_mut(&1).unwrap().hp = hp;
            run(&mut g, 1, "eat BREAD");
            assert_eq!(g.players[&1].hp, after);
            let msgs = drain(&mut rxs[0]);
            assert!(msgs.contains(&ServerMsg::Health(after)));
            assert!(msgs.iter().any(|m| matches!(m, ServerMsg::Inventory(_))));
            let text = format!("You eat the bread (+{gain} health).");
            assert!(msgs.iter().any(|m| matches!(m, ServerMsg::Log(l) if l.text == text)), "{msgs:?}");
        }
        assert!(g.players[&1].inventory.is_empty());
    }

    #[test]
    fn eat_without_argument_picks_best_food() {
        let (mut g, mut rxs) = setup();
        let p = g.players.get_mut(&1).unwrap();
        p.hp = 3;
        p.inventory = vec![(Item::Berry, 1), (Item::Bread, 1), (Item::GrilledFish, 1), (Item::Stone, 1)];
        run(&mut g, 1, "eat");
        assert_eq!(g.players[&1].hp, 8);
        assert_eq!(g.players[&1].inventory, vec![(Item::Berry, 1), (Item::GrilledFish, 1), (Item::Stone, 1)]);
        assert_eq!(logs(&mut rxs[0])[0].text, "You eat the bread (+5 health).");
    }

    #[test]
    fn eat_refused_consumes_nothing() {
        let (mut g, mut rxs) = setup();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Stone, 1), (Item::Berry, 1)];
        for (hp, line, expected) in [
            (MAX_HP, "eat berry", "You are not hungry."),
            (MAX_HP, "eat", "You are not hungry."),
            (3, "eat stone", "You can't eat stone."),
            (3, "eat bread", "You don't have 1 bread."),
            (3, "eat zzz", "Unknown item zzz."),
            (3, "eat berry 2", "Usage: /eat [item]"),
        ] {
            g.players.get_mut(&1).unwrap().hp = hp;
            run(&mut g, 1, line);
            assert_eq!(logs(&mut rxs[0])[0].text, expected, "{line}");
            assert_eq!(g.players[&1].hp, hp, "{line}");
        }
        assert_eq!(g.players[&1].inventory, vec![(Item::Stone, 1), (Item::Berry, 1)]);
        // Sac vide, puis sac sans rien de comestible.
        for inv in [vec![], vec![(Item::Stone, 1)]] {
            g.players.get_mut(&1).unwrap().inventory = inv;
            run(&mut g, 1, "eat");
            assert_eq!(logs(&mut rxs[0])[0].text, "You have nothing to eat.");
        }
    }

    #[test]
    fn give_moves_items_and_sends_inventories() {
        let (mut g, mut rxs) = setup();
        face_bob(&mut g, vec![(Item::Wood, 5)]);
        g.players.get_mut(&2).unwrap().inventory = vec![(Item::Wood, 1)];
        run(&mut g, 1, "give WOOD 3");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 2)]);
        assert_eq!(g.players[&2].inventory, vec![(Item::Wood, 4)]);
        let a = drain(&mut rxs[0]);
        let b = drain(&mut rxs[1]);
        assert!(a.contains(&ServerMsg::Inventory(vec![(Item::Wood, 2)])));
        assert!(b.contains(&ServerMsg::Inventory(vec![(Item::Wood, 4)])));
        let text = |v: &[ServerMsg]| {
            v.iter()
                .find_map(|m| if let ServerMsg::Log(l) = m { Some(l.text.clone()) } else { None })
                .unwrap()
        };
        assert_eq!(text(&a), "You give 3 wood to bob smith.");
        assert_eq!(text(&b), "alice gives you 3 wood.");
        run(&mut g, 1, "give wood");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 1)]);
        assert_eq!(g.players[&2].inventory, vec![(Item::Wood, 5)]);
    }

    #[test]
    fn give_refused_when_missing_items_or_target_or_item_or_args() {
        let (mut g, mut rxs) = setup();
        face_bob(&mut g, vec![(Item::Wood, 2)]);
        run(&mut g, 1, "give wood 3");
        assert_eq!(logs(&mut rxs[0])[0].text, "You don't have 3 wood.");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 2)]);
        assert!(g.players[&2].inventory.is_empty());
        run(&mut g, 1, "give zzz");
        assert_eq!(logs(&mut rxs[0])[0].text, "Unknown item zzz.");
        for bad in ["give", "give wood 0", "give wood x", "give wood 1 2"] {
            run(&mut g, 1, bad);
            assert_eq!(logs(&mut rxs[0])[0].text, "Usage: /give <item> [n]", "{bad}");
        }
        g.players.get_mut(&2).unwrap().pos = Pos { x: 9999, y: 9999 };
        g.players.get_mut(&3).unwrap().pos = Pos { x: 9999, y: 9999 };
        run(&mut g, 1, "give wood");
        assert_eq!(logs(&mut rxs[0])[0].text, "Face a player.");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 2)]);
    }

    #[test]
    fn give_to_player_on_same_tile() {
        let (mut g, _rxs) = setup();
        face_bob(&mut g, vec![(Item::Wood, 5)]);
        let here = g.players[&1].pos;
        g.players.get_mut(&2).unwrap().pos = here;
        g.players.get_mut(&3).unwrap().pos = Pos { x: 9999, y: 9999 };
        run(&mut g, 1, "give wood 3");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 2)]);
        assert_eq!(g.players[&2].inventory, vec![(Item::Wood, 3)]);
    }

    #[test]
    fn give_never_targets_self() {
        let (mut g, mut rxs) = setup();
        face_bob(&mut g, vec![(Item::Wood, 5)]);
        g.players.get_mut(&2).unwrap().pos = Pos { x: 9999, y: 9999 };
        g.players.get_mut(&3).unwrap().pos = Pos { x: 9999, y: 9999 };
        run(&mut g, 1, "give wood");
        assert_eq!(logs(&mut rxs[0])[0].text, "Face a player.");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 5)]);
    }

    #[test]
    fn give_refused_when_receiver_stack_would_overflow() {
        let (mut g, mut rxs) = setup();
        face_bob(&mut g, vec![(Item::Wood, 5)]);
        g.players.get_mut(&2).unwrap().inventory = vec![(Item::Wood, MAX_STACK - 1)];
        run(&mut g, 1, "give wood 2");
        assert_eq!(logs(&mut rxs[0])[0].text, "bob smith's bag is full.");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 5)]);
        assert_eq!(g.players[&2].inventory, vec![(Item::Wood, MAX_STACK - 1)]);
    }

    #[test]
    fn give_checks_giver_stock_before_receiver_bag() {
        let (mut g, mut rxs) = setup();
        face_bob(&mut g, vec![]);
        g.players.get_mut(&2).unwrap().inventory = vec![(Item::Wood, MAX_STACK - 1)];
        run(&mut g, 1, "give wood 5");
        assert_eq!(logs(&mut rxs[0])[0].text, "You don't have 5 wood.");
        assert!(g.players[&1].inventory.is_empty());
        assert_eq!(g.players[&2].inventory, vec![(Item::Wood, MAX_STACK - 1)]);
    }

    fn face_chest(g: &mut Game) -> Pos {
        let p = &g.players[&1];
        let spot = p.pos.step(p.facing);
        g.world.set_tile(spot, Tile::Chest);
        spot
    }

    #[test]
    fn put_and_take_move_items() {
        let (mut g, mut rxs) = setup();
        let spot = face_chest(&mut g);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, 5)];
        drain(&mut rxs[0]);
        run(&mut g, 1, "put WOOD 3");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 2)]);
        assert_eq!(g.world.chest(spot), Some(&vec![(Item::Wood, 3)]));
        let m = drain(&mut rxs[0]);
        assert!(m.contains(&ServerMsg::Inventory(vec![(Item::Wood, 2)])));
        assert!(logs_of(&m).contains(&"You put 3 wood in the chest.".to_string()));
        run(&mut g, 1, "take wood 2");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 4)]);
        assert_eq!(g.world.chest(spot), Some(&vec![(Item::Wood, 1)]));
        let m = drain(&mut rxs[0]);
        assert!(m.contains(&ServerMsg::Inventory(vec![(Item::Wood, 4)])));
        assert!(logs_of(&m).contains(&"You take 2 wood from the chest.".to_string()));
        run(&mut g, 1, "take wood");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 5)]);
        assert_eq!(g.world.chest(spot), Some(&vec![]));
    }

    fn logs_of(v: &[ServerMsg]) -> Vec<String> {
        v.iter().filter_map(|m| if let ServerMsg::Log(l) = m { Some(l.text.clone()) } else { None }).collect()
    }

    #[test]
    fn put_take_errors_leave_bags_and_chest_unchanged() {
        let (mut g, mut rxs) = setup();
        let spot = face_chest(&mut g);
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, 2)];
        run(&mut g, 1, "put wood 3");
        assert_eq!(logs(&mut rxs[0])[0].text, "You don't have 3 wood.");
        run(&mut g, 1, "take wood");
        assert_eq!(logs(&mut rxs[0])[0].text, "The chest doesn't have 1 wood.");
        for bad in ["put", "put wood 0", "take wood x", "take wood 1 2"] {
            run(&mut g, 1, bad);
            let want = format!("Usage: /{} <item> [n]", bad.split(' ').next().unwrap());
            assert_eq!(logs(&mut rxs[0])[0].text, want, "{bad}");
        }
        run(&mut g, 1, "put zzz");
        assert_eq!(logs(&mut rxs[0])[0].text, "Unknown item zzz.");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 2)]);
        assert!(g.world.chest(spot).is_none_or(|c| c.is_empty()));

        *g.world.chest_mut(spot) = vec![(Item::Wood, MAX_STACK - 1)];
        run(&mut g, 1, "put wood 2");
        assert_eq!(logs(&mut rxs[0])[0].text, "The chest is full of wood.");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 2)]);
        assert_eq!(g.world.chest(spot), Some(&vec![(Item::Wood, MAX_STACK - 1)]));

        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, MAX_STACK - 1)];
        run(&mut g, 1, "take wood 2");
        assert_eq!(logs(&mut rxs[0])[0].text, "Your bag is full of wood.");
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, MAX_STACK - 1)]);
        assert_eq!(g.world.chest(spot), Some(&vec![(Item::Wood, MAX_STACK - 1)]));
    }

    #[test]
    fn put_take_need_a_chest() {
        let (mut g, mut rxs) = setup();
        g.players.get_mut(&1).unwrap().inventory = vec![(Item::Wood, 2)];
        for cmd in ["put wood", "take wood"] {
            run(&mut g, 1, cmd);
            assert_eq!(logs(&mut rxs[0])[0].text, "Face a chest.", "{cmd}");
        }
        assert_eq!(g.players[&1].inventory, vec![(Item::Wood, 2)]);
    }

    #[test]
    fn interact_lists_chest_content() {
        let (mut g, mut rxs) = setup();
        let spot = face_chest(&mut g);
        drain(&mut rxs[0]);
        let facing = g.players[&1].facing;
        let interact = |g: &mut Game| {
            g.event(
                crate::game::Event::Msg(1, idk_shared::protocol::ClientMsg::Interact(facing)),
                Instant::now(),
            )
        };
        interact(&mut g);
        assert_eq!(logs(&mut rxs[0])[0].text, "The chest is empty.");
        *g.world.chest_mut(spot) = vec![(Item::Wood, 3), (Item::Stone, 2)];
        interact(&mut g);
        assert_eq!(logs(&mut rxs[0])[0].text, "Chest: 3 wood, 2 stone.");
    }
}
