//! Normal layout: map, side panels, event log.

use std::collections::BTreeMap;
use std::time::Instant;

use idk_shared::content::{Item, PLAYER_COLORS, Rgb, Tile};
use idk_shared::geo::Pos;
use idk_shared::protocol::{LogKind, Look};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use unicode_segmentation::UnicodeSegmentation;

use super::map::{self, MapStyle};
use super::theme::{NORMAL, Theme};
use super::{bordered, pick};
use crate::app::{App, Mode, Status};
use crate::config::GlyphSet;
use crate::input::BINDINGS;
use crate::state::{shifted, utc_offset};

const SIDEBAR: u16 = 32;
const MAP_MIN_WIDTH: u16 = 20;
const LOG_HEIGHT: u16 = 9;
const SEED_MIN_WIDTH: u16 = 40;
const LOG_MIN_HEIGHT: u16 = 4;
const ME_HEIGHT: u16 = 8;
const LIST_MIN_HEIGHT: u16 = 3;
const NEARBY_RADIUS: i32 = 12;

pub fn draw(f: &mut Frame, app: &App) {
    let t = &NORMAL;
    let paint = |c: Rgb| app.config.colors.paint(c);
    let g = app.config.glyphs;
    // Journal : au plus un quart de la hauteur, jamais sous LOG_MIN_HEIGHT
    let log_h = (f.area().height / 4).clamp(LOG_MIN_HEIGHT, LOG_HEIGHT);
    let [main, log] = Layout::vertical([Constraint::Min(8), Constraint::Length(log_h)]).areas(f.area());
    // Terminal étroit : pas de sidebar, la carte prend toute la largeur.
    let wide = main.width >= MAP_MIN_WIDTH + SIDEBAR;
    let [map_area, side] = if wide {
        Layout::horizontal([Constraint::Min(MAP_MIN_WIDTH), Constraint::Length(SIDEBAR)]).areas(main)
    } else {
        [main, Rect::default()]
    };

    let block = |title: &str| {
        bordered(g)
            .border_style(Style::new().fg(paint(t.border)))
            .title(Span::styled(format!(" {title} "), Style::new().fg(paint(t.title)).bold()))
    };

    // Map
    let s = &app.state;
    let now = Instant::now();
    // Seed en hex court (8 caractères), seulement si le titre « idk » a la place
    // Pas de seed avant le premier Welcome (elle reste connue hors ligne)
    let online = if map_area.width >= SEED_MIN_WIDTH && (s.me.is_some() || s.is_offline()) {
        format!(" seed {:08x} {} {} online ", s.seed as u32, pick(g, "·", "-"), s.online.len())
    } else {
        format!(" {} online ", s.online.len())
    };
    let map_block =
        block("idk").title_top(Line::styled(online, Style::new().fg(paint(t.dim))).right_aligned());
    let inner = map_block.inner(map_area);
    f.render_widget(map_block, map_area);
    let style = MapStyle { glyphs: app.config.glyphs, colors: app.config.colors, theme: t, particles: true };
    map::render(f.buffer_mut(), inner, s, &style, now);

    let dim = Style::new().fg(paint(t.dim));
    let text = Style::new().fg(paint(t.text));
    // Groupés par espèce et, pour mes animaux, par état (un groupe par état : les états peuvent différer).
    // Les animaux nommés ne sont pas comptés : une ligne chacun après les groupes.
    let mut nearby: BTreeMap<(&str, Option<bool>), usize> = BTreeMap::new();
    let mut named: Vec<(&str, &str, Option<bool>)> = Vec::new();
    if let Some(pos) = s.my_pos() {
        for e in s.entities.iter().filter(|e| e.pos.dist(pos) <= NEARBY_RADIUS) {
            if let Look::Animal { species, tamed_by, staying, name } = &e.look {
                let mine = tamed_by.as_deref() == Some(s.name.as_str());
                if let Some(name) = name {
                    named.push((name, species.def().name, mine.then_some(*staying)));
                    continue;
                }
                *nearby.entry((species.def().name, mine.then_some(*staying))).or_default() += 1;
            }
        }
    }
    let with_state = |mut l: Line<'static>, state: &Option<bool>| {
        if let Some(staying) = state {
            let label = if *staying { " (stays)" } else { " (follows you)" };
            l.push_span(Span::styled(label, Style::new().fg(paint(Rgb(255, 95, 135)))));
        }
        l
    };
    let mut nearby_lines: Vec<Line> = if nearby.is_empty() && named.is_empty() {
        vec![Line::styled("nothing around", dim)]
    } else {
        let groups = nearby.iter().map(|((name, state), n)| {
            let l =
                Line::from(vec![Span::styled(format!("{n:>3} "), dim), Span::styled(plural(name, *n), text)]);
            with_state(l, state)
        });
        let singles = named.iter().map(|(name, species, state)| {
            let l = Line::from(vec![
                Span::styled("    ", dim),
                Span::styled(format!("{name} ({species})"), text),
            ]);
            with_state(l, state)
        });
        groups.chain(singles).collect()
    };

    // Side panels
    // Priorité de place : you > bag > online > nearby > keys (keys entier ou masqué en premier, F1 donne l'aide)
    let keys = BINDINGS.iter().filter(|b| b.help.is_some()).count() as u16;
    let keys_h = keys + 2;
    let [me_area, below_me] =
        Layout::vertical([Constraint::Length(ME_HEIGHT), Constraint::Min(0)]).areas(side);
    // Sac compact (puis `+N more`) pour laisser LIST_MIN_HEIGHT à online et à nearby ; si la place
    // ne suffit pas aux trois, il prend ce qu'il faut de toute la hauteur. Masqué sous LIST_MIN_HEIGHT.
    let reserved = below_me.height.saturating_sub(2 * LIST_MIN_HEIGHT);
    let max = if reserved >= LIST_MIN_HEIGHT { reserved } else { below_me.height };
    // Hauteur voulue, 2 bordures comprises : une ligne par objet (ou `empty`), ou les lignes de
    // l'affichage compact si la liste dépasse `reserved`. La liste est gardée si elle tient dans `max`
    // et que le compact ne libérerait pas de quoi afficher `online`.
    let mut wanted = s.inventory.len().max(1) as u16 + 2;
    if wanted > reserved {
        let inner_width = below_me.width.saturating_sub(2) as usize;
        let compact = compact_bag_lines(app, t, inner_width, usize::MAX).len().max(1) as u16 + 2;
        if wanted > max || compact + LIST_MIN_HEIGHT <= below_me.height {
            wanted = compact;
        }
    }
    let bag_h = wanted.min(max);
    let (bag_area, rest) = if bag_h >= LIST_MIN_HEIGHT {
        let [b, r] = Layout::vertical([Constraint::Length(bag_h), Constraint::Min(0)]).areas(below_me);
        (Some(b), r)
    } else {
        (None, below_me)
    };
    // keys n'est affiché que s'il reste de quoi montrer online et nearby entiers.
    let online_h = s.online.len().max(1) as u16 + 2;
    let lists_need = online_h + nearby_lines.len() as u16 + 2;
    let show_keys = rest.height >= keys_h + lists_need;
    let (keys_area, lists) = if show_keys {
        let [k, l] = Layout::vertical([Constraint::Length(keys_h), Constraint::Min(0)]).areas(rest);
        (Some(k), l)
    } else {
        (None, rest)
    };
    let show_online = lists.height >= LIST_MIN_HEIGHT;
    let show_nearby = lists.height >= 2 * LIST_MIN_HEIGHT;
    let [online_area, nearby_area] = Layout::vertical([
        // online prend sa hauteur entière, nearby le reste (au moins LIST_MIN_HEIGHT)
        Constraint::Length(if show_nearby {
            online_h.min(lists.height - LIST_MIN_HEIGHT)
        } else {
            lists.height
        }),
        Constraint::Min(0),
    ])
    .areas(lists);
    let kv_styled = |k: &str, v: String, style: Style| {
        Line::from(vec![Span::styled(format!("{k:<8}"), dim), Span::styled(v, style)])
    };
    let kv = |k: &str, v: String| kv_styled(k, v, text);

    let me_lines = match s.me() {
        Some(me) => {
            let facing = me.pos.step(s.facing());
            let faced = s
                .entity_at(facing)
                .map(|e| match &e.look {
                    Look::Player { name, .. } => name.clone(),
                    Look::Animal { species, name, .. } => {
                        name.clone().unwrap_or_else(|| species.def().name.to_string())
                    }
                })
                .or_else(|| s.tile(facing).map(|t| t.def().name.to_string()))
                .unwrap_or_default();
            let mut name = kv("name", s.name.clone());
            if let Some(hp) = s.hp {
                let style = if hp <= 3 {
                    Style::new().fg(Color::Red).bold()
                } else {
                    Style::new().fg(paint(Rgb(255, 95, 135)))
                };
                name.push_span(Span::styled(format!(" {}{hp}", pick(g, "♥", "<3 ")), style));
            }
            vec![
                name,
                kv("pos", format!("{}, {}", me.pos.x, me.pos.y)),
                kv("biome", s.biome(me.pos).map(|b| b.def().name).unwrap_or("?").to_string()),
                kv("facing", format!("{faced} ({})", s.facing().name())),
                kv("build", app.build.def().name.to_string()),
                kv_styled(
                    "cost",
                    build_cost(app.build),
                    if affordable(app.build, &s.inventory) { text } else { Style::new().fg(Color::Red) },
                ),
            ]
        }
        None => me_offline_lines(s.is_offline(), s.map_center(), dim, text),
    };
    // Heure du monde dans le titre : pas de ligne en plus dans la sidebar.
    let you_title = match s.day_phase(now) {
        Some(phase) => format!("you {} {}", pick(g, "·", "-"), clock_text(phase)),
        None => "you".to_string(),
    };
    f.render_widget(Paragraph::new(me_lines).block(block(&you_title)), me_area);

    if let Some(bag_area) = bag_area {
        let inner_width = bag_area.width.saturating_sub(2) as usize;
        let lines = bag_lines(app, t, inner_width, bag_area.height.saturating_sub(2) as usize);
        f.render_widget(Paragraph::new(lines).block(block("bag")), bag_area);
    }

    // Lignes dispo = hauteur moins les 2 bordures ; si ça déborde, la dernière devient `+K more`.
    let avail = online_area.height.saturating_sub(2) as usize;
    // Une seule ligne utile et plusieurs joueurs : un autre joueur plutôt que le seul compteur.
    let solo = s.online.iter().position(|(n, _)| *n != s.name).filter(|_| avail == 1 && s.online.len() > 1);
    let (first, shown) = match solo {
        Some(i) => (i, 1),
        None if s.online.len() > avail => (0, avail.saturating_sub(1)),
        None => (0, s.online.len()),
    };
    let inner_width = online_area.width.saturating_sub(2) as usize;
    let my_pos = s.my_pos();
    let mut online_lines: Vec<Line> = s
        .online
        .iter()
        .skip(first)
        .take(shown)
        .map(|(name, c)| {
            let color = PLAYER_COLORS[*c as usize % PLAYER_COLORS.len()];
            let mut style = Style::new().fg(paint(color));
            if *name == s.name {
                style = style.add_modifier(Modifier::BOLD);
            }
            let mut spans = vec![Span::styled("@ ", style), Span::styled(name.clone(), style)];
            // Cap et distance vers les autres joueurs ; coupés (jamais le nom) s'ils débordent.
            let target = s.positions.iter().find(|(n, _)| n == name).map(|(_, p)| *p);
            if let (Some(from), Some(to), true) = (my_pos, target, *name != s.name) {
                let room = inner_width.saturating_sub(2 + name.chars().count() + 1);
                let text: String = bearing(from, to, g).chars().take(room).collect();
                if !text.is_empty() {
                    spans.push(Span::raw(" "));
                    spans.push(Span::styled(text, dim));
                }
            }
            Line::from(spans)
        })
        .collect();
    if solo.is_none() && s.online.len() > shown && avail > 0 {
        online_lines.push(Line::styled(format!("+{} more", s.online.len() - shown), dim));
    }
    if show_online {
        let title = if s.online.len() > shown {
            format!("online ({})", s.online.len())
        } else {
            "online".to_string()
        };
        f.render_widget(Paragraph::new(online_lines).block(block(&title)), online_area);
    }

    if show_nearby {
        truncate_with_more(&mut nearby_lines, nearby_area.height.saturating_sub(2) as usize, dim);
        f.render_widget(Paragraph::new(nearby_lines).block(block("nearby")), nearby_area);
    }

    let key_lines: Vec<Line> = BINDINGS
        .iter()
        .filter_map(|b| b.help)
        .map(|(k, what)| {
            // Les flèches ne sont pas ASCII
            let k = if g == GlyphSet::Ascii { k.replace("↑←↓→", "arrows") } else { k.to_string() };
            Line::from(vec![
                Span::styled(format!("{k:<17}"), Style::new().fg(paint(t.accent))),
                Span::styled(what, dim),
            ])
        })
        .collect();
    if let Some(keys_area) = keys_area {
        f.render_widget(Paragraph::new(key_lines).block(block("keys")), keys_area);
    }

    draw_log(
        f,
        app,
        t,
        log,
        block(&if matches!(app.mode, Mode::Chat(_)) {
            pick(g, "chat · enter send · esc cancel", "chat - enter send - esc cancel").to_string()
        } else if app.state.log_scroll > 0 {
            format!("log {}{}", pick(g, "↓", "v"), app.state.log_scroll)
        } else {
            "log".to_string()
        }),
    );
    draw_status(f, app, t, map_area);
}

