//! Client main loop: terminal input, network events and rendering.

use std::cell::Cell;
use std::io::Write;
use std::time::{Duration, Instant};

use crossterm::event::{Event, EventStream, KeyCode, KeyEventKind};
use futures::StreamExt;
use idk_shared::content::Tile;
use idk_shared::protocol::{ClientMsg, LogKind, LogLine, MAX_CHAT, ServerMsg};
use ratatui::DefaultTerminal;
use tokio::sync::mpsc::{self, UnboundedSender};

use crate::config::Config;
use crate::input::{Action, action_for, has_modifier, push_pasted};
use crate::mapfile;
use crate::net::{self, NetEvent};
use crate::state::GameState;

const FRAME: Duration = Duration::from_millis(33);
/// Intervalle entre deux sauvegardes de la carte explorée.
const MAP_SAVE_EVERY: Duration = Duration::from_secs(60);
/// Entrées du journal sautées par PgUp / PgDn.
const LOG_PAGE: usize = 5;
/// Taille max de l'historique des messages envoyés (le plus ancien est retiré).
const CHAT_HISTORY: usize = 50;
const NOT_CONNECTED: &str = "Not connected.";
/// Délai max entre deux Esc pour confirmer la sortie.
const QUIT_CONFIRM: Duration = Duration::from_secs(2);
/// Un Esc arrivé moins de ce délai après le précédent est une répétition (autorepeat du terminal,
/// sans protocole clavier kitty il arrive en `Press`) : ignoré, il ne compte pas comme second appui.
const ESC_REPEAT: Duration = Duration::from_millis(150);
/// Lignes sautées par PgUp / PgDn dans l'écran d'aide.
const HELP_PAGE: u16 = 10;

pub enum Mode {
    Play,
    Chat(String),
    /// Écran d'aide (F1) ; `scroll` = lignes masquées en haut.
    Help {
        scroll: u16,
    },
    /// Carte du monde plein écran (`m`) ; `cx`, `cy` = centre de la vue en coordonnées de chunk.
    Map {
        cx: i32,
        cy: i32,
    },
}

pub enum Status {
    Connecting,
    Online,
    Offline(String),
    Rejected(String),
}

/// Tuile à construire au démarrage (le mur, pas la 1re de `buildable()` qui dépend de l'ordre de `Tile::ALL`).
pub const DEFAULT_BUILD: Tile = Tile::Wall;

/// Tuiles constructibles : celles qui ont un coût de construction.
pub fn buildable() -> impl Iterator<Item = Tile> {
    Tile::ALL.iter().copied().filter(|t| !t.def().cost.is_empty())
}

/// Tuile constructible `step` crans après `current` (négatif : avant), avec bouclage.
fn cycle(current: Tile, step: i32) -> Tile {
    let list: Vec<Tile> = buildable().collect();
    let i = list.iter().position(|t| *t == current).unwrap_or(0) as i32;
    list[(i + step).rem_euclid(list.len() as i32) as usize]
}

pub struct App {
    pub config: Config,
    pub state: GameState,
    pub mode: Mode,
    pub status: Status,
    pub incognito: bool,
    /// Tuile envoyée par `Action::Build` (changée par `[` / `]`).
    pub build: Tile,
    pub started: Instant,
    /// Seed dont la carte explorée est chargée ; `None` avant le premier Welcome.
    map_seed: Option<u64>,
    /// Prochaine sauvegarde périodique de la carte explorée.
    next_map_save: Instant,
    /// Une erreur d'écriture a déjà été signalée (un seul log).
    map_save_failed: bool,
    net: UnboundedSender<ClientMsg>,
    #[cfg(test)]
    sent: mpsc::UnboundedReceiver<ClientMsg>,
    quit: bool,
    /// Instant du premier Esc en jeu, en attente de confirmation.
    quit_armed: Option<Instant>,
    /// Instant du dernier Esc reçu (toutes modes), pour filtrer l'autorepeat.
    last_esc: Option<Instant>,
    /// Messages de chat envoyés pendant la session (le plus récent en dernier).
    chat_history: Vec<String>,
    /// Position dans `chat_history` pendant la navigation ↑/↓ ; `None` = tampon en cours.
    history_pos: Option<usize>,
    /// Tampon en cours de saisie, sauvegardé au premier ↑ et restauré en sortant par ↓.
    chat_draft: String,
    /// Défilement max de l'aide, écrit par `ui::help::draw` (la hauteur visible n'est connue qu'au rendu).
    pub help_max_scroll: Cell<u16>,
    /// Cloche du terminal à émettre après le prochain rendu (une seule par image).
    bell: bool,
}

impl App {
    #[cfg(test)]
    pub fn for_test(status: Status) -> Self {
        let (net, sent) = mpsc::unbounded_channel();
        Self {
            config: Config::default(),
            incognito: false,
            build: DEFAULT_BUILD,
            state: GameState::default(),
            mode: Mode::Play,
            status,
            started: Instant::now(),
            map_seed: None,
            next_map_save: Instant::now() + MAP_SAVE_EVERY,
            map_save_failed: false,
            net,
            sent,
            quit: false,
            quit_armed: None,
            last_esc: None,
            chat_history: Vec::new(),
            history_pos: None,
            chat_draft: String::new(),
            help_max_scroll: Cell::new(0),
            bell: false,
        }
    }
}

