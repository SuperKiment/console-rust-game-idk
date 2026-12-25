//! Incognito layout: passes for a text editor above a log pane, in grays.

use std::time::Instant;

use idk_shared::protocol::{LogKind, LogLine, MAX_HP};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::map::{self, MapStyle};
use super::pick;
use super::theme::INCOGNITO;
use crate::app::{App, Mode, Status};
use crate::config::GlyphSet;
use crate::state::{shifted, unix_now, utc_offset};

/// Log pane height including its header row.
const LOG_HEIGHT: u16 = 8;
/// Line-number columns, so the gutter does not jitter around 99 -> 100.
const MIN_GUTTER: usize = 3;
const OTHER_TABS: [&str; 2] = ["world.log", "Cargo.toml"];

pub fn draw(f: &mut Frame, app: &App) {
    let log_height = (f.area().height / 3).min(LOG_HEIGHT);
    let [tabs, editor, log, bar] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(log_height),
        Constraint::Length(1),
    ])
    .areas(f.area());
    draw_tabs(f, app, tabs);
    draw_editor(f, app, editor);
    draw_log(f, app, log);
    draw_bar(f, app, bar);
}

fn draw_tabs(f: &mut Frame, app: &App, area: Rect) {
    let t = &INCOGNITO;
    let paint = |c| app.config.colors.paint(c);
    let s = &app.state;
    let biome = s.my_pos().and_then(|p| s.biome(p)).map(|b| b.def().name.replace(' ', "_"));
    let file = biome.map_or_else(|| "main.rs".to_string(), |b| format!("{b}.rs"));
    // The open tab shares the editor's background (the terminal's), the others sit on the bar.
    let mut spans = vec![Span::styled(
        format!(" {file}  {} ", pick(app.config.glyphs, "×", "x")),
        Style::new().fg(paint(t.text)).bg(Color::Reset),
    )];
    spans.extend(OTHER_TABS.map(|name| Span::styled(format!(" {name} "), Style::new().fg(paint(t.dim)))));
    f.render_widget(Paragraph::new(Line::from(spans)).style(Style::new().bg(paint(t.border))), area);
}

fn draw_editor(f: &mut Frame, app: &App, area: Rect) {
    let t = &INCOGNITO;
    let paint = |c| app.config.colors.paint(c);
    let Some(center) = app.state.map_center() else { return };
    let first = center.y - area.height as i32 / 2;
    let width = gutter_width(first, first + area.height as i32 - 1);
    let [gutter, text] = Layout::horizontal([Constraint::Length(width), Constraint::Min(0)]).areas(area);
    let lines: Vec<Line> = (first..first + area.height as i32)
        .map(|y| {
            let color = if y == center.y { t.text } else { t.dim };
            Line::styled(gutter_line(y, width), Style::new().fg(paint(color)))
        })
        .collect();
    f.render_widget(Paragraph::new(lines), gutter);
    let style = MapStyle { glyphs: GlyphSet::Ascii, colors: app.config.colors, theme: t, particles: false };
    map::render(f.buffer_mut(), text, &app.state, &style, Instant::now());
}

/// Total gutter width (digits and a trailing space) for lines `first..=last`, numérotées par `editor_coord`
/// (le bouclage 10000 -> 1 dans la vue garde la largeur du plus grand nombre affiché).
fn gutter_width(first: i32, last: i32) -> u16 {
    let digits = (first..=last).map(|y| editor_coord(y).to_string().len()).max().unwrap_or(0);
    digits.max(MIN_GUTTER) as u16 + 1
}

/// Numéro de ligne (`editor_coord(y)`, comme `Ln` de la barre d'état) aligné à droite dans une gouttière de largeur `width`.
fn gutter_line(y: i32, width: u16) -> String {
    format!("{:>w$} ", editor_coord(y), w = width as usize - 1)
}