/// Si les lignes dépassent les `avail` lignes du panneau, la dernière devient `+K more`.
fn truncate_with_more(lines: &mut Vec<Line>, avail: usize, dim: Style) {
    if lines.len() > avail && avail > 0 {
        let hidden = lines.len() - (avail - 1);
        lines.truncate(avail - 1);
        lines.push(Line::styled(format!("+{hidden} more"), dim));
    }
}

/// Coût d'une tuile à construire : `1 wood, 1 fiber`.
fn build_cost(tile: Tile) -> String {
    let cost: Vec<String> =
        tile.def().cost.iter().map(|(item, n)| format!("{n} {}", item.def().name)).collect();
    cost.join(", ")
}

/// Vrai si l'inventaire couvre le coût de la tuile.
fn affordable(tile: Tile, inv: &[(Item, u16)]) -> bool {
    tile.def().cost.iter().all(|(item, n)| inv.iter().any(|(i, have)| i == item && have >= n))
}

/// Panneau « you » sans joueur : hors ligne (dernière position connue gardée) ou pas encore entré.
fn me_offline_lines(offline: bool, last: Option<Pos>, dim: Style, text: Style) -> Vec<Line<'static>> {
    if !offline {
        return vec![Line::styled("not in the world yet", dim)];
    }
    let mut lines = vec![Line::styled("offline", dim)];
    if let Some(p) = last {
        lines.push(Line::from(vec![
            Span::styled(format!("{:<8}", "pos"), dim),
            Span::styled(format!("{}, {}", p.x, p.y), text),
        ]));
    }
    lines
}

