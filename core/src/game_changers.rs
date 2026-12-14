//! The official Commander Game Changers list and bracket rules, built in.
//!
//! Commander Lab used to take the Game Changer flag only from Scryfall's
//! card data, so a list change only reached the app once Scryfall updated
//! and the player refreshed their cards. The list now lives here, with the
//! date of the Commander Format Panel update it matches, and it decides
//! which cards are Game Changers everywhere in the app (the card database
//! applies it when it reads a card). The same update's banlist changes are
//! applied to Commander legality here too.
//!
//! Current as of the **Commander Brackets Beta update of December 14, 2026**:
//! - Brackets renamed and reworked: 1 Exhibition, 2 Battlecruiser (was
//!   Core), 3 Clash (was Upgraded), 4 High-Power (new), 5 Unlimited (the old
//!   Brackets 4 and 5, cEDH included).
//! - Clash: up to 3 Game Changers, none of them Permanent Fast Mana, no
//!   two-card combos at any point. High-Power: up to 6 Game Changers, at most
//!   3 Permanent Fast Mana; combos and extra turns allowed. No mass land
//!   denial below Unlimited.
//! - Extra turns, Brackets 1–3: "Do you intend to take more than one
//!   additional turn?" must be no (simple version: one extra-turn card).
//! - Game Changers sorted into five categories.
//! - Added: Griselbrand and Sylvan Primordial (unbanned), Entomb, Demonic
//!   Consultation, Tainted Pact, Displacer Kitten, Mana Drain, Mox Opal, Mox
//!   Amber, Gemstone Caverns. Removed: Biorhythm, Coalition Victory,
//!   Consecrated Sphinx, Panoptic Mirror.
//!
//! Wizards' article names only a few cards per category (Ancient Tomb,
//! Chrome Mox, Mox Amber and Mox Opal as Permanent Fast Mana). The rest are
//! placed by the panel's definitions; [`CATEGORY_NOTE`] says so in the app.

use serde::Serialize;

/// The Commander Format Panel update this list and the bracket rules match.
pub const RULES_UPDATE: &str = "December 14, 2026";

/// Shown wherever categories appear.
pub const CATEGORY_NOTE: &str = "Wizards named example cards for each category; Commander Lab places the rest by the panel's definitions.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Category {
    /// Makes you hard to interact with, or hinders other players' games.
    Disruption,
    /// Searches your library; increases consistency.
    Tutors,
    /// A large advantage right away or by snowballing.
    ResourceAdvantage,
    /// Permanents that accelerate how much mana you have access to. Not
    /// allowed at Clash (Bracket 3); at most 3 at High-Power (Bracket 4).
    PermanentFastMana,
    /// Cards whose main job is to be part of a combo.
    ComboPieces,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Disruption => "Disruption",
            Category::Tutors => "Tutors",
            Category::ResourceAdvantage => "Resource Advantage",
            Category::PermanentFastMana => "Permanent Fast Mana",
            Category::ComboPieces => "Combo Pieces",
        }
    }
}

use Category::*;

/// The 59 Game Changers after the December 14, 2026 update.
pub const GAME_CHANGERS: &[(&str, Category)] = &[
    // Permanent Fast Mana (12)
    ("Ancient Tomb", PermanentFastMana),
    ("Chrome Mox", PermanentFastMana),
    ("Gaea's Cradle", PermanentFastMana),
    ("Gemstone Caverns", PermanentFastMana),
    ("Grim Monolith", PermanentFastMana),
    ("Lion's Eye Diamond", PermanentFastMana),
    ("Mana Vault", PermanentFastMana),
    ("Mishra's Workshop", PermanentFastMana),
    ("Mox Amber", PermanentFastMana),
    ("Mox Diamond", PermanentFastMana),
    ("Mox Opal", PermanentFastMana),
    ("Serra's Sanctum", PermanentFastMana),
    // Tutors (13)
    ("Crop Rotation", Tutors),
    ("Demonic Tutor", Tutors),
    ("Enlightened Tutor", Tutors),
    ("Entomb", Tutors),
    ("Gamble", Tutors),
    ("Gifts Ungiven", Tutors),
    ("Imperial Seal", Tutors),
    ("Intuition", Tutors),
    ("Mystical Tutor", Tutors),
    ("Natural Order", Tutors),
    ("Survival of the Fittest", Tutors),
    ("Vampiric Tutor", Tutors),
    ("Worldly Tutor", Tutors),
    // Resource Advantage (10)
    ("Bolas's Citadel", ResourceAdvantage),
    ("Field of the Dead", ResourceAdvantage),
    ("Griselbrand", ResourceAdvantage),
    ("Jeska's Will", ResourceAdvantage),
    ("Necropotence", ResourceAdvantage),
    ("Rhystic Study", ResourceAdvantage),
    ("Seedborn Muse", ResourceAdvantage),
    ("Smothering Tithe", ResourceAdvantage),
    ("Sylvan Primordial", ResourceAdvantage),
    ("The One Ring", ResourceAdvantage),
    // Disruption (18)
    ("Aura Shards", Disruption),
    ("Braids, Cabal Minion", Disruption),
    ("Cyclonic Rift", Disruption),
    ("Drannith Magistrate", Disruption),
    ("Farewell", Disruption),
    ("Fierce Guardianship", Disruption),
    ("Force of Will", Disruption),
    ("Glacial Chasm", Disruption),
    ("Grand Arbiter Augustin IV", Disruption),
    ("Humility", Disruption),
    ("Mana Drain", Disruption),
    ("Narset, Parter of Veils", Disruption),
    ("Notion Thief", Disruption),
    ("Opposition Agent", Disruption),
    ("Orcish Bowmasters", Disruption),
    ("Teferi's Protection", Disruption),
    ("Tergrid, God of Fright", Disruption),
    ("The Tabernacle at Pendrell Vale", Disruption),
    // Combo Pieces (6)
    ("Ad Nauseam", ComboPieces),
    ("Demonic Consultation", ComboPieces),
    ("Displacer Kitten", ComboPieces),
    ("Tainted Pact", ComboPieces),
    ("Thassa's Oracle", ComboPieces),
    ("Underworld Breach", ComboPieces),
];

