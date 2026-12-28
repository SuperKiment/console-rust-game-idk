use super::{Glyph, Item, Rgb, content_table, glyph};

/// Behaviour parameters shared by every animal. Combining them gives distinct personalities
/// without writing new AI code.
#[derive(Debug, Clone, Copy)]
pub struct Ai {
    /// Milliseconds between two steps.
    pub step_ms: u32,
    /// Probability of standing still on a given step.
    pub idle: f32,
    /// Runs away from players closer than this (0 = never flees).
    pub flee_radius: i32,
    /// Walks toward players closer than this (0 = indifferent).
    pub curious_radius: i32,
    /// Petting it makes it follow the player (the owner petting again toggles follow / stay; `/release` frees it).
    pub tameable: bool,
    /// Apprivoisable seulement pendant qu'il est nourri : la caresse le fait alors suivre comme `tameable`.
    pub tame_fed: bool,
    /// Probability per step of making an ambient sound.
    pub sound_chance: f32,
    /// Peut entrer sur l'eau peu profonde (`Tile::Water`).
    pub swims: bool,
    /// Mange le blé mûr sur lequel il marche (animal sans maître).
    pub grazes: bool,
    /// Points de vie retirés par une morsure (0 = ne mord pas).
    pub bite: u8,
    /// La nuit, chasse les joueurs dans le noir à cette distance ou moins (animal sans maître ; 0 = jamais).
    pub hunt_radius: i32,
    /// Apprivoisé, fait détaler les chasseurs proches.
    pub guards: bool,
    /// Points de vie d'un adversaire destructible (0 = animal, on ne le détruit pas). Un adversaire chasse de
    /// jour comme de nuit, dans la lumière et malgré une lanterne ; un chien ne l'effraie pas.
    pub hp: u8,
    /// Rayon de sa frappe, qui touche alors tous les joueurs proches (0 = sa seule proie). Un adversaire qui
    /// frappe en zone regagne des PV quand il n'a pas de proie.
    pub slam: i32,
    /// Peut porter un cavalier.
    pub rideable: bool,
}

const AI: Ai = Ai {
    step_ms: 900,
    idle: 0.6,
    flee_radius: 0,
    curious_radius: 0,
    tameable: false,
    tame_fed: false,
    sound_chance: 0.01,
    swims: false,
    grazes: false,
    bite: 0,
    hunt_radius: 0,
    guards: false,
    hp: 0,
    slam: 0,
    rideable: false,
};

/// Ce qu'un animal donne avec `x` face à lui, puis de nouveau après un délai côté serveur.
#[derive(Debug, Clone, Copy)]
pub struct Shear {
    pub item: Item,
    /// Action réussie, à la suite de « You ».
    pub done: &'static str,
    /// Message pendant le délai.
    pub wait: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct SpeciesDef {
    pub name: &'static str,
    pub glyph: Glyph,
    pub fg: Rgb,
    pub ai: Ai,
    /// Ambient sounds, picked at random.
    pub sounds: &'static [&'static str],
    /// Reactions to being petted, picked at random.
    pub pet: &'static [&'static str],
    /// Objet qui le nourrit (interact avec l'objet dans le sac). `None` : ne mange rien.
    pub food: Option<Item>,
    /// Ce qu'il donne avec `x` (tonte, traite, œuf). `None` : rien.
    pub shear: Option<Shear>,
    /// Ce que ses débris donnent à chaque joueur proche quand on détruit cet adversaire (`Ai::hp`).
    pub loot: &'static [(Item, u16)],
}