/// Lignes du panneau « bag » : glyphe, nom, puis compte aligné à droite dans `width` colonnes.
/// Si les objets dépassent les `height` lignes du panneau : affichage compact (`compact_bag_lines`).
fn bag_lines(app: &App, t: &Theme, width: usize, height: usize) -> Vec<Line<'static>> {
    let g = app.config.glyphs;
    let paint = |c: Rgb| app.config.colors.paint(c);
    let dim = Style::new().fg(paint(t.dim));
    if app.state.inventory.is_empty() {
        return vec![Line::styled("empty", dim)];
    }
    if app.state.inventory.len() > height {
        return compact_bag_lines(app, t, width, height);
    }
    app.state
        .inventory
        .iter()
        .map(|(item, n)| {
            let def = item.def();
            let mut buf = [0; 8];
            let symbol = g.symbol(&def.glyph, &mut buf);
            let count = format!("{}{n}", pick(g, "×", "x"));
            // Largeur réelle (glyphes Wide sur 2 colonnes) pour aligner le compte à droite.
            let used = Line::from(symbol).width()
                + 1
                + Line::from(def.name).width()
                + Line::from(count.as_str()).width();
            Line::from(vec![
                Span::styled(symbol.to_string(), Style::new().fg(paint(def.fg))),
                Span::raw(" "),
                Span::styled(def.name, Style::new().fg(paint(t.text))),
                Span::raw(" ".repeat(width.saturating_sub(used))),
                Span::styled(count, dim),
            ])
        })
        .collect()
}

/// Sac compact : glyphe et compte (`≡12 ●3`), à la suite sur chaque ligne sans couper une entrée.
/// Si même cela déborde, la dernière ligne devient `+N more` (N = objets cachés).
fn compact_bag_lines(app: &App, t: &Theme, width: usize, height: usize) -> Vec<Line<'static>> {
    let g = app.config.glyphs;
    let paint = |c: Rgb| app.config.colors.paint(c);
    let dim = Style::new().fg(paint(t.dim));
    let mut lines: Vec<Line<'static>> = Vec::new();
    // Nombre d'objets posés sur chaque ligne
    let mut counts: Vec<usize> = Vec::new();
    for (item, n) in &app.state.inventory {
        let def = item.def();
        let mut buf = [0; 8];
        let symbol = g.symbol(&def.glyph, &mut buf).to_string();
        let entry = Line::from(vec![
            Span::styled(symbol, Style::new().fg(paint(def.fg))),
            Span::styled(n.to_string(), dim),
        ]);
        match (lines.last_mut(), counts.last_mut()) {
            (Some(line), Some(count)) if line.width() + 1 + entry.width() <= width => {
                line.push_span(" ");
                line.spans.extend(entry.spans);
                *count += 1;
            }
            _ => {
                lines.push(entry);
                counts.push(1);
            }
        }
    }
    if lines.len() > height && height > 0 {
        lines.truncate(height - 1);
        let shown: usize = counts.iter().take(height - 1).sum();
        lines.push(Line::styled(format!("+{} more", app.state.inventory.len() - shown), dim));
    }
    lines
}

fn plural(name: &str, n: usize) -> String {
    if n == 1 || name == "sheep" {
        name.to_string()
    } else if ["x", "s", "sh", "ch"].iter().any(|e| name.ends_with(e)) {
        format!("{name}es")
    } else {
        format!("{name}s")
    }
}

/// Vrai si `text` contient `name` (insensible à la casse ASCII ; nom vide : jamais).
pub(crate) fn mentions(text: &str, name: &str) -> bool {
    !name.is_empty() && text.to_ascii_lowercase().contains(&name.to_ascii_lowercase())
}

fn draw_log(f: &mut Frame, app: &App, t: &Theme, area: Rect, block: Block) {
    let paint = |c: Rgb| app.config.colors.paint(c);
    let inner = block.inner(area);
    f.render_widget(block, area);
    let input_rows = matches!(app.mode, Mode::Chat(_)) as u16;
    let rows = inner.height.saturating_sub(input_rows) as usize;
    let lines: Vec<Line> = app
        .state
        .visible_log(rows)
        .map(|e| {
            let time = Span::styled(
                format!("{} ", super::clock(shifted(e.time, utc_offset()) % 86_400)),
                Style::new().fg(paint(t.dim)),
            );
            let body = match &e.line.kind {
                LogKind::Chat { from } => {
                    let color = PLAYER_COLORS[e.color as usize % PLAYER_COLORS.len()];
                    let author = from.split(" -> ").next().unwrap_or(from);
                    let text_style = if author != app.state.name && mentions(&e.line.text, &app.state.name) {
                        Style::new().fg(paint(t.accent)).bold()
                    } else {
                        Style::new().fg(paint(t.text))
                    };
                    vec![
                        Span::styled(format!("<{from}> "), Style::new().fg(paint(color)).bold()),
                        Span::styled(e.line.text.clone(), text_style),
                    ]
                }
                LogKind::System => {
                    vec![Span::styled(e.line.text.clone(), Style::new().fg(paint(t.system)).italic())]
                }
                LogKind::Animal => vec![Span::styled(e.line.text.clone(), Style::new().fg(paint(t.animal)))],
                LogKind::Info => vec![Span::styled(e.line.text.clone(), Style::new().fg(paint(t.text)))],
            };
            Line::from([vec![time], body].concat())
        })
        .collect();
    let [log_area, input_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(input_rows)]).areas(inner);
    render_tail(f, lines, log_area);
    if let Mode::Chat(input) = &app.mode {
        let line = Line::from(vec![
            Span::styled("> ", Style::new().fg(paint(t.accent)).bold()),
            Span::styled(
                super::tail_fit(input, (input_area.width as usize).saturating_sub(3)),
                Style::new().fg(paint(t.text)),
            ),
            Span::styled(pick(app.config.glyphs, "█", "_"), Style::new().fg(paint(t.accent))),
        ]);
        f.render_widget(Paragraph::new(line), input_area);
    }
}

