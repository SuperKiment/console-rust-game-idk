use super::{Rgb, Species, Tile, content_table};

/// Type de précipitation d'un biome quand il pleut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precip {
    None,
    Rain,
    Snow,
}

#[derive(Debug, Clone, Copy)]
pub struct BiomeDef {
    pub name: &'static str,
    /// Elevation band `[min, max)` where the biome can appear (noise roughly in -1..1).
    pub elevation: (f32, f32),
    /// Preferred `(temperature, moisture)` in 0..1. Inside an elevation band the biome whose
    /// climate is closest wins.
    pub climate: (f32, f32),
    /// Ground (background) color of the biome's tiles.
    pub bg: Rgb,
    /// Weighted tile palette.
    pub tiles: &'static [(Tile, u16)],
    /// Average number of animals of each species spawned per chunk.
    pub spawns: &'static [(Species, f32)],
    /// Précipitation qui tombe dans ce biome quand il pleut.
    pub precip: Precip,
    /// Espèce qui rôde la nuit (apparaît près des joueurs, disparaît au matin : `Game::prowl`).
    pub prowler: Option<Species>,
}

const LAND: (f32, f32) = (-0.27, 0.32);

content_table! {
    /// Biome kinds. Discriminants are the wire format: append new rows at the end.
    Biome: BiomeDef => BIOMES {
        DeepLake => BiomeDef { name: "deep lake", bg: Rgb(8, 20, 60), elevation: (-9.0, -0.42), climate: (0.5, 0.5),
            tiles: &[(Tile::DeepWater, 1)], spawns: &[], precip: Precip::Rain, prowler: None },
        Lake => BiomeDef { name: "lake", bg: Rgb(16, 40, 90), elevation: (-0.42, -0.32), climate: (0.5, 0.5),
            tiles: &[(Tile::Water, 1)], spawns: &[], precip: Precip::Rain, prowler: None },
        Shore => BiomeDef { name: "shore", bg: Rgb(52, 46, 28), elevation: (-0.32, LAND.0), climate: (0.5, 0.5),
            tiles: &[(Tile::Sand, 30), (Tile::Gravel, 2)], spawns: &[(Species::Chicken, 0.1), (Species::Duck, 0.5)], precip: Precip::Rain, prowler: None },
        Plains => BiomeDef { name: "plains", bg: Rgb(20, 36, 18), elevation: LAND, climate: (0.55, 0.45),
            tiles: &[(Tile::Grass, 80), (Tile::TallGrass, 14), (Tile::Flowers, 4), (Tile::Tree, 2), (Tile::BerryBush, 1)],
            spawns: &[(Species::Cow, 1.2), (Species::Sheep, 0.8), (Species::Chicken, 0.6), (Species::Dog, 0.4), (Species::Rabbit, 0.4),
                (Species::Cat, 0.1), (Species::Pig, 0.4), (Species::Horse, 0.2)], precip: Precip::Rain, prowler: None },
        Forest => BiomeDef { name: "forest", bg: Rgb(12, 28, 14), elevation: LAND, climate: (0.55, 0.8),
            tiles: &[(Tile::Grass, 52), (Tile::Tree, 26), (Tile::TallGrass, 14), (Tile::Pine, 5), (Tile::Flowers, 3), (Tile::BerryBush, 2), (Tile::Mushroom, 2)],
            spawns: &[(Species::Rabbit, 1.0), (Species::Dog, 0.4), (Species::Pig, 0.3), (Species::Fox, 0.3)], precip: Precip::Rain, prowler: Some(Species::Wolf) },
        Taiga => BiomeDef { name: "taiga", bg: Rgb(28, 34, 40), elevation: LAND, climate: (0.2, 0.7),
            tiles: &[(Tile::Snow, 50), (Tile::Pine, 22), (Tile::Grass, 20), (Tile::Gravel, 3), (Tile::Mushroom, 2)],
            spawns: &[(Species::Rabbit, 0.6), (Species::Sheep, 0.3), (Species::Fox, 0.4)], precip: Precip::Snow, prowler: Some(Species::Wolf) },
        Tundra => BiomeDef { name: "tundra", bg: Rgb(44, 48, 56), elevation: LAND, climate: (0.05, 0.3),
            tiles: &[(Tile::Snow, 85), (Tile::Gravel, 10), (Tile::Rock, 2), (Tile::Pine, 1)],
            spawns: &[(Species::Rabbit, 0.3), (Species::Fox, 0.3)], precip: Precip::Snow, prowler: Some(Species::Wolf) },
        Desert => BiomeDef { name: "desert", bg: Rgb(58, 50, 28), elevation: LAND, climate: (0.95, 0.1),
            tiles: &[(Tile::Sand, 90), (Tile::Cactus, 2), (Tile::Gravel, 4), (Tile::Rock, 1)],
            spawns: &[(Species::Lizard, 0.4)], precip: Precip::None, prowler: None },
        Meadow => BiomeDef { name: "meadow", bg: Rgb(26, 42, 20), elevation: LAND, climate: (0.75, 0.6),
            tiles: &[(Tile::Grass, 55), (Tile::TallGrass, 25), (Tile::Flowers, 18), (Tile::Tree, 1), (Tile::BerryBush, 1)],
            spawns: &[(Species::Sheep, 1.0), (Species::Cow, 0.6), (Species::Rabbit, 0.6), (Species::Cat, 0.4), (Species::Duck, 0.2), (Species::Horse, 0.2)], precip: Precip::Rain, prowler: None },
        Hills => BiomeDef { name: "hills", bg: Rgb(32, 34, 26), elevation: (LAND.1, 0.42), climate: (0.5, 0.5),
            tiles: &[(Tile::Gravel, 45), (Tile::Grass, 35), (Tile::Rock, 18), (Tile::Pine, 2)],
            spawns: &[(Species::Sheep, 0.5), (Species::Goat, 0.6)], precip: Precip::Rain, prowler: None },
        Mountain => BiomeDef { name: "mountain", bg: Rgb(38, 36, 34), elevation: (0.42, 0.54), climate: (0.5, 0.5),
            tiles: &[(Tile::Rock, 70), (Tile::Gravel, 30)], spawns: &[(Species::Goat, 0.4)], precip: Precip::Snow, prowler: None },
        Peak => BiomeDef { name: "peak", bg: Rgb(50, 52, 58), elevation: (0.54, 9.0), climate: (0.5, 0.5),
            tiles: &[(Tile::Rock, 55), (Tile::Snow, 45)], spawns: &[(Species::Goat, 0.3)], precip: Precip::Snow, prowler: None },
    }
}

