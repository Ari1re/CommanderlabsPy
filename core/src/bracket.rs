//! Commander Bracket estimate (the official 1–5 brackets, December 14, 2026
//! rules: see game_changers.rs).
//!
//! How it fits: [`estimate_bracket`] counts what the bracket rules care
//! about (Game Changers and how many are Permanent Fast Mana, extra-turn
//! cards, mass land denial, plus tutors and fast mana as softer signals) and
//! returns a [`BracketEstimate`] with the reasons. [`refine_with_combo_report`]
//! raises it for two-card combos Commander Spellbook finds (none allowed
//! below High-Power). Deck header, generator bracket lock and the agent all
//! use it.
//!
//! The estimate is the lowest bracket whose rules the deck fits:
//! - 1 Exhibition / 2 Battlecruiser: no Game Changers, no two-card combos, no
//!   mass land denial, at most one extra-turn card (1 vs 2 by tutor and fast
//!   mana density, since the difference is intent; tutors limit no bracket);
//! - 3 Clash: up to 3 Game Changers, none Permanent Fast Mana, same limits;
//! - 4 High-Power: up to 6 Game Changers, at most 3 Permanent Fast Mana; combos
//!   and extra turns fine; no mass land denial;
//! - 5 Unlimited: anything else.
//!
//! Things to work on:
//! - "Intent" can't be read from a list (a casual deck with one Game Changer);
//!   consider letting the player pin a bracket on a deck.

use crate::{
    analysis::classify_card,
    data::CardDb,
    deck::ParsedDeck,
    spellbook::ComboReport,
};
use anyhow::Result;

/// Cards whose place in Commander is competitive (cEDH) play: free/zero-mana
/// acceleration, Thassa's Oracle tutor-wins and storm engines. The generator
/// keeps these out of Brackets 1–3 unless the player asks for one by name;
/// High-Power (4) and Unlimited (5) may use them (High-Power still caps
/// Permanent Fast Mana Game Changers at 3). Banned cards are listed too so
/// old card data or another format's banlist can't let them back.
pub const CEDH_STAPLES: &[&str] = &[
    // Free / zero-mana acceleration
    "Mana Crypt",
    "Jeweled Lotus",
    "Dockside Extortionist",
    "Lion's Eye Diamond",
    "Chrome Mox",
    "Mox Diamond",
    "Mox Opal",
    "Mox Amber",
    "Lotus Petal",
    "Simian Spirit Guide",
    "Elvish Spirit Guide",
    "Gemstone Caverns",
    "Rite of Flame",
    "Cabal Ritual",
    "Culling the Weak",
    "Grim Monolith",
    // Tutor-into-win / compact cEDH win lines
    "Demonic Consultation",
    "Tainted Pact",
    "Doomsday",
    "Spoils of the Vault",
    "Ad Nauseam",
    "Final Fortune",
    // Free interaction that exists to win counter wars on turn 2
    "Pact of Negation",
    "Mental Misstep",
    "Mindbreak Trap",
    "Silence",
];

/// True for a card on the [`CEDH_STAPLES`] list (case-insensitive).
pub fn is_cedh_staple(name: &str) -> bool {
    CEDH_STAPLES.iter().any(|n| n.eq_ignore_ascii_case(name.trim()))
}

/// A deck's estimated bracket with what drove it: Game Changers found (and
/// the Permanent Fast Mana ones), fast mana, tutors, extra turns, mass land
/// denial, two-card combos, reasons in words and a confidence note.
#[derive(Debug, Clone, serde::Serialize)]
pub struct BracketEstimate {
    pub bracket: u8,
    pub label: String,
    pub game_changers: Vec<String>,
    /// Game Changers in the Permanent Fast Mana category (none at Clash, at
    /// most 3 at High-Power).
    pub fast_mana_game_changers: Vec<String>,
    pub fast_mana: u32,
    pub tutors: u32,
    pub extra_turn_cards: u32,
    pub mass_land_denial: u32,
    /// Complete combos Spellbook tags bracket 4+.
    pub ruthless_combos: usize,
    /// Complete two-card combos (none allowed below High-Power).
    pub two_card_combos: usize,
    pub reasons: Vec<String>,
    pub confidence_note: String,
}

