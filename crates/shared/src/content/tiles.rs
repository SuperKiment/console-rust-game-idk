use super::{Glyph, Item, Rgb, content_table, glyph};

#[derive(Debug, Clone, Copy)]
pub struct TileDef {
    pub name: &'static str,
    pub glyph: Glyph,
    pub fg: Rgb,
    /// Background override; `None` uses the biome's ground color.
    pub bg: Option<Rgb>,
    /// Players and animals can stand on it.
    pub walkable: bool,
    /// What it becomes when a player breaks it (`None` = unbreakable).
    pub breaks_into: Option<Tile>,
    /// Item given to the player who breaks it (`None` = nothing).
    pub drops: Option<Item>,
    /// Objet qui donne 1 `drops` de plus au joueur qui l'a dans son sac (`None` = aucun).
    pub tool: Option<Item>,
    /// Comme `bonus`, mais seulement si le sac contient `tool` (`None` = rien).
    pub tool_bonus: Option<(Item, u32)>,
    /// Objet donné en plus de `drops` quand un joueur casse la tuile, avec 1 chance sur n
    /// (1 = toujours ; `None` = rien).
    pub bonus: Option<(Item, u32)>,
    /// Objects consumed to build it (empty = cannot be built).
    pub cost: &'static [(Item, u16)],
    /// Rendered with box-drawing lines joined to neighbouring tiles of the same kind.
    pub connects: bool,
    /// Interact switches to this tile (`None` = nothing happens).
    pub toggles_to: Option<Tile>,
    /// Grows back into this tile after this many seconds (`None` = stays as is).
    pub regrow: Option<(Tile, u32)>,
    /// Light radius at night, in tiles (0 = none).
    pub light: u8,
}

/// Defaults for a plain walkable ground tile; rows override what differs.
const GROUND: TileDef = TileDef {
    name: "",
    glyph: glyph('.', '·', "· "),
    fg: Rgb(120, 120, 120),
    bg: None,
    walkable: true,
    breaks_into: None,
    drops: None,
    tool: None,
    tool_bonus: None,
    bonus: None,
    cost: &[],
    connects: false,
    toggles_to: None,
    regrow: None,
    light: 0,
};

/// Defaults for an obstacle that can be broken back into dirt.
const OBSTACLE: TileDef = TileDef { walkable: false, breaks_into: Some(Tile::Dirt), ..GROUND };

