//! Deck Wizard (Manafold-style goal sliders) for a finished deck.
//!
//! The player moves six sliders (Synergy, Theme, Ramp, Card draw, Removal,
//! Board wipes). Every card in the deck and every legal candidate gets a
//! score from those weights, and the wizard proposes one-for-one swaps that
//! raise the deck's score. It never breaks what the deck was built under:
//!
//! - the deck's play styles stay locked: no card a style's ruleset avoids or
//!   that works against the deck's plan comes in, and no cut takes a style
//!   below the number of pieces its ruleset needs;
//! - combo pieces the deck runs are never cut;
//! - the bracket holds: Game Changers stay under the bracket's limit, and
//!   no cEDH staples come into Brackets 1–4;
//! - with a budget set, no swap takes the deck over it (and while over,
//!   no swap adds cost);
//! - lands and commanders are left alone, so the mana base and size don't move.
//!
//! Pure scoring and selection; api.rs gathers the deck, EDHREC signals and
//! candidates.

use crate::{analysis::classify_card, budget, bracket::is_cedh_staple, data::Card, playstyle};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Slider positions, 0–100 each (50 is the middle).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Weights {
    #[serde(default = "mid")]
    pub synergy: f64,
    #[serde(default = "mid")]
    pub theme: f64,
    #[serde(default = "mid")]
    pub ramp: f64,
    #[serde(default = "mid")]
    pub draw: f64,
    #[serde(default = "mid")]
    pub removal: f64,
    #[serde(default = "mid")]
    pub wipes: f64,
}

fn mid() -> f64 {
    50.0
}

impl Default for Weights {
    fn default() -> Self {
        Self { synergy: 50.0, theme: 50.0, ramp: 50.0, draw: 50.0, removal: 50.0, wipes: 50.0 }
    }
}

impl Weights {
    fn unit(v: f64) -> f64 {
        (v / 100.0).clamp(0.0, 1.0)
    }
}

/// EDHREC numbers for one card with this commander.
#[derive(Debug, Clone, Copy, Default)]
pub struct Signal {
    /// EDHREC synergy, about -1..1.
    pub synergy: f64,
    /// Share of the commander's decks that run it, 0..1.
    pub inclusion: f64,
}

/// The four roles the sliders steer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Ramp,
    Draw,
    Removal,
    Wipes,
}

const ROLES: [Role; 4] = [Role::Ramp, Role::Draw, Role::Removal, Role::Wipes];

impl Role {
    fn label(self) -> &'static str {
        match self {
            Role::Ramp => "ramp",
            Role::Draw => "card draw",
            Role::Removal => "removal",
            Role::Wipes => "board wipes",
        }
    }

    fn weight(self, w: &Weights) -> f64 {
        Weights::unit(match self {
            Role::Ramp => w.ramp,
            Role::Draw => w.draw,
            Role::Removal => w.removal,
            Role::Wipes => w.wipes,
        })
    }

    /// How many the slider asks for: the slider runs from "few" to "lots".
    pub fn target(self, w: &Weights) -> u32 {
        let t = self.weight(w);
        let (lo, hi) = match self {
            Role::Ramp => (6.0, 16.0),
            Role::Draw => (6.0, 16.0),
            Role::Removal => (4.0, 14.0),
            Role::Wipes => (0.0, 6.0),
        };
        (lo + (hi - lo) * t).round() as u32
    }

    fn has(self, card: &Card) -> bool {
        let r = classify_card(card);
        match self {
            Role::Ramp => r.ramp,
            Role::Draw => r.draw,
            Role::Removal => r.removal || r.counter,
            Role::Wipes => r.wipe,
        }
    }
}

