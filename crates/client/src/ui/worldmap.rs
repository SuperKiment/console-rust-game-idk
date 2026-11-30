//! Carte du monde (`m`) : plein écran, un chunk par cellule, couleur du biome dominant.

use idk_shared::content::{Biome, PLAYER_COLORS, Rgb};
use idk_shared::geo::ChunkPos;
use idk_shared::protocol::Look;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;
use ratatui::widgets::Clear;

use super::glyphs::lighten;
use super::map::entity_look;
use super::theme::NORMAL;
use super::{bordered, pick};
use crate::app::{App, Mode};
use crate::config::GlyphSet;

/// Éclaircissement du fond de biome (les fonds de la carte normale sont presque noirs).
const LIGHTEN: f32 = 0.22;

/// Lettre de chaque biome en ASCII (jeu de glyphes sans couleur de fond distinguable).
const BIOME_LETTER: [(Biome, char); 12] = [
    (Biome::DeepLake, '~'),
    (Biome::Lake, '-'),
    (Biome::Shore, '_'),
    (Biome::Plains, 'p'),
    (Biome::Forest, 'f'),
    (Biome::Taiga, 't'),
    (Biome::Tundra, 'u'),
    (Biome::Desert, 'd'),
    (Biome::Meadow, 'm'),
    (Biome::Hills, 'h'),
    (Biome::Mountain, 'M'),
    (Biome::Peak, '^'),
];

fn letter(biome: Biome) -> char {
    BIOME_LETTER.iter().find(|(b, _)| *b == biome).map_or('?', |(_, c)| *c)
}