impl BracketEstimate {
    /// "Bracket 3 — Clash".
    pub fn display_name(&self) -> String {
        format!("Bracket {} — {}", self.bracket, self.label)
    }
}

/// The lowest bracket whose rules allow these counts (December 14, 2026).
pub fn lowest_bracket(gc: usize, fast_mana_gc: usize, two_card_combos: usize, extra_turn_cards: u32, mass_land_denial: u32) -> u8 {
    for rules in &crate::game_changers::BRACKETS {
        let fits = rules.max_game_changers.is_none_or(|m| gc <= m)
            && rules.max_fast_mana_game_changers.is_none_or(|m| fast_mana_gc <= m)
            && (rules.two_card_combos || two_card_combos == 0)
            && (rules.multiple_extra_turns || extra_turn_cards <= 1)
            && (rules.mass_land_denial || mass_land_denial == 0);
        if fits {
            return rules.number;
        }
    }
    5
}

/// Estimate the bracket from the cards alone (combos come later via
/// `refine_with_combo_report`); see the module notes for the rules.
pub fn estimate_bracket(deck: &ParsedDeck, db: &CardDb) -> Result<BracketEstimate> {
    let mut game_changers = Vec::new();
    let mut fast_mana_game_changers = Vec::new();
    let mut fast_mana = 0u32;
    let mut tutors = 0u32;
    let mut extra_turn_cards = 0u32;
    let mut mass_land_denial = 0u32;

    for entry in deck.commanders.iter().chain(deck.main.iter()) {
        let Some(card) = db.get_card(&entry.name)? else {
            continue;
        };

        if card.game_changer {
            game_changers.push(card.name.clone());
            if crate::game_changers::is_fast_mana_game_changer(&card.name) {
                fast_mana_game_changers.push(card.name.clone());
            }
        }

        let roles = classify_card(&card);
        if roles.tutor {
            tutors += entry.quantity;
        }

        let oracle = card.oracle_text.to_ascii_lowercase();
        let ty = card.type_line.to_ascii_lowercase();

        let makes_mana = roles.ramp
            || oracle.contains("add {")
            || oracle.contains("add one mana")
            || oracle.contains("add two mana")
            || oracle.contains("add three mana");

        if !ty.contains("land") && card.cmc <= 1.0 && makes_mana {
            fast_mana += entry.quantity;
        }

        if oracle.contains("take an extra turn")
            || oracle.contains("takes an extra turn")
        {
            extra_turn_cards += entry.quantity;
        }

        if oracle.contains("destroy all lands")
            || oracle.contains("destroy each land")
            || oracle.contains("lands don't untap")
            || oracle.contains("lands do not untap")
            || oracle.contains("players can't untap more than")
        {
            mass_land_denial += entry.quantity;
        }
    }

    game_changers.sort();
    game_changers.dedup();
    fast_mana_game_changers.sort();
    fast_mana_game_changers.dedup();

    let gc = game_changers.len();
    let mut bracket = lowest_bracket(gc, fast_mana_game_changers.len(), 0, extra_turn_cards, mass_land_denial);
    // Within the rules, 1 and 2 differ by intent; tutor and fast mana
    // density are the visible signs. (Tutors no longer limit any bracket,
    // so they never push a deck past Battlecruiser.)
    if bracket == 1 && (tutors >= 2 || fast_mana >= 1) {
        bracket = 2;
    }

    let mut reasons = Vec::new();
    if gc > 0 {
        reasons.push(format!("{} Game Changer(s): {}", gc, game_changers.join(", ")));
    } else {
        reasons.push("No Game Changers.".to_string());
    }
    if !fast_mana_game_changers.is_empty() {
        reasons.push(format!(
            "{} Permanent Fast Mana Game Changer(s) ({}): none allowed at Clash, at most 3 at High-Power.",
            fast_mana_game_changers.len(),
            fast_mana_game_changers.join(", ")
        ));
    }
    if gc > 6 {
        reasons.push("More than 6 Game Changers: only Unlimited allows that.".into());
    }
    reasons.push(format!("{fast_mana} fast-mana card(s)."));
    reasons.push(format!("{tutors} tutor card(s)."));
    if extra_turn_cards > 1 {
        reasons.push(format!("{extra_turn_cards} extra-turn cards: more than one extra turn isn't allowed below High-Power."));
    } else if extra_turn_cards == 1 {
        reasons.push("1 extra-turn card.".into());
    }
    if mass_land_denial > 0 {
        reasons.push(format!("{mass_land_denial} mass land denial card(s): only Unlimited allows mass land denial."));
    }

    Ok(BracketEstimate {
        bracket,
        label: crate::game_changers::rules(bracket).name.to_string(),
        game_changers,
        fast_mana_game_changers,
        fast_mana,
        tutors,
        extra_turn_cards,
        mass_land_denial,
        ruthless_combos: 0,
        two_card_combos: 0,
        reasons,
        confidence_note: format!(
            "Bracket detection is an estimate, using the Commander Brackets rules of {}. The brackets describe expectations, and intent and the pregame conversation matter.",
            crate::game_changers::RULES_UPDATE
        ),
    })
}