/// Everything the wizard needs about one deck.
pub struct WizardInput<'a> {
    pub commanders: &'a [Card],
    /// Main-deck cards (one entry per copy is fine; lands included).
    pub deck: &'a [Card],
    /// The deck's locked play styles.
    pub styles: &'a [String],
    /// EDHREC signals by lowercase card name.
    pub signals: &'a HashMap<String, Signal>,
    /// Legal cards not in the deck (already filtered to format and colours).
    pub candidates: &'a [Card],
    /// Lowercase names that must never be cut (combo pieces, requested cards).
    pub protected: &'a HashSet<String>,
    pub bracket: u8,
    /// Whole-deck budget, if any.
    pub budget: Option<f64>,
    /// Most swaps to propose.
    pub max_swaps: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct CardScore {
    pub name: String,
    /// Wizard score for the current sliders, 0–100.
    pub score: u32,
    /// EDHREC synergy in percent (Manafold's "+73 syn"), if EDHREC knows the card.
    pub synergy: Option<i32>,
    /// Share of this commander's decks that run it, percent.
    pub inclusion: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RoleCount {
    pub role: Role,
    pub label: &'static str,
    pub current: u32,
    pub target: u32,
    pub after: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Swap {
    pub cut: String,
    pub add: String,
    pub cut_score: u32,
    pub add_score: u32,
    pub add_synergy: Option<i32>,
    pub price_change: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WizardResult {
    pub weights: Weights,
    pub scores: Vec<CardScore>,
    pub roles: Vec<RoleCount>,
    pub swaps: Vec<Swap>,
    /// Best cards to add for these sliders that aren't already a swap.
    pub suggestions: Vec<CardScore>,
    pub price_before: f64,
    pub price_after: f64,
    pub budget: Option<f64>,
    /// Deck score now and after the swaps (average of nonland cards).
    pub deck_score_before: u32,
    pub deck_score_after: u32,
    /// Why some good cards were held back ("2 Game Changers over Bracket 3's limit").
    pub notes: Vec<String>,
}

fn is_land(card: &Card) -> bool {
    card.type_line.to_ascii_lowercase().contains("land")
}

/// Most Game Changers at this bracket (current official rules).
fn max_game_changers(bracket: u8) -> usize {
    if bracket == 0 {
        return 0;
    }
    crate::game_changers::rules(bracket).max_game_changers.unwrap_or(usize::MAX)
}

/// Most Permanent Fast Mana Game Changers at this bracket.
fn max_fast_mana_game_changers(bracket: u8) -> usize {
    if bracket == 0 {
        return 0;
    }
    crate::game_changers::rules(bracket).max_fast_mana_game_changers.unwrap_or(usize::MAX)
}

struct Scorer<'a> {
    w: Weights,
    signals: &'a HashMap<String, Signal>,
    profiles: Vec<std::sync::Arc<playstyle::Profile>>,
}

impl Scorer<'_> {
    fn signal(&self, card: &Card) -> Signal {
        self.signals.get(&card.name.to_lowercase()).copied().unwrap_or_default()
    }

    /// Share of the locked play styles this card is a piece of, 0..1.
    fn theme_fit(&self, card: &Card) -> f64 {
        if self.profiles.is_empty() {
            return 0.0;
        }
        let hits = self.profiles.iter().filter(|p| !playstyle::parts_of(p, card).is_empty()).count();
        hits as f64 / self.profiles.len() as f64
    }

    /// Static score 0..100 from the sliders (roles count at a flat rate here;
    /// the swap picker adds the "deck needs more of this" pull on top).
    fn score(&self, card: &Card) -> f64 {
        let s = self.signal(card);
        let syn = ((s.synergy + 0.1) / 0.6).clamp(0.0, 1.0);
        let pop = s.inclusion.clamp(0.0, 1.0);
        let ws = Weights::unit(self.w.synergy);
        let wt = Weights::unit(self.w.theme);
        let mut got = 0.35 * pop + ws * syn + wt * self.theme_fit(card);
        let mut most = 0.35 + ws + wt;
        for r in ROLES {
            let wr = r.weight(&self.w) * 0.6;
            most += wr;
            if r.has(card) {
                got += wr;
            }
        }
        if most <= 0.0 {
            return 0.0;
        }
        (got / most * 100.0).clamp(0.0, 100.0)
    }
}

/// Run the wizard.
pub fn run(input: &WizardInput, weights: Weights) -> WizardResult {
    let scorer = Scorer { w: weights, signals: input.signals, profiles: input.styles.iter().map(|s| playstyle::profile_for(s)).collect() };

    let mut deck: Vec<Card> = input.deck.to_vec();
    let price_before: f64 = input.commanders.iter().chain(deck.iter()).map(budget::price).sum();

    let count_role = |cards: &[Card], r: Role| cards.iter().filter(|c| !is_land(c) && r.has(c)).count() as u32;
    let current: Vec<u32> = ROLES.iter().map(|r| count_role(&deck, *r)).collect();
    let targets: Vec<u32> = ROLES.iter().map(|r| r.target(&weights)).collect();

    // Play-style pieces the deck has per component, and their limits.
    let comp_count = |cards: &[Card], pi: usize, ci: usize| -> u32 {
        let comp = &scorer.profiles[pi].components[ci];
        cards.iter().filter(|c| comp.matches(c)).count() as u32
    };

    let deck_score = |cards: &[Card]| -> u32 {
        let nonland: Vec<&Card> = cards.iter().filter(|c| !is_land(c)).collect();
        if nonland.is_empty() {
            return 0;
        }
        (nonland.iter().map(|c| scorer.score(c)).sum::<f64>() / nonland.len() as f64).round() as u32
    };
    let deck_score_before = deck_score(&deck);

    let mut notes = Vec::new();
    let max_gc = max_game_changers(input.bracket);
    let max_fast_gc = max_fast_mana_game_changers(input.bracket);
    let min_gc = match input.bracket {
        4 => 4,
        5 => 7,
        _ => 0,
    };
    let mut held_fast_gc = 0usize;

    // Candidates: nonland, not against any locked style or the deck's plan,
    // inside the bracket's hard lines, and priced when a budget is set.
    let deck_refs: Vec<&Card> = deck.iter().collect();
    let mut held_gc = 0usize;
    let mut held_cedh = 0usize;
    let mut pool: Vec<&Card> = Vec::new();
    for c in input.candidates {
        if is_land(c) || c.is_basic {
            continue;
        }
        if scorer.profiles.iter().any(|p| p.avoid_reason(c).is_some()) {
            continue;
        }
        if playstyle::nonbo_reason(c, input.commanders, &deck_refs, input.styles).is_some() {
            continue;
        }
        if input.bracket < 4 && is_cedh_staple(&c.name) {
            held_cedh += 1;
            continue;
        }
        if c.game_changer && max_gc == 0 {
            held_gc += 1;
            continue;
        }
        if crate::game_changers::is_fast_mana_game_changer(&c.name) && max_fast_gc == 0 {
            held_fast_gc += 1;
            continue;
        }
        if input.budget.is_some() && budget::known_price(c).is_none() {
            continue;
        }
        pool.push(c);
    }
    if held_cedh > 0 {
        notes.push(format!("Left out {held_cedh} cEDH staple{} to stay in Bracket {}.", if held_cedh == 1 { "" } else { "s" }, input.bracket));
    }
    if held_gc > 0 {
        notes.push(format!("Left out {held_gc} Game Changer{}: Bracket {} allows none.", if held_gc == 1 { "" } else { "s" }, input.bracket));
    }
    if held_fast_gc > 0 {
        notes.push(format!(
            "Left out {held_fast_gc} fast-mana Game Changer{}: Bracket {} ({}) allows none.",
            if held_fast_gc == 1 { "" } else { "s" },
            input.bracket,
            crate::game_changers::rules(input.bracket).name
        ));
    }
    let base: HashMap<String, f64> = pool.iter().map(|c| (c.name.clone(), scorer.score(c))).collect();
    pool.sort_by(|a, b| base[&b.name].total_cmp(&base[&a.name]));
    pool.truncate(250);

    let mut swaps = Vec::new();
    let mut used: HashSet<String> = HashSet::new();
    let mut cut_names: HashSet<String> = HashSet::new();
    let mut price_now = price_before;

    for _ in 0..input.max_swaps {
        let counts: Vec<u32> = ROLES.iter().map(|r| count_role(&deck, *r)).collect();
        let gc_now = deck.iter().filter(|c| c.game_changer).count();
        let fast_gc_now = deck.iter().filter(|c| crate::game_changers::is_fast_mana_game_changer(&c.name)).count();
        // Pull toward each role's target: needed roles are worth more,
        // surplus roles a little less.
        let pull = |card: &Card, adding: bool| -> f64 {
            let mut v = 0.0;
            for (i, r) in ROLES.iter().enumerate() {
                if !r.has(card) {
                    continue;
                }
                let w = r.weight(&weights);
                let (n, t) = (counts[i], targets[i]);
                if adding {
                    if n < t {
                        v += 35.0 * w.max(0.2);
                    } else if n > t {
                        v -= 12.0;
                    }
                } else if n <= t {
                    // Cutting would open (or widen) a gap.
                    v += 35.0 * w.max(0.2);
                } else {
                    v -= 12.0;
                }
            }
            v
        };

        // Cards that may go: nonland, unprotected, not a piece a style needs.
        let mut cuts: Vec<(usize, f64)> = deck
            .iter()
            .enumerate()
            .filter(|(_, c)| !is_land(c) && !c.is_basic)
            .filter(|(_, c)| !input.protected.contains(&c.name.to_lowercase()) && !used.contains(&c.name))
            .filter(|(_, c)| {
                scorer.profiles.iter().enumerate().all(|(pi, p)| {
                    p.components.iter().enumerate().all(|(ci, comp)| {
                        comp.max.is_some() || !comp.matches(c) || comp_count(&deck, pi, ci) > comp.min
                    })
                })
            })
            .map(|(i, c)| (i, scorer.score(c) + pull(c, false)))
            .collect();
        cuts.sort_by(|a, b| a.1.total_cmp(&b.1));
        cuts.truncate(25);

        let adds: Vec<(&Card, f64)> = pool
            .iter()
            .filter(|c| !used.contains(&c.name) && !cut_names.contains(&c.name))
            .filter(|c| {
                // Restrictions ("at most N") in a style stay respected.
                scorer.profiles.iter().enumerate().all(|(pi, p)| {
                    p.components.iter().enumerate().all(|(ci, comp)| match comp.max {
                        Some(m) => !comp.matches(c) || comp_count(&deck, pi, ci) < m,
                        None => true,
                    })
                })
            })
            .map(|c| (*c, base[&c.name] + pull(c, true)))
            .collect::<Vec<_>>();
        let mut adds = adds;
        adds.sort_by(|a, b| b.1.total_cmp(&a.1));
        adds.truncate(40);

        let mut best: Option<(usize, &Card, f64)> = None;
        for (add, av) in &adds {
            for (ci, cv) in &cuts {
                let cut = &deck[*ci];
                let gain = av - cv;
                if gain <= 8.0 || best.as_ref().is_some_and(|b| gain <= b.2) {
                    continue;
                }
                if add.game_changer && !cut.game_changer && gc_now >= max_gc {
                    continue;
                }
                // High-Power and Unlimited need their Game Changers: never
                // cut one below the bracket's floor (4 and 7).
                if cut.game_changer && !add.game_changer && gc_now <= min_gc {
                    continue;
                }
                let fast = |c: &Card| crate::game_changers::is_fast_mana_game_changer(&c.name);
                if fast(add) && !fast(cut) && fast_gc_now >= max_fast_gc {
                    continue;
                }
                if let Some(limit) = input.budget {
                    let after = price_now - budget::price(cut) + budget::price(add);
                    let over_now = price_now > limit;
                    if (over_now && after > price_now) || (!over_now && after > limit) {
                        continue;
                    }
                }
                best = Some((*ci, add, gain));
            }
        }
        let Some((ci, add, _)) = best else { break };
        let cut = deck[ci].clone();
        let mut why = Vec::new();
        for (i, r) in ROLES.iter().enumerate() {
            if r.has(add) && !r.has(&cut) && counts[i] < targets[i] {
                why.push(format!("more {} ({}/{})", r.label(), counts[i] + 1, targets[i]));
            }
            if r.has(&cut) && !r.has(add) && counts[i] > targets[i] {
                why.push(format!("less {} ({}/{})", r.label(), counts[i] - 1, targets[i]));
            }
        }
        let (sa, sc) = (scorer.signal(add), scorer.signal(&cut));
        if sa.synergy > sc.synergy + 0.1 {
            why.push(format!("synergy {:+.0} vs {:+.0}", sa.synergy * 100.0, sc.synergy * 100.0));
        }
        let fit_add = scorer.theme_fit(add);
        if fit_add > scorer.theme_fit(&cut) {
            why.push(format!("fits {}", input.styles.join(" + ")));
        }
        if why.is_empty() {
            why.push("better fit for your sliders".into());
        }
        let delta = budget::price(add) - budget::price(&cut);
        price_now += delta;
        swaps.push(Swap {
            cut: cut.name.clone(),
            add: add.name.clone(),
            cut_score: scorer.score(&cut).round() as u32,
            add_score: scorer.score(add).round() as u32,
            add_synergy: input.signals.get(&add.name.to_lowercase()).map(|s| (s.synergy * 100.0).round() as i32),
            price_change: (delta * 100.0).round() / 100.0,
            reason: why.join(", "),
        });
        used.insert(add.name.clone());
        cut_names.insert(cut.name.clone());
        deck[ci] = add.clone();
    }

    let after: Vec<u32> = ROLES.iter().map(|r| count_role(&deck, *r)).collect();
    let roles = ROLES
        .iter()
        .enumerate()
        .map(|(i, r)| RoleCount { role: *r, label: r.label(), current: current[i], target: targets[i], after: after[i] })
        .collect();

    let suggestions: Vec<CardScore> = pool
        .iter()
        .filter(|c| !used.contains(&c.name))
        .take(24)
        .map(|c| {
            let s = input.signals.get(&c.name.to_lowercase());
            CardScore {
                name: c.name.clone(),
                score: base[&c.name].round() as u32,
                synergy: s.map(|s| (s.synergy * 100.0).round() as i32),
                inclusion: s.map(|s| (s.inclusion * 100.0).round() as u32),
            }
        })
        .collect();

    let mut seen = HashSet::new();
    let scores = input
        .deck
        .iter()
        .chain(input.commanders.iter())
        .chain(pool.iter().copied())
        .filter(|c| seen.insert(c.name.clone()))
        .map(|c| {
            let s = input.signals.get(&c.name.to_lowercase());
            CardScore {
                name: c.name.clone(),
                score: scorer.score(c).round() as u32,
                synergy: s.map(|s| (s.synergy * 100.0).round() as i32),
                inclusion: s.map(|s| (s.inclusion * 100.0).round() as u32),
            }
        })
        .collect();

    WizardResult {
        weights,
        scores,
        roles,
        deck_score_after: deck_score(&deck),
        deck_score_before,
        swaps,
        suggestions,
        price_before: (price_before * 100.0).round() / 100.0,
        price_after: (price_now * 100.0).round() / 100.0,
        budget: input.budget,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, type_line: &str, text: &str) -> Card {
        Card { name: name.into(), type_line: type_line.into(), oracle_text: text.into(), price_usd: Some(1.0), ..Default::default() }
    }

    #[test]
    fn swaps_fill_the_role_the_slider_asks_for() {
        let mut deck: Vec<Card> = (0..30).map(|i| card(&format!("Bear {i}"), "Creature — Bear", "")).collect();
        deck.push(card("Forest", "Basic Land — Forest", ""));
        let candidates = vec![
            card("Rampant Growth", "Sorcery", "Search your library for a basic land card, put that card onto the battlefield tapped"),
            card("Cultivate", "Sorcery", "Search your library for up to two basic land cards, reveal those cards, put one onto the battlefield tapped"),
        ];
        let signals = HashMap::new();
        let protected = HashSet::new();
        let input = WizardInput {
            commanders: &[],
            deck: &deck,
            styles: &[],
            signals: &signals,
            candidates: &candidates,
            protected: &protected,
            bracket: 3,
            budget: None,
            max_swaps: 5,
        };
        let w = Weights { ramp: 100.0, ..Weights::default() };
        let out = run(&input, w);
        assert!(!out.swaps.is_empty(), "ramp at 100 should pull ramp in");
        assert!(out.swaps.iter().all(|s| s.cut.starts_with("Bear")), "lands are never cut");
        let ramp = out.roles.iter().find(|r| r.role == Role::Ramp).unwrap();
        assert!(ramp.after > ramp.current);
    }

    #[test]
    fn budget_and_game_changers_hold() {
        let deck: Vec<Card> = (0..10).map(|i| card(&format!("Bear {i}"), "Creature — Bear", "")).collect();
        let mut pricey = card("Pricey Ramp", "Artifact", "{T}: Add {C}{C}.");
        pricey.price_usd = Some(500.0);
        let mut gc = card("Mana Vault", "Artifact", "{T}: Add {C}{C}{C}.");
        gc.game_changer = true;
        let candidates = vec![pricey, gc];
        let signals = HashMap::new();
        let protected = HashSet::new();
        let input = WizardInput {
            commanders: &[],
            deck: &deck,
            styles: &[],
            signals: &signals,
            candidates: &candidates,
            protected: &protected,
            bracket: 2,
            budget: Some(50.0),
            max_swaps: 5,
        };
        let out = run(&input, Weights { ramp: 100.0, ..Weights::default() });
        assert!(out.swaps.is_empty(), "{:?}", out.swaps);
    }
}