pub fn draw(f: &mut Frame, app: &App) {
    let Mode::Map { cx, cy } = app.mode else { return };
    let t = &NORMAL;
    let g = app.config.glyphs;
    let tw = g.tile_width();
    let paint = |c: Rgb| app.config.colors.paint(c);
    let area = f.area();
    let title = format!(" world map {} m/esc close, arrows move ", pick(g, "—", "-"));
    let block = bordered(g)
        .border_style(Style::new().fg(paint(t.accent)))
        .title(Span::styled(title, Style::new().fg(paint(t.title)).bold()));
    // `inner` d'un cadre trop petit est vide : rien à dessiner, pas de panique.
    let inner = block.inner(area);
    f.render_widget(Clear, area);
    f.render_widget(block, area);
    if inner.height < 2 || inner.width < tw {
        return;
    }
    // Dernière ligne intérieure réservée au texte de bas, le reste est la grille.
    let grid = Rect { height: inner.height - 1, ..inner };
    let footer = format!("chunk ({cx}, {cy})");
    let buf = f.buffer_mut();
    buf.set_stringn(
        inner.x,
        inner.y + grid.height,
        footer,
        inner.width as usize,
        Style::new().fg(paint(t.dim)),
    );

    let cols = (grid.width / tw) as i32;
    let (ox, oy) = (cx - cols / 2, cy - grid.height as i32 / 2);
    // Cellule écran du chunk `c`, si elle est dans la grille.
    let cell_of = |c: ChunkPos| {
        let (col, row) = (c.x - ox, c.y - oy);
        let inside = (0..cols).contains(&col) && (0..grid.height as i32).contains(&row);
        inside.then(|| (grid.x + col as u16 * tw, grid.y + row as u16))
    };
    let ground = |c: ChunkPos| app.state.explored().get(&c).map(|b| paint(lighten(b.def().bg, LIGHTEN)));

    for (&c, &biome) in app.state.explored() {
        let Some((x, y)) = cell_of(c) else { continue };
        let mut style = Style::new().bg(paint(lighten(biome.def().bg, LIGHTEN)));
        let mut text = [b' '; 2];
        if g == GlyphSet::Ascii {
            style = style.fg(paint(t.text));
            text[0] = letter(biome) as u8;
        }
        buf.set_stringn(x, y, std::str::from_utf8(&text).unwrap_or(" "), tw as usize, style);
    }

    // Marques par-dessus : autres joueurs, puis moi (dernier, donc au premier plan).
    let mark = |buf: &mut ratatui::buffer::Buffer, c: ChunkPos, sym: &str, color: Rgb| {
        let Some((x, y)) = cell_of(c) else { return };
        let mut style = Style::new().fg(paint(color)).bold();
        if let Some(bg) = ground(c) {
            style = style.bg(bg);
        }
        let text = if tw == 2 { format!("{sym} ") } else { sym.to_string() };
        buf.set_stringn(x, y, text, tw as usize, style);
    };
    if app.state.positions.is_empty() {
        // Repli (hors ligne, avant le premier envoi) : seuls les joueurs dans le rayon de vue.
        for e in &app.state.entities {
            if matches!(e.look, Look::Player { .. }) && Some(e.id) != app.state.me {
                mark(buf, e.pos.chunk(), "o", entity_look(e).1);
            }
        }
    } else {
        // Tous les joueurs connectés, où qu'ils soient.
        for (name, pos) in app.state.positions.iter().filter(|(n, _)| *n != app.state.name) {
            let color = app
                .state
                .online
                .iter()
                .find(|(n, _)| n == name)
                .map_or(t.accent, |(_, c)| PLAYER_COLORS[*c as usize % PLAYER_COLORS.len()]);
            mark(buf, pos.chunk(), "o", color);
        }
    }
    if let Some(p) = app.state.map_center() {
        let color = app.state.me().map_or(t.accent, |e| entity_look(e).1);
        mark(buf, p.chunk(), "@", color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Status;
    use idk_shared::content::{PLAYER_COLORS, Tile};
    use idk_shared::geo::{CHUNK_AREA, CHUNK_SIZE, Dir, Pos};
    use idk_shared::protocol::{ChunkData, EntityView, ServerMsg};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;
    use std::time::Instant;

    const W: u16 = 41;
    const H: u16 = 12;

    fn chunk(x: i32, y: i32, biome: Biome) -> ServerMsg {
        ServerMsg::Chunk(ChunkData {
            pos: ChunkPos::new(x, y),
            tiles: vec![Tile::Grass; CHUNK_AREA],
            biomes: vec![biome; CHUNK_AREA],
        })
    }

    fn player(id: u32, name: &str, pos: Pos, color: u8) -> EntityView {
        EntityView { id, pos, facing: Dir::North, look: Look::Player { name: name.into(), color } }
    }

    /// Joueur `a` (id 1) au chunk (0, 0), chunks explorés (0,0) forêt, (1,0) désert, (0,-1) montagne.
    fn map_app(glyphs: GlyphSet) -> App {
        let mut app = App::for_test(Status::Online);
        app.config.glyphs = glyphs;
        let now = Instant::now();
        let s = &mut app.state;
        s.apply(ServerMsg::Welcome { id: 1, name: "a".into(), seed: 0 }, now);
        for (x, y, b) in [(0, 0, Biome::Forest), (1, 0, Biome::Desert), (0, -1, Biome::Mountain)] {
            s.apply(chunk(x, y, b), now);
        }
        s.apply(ServerMsg::Entities(vec![player(1, "a", Pos::new(0, 0), 0)]), now);
        app.mode = Mode::Map { cx: 0, cy: 0 };
        app
    }

    fn render(app: &App, w: u16, h: u16) -> ratatui::buffer::Buffer {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| crate::ui::draw(f, app)).unwrap();
        term.backend().buffer().clone()
    }

    /// Cellule écran du chunk (cx + dx, cy + dy) pour une vue centrée sur (cx, cy), terminal `W`x`H`.
    fn at(g: GlyphSet, dx: i32, dy: i32) -> (u16, u16) {
        let tw = g.tile_width();
        let (cols, rows) = ((W - 2) / tw, H - 3);
        (1 + ((cols / 2) as i32 + dx) as u16 * tw, 1 + ((rows / 2) as i32 + dy) as u16)
    }

    #[test]
    fn ascii_shows_letters_and_marks() {
        let app = map_app(GlyphSet::Ascii);
        let buf = render(&app, W, H);
        let sym = |dx, dy| buf[at(GlyphSet::Ascii, dx, dy)].symbol().to_string();
        assert_eq!(sym(0, 0), "@", "joueur au centre, par-dessus la forêt");
        assert_eq!(sym(1, 0), "d");
        assert_eq!(sym(0, -1), "M");
        assert_eq!(sym(-1, 0), " ", "chunk inconnu");
        // Grille seule (sans titre ni ligne de bas).
        let grid = (1..H - 2).flat_map(|y| (1..W - 1).map(move |x| (x, y)));
        let letters = grid.filter(|&p| matches!(buf[p].symbol(), "d" | "M" | "f")).count();
        assert_eq!(letters, 2, "3 chunks : 2 lettres + le joueur sur le 3e");
        let bg = |dx, dy| buf[at(GlyphSet::Ascii, dx, dy)].bg;
        assert_ne!(bg(1, 0), Color::Reset);
        assert_eq!(bg(-1, 0), Color::Reset, "inconnu : pas de fond");
    }

    #[test]
    fn unicode_paints_biome_background() {
        let app = map_app(GlyphSet::Unicode);
        let buf = render(&app, W, H);
        let desert = lighten(Biome::Desert.def().bg, LIGHTEN);
        let Rgb(r, g, b) = desert;
        let cell = &buf[at(GlyphSet::Unicode, 1, 0)];
        assert_eq!((cell.symbol(), cell.bg), (" ", Color::Rgb(r, g, b)));
        let mountain = lighten(Biome::Mountain.def().bg, LIGHTEN);
        assert_eq!(buf[at(GlyphSet::Unicode, 0, -1)].bg, Color::Rgb(mountain.0, mountain.1, mountain.2));
        // Joueur au centre : `@` dans la couleur du joueur, sur le fond de son chunk.
        let me = &buf[at(GlyphSet::Unicode, 0, 0)];
        let Rgb(r, g, b) = PLAYER_COLORS[0];
        assert_eq!((me.symbol(), me.fg), ("@", Color::Rgb(r, g, b)));
        assert_ne!(me.bg, Color::Reset);
    }

    #[test]
    fn wide_uses_two_cells_per_chunk() {
        let app = map_app(GlyphSet::Wide);
        let buf = render(&app, W, H);
        let (x, y) = at(GlyphSet::Wide, 1, 0);
        assert_ne!(buf[(x, y)].bg, Color::Reset);
        assert_ne!(buf[(x + 1, y)].bg, Color::Reset, "2e cellule du chunk colorée");
        assert_eq!(buf[(x + 2, y)].bg, Color::Reset);
        assert_eq!(buf[at(GlyphSet::Wide, 0, 0)].symbol(), "@");
    }

    #[test]
    fn other_players_are_marked() {
        let mut app = map_app(GlyphSet::Ascii);
        let far = Pos::new(2 * CHUNK_SIZE + 1, 1);
        let ents = vec![player(1, "a", Pos::new(0, 0), 0), player(2, "b", far, 1)];
        app.state.apply(ServerMsg::Entities(ents), Instant::now());
        let buf = render(&app, W, H);
        let (x, y) = at(GlyphSet::Ascii, 2, 0);
        assert_eq!(buf[(x, y)].symbol(), "o");
        let Rgb(r, g, b) = PLAYER_COLORS[1];
        assert_eq!(buf[(x, y)].fg, Color::Rgb(r, g, b));
    }

    #[test]
    fn positions_mark_far_players_outside_view() {
        let mut app = map_app(GlyphSet::Ascii);
        let now = Instant::now();
        let far = Pos::new(10 * CHUNK_SIZE + 1, 1);
        app.state.apply(ServerMsg::Online(vec![("a".into(), 0), ("bob".into(), 2)]), now);
        app.state.apply(ServerMsg::Positions(vec![("a".into(), Pos::new(0, 0)), ("bob".into(), far)]), now);
        app.mode = Mode::Map { cx: 8, cy: 0 };
        let buf = render(&app, W, H);
        let (x, y) = at(GlyphSet::Ascii, 2, 0);
        assert_eq!(buf[(x, y)].symbol(), "o");
        let Rgb(r, g, b) = PLAYER_COLORS[2];
        assert_eq!(buf[(x, y)].fg, Color::Rgb(r, g, b));
    }

    #[test]
    fn empty_positions_fall_back_to_visible_entities() {
        let mut app = map_app(GlyphSet::Ascii);
        let ents = vec![player(1, "a", Pos::new(0, 0), 0), player(2, "bob", Pos::new(CHUNK_SIZE + 1, 1), 1)];
        app.state.apply(ServerMsg::Entities(ents), Instant::now());
        assert!(app.state.positions.is_empty());
        let buf = render(&app, W, H);
        assert_eq!(buf[at(GlyphSet::Ascii, 1, 0)].symbol(), "o");
    }

    #[test]
    fn positions_never_mark_self() {
        let mut app = map_app(GlyphSet::Ascii);
        let now = Instant::now();
        app.state.apply(ServerMsg::Positions(vec![("a".into(), Pos::new(0, 0))]), now);
        let buf = render(&app, W, H);
        assert_eq!(buf[at(GlyphSet::Ascii, 0, 0)].symbol(), "@");
        let grid = (1..H - 2).flat_map(|y| (1..W - 1).map(move |x| (x, y)));
        assert_eq!(grid.filter(|&p| buf[p].symbol() == "o").count(), 0);
    }

    #[test]
    fn view_follows_mode_center_and_shows_footer() {
        let mut app = map_app(GlyphSet::Ascii);
        app.mode = Mode::Map { cx: 1, cy: 0 };
        let buf = render(&app, W, H);
        assert_eq!(buf[at(GlyphSet::Ascii, 0, 0)].symbol(), "d", "désert au centre");
        assert_eq!(buf[at(GlyphSet::Ascii, -1, 0)].symbol(), "@", "joueur décalé d'un chunk");
        let last: String = (1..W - 1).map(|x| buf[(x, H - 2)].symbol().to_string()).collect();
        assert!(last.starts_with("chunk (1, 0)"), "{last}");
    }

    #[test]
    fn letters_cover_every_biome_once() {
        for b in Biome::ALL {
            assert_eq!(BIOME_LETTER.iter().filter(|(x, _)| x == b).count(), 1, "{b:?}");
        }
        assert_eq!(BIOME_LETTER.len(), Biome::ALL.len());
        let mut letters: Vec<char> = BIOME_LETTER.iter().map(|(_, c)| *c).collect();
        letters.sort_unstable();
        letters.dedup();
        assert_eq!(letters.len(), BIOME_LETTER.len(), "lettres uniques");
    }

    #[test]
    fn tiny_terminals_do_not_panic() {
        for g in [GlyphSet::Ascii, GlyphSet::Unicode, GlyphSet::Wide] {
            for (w, h) in [(20, 8), (4, 4), (3, 3), (2, 2), (1, 1), (80, 24)] {
                render(&map_app(g), w, h);
            }
        }
    }
}