pub async fn run(terminal: &mut DefaultTerminal, config: Config) -> std::io::Result<()> {
    let (events_tx, mut net_events) = mpsc::unbounded_channel();
    let net = net::spawn(config.server.clone(), config.name.clone(), events_tx);
    let mut app = App {
        incognito: config.incognito,
        build: DEFAULT_BUILD,
        config,
        state: GameState::default(),
        mode: Mode::Play,
        status: Status::Connecting,
        started: Instant::now(),
        map_seed: None,
        next_map_save: Instant::now() + MAP_SAVE_EVERY,
        map_save_failed: false,
        net,
        #[cfg(test)]
        sent: mpsc::unbounded_channel().1,
        quit: false,
        quit_armed: None,
        last_esc: None,
        chat_history: Vec::new(),
        history_pos: None,
        chat_draft: String::new(),
        help_max_scroll: Cell::new(0),
        bell: false,
    };
    let mut input = EventStream::new();
    let mut frame = tokio::time::interval(FRAME);
    let mut terminate = std::pin::pin!(terminate_signal());
    while !app.quit {
        tokio::select! {
            Some(Ok(ev)) = input.next() => app.on_terminal(ev),
            // Sortie normale : `main` restaure le terminal (écran alternatif, raw mode).
            _ = &mut terminate => app.quit = true,
            Some(ev) = net_events.recv() => app.on_net(ev),
            _ = frame.tick() => {
                terminal.draw(|f| crate::ui::draw(f, &app))?;
                if std::mem::take(&mut app.bell) {
                    let mut out = std::io::stdout();
                    out.write_all(b"\x07")?;
                    out.flush()?;
                }
                let now = Instant::now();
                if now >= app.next_map_save {
                    app.save_map();
                    app.next_map_save = now + MAP_SAVE_EVERY;
                }
            }
        }
    }
    app.save_map();
    Ok(())
}

/// SIGTERM (`docker stop`) ou SIGHUP (fenêtre de terminal fermée). Ne se résout jamais hors Unix
/// ou si l'installation du gestionnaire échoue.
pub(crate) async fn terminate_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let (Ok(mut term), Ok(mut hup)) = (signal(SignalKind::terminate()), signal(SignalKind::hangup())) {
            tokio::select! {
                _ = term.recv() => return,
                _ = hup.recv() => return,
            }
        }
    }
    std::future::pending::<()>().await
}

/// Vrai si la ligne doit faire sonner le terminal : message privé reçu ou chat public qui
/// mentionne `me`, jamais en incognito ni pour ses propres messages. `from` d'un privé vaut
/// « auteur -> destinataire » (serveur : `commands.rs`, `game.rs`).
fn rings(line: &LogLine, me: &str, incognito: bool) -> bool {
    let LogKind::Chat { from } = &line.kind else { return false };
    if incognito {
        return false;
    }
    let (author, to) = match from.split_once(" -> ") {
        Some((a, t)) => (a, Some(t)),
        None => (from.as_str(), None),
    };
    author != me && (to == Some(me) || crate::ui::game::mentions(&line.text, me))
}

impl App {
    fn on_net(&mut self, ev: NetEvent) {
        match ev {
            // Reconnexion en cours : le popup reste sur « offline » au lieu d'alterner toutes les 2 s.
            NetEvent::Connecting if self.state.is_offline() && matches!(self.status, Status::Offline(_)) => {}
            NetEvent::Connecting => self.status = Status::Connecting,
            NetEvent::Msg(msg) => {
                self.status = Status::Online;
                let welcome_seed = match &msg {
                    ServerMsg::Welcome { seed, .. } => Some(*seed),
                    _ => None,
                };
                // Autre monde : la carte du précédent est écrite avant que le Welcome ne la vide.
                if welcome_seed.is_some_and(|s| self.map_seed.is_some_and(|m| m != s)) {
                    self.save_map();
                }
                if let ServerMsg::Log(line) = &msg
                    && rings(line, &self.state.name, self.incognito)
                {
                    self.bell = true;
                }
                self.state.apply(msg, Instant::now());
                if let Some(seed) = welcome_seed.filter(|s| self.map_seed != Some(*s)) {
                    self.load_map(seed);
                }
            }
            NetEvent::Disconnected(reason) => {
                if matches!(self.status, Status::Online) {
                    self.state.push_log(LogLine::new(LogKind::System, format!("Disconnected: {reason}")));
                }
                self.state.disconnect();
                self.status = Status::Offline(reason);
            }
            NetEvent::Rejected(reason) => {
                // Esc doit quitter, pas seulement fermer le chat
                self.mode = Mode::Play;
                self.state.push_log(LogLine::new(LogKind::System, format!("Rejected: {reason}")));
                self.state.disconnect();
                self.status = Status::Rejected(reason);
            }
        }
    }

    /// Charge la carte explorée de `seed` depuis le disque. Une erreur n'est jamais fatale.
    fn load_map(&mut self, seed: u64) {
        match mapfile::load(seed) {
            Ok(Some(map)) => self.state.merge_explored(map),
            Ok(None) => {}
            Err(_) => {
                self.state.push_log(LogLine::new(LogKind::System, "explored map unreadable, starting fresh"));
            }
        }
        self.map_seed = Some(seed);
    }

    /// Écrit la carte explorée ; l'échec n'est signalé qu'une fois.
    fn save_map(&mut self) {
        let Some(seed) = self.map_seed else { return };
        if let Err(e) = mapfile::save(seed, self.state.explored())
            && !self.map_save_failed
        {
            self.map_save_failed = true;
            self.state.push_log(LogLine::new(LogKind::System, format!("explored map not saved: {e}")));
        }
    }

