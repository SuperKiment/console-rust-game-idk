use super::{Glyph, Rgb, content_table, glyph};

#[derive(Debug, Clone, Copy)]
pub struct ItemDef {
    pub name: &'static str,
    pub glyph: Glyph,
    pub fg: Rgb,
    /// PV retirés par un lancer, 0 = inoffensif.
    pub damage: u8,
    /// PV rendus quand on le mange, 0 = pas comestible.
    pub heal: u8,
    /// PV retirés de chaque coup reçu tant qu'il est dans le sac, 0 = aucune protection.
    pub armor: u8,
    /// Rayon éclairé la nuit autour de son porteur, qui n'est plus une proie ; 0 = n'éclaire pas.
    pub light: u8,
}

content_table! {
    /// Kind of an item. Discriminants are the wire/save format: append new rows at the end.
    Item: ItemDef => ITEMS {
        Wood => ItemDef { name: "wood", glyph: glyph('=', '≡', "🪵"), fg: Rgb(150, 110, 70), damage: 1, heal: 0, armor: 0, light: 0 },
        Stone => ItemDef { name: "stone", glyph: glyph('o', '●', "🪨"), fg: Rgb(160, 150, 140), damage: 2, heal: 0, armor: 0, light: 0 },
        Fiber => ItemDef { name: "fiber", glyph: glyph('%', '§', "🌾"), fg: Rgb(110, 180, 80), damage: 0, heal: 0, armor: 0, light: 0 },
        Flower => ItemDef { name: "flower", glyph: glyph('*', '✿', "🌼"), fg: Rgb(235, 200, 90), damage: 0, heal: 0, armor: 0, light: 0 },
        Berry => ItemDef { name: "berry", glyph: glyph(':', '•', "🫐"), fg: Rgb(200, 60, 90), damage: 0, heal: 1, armor: 0, light: 0 },
        Mushroom => ItemDef { name: "mushroom", glyph: glyph('?', 'τ', "🍄"), fg: Rgb(200, 160, 120), damage: 0, heal: 1, armor: 0, light: 0 },
        Fish => ItemDef { name: "fish", glyph: glyph('>', '∝', "🐟"), fg: Rgb(120, 170, 220), damage: 0, heal: 1, armor: 0, light: 0 },
        Seed => ItemDef { name: "seed", glyph: glyph('.', '∵', "∵ "), fg: Rgb(190, 170, 90), damage: 0, heal: 0, armor: 0, light: 0 },
        Wheat => ItemDef { name: "wheat", glyph: glyph('Y', 'ψ', "ψψ"), fg: Rgb(230, 200, 90), damage: 0, heal: 0, armor: 0, light: 0 },
        Bread => ItemDef { name: "bread", glyph: glyph('D', '◗', "🍞"), fg: Rgb(210, 160, 90), damage: 0, heal: 5, armor: 0, light: 0 },
        GrilledFish => ItemDef { name: "grilled-fish", glyph: glyph('<', '∞', "🍣"), fg: Rgb(220, 140, 80), damage: 0, heal: 4, armor: 0, light: 0 },
        Milk => ItemDef { name: "milk", glyph: glyph('u', '∪', "🥛"), fg: Rgb(240, 240, 230), damage: 0, heal: 2, armor: 0, light: 0 },
        Egg => ItemDef { name: "egg", glyph: glyph('0', '⬯', "🥚"), fg: Rgb(245, 225, 190), damage: 0, heal: 1, armor: 0, light: 0 },
        FriedEgg => ItemDef { name: "fried-egg", glyph: glyph('9', '◉', "🍳"), fg: Rgb(250, 215, 90), damage: 0, heal: 3, armor: 0, light: 0 },
        Cake => ItemDef { name: "cake", glyph: glyph('&', '▣', "🍰"), fg: Rgb(245, 200, 210), damage: 0, heal: 10, armor: 0, light: 0 },
        Axe => ItemDef { name: "axe", glyph: glyph('7', '¬', "🪓"), fg: Rgb(180, 180, 190), damage: 0, heal: 0, armor: 0, light: 0 },
        Pickaxe => ItemDef { name: "pickaxe", glyph: glyph('^', '⊤', "⊤ "), fg: Rgb(150, 160, 175), damage: 0, heal: 0, armor: 0, light: 0 },
        Iron => ItemDef { name: "iron", glyph: glyph('I', '▬', "▬▬"), fg: Rgb(200, 205, 215), damage: 0, heal: 0, armor: 0, light: 0 },
        Shield => ItemDef { name: "shield", glyph: glyph(')', '◊', "◊ "), fg: Rgb(120, 150, 200), damage: 0, heal: 0, armor: 1, light: 0 },
        Lantern => ItemDef { name: "lantern", glyph: glyph('!', '¤', "🏮"), fg: Rgb(255, 200, 90), damage: 0, heal: 0, armor: 0, light: 10 },
        Boat => ItemDef { name: "boat", glyph: glyph('U', '⌣', "🛶"), fg: Rgb(170, 120, 70), damage: 0, heal: 0, armor: 0, light: 0 },
        Relic => ItemDef { name: "relic", glyph: glyph('8', '◈', "🏺"), fg: Rgb(190, 140, 220), damage: 0, heal: 0, armor: 0, light: 0 },
        Amulet => ItemDef { name: "amulet", glyph: glyph('"', '◇', "📿"), fg: Rgb(90, 220, 180), damage: 0, heal: 0, armor: 0, light: 0 },
        Honey => ItemDef { name: "honey", glyph: glyph('H', '◆', "🍯"), fg: Rgb(240, 185, 40), damage: 0, heal: 4, armor: 0, light: 0 },
        Saddle => ItemDef { name: "saddle", glyph: glyph('n', '∏', "∏ "), fg: Rgb(170, 100, 50), damage: 0, heal: 0, armor: 0, light: 0 },
        Shovel => ItemDef { name: "shovel", glyph: glyph('T', '⊥', "⊥ "), fg: Rgb(165, 170, 180), damage: 0, heal: 0, armor: 0, light: 0 },
        Map => ItemDef { name: "map", glyph: glyph('M', '⌑', "📜"), fg: Rgb(225, 205, 150), damage: 0, heal: 0, armor: 0, light: 0 },
        Bow => ItemDef { name: "bow", glyph: glyph('}', '⊃', "🏹"), fg: Rgb(165, 115, 65), damage: 0, heal: 0, armor: 0, light: 0 },
        Arrow => ItemDef { name: "arrow", glyph: glyph('/', '↗', "↗ "), fg: Rgb(205, 190, 160), damage: 3, heal: 0, armor: 0, light: 0 },
        Stoneplate => ItemDef { name: "stoneplate", glyph: glyph('[', '▨', "▨ "), fg: Rgb(150, 150, 155), damage: 0, heal: 0, armor: 2, light: 0 },
        SpeedPotion => ItemDef { name: "speed-potion", glyph: glyph('s', '↯', "↯ "), fg: Rgb(240, 215, 80), damage: 0, heal: 0, armor: 0, light: 0 },
        StrengthPotion => ItemDef { name: "strength-potion", glyph: glyph('+', '✚', "✚ "), fg: Rgb(220, 70, 60), damage: 0, heal: 0, armor: 0, light: 0 },
        StealthPotion => ItemDef { name: "stealth-potion", glyph: glyph('~', '◐', "◐ "), fg: Rgb(155, 100, 210), damage: 0, heal: 0, armor: 0, light: 0 },
        Sapling => ItemDef { name: "sapling", glyph: glyph('t', 'ϒ', "ϒ "), fg: Rgb(90, 190, 90), damage: 0, heal: 0, armor: 0, light: 0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::TILES;

    #[test]
    fn dropping_tiles_are_breakable() {
        for t in TILES {
            if t.drops.is_some() {
                assert!(t.breaks_into.is_some(), "{} a un drop mais ne se casse pas", t.name);
            }
        }
    }

    #[test]
    fn tool_tiles_have_a_drop() {
        for t in TILES {
            if t.tool.is_some() {
                assert!(t.drops.is_some(), "{} a un outil mais pas de drop", t.name);
            }
        }
    }

    #[test]
    fn buildable_tiles_are_breakable() {
        for t in TILES {
            if !t.cost.is_empty() {
                assert!(t.breaks_into.is_some(), "{} se construit mais ne se casse pas", t.name);
            }
        }
    }

    #[test]
    fn planks_are_walkable_and_buildable() {
        let def = crate::content::Tile::Planks.def();
        assert!(def.walkable);
        assert_eq!(def.cost, &[(Item::Wood, 1)]);
        assert_eq!(def.drops, Some(Item::Wood));
    }

    #[test]
    fn fence_blocks_and_is_buildable() {
        let def = crate::content::Tile::Fence.def();
        assert!(!def.walkable);
        assert!(!def.cost.is_empty());
    }

    #[test]
    fn flowers_drop_flower() {
        let def = crate::content::Tile::Flowers.def();
        assert_eq!(def.drops, Some(Item::Flower));
        assert_eq!(def.cost, &[(Item::Flower, 1)], "une fleur se replante");
        assert!(def.walkable, "les fleurs restent marchables");
    }

    #[test]
    fn berry_bush_drops_berry_and_empties() {
        use crate::content::Tile;
        let def = Tile::BerryBush.def();
        assert_eq!(def.drops, Some(Item::Berry));
        assert_eq!(def.breaks_into, Some(Tile::BushEmpty));
        assert_eq!(Tile::BushEmpty.def().drops, None);
    }

    #[test]
    fn mushroom_drops_mushroom_and_is_walkable() {
        let def = crate::content::Tile::Mushroom.def();
        assert_eq!(def.drops, Some(Item::Mushroom));
        assert_eq!(def.cost, &[(Item::Mushroom, 1)], "un champignon se replante");
        assert!(def.walkable, "les champignons restent marchables");
    }

    #[test]
    fn only_arrow_stone_and_wood_hurt_when_thrown() {
        for item in Item::ALL {
            let damage = match item {
                Item::Arrow => 3,
                Item::Stone => 2,
                Item::Wood => 1,
                _ => 0,
            };
            assert_eq!(item.def().damage, damage, "{}", item.def().name);
        }
    }

    #[test]
    fn only_the_shield_and_the_stoneplate_protect() {
        for item in Item::ALL {
            let armor = match item {
                Item::Shield => 1,
                Item::Stoneplate => 2,
                _ => 0,
            };
            assert_eq!(item.def().armor, armor, "{}", item.def().name);
        }
    }

    #[test]
    fn only_the_lantern_is_a_carried_light() {
        for item in Item::ALL {
            let light = if matches!(item, Item::Lantern) { 10 } else { 0 };
            assert_eq!(item.def().light, light, "{}", item.def().name);
        }
    }

    #[test]
    fn tool_bonus_requires_a_tool_and_valid_odds() {
        for t in TILES {
            if let Some((_, n)) = t.tool_bonus {
                assert!(t.tool.is_some(), "{} a un tool_bonus mais pas d'outil", t.name);
                assert!(n >= 1, "{} : tool_bonus à 1 chance sur 0", t.name);
            }
        }
    }

    #[test]
    fn food_heals_and_the_rest_does_not() {
        for item in Item::ALL {
            let heal = match item {
                Item::Berry | Item::Mushroom | Item::Fish | Item::Egg => 1,
                Item::Milk => 2,
                Item::FriedEgg => 3,
                Item::Cake => 10,
                Item::Bread => 5,
                Item::GrilledFish | Item::Honey => 4,
                _ => 0,
            };
            assert_eq!(item.def().heal, heal, "{}", item.def().name);
        }
    }

    #[test]
    fn item_names_are_unique() {
        for (i, a) in ITEMS.iter().enumerate() {
            assert!(!a.name.is_empty(), "objet sans nom : {:?}", a.glyph);
            assert!(ITEMS[i + 1..].iter().all(|b| b.name != a.name), "nom d'objet en double : {}", a.name);
        }
    }

    #[test]
    fn sprout_is_planted_with_a_seed_and_grows_into_wheat() {
        use crate::content::Tile;
        let def = Tile::Sprout.def();
        assert!(def.walkable);
        assert_eq!(def.breaks_into, Some(Tile::Dirt));
        assert_eq!(def.cost, &[(Item::Seed, 1)]);
        assert_eq!(def.drops, Some(Item::Seed), "une pousse arrachée rend sa graine");
        assert_eq!(def.regrow, Some((Tile::Wheat, 600)));
    }

    #[test]
    fn ripe_wheat_drops_wheat_and_always_a_seed() {
        use crate::content::Tile;
        let def = Tile::Wheat.def();
        assert!(def.walkable);
        assert_eq!(def.breaks_into, Some(Tile::Dirt));
        assert_eq!(def.drops, Some(Item::Wheat));
        assert_eq!(def.bonus, Some((Item::Seed, 1)));
    }

    #[test]
    fn a_tree_sometimes_gives_a_sapling_that_grows_into_a_tree() {
        use crate::content::Tile;
        assert_eq!(Tile::Tree.def().bonus, Some((Item::Sapling, 4)));
        let def = Tile::Sapling.def();
        assert!(def.walkable);
        assert_eq!(def.breaks_into, Some(Tile::Grass));
        assert_eq!((def.cost, def.drops), (&[(Item::Sapling, 1)][..], Some(Item::Sapling)));
        assert_eq!(def.regrow, Some((Tile::Tree, 600)));
    }

    #[test]
    fn tall_grass_sometimes_gives_a_seed() {
        assert_eq!(crate::content::Tile::TallGrass.def().bonus, Some((Item::Seed, 3)));
    }

    #[test]
    fn bonus_tiles_are_breakable_with_valid_odds() {
        for t in TILES {
            if let Some((_, n)) = t.bonus {
                assert!(t.breaks_into.is_some(), "{} a un bonus mais ne se casse pas", t.name);
                assert!(n >= 1, "{} : bonus à 1 chance sur 0", t.name);
            }
        }
    }
}