content_table! {
    /// Animal species. Discriminants are the wire/save format: append new rows at the end.
    Species: SpeciesDef => SPECIES {
        Cow => SpeciesDef {
            name: "cow", glyph: glyph('C', 'C', "🐄"), fg: Rgb(230, 220, 210),
            ai: Ai { step_ms: 1400, idle: 0.7, grazes: true, ..AI },
            sounds: &["Moo.", "Mooo!"],
            pet: &["The cow looks at you, chewing slowly.", "The cow lets out a happy moo."],
            food: Some(Item::Flower),
            shear: Some(Shear {
                item: Item::Milk,
                done: "milk the cow",
                wait: "The cow has no milk yet.",
            }),
            loot: &[],
        },
        Dog => SpeciesDef {
            name: "dog", glyph: glyph('d', 'd', "🐕"), fg: Rgb(205, 150, 90),
            ai: Ai { step_ms: 300, idle: 0.3, curious_radius: 6, tameable: true, sound_chance: 0.02, guards: true, ..AI },
            sounds: &["Woof!", "Arf arf!"],
            pet: &["The dog wags its tail.", "The dog licks your hand."],
            food: Some(Item::Berry),
            shear: None,
            loot: &[],
        },
        Sheep => SpeciesDef {
            name: "sheep", glyph: glyph('s', 's', "🐑"), fg: Rgb(240, 240, 240),
            ai: Ai { step_ms: 1100, idle: 0.6, grazes: true, ..AI },
            sounds: &["Baa.", "Baaa!"],
            pet: &["The sheep's wool is soft and warm.", "The sheep bleats contentedly."],
            food: Some(Item::Flower),
            shear: Some(Shear {
                item: Item::Fiber,
                done: "shear the sheep",
                wait: "The sheep's wool has not grown back yet.",
            }),
            loot: &[],
        },
        Chicken => SpeciesDef {
            name: "chicken", glyph: glyph('c', 'c', "🐔"), fg: Rgb(250, 230, 160),
            ai: Ai { step_ms: 450, idle: 0.5, flee_radius: 2, sound_chance: 0.02, grazes: true, ..AI },
            sounds: &["Cluck.", "Bok bok!"],
            pet: &["The chicken pecks at your fingers.", "The chicken flaps away indignantly."],
            food: Some(Item::Berry),
            shear: Some(Shear {
                item: Item::Egg,
                done: "take an egg from the chicken",
                wait: "The chicken has no egg yet.",
            }),
            loot: &[],
        },
        Rabbit => SpeciesDef {
            name: "rabbit", glyph: glyph('r', 'r', "🐇"), fg: Rgb(200, 180, 160),
            ai: Ai { step_ms: 250, idle: 0.6, flee_radius: 5, sound_chance: 0.0, grazes: true, ..AI },
            sounds: &[],
            pet: &["The rabbit twitches its nose.", "The rabbit freezes, then relaxes."],
            food: Some(Item::Flower),
            shear: None,
            loot: &[],
        },
        Cat => SpeciesDef {
            name: "cat", glyph: glyph('f', 'f', "🐈"), fg: Rgb(220, 170, 110),
            ai: Ai { step_ms: 500, idle: 0.7, curious_radius: 3, tameable: true, sound_chance: 0.01, ..AI },
            sounds: &["Meow.", "Mrrp?"],
            pet: &["The cat purrs.", "The cat rubs against your leg."],
            food: Some(Item::Fish),
            shear: None,
            loot: &[],
        },
        Pig => SpeciesDef {
            name: "pig", glyph: glyph('p', 'p', "🐖"), fg: Rgb(240, 160, 170),
            ai: Ai { step_ms: 1200, idle: 0.6, sound_chance: 0.015, ..AI },
            sounds: &["Oink.", "Snort!"],
            pet: &["The pig snuffles happily.", "The pig rolls over for a belly rub."],
            food: Some(Item::Mushroom),
            shear: None,
            loot: &[],
        },
        Duck => SpeciesDef {
            name: "duck", glyph: glyph('u', 'u', "🦆"), fg: Rgb(120, 180, 90),
            ai: Ai { step_ms: 600, idle: 0.5, flee_radius: 2, sound_chance: 0.02, swims: true, ..AI },
            sounds: &["Quack.", "Quack quack!"],
            pet: &["The duck waddles around you.", "The duck quacks and shakes its feathers."],
            food: Some(Item::Berry),
            shear: None,
            loot: &[],
        },
        Goat => SpeciesDef {
            name: "goat", glyph: glyph('g', 'g', "🐐"), fg: Rgb(190, 180, 165),
            ai: Ai { step_ms: 400, idle: 0.5, flee_radius: 3, sound_chance: 0.01, grazes: true, ..AI },
            sounds: &["Maaa.", "Meh-eh-eh!"],
            pet: &["The goat nibbles at your sleeve.", "The goat butts your hand gently."],
            food: Some(Item::Fiber),
            shear: None,
            loot: &[],
        },
        Fox => SpeciesDef {
            name: "fox", glyph: glyph('v', 'v', "🦊"), fg: Rgb(225, 120, 50),
            ai: Ai { step_ms: 300, idle: 0.5, flee_radius: 6, sound_chance: 0.005, ..AI },
            sounds: &["Yip!", "Ack-ack-ack!"],
            pet: &["The fox sniffs your hand warily.", "The fox lets you touch it, then darts back."],
            food: Some(Item::Berry),
            shear: None,
            loot: &[],
        },
        Lizard => SpeciesDef {
            name: "lizard", glyph: glyph('l', 'l', "🦎"), fg: Rgb(170, 190, 90),
            ai: Ai { step_ms: 250, idle: 0.7, flee_radius: 4, sound_chance: 0.005, ..AI },
            sounds: &["Tss.", "Tsss-tsk!"],
            pet: &["The lizard freezes, then lets you stroke its back.", "The lizard flicks its tongue at you."],
            food: Some(Item::Fiber),
            shear: None,
            loot: &[],
        },
        Wolf => SpeciesDef {
            name: "wolf", glyph: glyph('w', 'w', "🐺"), fg: Rgb(150, 155, 165),
            ai: Ai { step_ms: 350, idle: 0.4, flee_radius: 4, sound_chance: 0.01, bite: 2, hunt_radius: 16, tame_fed: true, guards: true, ..AI },
            sounds: &["Awooo!", "Grrr."],
            pet: &["The wolf sniffs your hand and growls softly.", "The wolf lets you touch its fur, watching you."],
            food: Some(Item::Fish),
            shear: None,
            loot: &[],
        },
        Guardian => SpeciesDef {
            name: "guardian", glyph: glyph('G', 'Ω', "🗿"), fg: Rgb(170, 175, 165),
            ai: Ai { step_ms: 400, idle: 1.0, sound_chance: 0.0, bite: 3, hunt_radius: 8, hp: 16, ..AI },
            sounds: &[],
            pet: &["The guardian does not even look at you."],
            food: None,
            shear: None,
            loot: &[(Item::Iron, 2), (Item::Relic, 1)],
        },
        Horse => SpeciesDef {
            name: "horse", glyph: glyph('h', 'h', "🐎"), fg: Rgb(160, 100, 60),
            ai: Ai { step_ms: 350, idle: 0.6, flee_radius: 5, tame_fed: true, grazes: true, rideable: true, ..AI },
            sounds: &["Neigh!", "Pfrrt."],
            pet: &["The horse nuzzles your shoulder.", "The horse swishes its tail."],
            food: Some(Item::Wheat),
            shear: None,
            loot: &[],
        },
        Colossus => SpeciesDef {
            name: "colossus", glyph: glyph('K', 'Φ', "👹"), fg: Rgb(115, 115, 125),
            ai: Ai { step_ms: 700, idle: 1.0, sound_chance: 0.0, bite: 4, hunt_radius: 10, hp: 60, slam: 2, ..AI },
            sounds: &[],
            pet: &["The colossus does not notice you."],
            food: None,
            shear: None,
            loot: &[(Item::Stoneplate, 1), (Item::Relic, 3)],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::PLAYER_GLYPH;
    use std::collections::HashSet;

    #[test]
    fn species_ascii_glyphs_are_unique() {
        let mut seen = HashSet::new();
        for g in SPECIES.iter().map(|s| s.glyph).chain([PLAYER_GLYPH]) {
            assert!(seen.insert(g.ascii), "glyphe ASCII en double : {:?}", g.ascii);
        }
    }

    #[test]
    fn every_species_food_is_obtainable() {
        use crate::content::Tile;
        for s in SPECIES.iter() {
            let Some(food) = s.food else { continue };
            // Le poisson ne tombe d'aucune tuile : il se pêche face à l'eau (serveur, `e`).
            let fished = food == crate::content::Item::Fish;
            assert!(
                fished || Tile::ALL.iter().any(|t| t.def().drops == Some(food)),
                "nourriture introuvable pour {} : {food:?}",
                s.name,
            );
        }
    }

    #[test]
    fn only_farm_animals_give_an_item_with_x() {
        use crate::content::Item;
        for (species, def) in Species::ALL.iter().map(|s| (*s, s.def())) {
            let item = match species {
                Species::Sheep => Some(Item::Fiber),
                Species::Cow => Some(Item::Milk),
                Species::Chicken => Some(Item::Egg),
                _ => None,
            };
            assert_eq!(def.shear.map(|s| s.item), item, "{}", def.name);
        }
    }

    #[test]
    fn only_foes_leave_loot() {
        for s in SPECIES.iter() {
            assert_eq!(s.ai.hp > 0, !s.loot.is_empty(), "{}", s.name);
        }
    }

    #[test]
    fn species_sounds_are_short_cries() {
        // `ai.rs` formate « The {name} goes "{sound}" » : un son doit être un cri court.
        for s in SPECIES.iter() {
            for sound in s.sounds {
                assert!(sound.chars().count() <= 20, "{} : son trop long {sound:?}", s.name);
                assert!(!sound.to_lowercase().contains(s.name), "{} : son contient le nom {sound:?}", s.name);
            }
        }
    }
}