    fn on_terminal(&mut self, ev: Event) {
        self.on_terminal_at(ev, Instant::now());
    }

    /// Comme `on_terminal`, avec l'instant de réception injectable (tests).
    fn on_terminal_at(&mut self, ev: Event, now: Instant) {
        let key = match ev {
            Event::Key(key) => key,
            // Collage (bracketed paste) : du texte, jamais des commandes.
            Event::Paste(s) => {
                if let Mode::Chat(text) = &mut self.mode {
                    push_pasted(text, &s, MAX_CHAT);
                }
                return;
            }
            _ => return,
        };
        if key.kind == KeyEventKind::Release {
            return;
        }
        // Autorepeat d'Esc : ignoré, mais il repousse l'horodatage (une rafale continue ne quitte jamais).
        if key.code == KeyCode::Esc {
            let repeat = key.kind == KeyEventKind::Repeat
                || self.last_esc.is_some_and(|t| now.duration_since(t) < ESC_REPEAT);
            self.last_esc = Some(now);
            if repeat {
                if self.quit_armed.is_some() {
                    self.quit_armed = Some(now);
                }
                return;
            }
        }
        // Seuls deux Esc consécutifs quittent : toute autre touche désarme.
        if key.code != KeyCode::Esc {
            self.quit_armed = None;
        }
        // Ctrl+C quitte aussi en chat et en aide ; les autres Ctrl/Alt/Super + touche sont ignorés.
        if matches!(self.mode, Mode::Chat(_) | Mode::Help { .. } | Mode::Map { .. }) && has_modifier(key) {
            if action_for(key) == Some(Action::Quit) {
                self.quit = true;
            }
            return;
        }
        // F2 bascule l'incognito aussi en saisie de chat, sans toucher au texte.
        if matches!(self.mode, Mode::Chat(_)) && action_for(key) == Some(Action::ToggleIncognito) {
            self.incognito = !self.incognito;
            return;
        }
        match &mut self.mode {
            Mode::Chat(text) => match key.code {
                // Hors ligne : on garde le chat ouvert et son texte, rien n'est perdu.
                KeyCode::Enter if !matches!(self.status, Status::Online) => {
                    self.state.push_log(LogLine::new(LogKind::System, NOT_CONNECTED));
                }
                KeyCode::Enter => {
                    let msg = std::mem::take(text);
                    if !msg.trim().is_empty() {
                        if self.chat_history.last() != Some(&msg) {
                            self.chat_history.push(msg.clone());
                            if self.chat_history.len() > CHAT_HISTORY {
                                self.chat_history.remove(0);
                            }
                        }
                        self.history_pos = None;
                        self.send(ClientMsg::Chat(msg));
                    }
                    self.mode = Mode::Play;
                }
                KeyCode::Esc => self.mode = Mode::Play,
                KeyCode::Up if !self.chat_history.is_empty() => {
                    let i = match self.history_pos {
                        None => {
                            self.chat_draft = text.clone();
                            self.chat_history.len() - 1
                        }
                        Some(i) => i.saturating_sub(1),
                    };
                    self.history_pos = Some(i);
                    *text = self.chat_history[i].clone();
                }
                KeyCode::Down if self.history_pos.is_some() => {
                    let next = self.history_pos.map(|i| i + 1).filter(|&i| i < self.chat_history.len());
                    self.history_pos = next;
                    *text = match next {
                        Some(i) => self.chat_history[i].clone(),
                        None => std::mem::take(&mut self.chat_draft),
                    };
                }
                KeyCode::Tab => {
                    let names: Vec<&str> = self.state.online.iter().map(|(n, _)| n.as_str()).collect();
                    if let Some(new) = complete_name(text, &names).filter(|n| n.chars().count() <= MAX_CHAT) {
                        *text = new;
                    }
                }
                KeyCode::Backspace => {
                    crate::input::pop_grapheme(text);
                }
                KeyCode::Char(c)
                    if !idk_shared::protocol::is_hidden_after(c, text.chars().next_back())
                        && text.chars().count() < MAX_CHAT =>
                {
                    text.push(c)
                }
                _ => {}
            },
            // Aide : Esc ou F1 referme (sans armer la sortie), ↑/↓ PgUp/PgDn défilent, le reste est ignoré.
            Mode::Help { scroll } => {
                let max = self.help_max_scroll.get();
                // `min(max)` d'abord : une fenêtre agrandie depuis le dernier rendu ne laisse pas de touches mortes.
                match key.code {
                    KeyCode::Esc | KeyCode::F(1) => self.mode = Mode::Play,
                    KeyCode::Up => *scroll = (*scroll).min(max).saturating_sub(1),
                    KeyCode::Down => *scroll = scroll.saturating_add(1).min(max),
                    KeyCode::PageUp => *scroll = (*scroll).min(max).saturating_sub(HELP_PAGE),
                    KeyCode::PageDown => *scroll = scroll.saturating_add(HELP_PAGE).min(max),
                    _ => {}
                }
            }
            // Carte : flèches / wasd / hjkl / zqsd déplacent la vue d'un chunk, `m` ou Esc referme
            // (sans armer la sortie), le reste est ignoré.
            Mode::Map { cx, cy } => match key.code {
                KeyCode::Esc | KeyCode::Char('m') => self.mode = Mode::Play,
                _ => {
                    if let Some(Action::Move(dir)) = action_for(key) {
                        let (dx, dy) = dir.delta();
                        *cx += dx;
                        *cy += dy;
                    }
                }
            },
            Mode::Play => {
                if let Some(action) = action_for(key) {
                    match action {
                        Action::ConfirmQuit => self.confirm_quit(now),
                        _ => self.act(action),
                    }
                }
            }
        }
    }