/// Affiche `lines` avec retour à la ligne, puis défilement pour garder les lignes les plus récentes
/// visibles. Commun au log du layout normal et à celui du layout incognito.
pub(super) fn render_tail(f: &mut Frame, lines: Vec<Line>, area: Rect) {
    // Pas de bloc sur ce `Paragraph` : `area.width` est la largeur réellement utilisée.
    let lines = prewrap_long_words(lines, area.width as usize);
    let text = Paragraph::new(lines).wrap(Wrap { trim: false });
    let hidden = text.line_count(area.width).saturating_sub(area.height as usize);
    f.render_widget(text.scroll((hidden.min(u16::MAX as usize) as u16, 0)), area);
}

/// Le `Wrap` de ratatui renvoie à la ligne un mot plus large que la zone avant de le couper, ce qui
/// laisse le début de la ligne seul. Les lignes contenant un tel mot sont donc découpées ici par
/// colonnes (par graphème, styles conservés) ; les autres passent inchangées.
fn prewrap_long_words(lines: Vec<Line<'_>>, width: usize) -> Vec<Line<'_>> {
    if width == 0 {
        return lines;
    }
    let has_long_word = |line: &Line| {
        let mut run = 0;
        for span in &line.spans {
            for g in span.content.graphemes(true) {
                if g.chars().all(char::is_whitespace) {
                    run = 0;
                } else {
                    run += Line::from(g).width();
                    if run > width {
                        return true;
                    }
                }
            }
        }
        false
    };
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        if !has_long_word(&line) {
            out.push(line);
            continue;
        }
        let mut row: Vec<Span> = Vec::new();
        let mut used = 0;
        for span in &line.spans {
            for g in span.content.graphemes(true) {
                let w = Line::from(g).width();
                // Un graphème large qui ne tient pas dans la colonne restante passe à la ligne suivante.
                if used + w > width && used > 0 {
                    out.push(Line::from(std::mem::take(&mut row)).style(line.style));
                    used = 0;
                }
                match row.last_mut() {
                    Some(last) if last.style == span.style => last.content.to_mut().push_str(g),
                    _ => row.push(Span::styled(g.to_string(), span.style)),
                }
                used += w;
            }
        }
        if !row.is_empty() {
            out.push(Line::from(row).style(line.style));
        }
    }
    out
}

/// Centered popup while not connected.
fn draw_status(f: &mut Frame, app: &App, t: &Theme, area: Rect) {
    let paint = |c: Rgb| app.config.colors.paint(c);
    let g = app.config.glyphs;
    let spinner: &[char] = if g == GlyphSet::Ascii {
        &['|', '/', '-', '\\']
    } else {
        &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏']
    };
    let frame = spinner[(app.started.elapsed().as_millis() / 80) as usize % spinner.len()];
    let dots = pick(g, "…", "...");
    let (title, msg) = match &app.status {
        Status::Online if app.state.me().is_some() => return,
        Status::Online => ("joining", format!("{frame} entering the world{dots}")),
        Status::Connecting => ("connecting", format!("{frame} connecting to {}{dots}", app.config.server)),
        Status::Offline(reason) => ("offline", format!("{frame} {reason}\nretrying{dots}")),
        Status::Rejected(reason) => ("rejected", format!("{reason}\npress esc to quit")),
    };
    let w = (msg.lines().map(|l| Line::from(l).width()).max().unwrap_or(0) as u16 + 6).min(area.width);
    let text = Paragraph::new(msg).alignment(Alignment::Center).wrap(Wrap { trim: true });
    // Hauteur après retour à la ligne (bordures : 2 colonnes et 2 lignes)
    let h = (text.line_count(w.saturating_sub(2)) as u16 + 2).min(area.height);
    let popup = Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
    f.render_widget(Clear, popup);
    let block = bordered(g)
        .border_style(Style::new().fg(paint(t.accent)))
        .title(Span::styled(format!(" {title} "), Style::new().fg(paint(t.title)).bold()));
    f.render_widget(text.block(block).fg(paint(t.text)), popup);
}

/// Cap et distance de `from` vers `to` : `↗ 42`, `NE 42` en ASCII, `here` à moins de 2 tuiles.
fn bearing(from: Pos, to: Pos, glyphs: GlyphSet) -> String {
    const ARROWS: [(&str, &str); 8] =
        [("N", "↑"), ("NE", "↗"), ("E", "→"), ("SE", "↘"), ("S", "↓"), ("SW", "↙"), ("W", "←"), ("NW", "↖")];
    let dist = from.dist(to);
    if dist < 2 {
        return "here".to_string();
    }
    let compass = from.compass(to);
    let arrow = ARROWS.iter().find(|(c, _)| *c == compass).map_or(compass, |(_, a)| pick(glyphs, a, compass));
    format!("{arrow} {dist}")
}