impl Biome {
    /// Biome for a given elevation and climate, following the table's bands and climates.
    pub fn select(elevation: f32, temperature: f32, moisture: f32) -> Biome {
        let d = |b: &BiomeDef| (b.climate.0 - temperature).powi(2) + (b.climate.1 - moisture).powi(2);
        *Biome::ALL
            .iter()
            .filter(|b| (b.def().elevation.0..b.def().elevation.1).contains(&elevation))
            .min_by(|a, b| d(a.def()).total_cmp(&d(b.def())))
            .expect("biome elevation bands must cover the whole range")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_bands_cover_range() {
        for i in -100..=100 {
            Biome::select(i as f32 / 50.0, 0.5, 0.5);
        }
    }

    #[test]
    fn climate_picks_nearest() {
        assert_eq!(Biome::select(0.0, 0.95, 0.05), Biome::Desert);
        assert_eq!(Biome::select(0.0, 0.0, 0.3), Biome::Tundra);
        assert_eq!(Biome::select(-0.5, 0.0, 0.0), Biome::DeepLake);
    }

    #[test]
    fn cold_biomes_snow_desert_dry() {
        assert_eq!(Biome::Tundra.def().precip, Precip::Snow);
        assert_eq!(Biome::Desert.def().precip, Precip::None);
        assert_eq!(Biome::Plains.def().precip, Precip::Rain);
    }
}
