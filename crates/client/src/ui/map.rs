//! Map rendering, shared by every layout.

use std::sync::OnceLock;
use std::time::Instant;

use idk_shared::content::{PLAYER_COLORS, PLAYER_GLYPH, Precip, Rgb, TILES, Tile};
use idk_shared::geo::{Dir, Pos};
use idk_shared::protocol::{EntityView, Look};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::glyphs::lighten;
use super::theme::Theme;
use crate::config::{ColorDepth, GlyphSet};
use crate::state::GameState;

pub struct MapStyle<'a> {
    pub glyphs: GlyphSet,
    pub colors: ColorDepth,
    pub theme: &'a Theme,
    /// Particules de précipitation (désactivées en incognito).
    pub particles: bool,
}

/// Rayon (en tuiles, `Pos::dist`) autour du joueur où la nuit n'assombrit pas la carte, sans lumière portée.
const LIGHT_RADIUS: i32 = 6;
/// Luminosité de la carte en pleine nuit (19:00 à 05:00).
const NIGHT_LIGHT: f32 = 0.35;

/// Une particule change de place toutes les 250 ms.
const PARTICLE_STEP_MS: u64 = 250;
/// Couleur des particules : blanc bleuté.
const PARTICLE_FG: Rgb = Rgb(190, 210, 255);