/// Heure du monde `HH:MM` (24 h) pour une phase du jour (0 = minuit, 0,5 = midi).
fn clock_text(phase: f32) -> String {
    let minutes = ((phase * 1440.0) as u32).min(1439);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn clock_text_formats_day_phase() {
        assert_eq!(clock_text(0.0), "00:00");
        assert_eq!(clock_text(0.5), "12:00");
        assert_eq!(clock_text(0.75), "18:00");
        assert_eq!(clock_text(0.9999), "23:59");
    }

    #[test]
    fn you_title_shows_world_clock_only_when_known() {
        use idk_shared::protocol::ServerMsg;
        let mut app = app_with_me();
        let s = screen_at(&app, 120, 40);
        assert!(s.contains(" you "), "{s}");
        assert!(!s.contains("you ·") && !s.contains("you -"), "{s}");
        let len = 86_400_000;
        app.state.apply(ServerMsg::Time { day_ms: len / 2, day_len_ms: len }, Instant::now());
        let s = screen_at(&app, 120, 40);
        assert!(s.contains("you · 12:00") || s.contains("you · 12:01"), "{s}");
    }

    #[test]
    fn plural_rules() {
        assert_eq!(plural("fox", 2), "foxes");
        assert_eq!(plural("sheep", 2), "sheep");
        assert_eq!(plural("cat", 2), "cats");
        assert_eq!(plural("fox", 1), "fox");
    }

    #[test]
    fn long_status_reason_keeps_last_line() {
        let app = App::for_test(Status::Offline("x".repeat(200)));
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| draw_status(f, &app, &NORMAL, f.area())).unwrap();
        let screen = term.backend().to_string();
        assert!(screen.contains("retrying"), "{screen}");
    }

    fn screen(app: &App) -> String {
        screen_at(app, 80, 24)
    }

    fn screen_at(app: &App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        term.backend().to_string()
    }

    fn two_players_app() -> App {
        let mut app = App::for_test(Status::Online);
        app.state.online = vec![("alice".into(), 0), ("bob".into(), 0)];
        app
    }

    #[test]
    fn online_names_stay_visible_and_keys_hides_first() {
        let s = screen_at(&two_players_app(), 120, 40);
        assert!(s.contains("bob"), "{s}");
        assert!(!s.contains("more"), "{s}");
        assert!(!s.contains(" keys "), "{s}");
    }

    #[test]
    fn keys_shown_when_room_for_online_too() {
        let s = screen_at(&two_players_app(), 120, 60);
        assert!(s.contains(" keys "), "{s}");
        assert!(s.contains("bob"), "{s}");
    }

    #[test]
    fn long_chat_input_keeps_end_and_cursor() {
        let mut app = App::for_test(Status::Online);
        app.mode = Mode::Chat(format!("{}END", "x".repeat(150)));
        let s = screen(&app);
        assert!(s.contains("END█"), "{s}");
    }

    #[test]
    fn long_log_message_wraps_and_stays_at_bottom() {
        use idk_shared::protocol::LogLine;
        let mut app = App::for_test(Status::Online);
        let line = |text: String| LogLine { kind: LogKind::Info, text };
        app.state.log.push_back(crate::state::LogEntry {
            time: 0,
            line: line(format!("{}FINMSG", "y".repeat(200))),
            color: 0,
        });
        app.state.log.push_back(crate::state::LogEntry { time: 0, line: line("derniere".into()), color: 0 });
        let s = screen(&app);
        assert!(s.contains("FINMSG"), "{s}");
        assert!(s.contains("derniere"), "{s}");
    }

    #[test]
    fn prewrap_cuts_long_words_by_grapheme_and_keeps_styles() {
        let red = Style::new().fg(ratatui::style::Color::Red);
        let line = Line::from(vec![Span::raw("ab "), Span::styled("日".repeat(5), red)]);
        let out = prewrap_long_words(vec![Line::from("court mot"), line], 5);
        assert_eq!(out.len(), 1 + 3);
        assert_eq!(out[0].to_string(), "court mot");
        // `日` fait 2 colonnes : 2 par ligne dans 5 colonnes, jamais coupé en deux.
        assert_eq!(out[1].to_string(), "ab 日");
        assert_eq!(out[2].to_string(), "日日");
        assert_eq!(out[3].to_string(), "日日");
        assert!(out[1..].iter().all(|l| l.width() <= 5));
        assert_eq!(out[2].spans[0].style, red);
    }

    #[test]
    fn prewrap_survives_graphemes_wider_than_area() {
        let out = prewrap_long_words(vec![Line::from("日日")], 1);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn long_word_chat_starts_on_the_name_line() {
        use idk_shared::protocol::LogLine;
        let mut app = App::for_test(Status::Online);
        let kind = LogKind::Chat { from: "alice".into() };
        let text = format!("{}FINMSG", "A".repeat(300));
        app.state.log.push_back(crate::state::LogEntry { time: 0, line: LogLine { kind, text }, color: 0 });
        let s = screen_at(&app, 120, 40);
        let row = s.lines().find(|l| l.contains("<alice>")).expect(&s);
        assert!(row.contains("<alice> AAAA"), "{s}");
        assert!(s.contains("FINMSG"), "{s}");
    }

    #[test]
    fn mentions_matches_name_case_insensitively() {
        assert!(mentions("hi Alice", "alice"));
        assert!(!mentions("hi bob", "alice"));
        assert!(!mentions("hi bob", ""));
    }

    /// Style de la cellule où commence `needle` sur la ligne contenant `row_marker`.
    fn style_of(app: &App, row_marker: &str, needle: &str) -> Style {
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        let buf = term.backend().buffer();
        let width = buf.area.width as usize;
        let rows: Vec<String> =
            buf.content().chunks(width).map(|r| r.iter().map(|c| c.symbol()).collect()).collect();
        let (y, row) = rows.iter().enumerate().find(|(_, r)| r.contains(row_marker)).expect("row");
        let x = row[..row.find(needle).expect("needle")].chars().count();
        buf[(x as u16, y as u16)].style()
    }

    #[test]
    fn mention_is_highlighted_for_recipient_only() {
        use idk_shared::protocol::LogLine;
        let mut app = App::for_test(Status::Online);
        app.state.name = "alice".into();
        let kind = |from: &str| LogKind::Chat { from: from.into() };
        let mut push = |from: &str, text: &str| {
            app.state.log.push_back(crate::state::LogEntry {
                time: 0,
                line: LogLine { kind: kind(from), text: text.into() },
                color: 0,
            });
        };
        push("bob", "yo ALICE ping");
        push("alice", "me alice talk");
        let t = &NORMAL;
        let accent = Style::new().fg(app.config.colors.paint(t.accent)).bold();
        assert_eq!(style_of(&app, "<bob>", "yo ALICE").fg, accent.fg);
        assert!(style_of(&app, "<bob>", "yo ALICE").add_modifier.contains(Modifier::BOLD));
        let own = style_of(&app, "<alice>", "me alice");
        assert_eq!(own.fg, Some(app.config.colors.paint(t.text)));
        assert!(!own.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn online_panel_says_how_many_are_hidden() {
        let mut app = App::for_test(Status::Online);
        for i in 0..40 {
            app.state.online.push((format!("p{i}"), i));
        }
        let s = screen_at(&app, 120, 40);
        assert!(s.contains("more"), "{s}");
    }

    #[test]
    fn one_line_online_panel_names_the_other_player() {
        let mut app = app_with_me();
        app.state.online = vec![("alice".into(), 1), ("bob".into(), 0)];
        app.state.name = "alice".into();
        // 11 objets en 2 piles : le sac prend 4 lignes, `online` n'en a plus qu'une utile.
        app.state.inventory = vec![(Item::Wood, 5), (Item::Fiber, 6)];
        let s = screen(&app);
        assert!(s.contains(" bag "), "{s}");
        assert!(s.contains("@ bob"), "{s}");
        assert!(s.contains(" online (2) "), "{s}");
        assert!(!s.contains("@ alice") && !s.contains("more"), "{s}");
    }

    #[test]
    fn online_panel_shows_bearing_of_other_players() {
        use idk_shared::protocol::ServerMsg;
        let mut app = app_with_me();
        app.state.online = vec![("alice".into(), 1), ("bob".into(), 0)];
        app.state.apply(
            ServerMsg::Positions(vec![("alice".into(), Pos::new(13, -6)), ("bob".into(), Pos::new(3, 4))]),
            Instant::now(),
        );
        let s = screen_at(&app, 120, 50);
        assert!(s.contains("@ alice ↗ 10"), "{s}");
        assert!(!s.contains("bob ↗") && !s.contains("bob here"), "{s}");
    }

    #[test]
    fn bearing_directions_here_and_ascii() {
        let o = Pos::new(0, 0);
        for ((x, y), arrow, ascii) in [
            ((0, -5), "↑", "N"),
            ((5, -5), "↗", "NE"),
            ((5, 0), "→", "E"),
            ((5, 5), "↘", "SE"),
            ((0, 5), "↓", "S"),
            ((-5, 5), "↙", "SW"),
            ((-5, 0), "←", "W"),
            ((-5, -5), "↖", "NW"),
        ] {
            assert_eq!(bearing(o, Pos::new(x, y), GlyphSet::Unicode), format!("{arrow} 5"));
            assert_eq!(bearing(o, Pos::new(x, y), GlyphSet::Wide), format!("{arrow} 5"));
            assert_eq!(bearing(o, Pos::new(x, y), GlyphSet::Ascii), format!("{ascii} 5"));
        }
        assert_eq!(bearing(o, o, GlyphSet::Unicode), "here");
        assert_eq!(bearing(o, Pos::new(1, 1), GlyphSet::Ascii), "here");
    }

    /// App connectée avec un joueur au centre d'un chunk de plaine.
    fn app_with_me() -> App {
        use idk_shared::geo::{Dir, Pos};
        use idk_shared::protocol::{EntityView, ServerMsg};
        let mut app = App::for_test(Status::Online);
        let now = Instant::now();
        app.state
            .apply(ServerMsg::Welcome { id: 1, name: "bob".into(), seed: 12_345_678_901_234_567_890 }, now);
        let look = Look::Player { name: "bob".into(), color: 0 };
        app.state.apply(
            ServerMsg::Entities(vec![EntityView {
                id: 1,
                pos: Pos { x: 3, y: 4 },
                facing: Dir::South,
                look,
            }]),
            now,
        );
        app
    }

    /// Panneau `nearby` avec deux animaux posés près du joueur (id 10 : à moi, id 11 : à un autre).
    fn nearby_screen(mine_staying: bool) -> String {
        use idk_shared::content::Species;
        use idk_shared::geo::{Dir, Pos};
        use idk_shared::protocol::{EntityView, ServerMsg};
        let mut app = app_with_me();
        let animal = |id, tamed_by: &str, staying| EntityView {
            id,
            pos: Pos { x: 4, y: 4 },
            facing: Dir::South,
            look: Look::Animal {
                species: Species::Cow,
                tamed_by: Some(tamed_by.into()),
                staying,
                name: None,
            },
        };
        let me = EntityView {
            id: 1,
            pos: Pos { x: 3, y: 4 },
            facing: Dir::South,
            look: Look::Player { name: "bob".into(), color: 0 },
        };
        let es = vec![me, animal(10, "bob", mine_staying), animal(11, "eve", true)];
        app.state.apply(ServerMsg::Entities(es), Instant::now());
        screen_at(&app, 120, 44)
    }

    #[test]
    fn nearby_shows_state_of_my_animals_only() {
        let s = nearby_screen(true);
        assert!(s.contains("cow (stays)"), "{s}");
        assert!(!s.contains("follows you"), "{s}");
        // L'animal de l'autre joueur (staying) n'a pas de suffixe : une seule ligne « (stays) »
        assert_eq!(s.matches("(stays)").count(), 1, "{s}");
        let s = nearby_screen(false);
        assert!(s.contains("cow (follows you)"), "{s}");
        assert!(!s.contains("(stays)"), "{s}");
    }

    /// Deux vaches sauvages et mon chien Rex (id 12) en (3, 5), la case visée par le joueur.
    fn named_screen() -> String {
        use idk_shared::content::Species;
        use idk_shared::geo::{Dir, Pos};
        use idk_shared::protocol::{EntityView, ServerMsg};
        let mut app = app_with_me();
        let view = |id, x, y, species, tamed_by: Option<&str>, name: Option<&str>| EntityView {
            id,
            pos: Pos { x, y },
            facing: Dir::South,
            look: Look::Animal {
                species,
                tamed_by: tamed_by.map(Into::into),
                staying: false,
                name: name.map(Into::into),
            },
        };
        let me = EntityView {
            id: 1,
            pos: Pos { x: 3, y: 4 },
            facing: Dir::South,
            look: Look::Player { name: "bob".into(), color: 0 },
        };
        let es = vec![
            me,
            view(10, 4, 4, Species::Cow, None, None),
            view(11, 2, 4, Species::Cow, None, None),
            view(12, 3, 5, Species::Dog, Some("bob"), Some("Rex")),
        ];
        app.state.apply(ServerMsg::Entities(es), Instant::now());
        screen_at(&app, 120, 44)
    }

    #[test]
    fn nearby_lists_named_animals_apart_from_groups() {
        let s = named_screen();
        assert!(s.contains("2 cows"), "{s}");
        assert!(s.contains("Rex (dog) (follows you)"), "{s}");
        assert!(!s.contains("1 dog"), "{s}");
    }

    #[test]
    fn nearby_shows_all_lines_at_120x40_and_keys_hides() {
        use idk_shared::content::Species;
        use idk_shared::geo::{Dir, Pos};
        use idk_shared::protocol::{EntityView, ServerMsg};
        let mut app = app_with_me();
        let view = |id, x, species, tamed_by: Option<&str>, name: Option<&str>| EntityView {
            id,
            pos: Pos { x, y: 4 },
            facing: Dir::South,
            look: Look::Animal {
                species,
                tamed_by: tamed_by.map(Into::into),
                staying: false,
                name: name.map(Into::into),
            },
        };
        let me = EntityView {
            id: 1,
            pos: Pos { x: 3, y: 4 },
            facing: Dir::South,
            look: Look::Player { name: "bob".into(), color: 0 },
        };
        let es = vec![
            me,
            view(10, 4, Species::Cow, None, None),
            view(11, 2, Species::Cat, None, None),
            view(12, 5, Species::Dog, None, None),
            view(13, 6, Species::Cat, Some("bob"), Some("Rex")),
        ];
        app.state.apply(ServerMsg::Entities(es), Instant::now());
        let s = screen_at(&app, 120, 40);
        assert!(s.contains("cow") && s.contains("dog") && s.contains("cat"), "{s}");
        assert!(s.contains("Rex (cat) (follows you)"), "{s}");
        assert!(!s.contains("more"), "{s}");
        assert!(!s.contains(" keys "), "{s}");
    }

    #[test]
    fn nearby_panel_says_how_many_are_hidden() {
        use idk_shared::content::Species;
        use idk_shared::geo::{Dir, Pos};
        use idk_shared::protocol::{EntityView, ServerMsg};
        let mut app = app_with_me();
        let mut es = vec![EntityView {
            id: 1,
            pos: Pos { x: 3, y: 4 },
            facing: Dir::South,
            look: Look::Player { name: "bob".into(), color: 0 },
        }];
        for (i, species) in [Species::Cow, Species::Cat, Species::Dog].into_iter().enumerate() {
            es.push(EntityView {
                id: 10 + i as u32,
                pos: Pos { x: 4, y: 4 },
                facing: Dir::South,
                look: Look::Animal { species, tamed_by: None, staying: false, name: None },
            });
        }
        app.state.apply(ServerMsg::Entities(es), Instant::now());
        let s = screen_at(&app, 120, 22);
        assert!(s.contains("nearby") && s.contains("more"), "{s}");
    }

    #[test]
    fn me_panel_shows_name_of_faced_named_animal() {
        let s = named_screen();
        assert!(s.contains("facing  Rex (south)") || s.contains("Rex (south)"), "{s}");
    }

    #[test]
    fn me_panel_says_offline_with_last_position() {
        let mut app = app_with_me();
        app.state.disconnect();
        app.status = Status::Offline("lost".into());
        let s = screen_at(&app, 120, 40);
        assert!(s.contains("offline") && s.contains("pos") && s.contains("3, 4"), "{s}");
        assert!(!s.contains("not in the world yet"), "{s}");
        // Avant le premier Welcome : pas encore dans le monde
        let fresh = App::for_test(Status::Connecting);
        assert!(screen_at(&fresh, 120, 40).contains("not in the world yet"));
    }

    #[test]
    fn small_terminals_keep_me_panel() {
        let app = app_with_me();
        for (w, h) in [(80, 24), (60, 18)] {
            let s = screen_at(&app, w, h);
            assert!(s.contains("pos"), "{w}x{h}\n{s}");
            assert!(s.contains("biome"), "{w}x{h}\n{s}");
            assert!(s.contains("idk"), "{w}x{h}\n{s}");
        }
    }

    #[test]
    fn keys_panel_is_whole_or_hidden() {
        let app = app_with_me();
        assert!(screen_at(&app, 120, 44).contains("quit"));
        assert!(!screen_at(&app, 60, 18).contains("keys"));
    }

    #[test]
    fn you_panel_shows_build_choice() {
        let app = app_with_me();
        let s = screen_at(&app, 120, 40);
        assert!(s.contains("build") && s.contains("wall"), "{s}");
        assert!(s.contains("cost") && s.contains("1 stone"), "{s}");
    }

    #[test]
    fn affordable_checks_every_cost_item() {
        assert!(!affordable(Tile::Wall, &[]));
        assert!(affordable(Tile::Wall, &[(Item::Stone, 1)]));
        assert!(!affordable(Tile::Torch, &[(Item::Wood, 1)]));
        assert!(affordable(Tile::Torch, &[(Item::Wood, 1), (Item::Fiber, 1)]));
    }

    /// Couleur de premier plan de la valeur de la ligne `cost` (colonne 8 après le libellé).
    fn cost_value_fg(app: &App) -> Option<Color> {
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
        term.draw(|f| draw(f, app)).unwrap();
        let buf = term.backend().buffer();
        for y in 0..buf.area.height {
            let row: Vec<&str> = (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect();
            if let Some(x) = row.windows(4).position(|w| w == ["c", "o", "s", "t"]) {
                return Some(buf[(x as u16 + 8, y)].fg);
            }
        }
        None
    }

    #[test]
    fn cost_line_is_red_when_unaffordable() {
        let mut app = app_with_me();
        assert_eq!(cost_value_fg(&app), Some(Color::Red));
        app.state.inventory = vec![(Item::Stone, 1)];
        let fg = cost_value_fg(&app);
        assert!(fg.is_some() && fg != Some(Color::Red), "{fg:?}");
    }

    #[test]
    fn build_lines_fit_sidebar() {
        for tile in crate::app::buildable() {
            let name = tile.def().name.chars().count();
            let cost = build_cost(tile).chars().count();
            let max = usize::from(SIDEBAR) - 2;
            assert!(8 + name <= max, "{tile:?} name");
            assert!(8 + cost <= max, "{tile:?} cost");
        }
    }

    #[test]
    fn bag_panel_lists_items_with_counts() {
        use idk_shared::content::Item;
        let mut app = app_with_me();
        app.state.inventory = vec![(Item::Wood, 12), (Item::Stone, 3)];
        let s = screen_at(&app, 120, 40);
        assert!(s.contains("bag") && s.contains("wood") && s.contains("12"), "{s}");
        assert!(s.contains("stone") && s.contains("×3"), "{s}");
        // Compte aligné à droite, dans la même ligne que le nom
        let row = s.lines().find(|l| l.contains("wood")).expect(&s);
        assert!(row.contains("×12"), "{row}");
    }

    #[test]
    fn empty_bag_says_empty() {
        let s = screen_at(&app_with_me(), 120, 40);
        assert!(s.contains("bag") && s.contains("empty"), "{s}");
    }

    #[test]
    fn bag_count_stays_aligned_in_wide_glyphs() {
        use crate::config::GlyphSet;
        use idk_shared::content::Item;
        let mut app = app_with_me();
        app.config.glyphs = GlyphSet::Wide;
        app.state.inventory = vec![(Item::Wood, 12), (Item::Flower, 7)];
        let width = |name: &str| {
            let mut app = app_with_me();
            app.config.glyphs = GlyphSet::Wide;
            app.state.inventory = vec![(Item::Wood, 12), (Item::Flower, 7)];
            let lines = bag_lines(&app, &NORMAL, 30, 2);
            lines.iter().find(|l| l.to_string().contains(name)).map(|l| l.width()).unwrap()
        };
        assert_eq!(width("wood"), 30);
        assert_eq!(width("flower"), 30);
        let s = screen_at(&app, 120, 40);
        assert!(s.contains("12"), "{s}");
    }

    #[test]
    fn bag_panel_survives_small_terminals() {
        use idk_shared::content::Item;
        let mut app = app_with_me();
        app.state.inventory = Item::ALL.iter().map(|i| (*i, 5)).collect();
        for (w, h) in [(80, 24), (60, 18), (52, 12)] {
            let s = screen_at(&app, w, h);
            assert!(s.contains("pos"), "{w}x{h}\n{s}");
        }
    }

    fn full_bag_app() -> App {
        let mut app = app_with_me();
        app.state.inventory = Item::ALL.iter().map(|i| (*i, 5)).collect();
        app.state.online = vec![("bob".into(), 0)];
        app
    }

    /// Entrée compacte attendue (`≡5`) d'un objet en 5 exemplaires.
    fn compact_entry(item: Item, g: GlyphSet) -> String {
        let mut buf = [0; 8];
        format!("{}5", g.symbol(&item.def().glyph, &mut buf))
    }

    #[test]
    fn full_bag_is_compact_and_leaves_room_for_lists() {
        let s = screen_at(&full_bag_app(), 80, 24);
        assert!(s.contains(" bag ") && s.contains("@ bob") && s.contains(" nearby "), "{s}");
        // Sac de 4 lignes : 10 objets en compact, sans nom, puis le reste compté
        for item in &Item::ALL[..10] {
            assert!(s.contains(&compact_entry(*item, GlyphSet::Unicode)), "{item:?}\n{s}");
        }
        assert!(!s.contains("wood") && s.contains(&format!("+{} more", Item::ALL.len() - 10)), "{s}");
    }

    #[test]
    fn full_bag_is_shown_on_small_terminal() {
        let s = screen_at(&full_bag_app(), 60, 18);
        assert!(s.contains(" bag ") && s.contains(&compact_entry(Item::Lantern, GlyphSet::Unicode)), "{s}");
    }

    #[test]
    fn compact_bag_wraps_between_entries_in_every_glyph_set() {
        let mut app = full_bag_app();
        for g in [GlyphSet::Ascii, GlyphSet::Unicode, GlyphSet::Wide] {
            app.config.glyphs = g;
            let lines = bag_lines(&app, &NORMAL, 30, 10);
            assert!(lines.iter().all(|l| l.width() <= 30), "{g:?} {lines:?}");
            // Chaque ligne est une suite d'entrées entières séparées par une espace
            let joined: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
            let all: Vec<String> = Item::ALL.iter().map(|i| compact_entry(*i, g)).collect();
            assert_eq!(joined.join(" "), all.join(" "), "{g:?}");
        }
    }

    #[test]
    fn overflowing_compact_bag_counts_hidden_items() {
        let mut app = full_bag_app();
        app.config.glyphs = GlyphSet::Wide;
        // Entrées de 3 colonnes : 7 par ligne de 30, la 2e ligne compte les 20 autres
        let lines = bag_lines(&app, &NORMAL, 30, 2);
        let shown: Vec<String> = Item::ALL[..7].iter().map(|i| compact_entry(*i, GlyphSet::Wide)).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].to_string(), shown.join(" "));
        assert_eq!(lines[1].to_string(), format!("+{} more", Item::ALL.len() - 7));
        let lines = bag_lines(&app, &NORMAL, 30, 1);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].to_string(), format!("+{} more", Item::ALL.len()));
    }

    /// Lignes de l'écran depuis le titre du panneau `bag`.
    fn from_bag(screen: &str) -> Vec<&str> {
        screen.lines().skip_while(|l| !l.contains(" bag ")).collect()
    }

    #[test]
    fn compact_bag_frame_has_no_empty_line() {
        let s = screen_at(&full_bag_app(), 120, 40);
        let rows = from_bag(&s);
        // Lignes compactes de 10 objets, puis la bordure basse et les panneaux suivants
        let n = Item::ALL.len().div_ceil(10);
        assert!(rows[1].contains(&compact_entry(Item::ALL[0], GlyphSet::Unicode)), "{s}");
        assert!(rows[n].contains(&compact_entry(Item::ALL[Item::ALL.len() - 1], GlyphSet::Unicode)), "{s}");
        assert!(rows[n + 1].contains('╯'), "{s}");
        // online (3 lignes) suit, nearby prend tout le reste
        assert!(rows[n + 2].contains(" online") && rows[n + 5].contains(" nearby "), "{s}");
    }

    #[test]
    fn compact_bag_leaves_online_visible_on_short_terminal() {
        // 80x22 : la liste dépasse l'écran, le sac compact laisse la place à `online`
        let s = screen_at(&full_bag_app(), 80, 22);
        assert!(s.contains(" bag ") && s.contains("@ bob"), "{s}");
    }

    #[test]
    fn bag_keeps_names_when_compact_would_free_no_list() {
        // 80x17 : 5 lignes sous `you`, `online` ne tient sous aucun sac
        let mut app = full_bag_app();
        app.state.inventory.truncate(3);
        let s = screen_at(&app, 80, 17);
        assert!(s.contains(Item::ALL[2].def().name), "{s}");
    }

    #[test]
    fn full_bag_is_whole_on_large_terminal() {
        let s = screen_at(&full_bag_app(), 120, 58);
        for item in Item::ALL {
            assert!(s.contains(item.def().name), "{item:?}\n{s}");
        }
        assert!(!s.contains("more"), "{s}");
    }

    #[test]
    fn you_panel_shows_hp_after_the_longest_name() {
        let mut app = app_with_me();
        app.state.name = "abcdefghijklmnop".into();
        app.state.hp = Some(7);
        let s = screen_at(&app, 120, 40);
        assert!(s.contains("abcdefghijklmnop ♥7"), "{s}");
        app.config.glyphs = GlyphSet::Ascii;
        app.state.hp = Some(10);
        let s = screen_at(&app, 120, 40);
        assert!(s.contains("abcdefghijklmnop <3 10"), "{s}");
    }

    #[test]
    fn you_panel_shows_no_heart_while_hp_unknown() {
        let s = screen_at(&app_with_me(), 120, 40);
        assert!(!s.contains('♥'), "{s}");
    }

    #[test]
    fn low_hp_is_bold_red() {
        let mut app = app_with_me();
        let heart = |app: &App| {
            let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
            term.draw(|f| draw(f, app)).unwrap();
            let cell = term.backend().buffer().content.iter().find(|c| c.symbol() == "♥").unwrap();
            (cell.fg, cell.modifier.contains(Modifier::BOLD))
        };
        app.state.hp = Some(4);
        assert_eq!(heart(&app), (app.config.colors.paint(Rgb(255, 95, 135)), false));
        app.state.hp = Some(3);
        assert_eq!(heart(&app), (Color::Red, true));
    }

    #[test]
    fn ascii_glyphs_leave_no_unicode_in_chrome() {
        use crate::config::GlyphSet;
        // Connecté, chat ouvert, puis popup offline sur une autre app
        let mut app = app_with_me();
        app.state.inventory =
            vec![(idk_shared::content::Item::Wood, 12), (idk_shared::content::Item::Flower, 1)];
        app.config.glyphs = GlyphSet::Ascii;
        app.state.hp = Some(2);
        app.mode = Mode::Chat("salut".into());
        let s = screen_at(&app, 120, 40);
        assert!(s.contains("<3 2") && s.is_ascii(), "{s}");
        let mut off = App::for_test(Status::Offline("connection lost".into()));
        off.config.glyphs = GlyphSet::Ascii;
        let s = screen_at(&off, 120, 40);
        assert!(s.contains("retrying...") && s.is_ascii(), "{s}");
        // Incognito
        app.incognito = true;
        app.mode = Mode::Play;
        assert!(screen_at(&app, 120, 40).is_ascii());
        off.incognito = true;
        assert!(screen_at(&off, 120, 40).is_ascii());
    }
}