content_table! {
    /// Kind of a world tile. Discriminants are the wire/save format: append new rows at the end.
    Tile: TileDef => TILES {
        Grass => TileDef { name: "grass", glyph: glyph('.', '·', "· "), fg: Rgb(98, 160, 72), ..GROUND },
        TallGrass => TileDef { name: "tall grass", glyph: glyph('"', '"', "\" "), fg: Rgb(120, 190, 80), breaks_into: Some(Tile::Grass), drops: Some(Item::Fiber), bonus: Some((Item::Seed, 3)), ..GROUND },
        Flowers => TileDef { name: "flowers", glyph: glyph('*', '✿', "🌼"), fg: Rgb(235, 200, 90), breaks_into: Some(Tile::Grass), drops: Some(Item::Flower), cost: &[(Item::Flower, 1)], ..GROUND },
        Dirt => TileDef { name: "dirt", glyph: glyph('.', '·', "· "), fg: Rgb(150, 110, 70), ..GROUND },
        Sand => TileDef { name: "sand", glyph: glyph('.', '∙', "∙ "), fg: Rgb(220, 200, 130), ..GROUND },
        Snow => TileDef { name: "snow", glyph: glyph('.', '·', "· "), fg: Rgb(230, 235, 245), ..GROUND },
        Gravel => TileDef { name: "gravel", glyph: glyph(',', '∴', "∴ "), fg: Rgb(140, 140, 140), ..GROUND },
        Water => TileDef { name: "water", glyph: glyph('~', '≈', "≈≈"), fg: Rgb(110, 170, 240), bg: Some(Rgb(16, 40, 90)), walkable: false, ..GROUND },
        DeepWater => TileDef { name: "deep water", glyph: glyph('~', '≈', "≈≈"), fg: Rgb(70, 110, 200), bg: Some(Rgb(8, 20, 60)), walkable: false, ..GROUND },
        Tree => TileDef { name: "tree", glyph: glyph('T', '♣', "🌳"), fg: Rgb(60, 170, 70), breaks_into: Some(Tile::Stump), drops: Some(Item::Wood), tool: Some(Item::Axe), bonus: Some((Item::Sapling, 4)), ..OBSTACLE },
        Pine => TileDef { name: "pine", glyph: glyph('A', '♠', "🌲"), fg: Rgb(40, 130, 90), breaks_into: Some(Tile::PineStump), drops: Some(Item::Wood), tool: Some(Item::Axe), ..OBSTACLE },
        Cactus => TileDef { name: "cactus", glyph: glyph('!', '¥', "🌵"), fg: Rgb(110, 180, 80), breaks_into: Some(Tile::Sand), drops: Some(Item::Fiber), ..OBSTACLE },
        Rock => TileDef { name: "rock", glyph: glyph('^', '▲', "▲▲"), fg: Rgb(160, 150, 140), bg: Some(Rgb(40, 38, 36)), breaks_into: Some(Tile::Gravel), drops: Some(Item::Stone), tool: Some(Item::Pickaxe), tool_bonus: Some((Item::Iron, 6)), ..OBSTACLE },
        Wall => TileDef { name: "wall", glyph: glyph('#', '#', "##"), fg: Rgb(200, 190, 170), bg: Some(Rgb(48, 44, 40)), drops: Some(Item::Stone), cost: &[(Item::Stone, 1)], connects: true, ..OBSTACLE },
        Door => TileDef { name: "door", glyph: glyph('+', '▣', "🚪"), fg: Rgb(170, 110, 60), bg: Some(Rgb(70, 45, 25)), drops: Some(Item::Wood), cost: &[(Item::Wood, 2)], toggles_to: Some(Tile::OpenDoor), ..OBSTACLE },
        OpenDoor => TileDef { name: "open door", glyph: glyph('\'', '▢', "▢ "), fg: Rgb(170, 110, 60), bg: Some(Rgb(70, 45, 25)), breaks_into: Some(Tile::Dirt), drops: Some(Item::Wood), toggles_to: Some(Tile::Door), ..GROUND },
        Planks => TileDef { name: "planks", glyph: glyph('=', '▤', "▤▤"), fg: Rgb(190, 140, 90), bg: Some(Rgb(90, 60, 30)), breaks_into: Some(Tile::Dirt), drops: Some(Item::Wood), cost: &[(Item::Wood, 1)], ..GROUND },
        Fence => TileDef { name: "fence", glyph: glyph('|', '┼', "┼─"), fg: Rgb(170, 120, 70), drops: Some(Item::Wood), cost: &[(Item::Wood, 1)], ..OBSTACLE },
        BerryBush => TileDef { name: "berry bush", glyph: glyph('&', '♧', "🫐"), fg: Rgb(200, 60, 90), breaks_into: Some(Tile::BushEmpty), drops: Some(Item::Berry), ..OBSTACLE },
        BushEmpty => TileDef { name: "bare bush", glyph: glyph('{', '♤', "🌿"), fg: Rgb(70, 110, 60), breaks_into: Some(Tile::Grass), regrow: Some((Tile::BerryBush, 300)), cost: &[(Item::Berry, 1)], ..GROUND },
        Mushroom => TileDef { name: "mushroom", glyph: glyph(';', 'τ', "🍄"), fg: Rgb(200, 160, 120), breaks_into: Some(Tile::Grass), drops: Some(Item::Mushroom), cost: &[(Item::Mushroom, 1)], ..GROUND },
        Sign => TileDef { name: "sign", glyph: glyph('?', '¶', "🪧"), fg: Rgb(190, 150, 100), drops: Some(Item::Wood), cost: &[(Item::Wood, 1)], ..OBSTACLE },
        Torch => TileDef { name: "torch", glyph: glyph('i', '¡', "🔥"), fg: Rgb(255, 190, 80), drops: Some(Item::Wood), cost: &[(Item::Wood, 1), (Item::Fiber, 1)], light: 5, ..OBSTACLE },
        Chest => TileDef { name: "chest", glyph: glyph('$', '⊟', "📦"), fg: Rgb(170, 120, 60), drops: Some(Item::Wood), cost: &[(Item::Wood, 4)], ..OBSTACLE },
        Stump => TileDef { name: "stump", glyph: glyph('_', '∩', "∩ "), fg: Rgb(130, 95, 60), breaks_into: Some(Tile::Grass), regrow: Some((Tile::Tree, 600)), ..GROUND },
        PineStump => TileDef { name: "pine stump", glyph: glyph('-', '⊓', "⊓ "), fg: Rgb(100, 85, 60), breaks_into: Some(Tile::Grass), regrow: Some((Tile::Pine, 600)), ..GROUND },
        Bridge => TileDef { name: "bridge", glyph: glyph('H', '╪', "╪╪"), fg: Rgb(190, 140, 90), bg: Some(Rgb(16, 40, 90)), breaks_into: Some(Tile::Water), drops: Some(Item::Wood), cost: &[(Item::Wood, 2)], ..GROUND },
        Path => TileDef { name: "path", glyph: glyph(':', '░', "░░"), fg: Rgb(170, 165, 155), bg: Some(Rgb(60, 58, 55)), breaks_into: Some(Tile::Gravel), drops: Some(Item::Stone), cost: &[(Item::Stone, 1)], ..GROUND },
        Gate => TileDef { name: "gate", glyph: glyph('/', '╫', "╫─"), fg: Rgb(170, 120, 70), drops: Some(Item::Wood), cost: &[(Item::Wood, 2)], toggles_to: Some(Tile::OpenGate), ..OBSTACLE },
        OpenGate => TileDef { name: "open gate", glyph: glyph('\\', '╨', "╨ "), fg: Rgb(170, 120, 70), breaks_into: Some(Tile::Grass), drops: Some(Item::Wood), toggles_to: Some(Tile::Gate), ..GROUND },
        Bed => TileDef { name: "bed", glyph: glyph('b', 'Ш', "🛏"), fg: Rgb(200, 80, 80), drops: Some(Item::Wood), cost: &[(Item::Wood, 2), (Item::Fiber, 2)], ..OBSTACLE },
        Campfire => TileDef { name: "campfire", glyph: glyph('W', 'Ж', "ЖЖ"), fg: Rgb(255, 140, 50), drops: Some(Item::Stone), cost: &[(Item::Wood, 3), (Item::Stone, 2)], light: 8, ..OBSTACLE },
        Sprout => TileDef { name: "wheat sprout", glyph: glyph('t', 'ι', "🌱"), fg: Rgb(130, 200, 90), breaks_into: Some(Tile::Dirt), drops: Some(Item::Seed), cost: &[(Item::Seed, 1)], regrow: Some((Tile::Wheat, 600)), ..GROUND },
        Wheat => TileDef { name: "ripe wheat", glyph: glyph('Y', 'ψ', "🌾"), fg: Rgb(230, 200, 90), breaks_into: Some(Tile::Dirt), drops: Some(Item::Wheat), bonus: Some((Item::Seed, 1)), ..GROUND },
        Scarecrow => TileDef { name: "scarecrow", glyph: glyph('%', '‡', "‡‡"), fg: Rgb(210, 180, 90), drops: Some(Item::Wood), cost: &[(Item::Wood, 2), (Item::Wheat, 1)], ..OBSTACLE },
        Workbench => TileDef { name: "workbench", glyph: glyph('n', '╥', "╥╥"), fg: Rgb(180, 130, 80), drops: Some(Item::Wood), cost: &[(Item::Wood, 4), (Item::Stone, 2)], ..OBSTACLE },
        Stall => TileDef { name: "stall", glyph: glyph('S', '╦', "🏪"), fg: Rgb(230, 170, 80), bg: Some(Rgb(90, 45, 30)), breaks_into: None, light: 5, ..OBSTACLE },
        Hive => TileDef { name: "hive", glyph: glyph('B', '⌂', "⌂ "), fg: Rgb(190, 150, 90), drops: Some(Item::Wood), cost: &[(Item::Wood, 4), (Item::Flower, 1)], regrow: Some((Tile::HiveFull, 600)), ..OBSTACLE },
        HiveFull => TileDef { name: "full hive", glyph: glyph('8', '⌂', "🍯"), fg: Rgb(240, 185, 40), drops: Some(Item::Honey), ..OBSTACLE },
        Hole => TileDef { name: "hole", glyph: glyph('O', '◌', "◌ "), fg: Rgb(95, 65, 40), walkable: false, ..GROUND },
        Cauldron => TileDef { name: "cauldron", glyph: glyph('Q', '⊍', "⊍ "), fg: Rgb(110, 130, 155), drops: Some(Item::Iron), cost: &[(Item::Iron, 3), (Item::Stone, 2)], ..OBSTACLE },
        Sapling => TileDef { name: "sapling", glyph: glyph('y', 'ϒ', "ϒ "), fg: Rgb(90, 190, 90), breaks_into: Some(Tile::Grass), drops: Some(Item::Sapling), cost: &[(Item::Sapling, 1)], regrow: Some((Tile::Tree, 600)), ..GROUND },
        FishTrap => TileDef { name: "fish trap", glyph: glyph('x', '⊠', "⊠ "), fg: Rgb(180, 130, 75), bg: Some(Rgb(16, 40, 90)), walkable: false, breaks_into: Some(Tile::Water), drops: Some(Item::Wood), cost: &[(Item::Wood, 3), (Item::Fiber, 2)], regrow: Some((Tile::FishTrapFull, 300)), ..GROUND },
        FishTrapFull => TileDef { name: "full fish trap", glyph: glyph('X', '⊠', "🐟"), fg: Rgb(205, 215, 230), bg: Some(Rgb(16, 40, 90)), walkable: false, breaks_into: Some(Tile::Water), drops: Some(Item::Fish), ..GROUND },
    }
}