/// Particule de précipitation sur la case `p` à l'instant `t_ms` : environ 3 % des cases, sans état.
fn particle(p: Pos, t_ms: u64, precip: Precip) -> Option<char> {
    let glyphs = match precip {
        Precip::None => return None,
        Precip::Rain => ['\'', ','],
        Precip::Snow => ['*', '.'],
    };
    let mut h = (p.x as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (p.y as u32 as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (t_ms / PARTICLE_STEP_MS).wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 32;
    h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    h ^= h >> 32;
    (h % 100 < 3).then(|| glyphs[(h >> 8) as usize & 1])
}

/// World position shown at the top-left cell, so that `center` is in the middle of `area`.
pub fn origin(area: Rect, glyphs: GlyphSet, center: Pos) -> Pos {
    let cols = (area.width / glyphs.tile_width()) as i32;
    Pos::new(center.x - cols / 2, center.y - area.height as i32 / 2)
}

pub fn render(buf: &mut Buffer, area: Rect, state: &GameState, s: &MapStyle, now: Instant) {
    let Some(center) = state.map_center() else { return };
    // Hors ligne : carte figée et grisée, sans entités, effets ni case visée.
    let offline = state.is_offline();
    let tw = s.glyphs.tile_width();
    let o = origin(area, s.glyphs, center);
    let facing = center.step(state.facing());
    let paint_base = |c: Rgb| s.colors.paint(if offline { darken(c) } else { c });
    let mut sym = [0u8; 8];
    let t_ms = {
        static START: OnceLock<Instant> = OnceLock::new();
        now.saturating_duration_since(*START.get_or_init(|| now)).as_millis() as u64
    };
    let raining = s.particles && state.raining && !offline;
    // Nuit : seulement avec ambiance (pas incognito), carte en couleur, en ligne et horloge connue.
    let phase = (s.particles && s.theme.map_colors && !offline).then(|| state.day_phase(now)).flatten();
    // Sources lumineuses (position, rayon) de la zone affichée, élargie du plus grand rayon.
    // Une tuile hors chunks chargés (`state.tile` = None) n'éclaire pas.
    let mut sources = Vec::new();
    if phase.is_some() {
        let reach = TILES.iter().map(|t| t.light).max().unwrap_or(0) as i32;
        for y in o.y - reach..o.y + area.height as i32 + reach {
            for x in o.x - reach..o.x + (area.width / tw) as i32 + reach {
                let p = Pos::new(x, y);
                let light = state.tile(p).map_or(0, |t| t.def().light);
                if light > 0 {
                    sources.push((p, light as i32));
                }
            }
        }
    }

    // Rayon éclairé autour du joueur, élargi par une lumière portée.
    let own_light =
        state.inventory.iter().map(|(i, _)| i32::from(i.def().light)).fold(LIGHT_RADIUS, i32::max);

    for row in 0..area.height {
        for col in 0..area.width / tw {
            let p = Pos::new(o.x + col as i32, o.y + row as i32);
            let (x, y) = (area.x + col * tw, area.y + row);
            let light = match phase {
                Some(ph) if !is_lit(p, center, own_light, &sources) => daylight(ph),
                _ => 1.0,
            };
            let paint = |c: Rgb| paint_base(shade(c, light));
            let Some(tile) = state.tile(p) else {
                let blank =
                    if s.theme.map_colors { Style::new().bg(paint(s.theme.unknown)) } else { Style::new() };
                buf.set_stringn(x, y, "  ", tw as usize, blank);
                continue;
            };
            let def = tile.def();
            let mut style = Style::new();
            let mut ground = false;
            // Hors ligne, entités et effets sont vidés (`GameState::disconnect`) : seules les tuiles restent.
            let mut text = if let Some(effect) = state.effect_at(p, now) {
                let d = effect.def();
                style = style.fg(paint(d.fg)).add_modifier(Modifier::BOLD);
                s.glyphs.symbol(&d.glyph, &mut sym)
            } else if let Some(e) = state.entity_at(p) {
                let (glyph, color) = entity_look(e);
                style = style.fg(paint(color));
                if Some(e.id) == state.me
                    || matches!(&e.look, Look::Animal { tamed_by: Some(n), .. } if *n == state.name)
                {
                    style = style.add_modifier(Modifier::BOLD);
                }
                s.glyphs.symbol(glyph, &mut sym)
            } else if def.connects {
                style = style.fg(paint(def.fg));
                s.glyphs.wall(wall_mask(state, p, tile), &mut sym)
            } else if tile == Tile::Fence {
                style = style.fg(paint(def.fg));
                s.glyphs.fence(fence_mask(state, p), &mut sym)
            } else {
                ground = def.walkable && def.bg.is_none();
                style = style.fg(paint(def.fg));
                let drop =
                    raining.then(|| state.biome(p).and_then(|b| particle(p, t_ms, b.def().precip))).flatten();
                if let Some(c) = drop {
                    style = style.fg(paint(PARTICLE_FG));
                    // Wide : deuxième cellule vide pour rester sur la grille de 2 cellules.
                    sym[..2].copy_from_slice(&[c as u8, b' ']);
                    std::str::from_utf8(&sym[..tw as usize]).unwrap_or(" ")
                } else {
                    s.glyphs.symbol(&def.glyph, &mut sym)
                }
            };
            if offline {
                style = style.add_modifier(Modifier::DIM);
            }
            if s.theme.map_colors {
                let ground = def.bg.or_else(|| state.biome(p).map(|b| b.def().bg)).unwrap_or(s.theme.unknown);
                let bg = if p == facing && !offline { lighten(ground, 0.22) } else { ground };
                style = style.bg(paint(bg));
            } else {
                // Monochrome: open ground is blank (sparse like a text file), the rest is plain text.
                style = style.fg(paint(s.theme.text));
                if ground {
                    text = " ";
                }
                if p == facing && !offline {
                    style = style.add_modifier(Modifier::UNDERLINED);
                }
            }
            buf.set_stringn(x, y, text, tw as usize, style);
        }
    }
}

/// Case éclairée la nuit : à `radius` ou moins du joueur, ou près d'une source lumineuse `(position, rayon)`.
fn is_lit(p: Pos, center: Pos, radius: i32, sources: &[(Pos, i32)]) -> bool {
    p.dist(center) <= radius || sources.iter().any(|&(s, r)| p.dist(s) <= r)
}

/// Luminosité de la carte selon la phase du jour (0 = minuit) : 1,0 de 07:00 à 17:00,
/// `NIGHT_LIGHT` de 19:00 à 05:00, transitions linéaires de 2 h entre les deux.
fn daylight(phase: f32) -> f32 {
    let h = phase * 24.0;
    let t = if !(5.0..19.0).contains(&h) {
        0.0
    } else if h < 7.0 {
        (h - 5.0) / 2.0
    } else if h <= 17.0 {
        1.0
    } else {
        (19.0 - h) / 2.0
    };
    NIGHT_LIGHT + (1.0 - NIGHT_LIGHT) * t
}

/// Multiplie chaque composante par `f` (arrondi, borné 0..=255).
fn shade(Rgb(r, g, b): Rgb, f: f32) -> Rgb {
    let m = |v: u8| (v as f32 * f).round().clamp(0.0, 255.0) as u8;
    Rgb(m(r), m(g), m(b))
}

/// Couleur atténuée pour la carte hors ligne.
fn darken(Rgb(r, g, b): Rgb) -> Rgb {
    Rgb(r / 2, g / 2, b / 2)
}

pub(super) fn entity_look(e: &EntityView) -> (&'static idk_shared::content::Glyph, Rgb) {
    match &e.look {
        Look::Player { color, .. } => (&PLAYER_GLYPH, PLAYER_COLORS[*color as usize % PLAYER_COLORS.len()]),
        Look::Animal { species, .. } => (&species.def().glyph, species.def().fg),
    }
}

fn wall_mask(state: &GameState, p: Pos, tile: Tile) -> u8 {
    neighbour_mask(state, p, &[tile])
}

/// Une clôture se relie aux autres clôtures et aux portillons (fermés ou ouverts).
fn fence_mask(state: &GameState, p: Pos) -> u8 {
    neighbour_mask(state, p, &[Tile::Fence, Tile::Gate, Tile::OpenGate])
}

/// Masque des voisins dont la tuile est dans `tiles` (1 = nord, 2 = est, 4 = sud, 8 = ouest).
fn neighbour_mask(state: &GameState, p: Pos, tiles: &[Tile]) -> u8 {
    [(Dir::North, 1), (Dir::East, 2), (Dir::South, 4), (Dir::West, 8)]
        .into_iter()
        .filter(|(d, _)| state.tile(p.step(*d)).is_some_and(|t| tiles.contains(&t)))
        .map(|(_, bit)| bit)
        .sum()
}

#[cfg(test)]
mod tests {
    use idk_shared::content::Item;
    use idk_shared::protocol::ServerMsg;

    use super::*;
    use crate::ui::theme::NORMAL;

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn daylight_curve() {
        let at = |h: f32| daylight(h / 24.0);
        assert!(approx(at(12.0), 1.0));
        assert!(approx(at(0.0), NIGHT_LIGHT));
        assert!(approx(at(6.0), 0.675));
        assert!(approx(at(18.0), 0.675));
        // Continuité aux bornes.
        for (h, v) in [(5.0, NIGHT_LIGHT), (7.0, 1.0), (17.0, 1.0), (19.0, NIGHT_LIGHT)] {
            assert!(approx(at(h), v), "{h}h");
            assert!((at(h - 0.001) - v).abs() < 0.01, "{h}h gauche");
            assert!((at(h + 0.001) - v).abs() < 0.01, "{h}h droite");
        }
    }

    #[test]
    fn torch_lights_nearby_cells_at_night() {
        let player = Pos::new(0, 0);
        let torch = [(Pos::new(100, 0), 5)];
        assert!(is_lit(Pos::new(103, 0), player, LIGHT_RADIUS, &torch));
        assert!(is_lit(Pos::new(105, 5), player, LIGHT_RADIUS, &torch));
        assert!(!is_lit(Pos::new(110, 0), player, LIGHT_RADIUS, &torch));
        assert!(is_lit(Pos::new(6, 0), player, LIGHT_RADIUS, &torch));
        assert!(!is_lit(Pos::new(7, 0), player, LIGHT_RADIUS, &[]));
    }

    #[test]
    fn carried_lantern_widens_the_lit_radius() {
        let now = Instant::now();
        let mut state = GameState::default();
        state.apply(ServerMsg::Welcome { id: 1, name: "bob".into(), seed: 0 }, now);
        let look = Look::Player { name: "bob".into(), color: 0 };
        let me = EntityView { id: 1, pos: Pos::new(0, 0), facing: Dir::South, look };
        state.apply(ServerMsg::Entities(vec![me]), now);
        state.apply(ServerMsg::Time { day_ms: 0, day_len_ms: 1000 }, now);
        let style = MapStyle {
            glyphs: GlyphSet::Ascii,
            colors: ColorDepth::Truecolor,
            theme: &NORMAL,
            particles: true,
        };
        // Fond de la case à `dx` tuiles à l'est du joueur, au centre d'une ligne de 41 cases.
        let bg = |state: &GameState, dx: u16| {
            let area = Rect::new(0, 0, 41, 1);
            let mut buf = Buffer::empty(area);
            render(&mut buf, area, state, &style, now);
            buf[(20 + dx, 0)].bg
        };
        let dark = bg(&state, 10);
        assert_ne!(bg(&state, 6), dark);
        state.apply(ServerMsg::Inventory(vec![(Item::Wood, 1), (Item::Lantern, 1)]), now);
        assert_ne!(bg(&state, 10), dark);
        assert_eq!(bg(&state, 11), dark);
    }

    #[test]
    fn shade_scales_and_clamps() {
        assert_eq!(shade(Rgb(100, 200, 255), 1.0), Rgb(100, 200, 255));
        assert_eq!(shade(Rgb(100, 200, 255), 0.5), Rgb(50, 100, 128));
        assert_eq!(shade(Rgb(100, 200, 255), 0.0), Rgb(0, 0, 0));
        assert_eq!(shade(Rgb(200, 10, 255), 2.0), Rgb(255, 20, 255));
    }

    #[test]
    fn no_particle_without_precip() {
        for x in 0..50 {
            for y in 0..50 {
                assert_eq!(particle(Pos::new(x, y), 1000, Precip::None), None);
            }
        }
    }

    #[test]
    fn about_three_percent_of_cells_and_deterministic() {
        for precip in [Precip::Rain, Precip::Snow] {
            let n = (0..100)
                .flat_map(|x| (0..100).map(move |y| Pos::new(x, y)))
                .filter(|&p| particle(p, 5000, precip).is_some())
                .count();
            assert!((100..=600).contains(&n), "{precip:?}: {n} particules sur 10000");
        }
        let p = Pos::new(-7, 12);
        assert_eq!(particle(p, 900, Precip::Rain), particle(p, 900, Precip::Rain));
    }

    #[test]
    fn glyphs_match_precip() {
        for x in 0..100 {
            for y in 0..100 {
                let p = Pos::new(x, y);
                if let Some(c) = particle(p, 0, Precip::Rain) {
                    assert!(c == '\'' || c == ',');
                }
                if let Some(c) = particle(p, 0, Precip::Snow) {
                    assert!(c == '*' || c == '.');
                }
            }
        }
    }
}