    fn act(&mut self, action: Action) {
        let facing = self.state.facing();
        match action {
            Action::Move(dir) => {
                self.state.set_facing(dir);
                self.send(ClientMsg::Move(dir));
            }
            Action::Interact => self.send(ClientMsg::Interact(facing)),
            Action::Build => self.send(ClientMsg::Build(facing, self.build)),
            Action::PrevBuild => self.build = cycle(self.build, -1),
            Action::NextBuild => self.build = cycle(self.build, 1),
            Action::Break => self.send(ClientMsg::Break(facing)),
            Action::Throw => self.send(ClientMsg::Throw(facing)),
            Action::Mark => self.send(ClientMsg::Mark),
            Action::Ride => self.send(ClientMsg::Chat("/ride".into())),
            Action::Chat | Action::Command if !matches!(self.status, Status::Online) => {
                self.state.push_log(LogLine::new(LogKind::System, NOT_CONNECTED));
            }
            Action::Chat | Action::Command => {
                self.history_pos = None;
                let text = if action == Action::Command { "/" } else { "" };
                self.mode = Mode::Chat(text.to_string());
            }
            Action::ToggleIncognito => self.incognito = !self.incognito,
            // Incognito : aucun popup de jeu dans le faux éditeur.
            Action::Help if self.incognito => {}
            Action::Help => self.mode = Mode::Help { scroll: 0 },
            Action::Map if self.incognito => {}
            Action::Map => {
                if let Some(c) = self.state.my_pos().map(|p| p.chunk()) {
                    self.mode = Mode::Map { cx: c.x, cy: c.y };
                }
            }
            Action::LogUp => self.state.scroll_log(true, LOG_PAGE),
            Action::LogDown => self.state.scroll_log(false, LOG_PAGE),
            Action::LogEnd => self.state.log_scroll = 0,
            Action::Quit => self.quit = true,
            Action::ConfirmQuit => self.confirm_quit(Instant::now()),
        }
    }

    /// Premier Esc : demande confirmation ; second Esc dans `QUIT_CONFIRM` : quitte.
    fn confirm_quit(&mut self, now: Instant) {
        // Rejeté : plus rien à perdre, le popup annonce « press esc to quit ».
        if matches!(self.status, Status::Rejected(_)) {
            self.quit = true;
            return;
        }
        match self.quit_armed {
            Some(t) if now.duration_since(t) <= QUIT_CONFIRM => self.quit = true,
            _ => {
                self.quit_armed = Some(now);
                self.state.push_log(LogLine::new(LogKind::System, "Press Esc again to quit."));
            }
        }
    }

    fn send(&self, msg: ClientMsg) {
        if matches!(self.status, Status::Online) {
            let _ = self.net.send(msg);
        }
    }
}