/// Raise the estimate for complete combos Commander Spellbook found:
/// two-card combos aren't allowed below High-Power (4), so any complete
/// two-card combo makes the deck at least 4; combos Spellbook tags bracket
/// 4+ ("ruthless") do too. Never lowers it.
pub fn refine_with_combo_report(
    estimate: &mut BracketEstimate,
    report: &ComboReport,
) {
    let complete = report
        .variants
        .iter()
        .filter(|combo| !combo.almost)
        .collect::<Vec<_>>();

    let ruthless = complete
        .iter()
        .filter(|combo| combo.bracket.unwrap_or(0) >= 4)
        .count();
    let two_card = complete.iter().filter(|combo| combo.cards.len() == 2).count();

    estimate.ruthless_combos = ruthless;
    estimate.two_card_combos = two_card;

    if two_card > 0 && estimate.bracket < 4 {
        estimate.bracket = 4;
        estimate.reasons.push(format!(
            "{two_card} two-card combo(s) (Commander Spellbook): none are allowed below High-Power."
        ));
    } else if ruthless > 0 && estimate.bracket < 4 {
        estimate.bracket = 4;
        estimate.reasons.push(format!(
            "{ruthless} Commander Spellbook combo(s) are tagged for bracket 4+."
        ));
    }
    estimate.label = crate::game_changers::rules(estimate.bracket).name.to_string();

    // A deck in Unlimited with the signs of competitive play.
    let competitive_profile = ruthless >= 2
        && estimate.fast_mana >= 4
        && estimate.tutors >= 5
        && estimate.game_changers.len() >= 2;
    if estimate.bracket == 5 && competitive_profile {
        estimate.reasons.push(
            "Several fast combo lines plus competitive fast mana and tutor density: a cEDH-like profile.".to_string(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn december_2026_rules() {
        // gc, fast-mana gc, two-card combos, extra-turn cards, MLD
        assert_eq!(lowest_bracket(0, 0, 0, 0, 0), 1);
        assert_eq!(lowest_bracket(0, 0, 0, 1, 0), 1, "one extra turn is fine");
        assert_eq!(lowest_bracket(0, 0, 0, 2, 0), 4, "more than one extra turn");
        assert_eq!(lowest_bracket(3, 0, 0, 0, 0), 3);
        assert_eq!(lowest_bracket(1, 1, 0, 0, 0), 4, "any fast-mana Game Changer is past Clash");
        assert_eq!(lowest_bracket(0, 0, 1, 0, 0), 4, "two-card combo is past Clash");
        assert_eq!(lowest_bracket(6, 3, 2, 3, 0), 4);
        assert_eq!(lowest_bracket(7, 0, 0, 0, 0), 5);
        assert_eq!(lowest_bracket(4, 4, 0, 0, 0), 5);
        assert_eq!(lowest_bracket(0, 0, 0, 0, 1), 5, "mass land denial only at Unlimited");
    }
}