fn draw_log(f: &mut Frame, app: &App, area: Rect) {
    let t = &INCOGNITO;
    let paint = |c| app.config.colors.paint(c);
    let [header, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    f.render_widget(
        Paragraph::new(match app.state.log_scroll {
            0 => " OUTPUT".to_string(),
            n => format!(" OUTPUT ({n} more)"),
        })
        .style(Style::new().fg(paint(t.dim)).bg(paint(t.border))),
        header,
    );
    let lines: Vec<Line> = app
        .state
        .visible_log(body.height as usize)
        .map(|e| {
            let level = level(&e.line);
            let level_style = match level {
                Level::Debug => Style::new().fg(paint(t.dim)),
                Level::Info => Style::new().fg(paint(t.system)),
                Level::Warn => Style::new().fg(paint(t.text)).add_modifier(Modifier::BOLD),
            };
            Line::from(vec![
                Span::styled(format!("{} ", iso_time(e.time, utc_offset())), Style::new().fg(paint(t.dim))),
                Span::styled(format!("{} ", level.label()), level_style),
                Span::styled(message(&e.line), Style::new().fg(paint(t.text))),
            ])
        })
        .collect();
    super::game::render_tail(f, lines, body);
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Level {
    Debug,
    Info,
    Warn,
}

impl Level {
    /// Padded to the width of the longest label.
    fn label(self) -> &'static str {
        match self {
            Level::Debug => "DEBUG",
            Level::Info => "INFO ",
            Level::Warn => "WARN ",
        }
    }
}

/// Disconnections and departures are warnings. The texts come from `on_net` and the server's
/// `leave` notice; `LogKind` has no finer category and the wire protocol is not worth widening for this.
fn level(line: &LogLine) -> Level {
    match line.kind {
        LogKind::Animal => Level::Debug,
        LogKind::System
            if line.text.starts_with("Disconnected") || line.text.ends_with("left the world.") =>
        {
            Level::Warn
        }
        _ => Level::Info,
    }
}

fn message(line: &LogLine) -> String {
    match &line.kind {
        LogKind::Chat { from } => format!("[chat] <{from}> {}", line.text),
        _ => line.text.clone(),
    }
}

/// `YYYY-MM-DDTHH:MM:SS` + `Z` ou `±HH:MM`, en heure locale (`offset` = local − UTC, secondes).
fn iso_time(unix: u64, offset: i64) -> String {
    let secs = shifted(unix, offset);
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    let zone = if offset == 0 {
        "Z".to_string()
    } else {
        let sign = if offset < 0 { '-' } else { '+' };
        format!("{sign}{:02}:{:02}", offset.abs() / 3600, offset.abs() / 60 % 60)
    };
    format!("{y:04}-{m:02}-{d:02}T{}{zone}", super::clock(secs % 86_400))
}

/// Gregorian date of a day count since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (month <= 2) as i64, month, day)
}

fn draw_bar(f: &mut Frame, app: &App, area: Rect) {
    let t = &INCOGNITO;
    let paint = |c| app.config.colors.paint(c);
    let bar = Style::new().fg(paint(t.text)).bg(paint(t.border));
    let typing = matches!(app.mode, Mode::Chat(_));
    let mode = if typing { " INSERT " } else { " NORMAL " };
    let right = format!(
        " {} {} {} ",
        users(app.state.online.len()),
        pick(app.config.glyphs, "·", "|"),
        &super::clock(shifted(unix_now(), utc_offset()) % 86_400)[..5]
    );
    let [mode_area, mid, right_area] = Layout::horizontal([
        Constraint::Length(mode.len() as u16),
        Constraint::Min(0),
        Constraint::Length(right.chars().count() as u16),
    ])
    .areas(area);
    let mode_style = Style::new().fg(paint(t.border)).bg(paint(t.text)).add_modifier(Modifier::BOLD);
    f.render_widget(Paragraph::new(mode).style(mode_style), mode_area);
    f.render_widget(Paragraph::new(right).style(bar), right_area);

    let middle = match &app.mode {
        Mode::Chat(text) => command_line(text, mid.width as usize),
        // `Mode::Help` et `Mode::Map` n'existent pas en incognito (F1 et `m` ignorés) ; traité comme `Play` par exhaustivité.
        Mode::Play | Mode::Help { .. } | Mode::Map { .. } => match notice(app) {
            Some(n) => format!(" {n}"),
            None => app
                .state
                .my_pos()
                .map(|p| {
                    format!(
                        " Ln {}, Col {}{}{}",
                        editor_coord(p.y),
                        editor_coord(p.x),
                        checks(app),
                        deps(app)
                    )
                })
                .unwrap_or_default(),
        },
    };
    if typing && mid.width > 0 {
        f.set_cursor_position(Position::new(mid.x + Line::from(middle.as_str()).width() as u16, mid.y));
    }
    f.render_widget(Paragraph::new(middle).style(bar), mid);
}

/// Coordonnée affichée comme un numéro de ligne/colonne d'éditeur : 1..=10000, jamais négative ni nulle.
fn editor_coord(v: i32) -> i32 {
    v.rem_euclid(10_000) + 1
}