/// Complète le dernier mot de `text` avec un nom parmi `names` (préfixe, casse ASCII ignorée).
/// Un seul candidat : nom complet + espace ; plusieurs : plus long préfixe commun ; sinon `None`.
fn complete_name(text: &str, names: &[&str]) -> Option<String> {
    let word = text.rsplit(' ').next().unwrap_or(text);
    if word.is_empty() {
        return None;
    }
    let wlen = word.chars().count();
    let cands: Vec<&str> = names
        .iter()
        .copied()
        .filter(|n| {
            n.chars().count() >= wlen && n.chars().zip(word.chars()).all(|(a, b)| a.eq_ignore_ascii_case(&b))
        })
        .collect();
    let head = &text[..text.len() - word.len()];
    match cands.as_slice() {
        [] => None,
        [one] => Some(format!("{head}{one} ")),
        [first, rest @ ..] => {
            let mut common: Vec<char> = first.chars().collect();
            for n in rest {
                let k = common.iter().zip(n.chars()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
                common.truncate(k);
            }
            if common.len() <= wlen {
                return None;
            }
            Some(format!("{head}{}", common.into_iter().collect::<String>()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEvent, KeyModifiers};
    use idk_shared::geo::Dir;

    #[test]
    fn complete_name_cases() {
        let ab = ["alice", "bob"];
        assert_eq!(complete_name("hi bo", &ab).as_deref(), Some("hi bob "));
        assert_eq!(complete_name("/msg AL", &["alice"]).as_deref(), Some("/msg alice "));
        assert_eq!(complete_name("x", &["alice"]), None);
        assert_eq!(complete_name("hi ", &ab), None);
        let bb = ["bob", "bobby"];
        assert_eq!(complete_name("b", &bb).as_deref(), Some("bob"));
        assert_eq!(complete_name("bob", &bb), None);
        assert_eq!(complete_name("/tp ja", &["jane doe"]).as_deref(), Some("/tp jane doe "));
    }

    fn chat(from: &str, text: &str) -> LogLine {
        LogLine::new(LogKind::Chat { from: from.into() }, text)
    }

    #[test]
    fn rings_on_private_received() {
        assert!(rings(&chat("bob -> alice", "psst"), "alice", false));
    }

    #[test]
    fn rings_not_on_private_sent() {
        assert!(!rings(&chat("alice -> bob", "psst"), "alice", false));
    }

    #[test]
    fn rings_on_public_mention() {
        assert!(rings(&chat("bob", "hey Alice !"), "alice", false));
        assert!(!rings(&chat("bob", "hey"), "alice", false));
    }

    #[test]
    fn rings_not_on_own_message_with_own_name() {
        assert!(!rings(&chat("alice", "I am alice"), "alice", false));
    }

    #[test]
    fn rings_not_on_info_with_name() {
        assert!(!rings(&LogLine::new(LogKind::Info, "alice found wood"), "alice", false));
    }

    #[test]
    fn rings_not_in_incognito() {
        assert!(!rings(&chat("bob -> alice", "psst"), "alice", true));
        assert!(!rings(&chat("bob", "alice ?"), "alice", true));
    }

    #[test]
    fn on_net_log_sets_bell() {
        let mut app = App::for_test(Status::Online);
        app.state.name = "alice".into();
        app.on_net(NetEvent::Msg(ServerMsg::Log(chat("bob -> alice", "psst"))));
        assert!(app.bell);
    }

    #[test]
    fn rejected_leaves_chat_mode() {
        let mut app = App::for_test(Status::Connecting);
        app.mode = Mode::Chat("salut".into());
        app.on_net(NetEvent::Rejected("name taken".into()));
        assert!(matches!(app.mode, Mode::Play));
        assert!(matches!(app.status, Status::Rejected(_)));
    }

    #[test]
    fn single_esc_quits_when_rejected() {
        let mut app = App::for_test(Status::Rejected("protocol mismatch".into()));
        app.confirm_quit(Instant::now());
        assert!(app.quit);
    }

    fn chat_app(text: &str) -> App {
        let mut app = App::for_test(Status::Online);
        app.mode = Mode::Chat(text.into());
        app
    }

    fn chat_text(app: &App) -> &str {
        let Mode::Chat(t) = &app.mode else { panic!("not in chat") };
        t
    }

    fn press(app: &mut App, code: KeyCode) {
        app.on_terminal(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    /// Envoie `msg` : ouvre le chat, tape le texte, Entrée.
    fn send_chat(app: &mut App, msg: &str) {
        app.act(Action::Chat);
        for c in msg.chars() {
            press(app, KeyCode::Char(c));
        }
        press(app, KeyCode::Enter);
    }

    #[test]
    fn chat_history_up_walks_back_and_down_restores_draft() {
        let mut app = App::for_test(Status::Online);
        send_chat(&mut app, "one");
        send_chat(&mut app, "two");
        app.act(Action::Chat);
        press(&mut app, KeyCode::Char('x'));
        press(&mut app, KeyCode::Up);
        assert_eq!(chat_text(&app), "two");
        press(&mut app, KeyCode::Up);
        assert_eq!(chat_text(&app), "one");
        press(&mut app, KeyCode::Up);
        assert_eq!(chat_text(&app), "one");
        press(&mut app, KeyCode::Down);
        assert_eq!(chat_text(&app), "two");
        press(&mut app, KeyCode::Down);
        assert_eq!(chat_text(&app), "x");
        press(&mut app, KeyCode::Down);
        assert_eq!(chat_text(&app), "x");
    }

    #[test]
    fn chat_history_skips_consecutive_duplicates_and_offline_sends() {
        let mut app = App::for_test(Status::Online);
        send_chat(&mut app, "a");
        send_chat(&mut app, "a");
        assert_eq!(app.chat_history, ["a"]);
        app.status = Status::Offline("x".into());
        app.mode = Mode::Chat("b".into());
        press(&mut app, KeyCode::Enter);
        assert_eq!(app.chat_history, ["a"]);
    }

    #[test]
    fn chat_history_is_capped() {
        let mut app = App::for_test(Status::Online);
        for i in 0..CHAT_HISTORY + 5 {
            send_chat(&mut app, &i.to_string());
        }
        assert_eq!(app.chat_history.len(), CHAT_HISTORY);
        assert_eq!(app.chat_history[0], "5");
    }

    #[test]
    fn f2_toggles_incognito_in_chat_and_keeps_text() {
        let mut app = chat_app("salut");
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::F(2), KeyModifiers::NONE)));
        assert!(app.incognito);
        assert_eq!(chat_text(&app), "salut");
    }

    #[test]
    fn single_esc_does_not_quit() {
        let mut app = App::for_test(Status::Online);
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(!app.quit);
        assert_eq!(app.state.log.back().unwrap().line.text, "Press Esc again to quit.");
    }

    #[test]
    fn quick_double_esc_quits() {
        let mut app = App::for_test(Status::Online);
        let t = Instant::now();
        app.confirm_quit(t);
        app.confirm_quit(t + Duration::from_millis(500));
        assert!(app.quit);
    }

    fn esc() -> Event {
        Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn esc_autorepeat_does_not_quit() {
        let mut app = App::for_test(Status::Online);
        let t = Instant::now();
        app.on_terminal_at(esc(), t);
        app.on_terminal_at(esc(), t + ms(40));
        assert!(!app.quit);
    }

    #[test]
    fn esc_after_pause_quits() {
        let mut app = App::for_test(Status::Online);
        let t = Instant::now();
        app.on_terminal_at(esc(), t);
        app.on_terminal_at(esc(), t + ms(500));
        assert!(app.quit);
    }

    #[test]
    fn esc_burst_never_quits() {
        let mut app = App::for_test(Status::Online);
        let t = Instant::now();
        for i in 0..10 {
            app.on_terminal_at(esc(), t + ms(40 * i));
        }
        assert!(!app.quit);
    }

    #[test]
    fn esc_repeat_kind_is_ignored() {
        let mut app = App::for_test(Status::Online);
        let t = Instant::now();
        app.on_terminal_at(esc(), t);
        let mut ev = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        ev.kind = KeyEventKind::Repeat;
        app.on_terminal_at(Event::Key(ev), t + ms(500));
        assert!(!app.quit);
    }

    #[test]
    fn esc_closing_chat_does_not_arm_on_repeat() {
        let mut app = chat_app("");
        let t = Instant::now();
        app.on_terminal_at(esc(), t);
        app.on_terminal_at(esc(), t + ms(40));
        assert!(matches!(app.mode, Mode::Play) && !app.quit && app.quit_armed.is_none());
    }

    #[test]
    fn other_key_disarms_quit() {
        let mut app = App::for_test(Status::Online);
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(app.quit_armed.is_some());
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)));
        assert!(app.quit_armed.is_none());
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(!app.quit);
    }

    #[test]
    fn late_second_esc_only_rearms() {
        let mut app = App::for_test(Status::Online);
        let t = Instant::now();
        app.confirm_quit(t);
        app.confirm_quit(t + Duration::from_secs(3));
        assert!(!app.quit);
        app.confirm_quit(t + Duration::from_secs(4));
        assert!(app.quit);
    }

    #[test]
    fn esc_cancels_chat_without_arming_quit() {
        let mut app = chat_app("a");
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(matches!(app.mode, Mode::Play) && !app.quit && app.quit_armed.is_none());
    }

    #[test]
    fn chat_ctrl_j_adds_nothing_and_ctrl_c_quits() {
        let mut app = chat_app("a");
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL)));
        assert_eq!(chat_text(&app), "a");
        assert!(!app.quit);
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
        assert!(app.quit);
    }

    #[test]
    fn chat_paste_is_one_line_and_not_sent() {
        let mut app = chat_app("");
        app.on_terminal(Event::Paste("hello\nxbbbq".into()));
        assert_eq!(chat_text(&app), "hello xbbbq");
        assert!(app.sent.try_recv().is_err());
    }

    #[test]
    fn play_paste_does_nothing() {
        let mut app = App::for_test(Status::Online);
        app.on_terminal(Event::Paste("hello\nxbbbq".into()));
        assert!(matches!(app.mode, Mode::Play));
        assert!(app.sent.try_recv().is_err());
    }

    #[test]
    fn disconnect_keeps_map_but_drops_me() {
        use idk_shared::content::{Biome, Tile};
        use idk_shared::geo::CHUNK_AREA;
        use idk_shared::geo::Pos;
        use idk_shared::protocol::{ChunkData, EntityView, Look, ServerMsg};
        let mut app = App::for_test(Status::Online);
        let now = Instant::now();
        app.state.apply(ServerMsg::Welcome { id: 1, name: "a".into(), seed: 0 }, now);
        let pos = Pos::new(3, 4);
        let mut chunk = ChunkData {
            pos: pos.chunk(),
            tiles: vec![Tile::Grass; CHUNK_AREA],
            biomes: vec![Biome::Plains; CHUNK_AREA],
        };
        chunk.tiles[pos.local_index()] = Tile::Wall;
        app.state.apply(ServerMsg::Chunk(chunk), now);
        app.state.apply(
            ServerMsg::Entities(vec![EntityView {
                id: 1,
                pos,
                facing: Dir::North,
                look: Look::Player { name: "a".into(), color: 0 },
            }]),
            now,
        );
        app.on_net(NetEvent::Disconnected("gone".into()));
        assert!(app.state.me.is_none());
        assert!(app.state.is_offline());
        assert_eq!(app.state.map_center(), Some(pos));
        assert_eq!(app.state.tile(pos), Some(Tile::Wall));
        assert!(app.state.entities.is_empty());
    }

    #[test]
    fn command_opens_chat_with_slash_when_online() {
        let mut app = App::for_test(Status::Online);
        app.act(Action::Command);
        assert!(matches!(&app.mode, Mode::Chat(text) if text == "/"));
    }

    #[test]
    fn command_offline_stays_in_play_and_logs() {
        let mut app = App::for_test(Status::Offline("gone".into()));
        app.act(Action::Command);
        assert!(matches!(app.mode, Mode::Play));
        assert!(
            matches!(&app.state.log.back().unwrap().line, LogLine { text, .. } if text == "Not connected.")
        );
    }

    #[test]
    fn chat_offline_stays_in_play_and_logs() {
        let mut app = App::for_test(Status::Offline("gone".into()));
        app.act(Action::Chat);
        assert!(matches!(app.mode, Mode::Play));
        assert!(
            matches!(&app.state.log.back().unwrap().line, LogLine { text, .. } if text == "Not connected.")
        );
    }

    #[test]
    fn default_build_is_buildable() {
        assert!(buildable().any(|t| t == DEFAULT_BUILD));
    }

    #[test]
    fn cycle_wraps_both_ways() {
        let list: Vec<Tile> = buildable().collect();
        let n = list.len() as i32;
        for (i, t) in list.iter().enumerate() {
            assert_eq!(cycle(*t, 1), list[(i + 1) % list.len()]);
            assert_eq!(cycle(*t, -1), list[(i + list.len() - 1) % list.len()]);
            assert_eq!(cycle(*t, n), *t);
            assert_eq!(cycle(*t, -n), *t);
        }
    }

    #[test]
    fn f_throws_in_facing_direction_but_not_in_chat() {
        let mut app = App::for_test(Status::Online);
        app.act(Action::Move(Dir::East));
        app.sent.try_recv().unwrap();
        press(&mut app, KeyCode::Char('f'));
        assert_eq!(app.sent.try_recv().unwrap(), ClientMsg::Throw(Dir::East));
        app.act(Action::Chat);
        press(&mut app, KeyCode::Char('f'));
        assert!(app.sent.try_recv().is_err());
        assert_eq!(chat_text(&app), "f");
    }

    #[test]
    fn mark_sends_mark() {
        let mut app = App::for_test(Status::Online);
        app.act(Action::Mark);
        assert_eq!(app.sent.try_recv().unwrap(), ClientMsg::Mark);
    }

    #[test]
    fn r_sends_ride_but_stays_a_letter_in_chat() {
        let mut app = App::for_test(Status::Online);
        press(&mut app, KeyCode::Char('r'));
        assert_eq!(app.sent.try_recv().unwrap(), ClientMsg::Chat("/ride".into()));
        app.act(Action::Chat);
        press(&mut app, KeyCode::Char('r'));
        assert!(app.sent.try_recv().is_err());
        assert_eq!(chat_text(&app), "r");
    }

    #[test]
    fn next_build_changes_tile_sent_by_build() {
        let mut app = App::for_test(Status::Online);
        let first = DEFAULT_BUILD;
        let second = cycle(first, 1);
        let facing = app.state.facing();
        app.act(Action::NextBuild);
        assert_eq!(app.build, second);
        assert!(app.sent.try_recv().is_err(), "[ ] must not send anything");
        app.act(Action::Build);
        assert_eq!(app.sent.try_recv().unwrap(), ClientMsg::Build(facing, second));
        app.act(Action::PrevBuild);
        assert_eq!(app.build, first);
        assert!(app.sent.try_recv().is_err());
    }

    #[test]
    fn build_uses_local_facing_after_move() {
        let mut app = App::for_test(Status::Online);
        app.act(Action::Move(Dir::East));
        app.act(Action::Move(Dir::North));
        app.act(Action::Build);
        assert_eq!(app.sent.try_recv().unwrap(), ClientMsg::Move(Dir::East));
        assert_eq!(app.sent.try_recv().unwrap(), ClientMsg::Move(Dir::North));
        assert_eq!(app.sent.try_recv().unwrap(), ClientMsg::Build(Dir::North, DEFAULT_BUILD));
    }

    #[test]
    fn chat_enter_offline_keeps_chat_open_and_logs() {
        let mut app = chat_app("salut");
        app.on_net(NetEvent::Disconnected("gone".into()));
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        assert_eq!(chat_text(&app), "salut");
        assert_eq!(app.state.log.back().unwrap().line.text, "Not connected.");
        assert!(app.sent.try_recv().is_err());
    }

    #[test]
    fn connecting_keeps_offline_after_a_session_but_not_before() {
        use idk_shared::protocol::ServerMsg;
        // Avant toute session : Connecting passe normalement.
        let mut app = App::for_test(Status::Offline("refused".into()));
        app.on_net(NetEvent::Connecting);
        assert!(matches!(app.status, Status::Connecting));
        // Après une session : le popup reste sur « offline ».
        let mut app = App::for_test(Status::Online);
        let now = Instant::now();
        app.state.apply(ServerMsg::Welcome { id: 1, name: "a".into(), seed: 0 }, now);
        app.state.apply(
            ServerMsg::Entities(vec![idk_shared::protocol::EntityView {
                id: 1,
                pos: idk_shared::geo::Pos::new(0, 0),
                facing: Dir::North,
                look: idk_shared::protocol::Look::Player { name: "a".into(), color: 0 },
            }]),
            now,
        );
        app.on_net(NetEvent::Disconnected("gone".into()));
        app.on_net(NetEvent::Connecting);
        assert!(matches!(&app.status, Status::Offline(r) if r == "gone"));
    }

    fn screen(app: &App) -> String {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
        term.draw(|f| crate::ui::draw(f, app)).unwrap();
        term.backend().to_string()
    }

    #[test]
    fn page_up_shows_older_entries_and_end_returns() {
        let mut app = App::for_test(Status::Online);
        for i in 0..30 {
            app.state.push_log(LogLine::new(LogKind::Info, format!("msg{i:02}")));
        }
        let s = screen(&app);
        assert!(s.contains("msg29") && !s.contains("msg20"), "{s}");
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE)));
        let s = screen(&app);
        assert!(s.contains("msg20") && !s.contains("msg29") && s.contains("↓5"), "{s}");
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE)));
        let s = screen(&app);
        assert!(s.contains("msg29") && !s.contains("↓5"), "{s}");
    }

    fn key(code: KeyCode) -> Event {
        Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    /// Appli en ligne avec le joueur en (40, -3), soit le chunk (2, -1).
    fn map_app() -> App {
        use idk_shared::protocol::{EntityView, Look, ServerMsg};
        let mut app = App::for_test(Status::Online);
        let now = Instant::now();
        app.state.apply(ServerMsg::Welcome { id: 1, name: "a".into(), seed: 0 }, now);
        app.state.apply(
            ServerMsg::Entities(vec![EntityView {
                id: 1,
                pos: idk_shared::geo::Pos::new(40, -3),
                facing: Dir::North,
                look: Look::Player { name: "a".into(), color: 0 },
            }]),
            now,
        );
        app
    }

    #[test]
    fn m_opens_map_on_player_chunk_and_arrows_pan() {
        let mut app = map_app();
        let c = idk_shared::geo::Pos::new(40, -3).chunk();
        app.on_terminal(key(KeyCode::Char('m')));
        assert!(matches!(app.mode, Mode::Map { cx, cy } if (cx, cy) == (c.x, c.y)));
        app.on_terminal(key(KeyCode::Right));
        assert!(matches!(app.mode, Mode::Map { cx, cy } if (cx, cy) == (c.x + 1, c.y)));
        app.on_terminal(key(KeyCode::Char('k')));
        assert!(matches!(app.mode, Mode::Map { cx, cy } if (cx, cy) == (c.x + 1, c.y - 1)));
        app.on_terminal(key(KeyCode::Char('t')));
        assert!(matches!(app.mode, Mode::Map { .. }));
        app.on_terminal(key(KeyCode::Char('m')));
        assert!(matches!(app.mode, Mode::Play));
        assert!(app.sent.try_recv().is_err());
    }

    #[test]
    fn map_esc_returns_to_play_without_quit_prompt() {
        let mut app = map_app();
        app.on_terminal(key(KeyCode::Char('m')));
        app.on_terminal(key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Play));
        assert!(!app.quit && app.quit_armed.is_none());
        assert!(app.sent.try_recv().is_err());
    }

    #[test]
    fn m_does_nothing_in_incognito_or_without_position() {
        let mut app = map_app();
        app.incognito = true;
        app.on_terminal(key(KeyCode::Char('m')));
        assert!(matches!(app.mode, Mode::Play));
        let mut app = App::for_test(Status::Online);
        app.on_terminal(key(KeyCode::Char('m')));
        assert!(matches!(app.mode, Mode::Play));
    }

    #[test]
    fn f1_then_esc_returns_to_play_without_quit_prompt() {
        let mut app = App::for_test(Status::Online);
        app.on_terminal(key(KeyCode::F(1)));
        assert!(matches!(app.mode, Mode::Help { scroll: 0 }));
        app.on_terminal(key(KeyCode::Esc));
        assert!(matches!(app.mode, Mode::Play));
        assert!(!app.quit && app.quit_armed.is_none());
        assert!(app.state.log.is_empty(), "no log line expected");
    }

    #[test]
    fn f1_toggles_help_and_ignores_other_keys() {
        let mut app = App::for_test(Status::Online);
        app.on_terminal(key(KeyCode::F(1)));
        for c in ['z', 'b', 't', 'x'] {
            app.on_terminal(key(KeyCode::Char(c)));
        }
        app.on_terminal(key(KeyCode::Enter));
        app.on_terminal(key(KeyCode::F(2)));
        assert!(matches!(app.mode, Mode::Help { .. }) && !app.incognito);
        assert!(app.sent.try_recv().is_err());
        app.on_terminal(key(KeyCode::F(1)));
        assert!(matches!(app.mode, Mode::Play));
    }

    #[test]
    fn help_esc_autorepeat_never_quits() {
        let mut app = App::for_test(Status::Online);
        app.on_terminal(key(KeyCode::F(1)));
        let t = Instant::now();
        for i in 0..5 {
            app.on_terminal_at(esc(), t + ms(40 * i));
        }
        assert!(matches!(app.mode, Mode::Play) && !app.quit && app.quit_armed.is_none());
    }

    #[test]
    fn help_scroll_keys_move_help_not_log() {
        let mut app = App::for_test(Status::Online);
        for i in 0..30 {
            app.state.push_log(LogLine::new(LogKind::Info, i.to_string()));
        }
        app.help_max_scroll.set(25);
        app.on_terminal(key(KeyCode::F(1)));
        app.on_terminal(key(KeyCode::Down));
        app.on_terminal(key(KeyCode::Down));
        assert!(matches!(app.mode, Mode::Help { scroll: 2 }));
        app.on_terminal(key(KeyCode::PageDown));
        assert!(matches!(app.mode, Mode::Help { scroll: 12 }));
        app.on_terminal(key(KeyCode::PageDown));
        app.on_terminal(key(KeyCode::PageDown));
        assert!(matches!(app.mode, Mode::Help { scroll: 25 }));
        app.on_terminal(key(KeyCode::Up));
        assert!(matches!(app.mode, Mode::Help { scroll: 24 }));
        app.on_terminal(key(KeyCode::PageUp));
        app.on_terminal(key(KeyCode::PageUp));
        app.on_terminal(key(KeyCode::PageUp));
        assert!(matches!(app.mode, Mode::Help { scroll: 0 }));
        assert_eq!(app.state.log_scroll, 0);
    }

    #[test]
    fn help_is_ignored_in_incognito_and_ctrl_c_quits_from_help() {
        let mut app = App::for_test(Status::Online);
        app.incognito = true;
        app.on_terminal(key(KeyCode::F(1)));
        assert!(matches!(app.mode, Mode::Play));
        app.incognito = false;
        app.on_terminal(key(KeyCode::F(1)));
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
        assert!(app.quit);
    }

    #[test]
    fn page_up_is_ignored_in_chat() {
        let mut app = App::for_test(Status::Online);
        for i in 0..30 {
            app.state.push_log(LogLine::new(LogKind::Info, i.to_string()));
        }
        app.mode = Mode::Chat(String::new());
        app.on_terminal(Event::Key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE)));
        assert_eq!(app.state.log_scroll, 0);
    }
}