/// Unbanned in Commander by this update (Scryfall data may still say banned).
pub const COMMANDER_UNBANNED: &[&str] = &["Griselbrand", "Sylvan Primordial"];

fn key(name: &str) -> String {
    // Match on the front face ("Tergrid, God of Fright // Tergrid's Lantern").
    name.split(" // ").next().unwrap_or(name).trim().to_ascii_lowercase()
}

/// The card's Game Changer category, if it's on the list.
pub fn category(name: &str) -> Option<Category> {
    let k = key(name);
    GAME_CHANGERS.iter().find(|(n, _)| n.to_ascii_lowercase() == k).map(|(_, c)| *c)
}

pub fn is_game_changer(name: &str) -> bool {
    category(name).is_some()
}

pub fn is_fast_mana_game_changer(name: &str) -> bool {
    category(name) == Some(PermanentFastMana)
}

/// Commander legality after this update's unbans.
pub fn commander_unbanned(name: &str) -> bool {
    let k = key(name);
    COMMANDER_UNBANNED.iter().any(|n| n.to_ascii_lowercase() == k)
}

/// One bracket's rules.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct BracketRules {
    pub number: u8,
    pub name: &'static str,
    /// Most Game Changers (None = no limit).
    pub max_game_changers: Option<usize>,
    /// Most Permanent Fast Mana Game Changers (None = no limit).
    pub max_fast_mana_game_changers: Option<usize>,
    pub two_card_combos: bool,
    /// More than one extra turn intended (more than one extra-turn card).
    pub multiple_extra_turns: bool,
    pub mass_land_denial: bool,
    /// About how many turns a game lasts.
    pub turns: &'static str,
    pub summary: &'static str,
}

pub const BRACKETS: [BracketRules; 5] = [
    BracketRules {
        number: 1,
        name: "Exhibition",
        max_game_changers: Some(0),
        max_fast_mana_game_changers: Some(0),
        two_card_combos: false,
        multiple_extra_turns: false,
        mass_land_denial: false,
        turns: "about 9",
        summary: "Theme first. No Game Changers, two-card combos, mass land denial or more than one extra turn.",
    },
    BracketRules {
        number: 2,
        name: "Battlecruiser",
        max_game_changers: Some(0),
        max_fast_mana_game_changers: Some(0),
        two_card_combos: false,
        multiple_extra_turns: false,
        mass_land_denial: false,
        turns: "about 8",
        summary: "Big casual games. No Game Changers, two-card combos, mass land denial or more than one extra turn.",
    },
    BracketRules {
        number: 3,
        name: "Clash",
        max_game_changers: Some(3),
        max_fast_mana_game_changers: Some(0),
        two_card_combos: false,
        multiple_extra_turns: false,
        mass_land_denial: false,
        turns: "about 7",
        summary: "Up to 3 Game Changers, none of them fast mana. No two-card combos at any point, no mass land denial, no more than one extra turn.",
    },
    BracketRules {
        number: 4,
        name: "High-Power",
        max_game_changers: Some(6),
        max_fast_mana_game_changers: Some(3),
        two_card_combos: true,
        multiple_extra_turns: true,
        mass_land_denial: false,
        turns: "about 5",
        summary: "Up to 6 Game Changers, at most 3 of them fast mana. Combos and extra turns allowed; no mass land denial.",
    },
    BracketRules {
        number: 5,
        name: "Unlimited",
        max_game_changers: None,
        max_fast_mana_game_changers: None,
        two_card_combos: true,
        multiple_extra_turns: true,
        mass_land_denial: true,
        turns: "as few as the deck can manage",
        summary: "No restrictions beyond the banned list. Includes cEDH.",
    },
];

/// Rules for bracket `n` (clamped to 1–5).
pub fn rules(n: u8) -> &'static BracketRules {
    &BRACKETS[(n.clamp(1, 5) - 1) as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_matches_the_update() {
        assert_eq!(GAME_CHANGERS.len(), 59);
        for added in ["Entomb", "Griselbrand", "Sylvan Primordial", "Demonic Consultation", "Tainted Pact", "Displacer Kitten", "Mana Drain", "Mox Opal", "Mox Amber", "Gemstone Caverns"] {
            assert!(is_game_changer(added), "{added}");
        }
        for removed in ["Biorhythm", "Coalition Victory", "Consecrated Sphinx", "Panoptic Mirror", "Sol Ring"] {
            assert!(!is_game_changer(removed), "{removed}");
        }
        for fm in ["Ancient Tomb", "Chrome Mox", "Mox Amber", "Mox Opal"] {
            assert!(is_fast_mana_game_changer(fm), "Wizards' own examples: {fm}");
        }
        assert!(!is_fast_mana_game_changer("Jeska's Will"), "not a permanent");
        assert!(is_game_changer("Tergrid, God of Fright // Tergrid's Lantern"));
        let mut names: Vec<_> = GAME_CHANGERS.iter().map(|(n, _)| *n).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 59, "no duplicates");
        assert!(commander_unbanned("Griselbrand"));
        assert_eq!(rules(3).name, "Clash");
        assert_eq!(rules(4).max_game_changers, Some(6));
    }
}