/// PV déguisés en vérifications réussies : ` | checks 8/10` (vide à PV pleins ou inconnus).
fn checks(app: &App) -> String {
    match app.state.hp {
        Some(hp) if hp < MAX_HP => format!(" | checks {hp}/{MAX_HP}"),
        _ => String::new(),
    }
}

/// Inventaire déguisé en dépendances : ` | deps: wood=12 stone=3` (vide si le sac l'est).
fn deps(app: &App) -> String {
    if app.state.inventory.is_empty() {
        return String::new();
    }
    let list: Vec<String> = app
        .state
        .inventory
        .iter()
        .map(|(item, n)| format!("{}={n}", item.def().name.replace(' ', "_")))
        .collect();
    format!(" | deps: {}", list.join(" "))
}

fn users(n: usize) -> String {
    format!("{n} user{}", if n == 1 { "" } else { "s" })
}

/// Vim-style command line showing the end of `text`, leaving one cell for the cursor.
fn command_line(text: &str, width: usize) -> String {
    format!(":{}", super::tail_fit(text, width.saturating_sub(2)))
}

/// Connection state, shown in the status bar instead of a popup.
fn notice(app: &App) -> Option<String> {
    let g = app.config.glyphs;
    let (dots, dash) = (pick(g, "…", "..."), pick(g, "—", "-"));
    match &app.status {
        Status::Online if app.state.me().is_some() => None,
        Status::Online => Some(format!("[joining{dots}]")),
        Status::Connecting => Some(format!("[connecting to {}{dots}]", app.config.server)),
        Status::Offline(_) => Some(format!("[disconnected {dash} retrying]")),
        Status::Rejected(reason) => Some(format!("[rejected: {reason} {dash} esc to quit]")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::LogEntry;

    #[test]
    fn editor_coord_wraps_into_1_to_10000() {
        assert_eq!(editor_coord(0), 1);
        assert_eq!(editor_coord(-1), 10_000);
        assert_eq!(editor_coord(3), 4);
    }

    fn entry(time: u64, kind: LogKind, text: &str) -> LogEntry {
        LogEntry { time, line: LogLine::new(kind, text), color: 0 }
    }

    #[test]
    fn iso_dates() {
        assert_eq!(iso_time(0, 0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_time(951_782_400, 0), "2000-02-29T00:00:00Z");
        assert_eq!(iso_time(ISO_REF, 0), "2026-11-20T10:01:28Z");
        // Heure locale : Paris en hiver (+1 h), et passage de minuit vers le jour précédent.
        assert_eq!(iso_time(ISO_REF, 3600), "2026-11-20T11:01:28+01:00");
        assert_eq!(iso_time(951_782_400, -3600), "2000-02-28T23:00:00-01:00");
        assert_eq!(iso_time(ISO_REF, -5 * 3600 - 1800), "2026-11-20T04:31:28-05:30");
    }

    /// e.g. `2026-11-20T10:01:28Z INFO  alice joined the world.`
    fn log_text(e: &LogEntry) -> String {
        format!("{} {} {}", iso_time(e.time, 0), level(&e.line).label(), message(&e.line))
    }

    const ISO_REF: u64 = 1_795_168_888;

    #[test]
    fn log_lines_look_like_server_logs() {
        let join = entry(ISO_REF, LogKind::System, "alice joined the world.");
        assert_eq!(log_text(&join), "2026-11-20T10:01:28Z INFO  alice joined the world.");
        let leave = entry(ISO_REF, LogKind::System, "bob left the world.");
        assert!(log_text(&leave).contains(" WARN  bob left"));
        let lost = entry(ISO_REF, LogKind::System, "Disconnected: eof");
        assert_eq!(level(&lost.line), Level::Warn);
        let cow = entry(ISO_REF, LogKind::Animal, "The cow goes \"moo\"");
        assert!(log_text(&cow).contains(" DEBUG The cow"));
        let chat = entry(ISO_REF, LogKind::Chat { from: "bob".into() }, "salut");
        assert!(log_text(&chat).ends_with("INFO  [chat] <bob> salut"));
    }

    #[test]
    fn gutter_aligns_right_and_wraps_like_ln() {
        assert_eq!(gutter_width(5, 30), 4);
        assert_eq!(gutter_width(-3, 3), 6);
        assert_eq!(gutter_width(-1200, -1180), 5);
        assert_eq!(gutter_line(6, 4), "  7 ");
        assert_eq!(gutter_line(-1, 6), "10000 ");
        assert_eq!(gutter_line(0, 6), "    1 ");
        assert_eq!(gutter_line(1000, 5), "1001 ");
    }

    #[test]
    fn gutter_matches_status_bar_ln() {
        for y in [-25_000, -1, 0, 41, 9_999, 10_000] {
            let width = gutter_width(y - 5, y + 5);
            assert_eq!(gutter_line(y, width).trim(), editor_coord(y).to_string());
        }
    }

    #[test]
    fn command_line_keeps_the_tail() {
        assert_eq!(command_line("hi", 20), ":hi");
        assert_eq!(command_line("abcdefgh", 6), ":efgh");
        assert_eq!(command_line("x", 0), ":");
    }

    #[test]
    fn command_line_counts_display_width() {
        // caractères de 2 cellules : largeur 5 = \":\" + curseur + 3 cellules, donc un seul tient
        assert_eq!(command_line("日本語", 5), ":語");
        assert_eq!(command_line("日本語", 8), ":日本語");
        assert_eq!(Line::from(command_line("a日本語", 6)).width(), 5);
    }

    #[test]
    fn long_chat_wraps_and_end_stays_visible() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let mut app = App::for_test(Status::Online);
        let text = format!("{}FINMSG", "z".repeat(160));
        app.state.log.push_back(entry(0, LogKind::Chat { from: "bob".into() }, &text));
        app.state.log.push_back(entry(0, LogKind::System, "derniere"));
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
        term.draw(|f| draw(f, &app)).unwrap();
        let screen = term.backend().to_string();
        assert!(screen.contains("FINMSG") && screen.contains("derniere"), "{screen}");
    }

    /// App incognito connectée, joueur en (3, 4).
    fn joined_app() -> App {
        use idk_shared::protocol::{EntityView, Look, ServerMsg};
        let mut app = App::for_test(Status::Online);
        let now = Instant::now();
        app.state.apply(ServerMsg::Welcome { id: 1, name: "bob".into(), seed: 1 }, now);
        app.state.apply(
            ServerMsg::Entities(vec![EntityView {
                id: 1,
                pos: idk_shared::geo::Pos { x: 3, y: 4 },
                facing: idk_shared::geo::Dir::South,
                look: Look::Player { name: "bob".into(), color: 0 },
            }]),
            now,
        );
        app.incognito = true;
        app
    }

    fn draw_screen(app: &App, width: u16) -> String {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let mut term = Terminal::new(TestBackend::new(width, 40)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        term.backend().to_string()
    }

    #[test]
    fn inventory_shows_as_deps_in_the_status_bar() {
        use idk_shared::content::Item;
        let mut app = joined_app();
        assert!(!draw_screen(&app, 120).contains("deps"));
        app.state.inventory = vec![(Item::Wood, 12), (Item::Stone, 3)];
        let screen = draw_screen(&app, 120);
        assert!(screen.contains("Ln 5, Col 4 | deps: wood=12 stone=3"), "{screen}");
        assert!(screen.contains("users"), "{screen}");
    }

    #[test]
    fn missing_hp_shows_as_checks_in_the_status_bar() {
        use idk_shared::content::Item;
        let mut app = joined_app();
        app.state.inventory = vec![(Item::Wood, 12)];
        app.state.hp = Some(8);
        let screen = draw_screen(&app, 120);
        assert!(screen.contains("Ln 5, Col 4 | checks 8/10 | deps: wood=12"), "{screen}");
    }

    #[test]
    fn full_or_unknown_hp_leaves_the_status_bar_unchanged() {
        let mut app = joined_app();
        for hp in [None, Some(MAX_HP)] {
            app.state.hp = hp;
            let screen = draw_screen(&app, 120);
            assert!(screen.contains("Ln 5, Col 4"), "{screen}");
            assert!(!screen.contains("checks"), "{screen}");
        }
    }

    #[test]
    fn checks_stay_visible_at_80_columns_with_a_full_bag() {
        use idk_shared::content::Item;
        let mut app = joined_app();
        app.state.hp = Some(8);
        app.state.inventory = Item::ALL.iter().take(15).map(|&item| (item, 99)).collect();
        assert_eq!(app.state.inventory.len(), 15);
        let screen = draw_screen(&app, 80);
        assert!(screen.contains("checks 8/10"), "{screen}");
    }
}
