//! The rules review: the step the AI model's deck agent does, done by rules,
//! on every build.
//!
//! After the generator has a finished, validated list, the review looks for
//! the deck's biggest gaps and fixes them one swap at a time:
//!
//! - roles under this commander's targets (interaction, card draw, ramp,
//!   board wipes, protection, recursion, tutors), and ramp or draw piled far
//!   past them;
//! - core parts of the play style that are short (creatures to carry Auras,
//!   lords for a typal deck, payoffs);
//! - cards that do nothing in this deck ("dead cards"): a noncombat-damage
//!   doubler with almost no noncombat damage, a typal lord for a type the
//!   deck barely runs, an Equipment or Aura payoff without the Equipment or
//!   Auras, and stacks of 7+ mana spells;
//! - card quality (EDHREC play rate and synergy with this commander, the
//!   card's overall rank, fit with the play style and the commander).
//!
//! Each round it scores the top candidates to add against the weakest cards
//! that may go, and keeps the single best swap if it raises the deck's
//! score. Every swap goes through the same checks as the AI's
//! ([`crate::ai_agent::apply_swaps`]): legal, in colours, never a protected
//! card (commanders, requested cards, combo pieces), the bracket's Game
//! Changer limit, the budget, the play style's minimums, and nothing that
//! works against the deck. Lands are left alone. The generator checks the
//! bracket and combos again afterwards.
//!
//! The swap search uses a fast score (no goldfish games); the full test with
//! goldfish games runs on the list before and after, so the notes can say
//! what changed. Runs in milliseconds, with no model and no network.

use crate::{
    ai_agent::{AgentSetup, apply_swaps, evaluate_report},
    analysis::classify_card,
    data::Card,
    deck::ParsedDeck,
    playstyle,
};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

/// Most swaps one review makes.
pub const MAX_SWAPS: usize = 12;
/// Candidates to add and cards to cut tried each round.
const ADDS_PER_ROUND: usize = 60;
const CUTS_PER_ROUND: usize = 20;
/// A swap has to raise the fast score by at least this much.
const MIN_GAIN: f64 = 0.6;

/// What the review did.
#[derive(Debug, Clone, Default)]
pub struct ReviewOutcome {
    pub deck: Option<ParsedDeck>,
    /// (cut, added, why) per kept swap.
    pub changes: Vec<(String, String, String)>,
    pub score_before: f64,
    pub score_after: f64,
    /// Gaps still open after the review ("interaction 6/8").
    pub still_short: Vec<String>,
    pub dead_left: Vec<String>,
}

/// One deck's numbers for the fast score.
#[derive(Clone)]
struct Shape {
    roles: [u32; 7],
    /// Cards per play-style part: [style][part].
    comps: Vec<Vec<u32>>,
    mv_sum: f64,
    nonland: usize,
    style_short: Vec<(String, f64)>,
    theme: usize,
    gcs: usize,
    price: f64,
    avg_mv: f64,
    big_spells: usize,
    quality: f64,
    dead: Vec<(String, String)>,
    /// Cards counting toward each of the player's instruction rules.
    instr: Vec<u32>,
}

/// One card's share of a Shape, worked out once per card.
#[derive(Clone)]
struct Feat {
    roles: [bool; 7],
    parts: Vec<(usize, usize)>,
    theme: bool,
    gc: bool,
    price: f64,
    cmc: f64,
    quality: f64,
    instr: Vec<bool>,
}

fn feat(setup: &AgentSetup, profiles: &[std::sync::Arc<playstyle::Profile>], card: &Card) -> Feat {
    let parts = profiles
        .iter()
        .enumerate()
        .flat_map(|(pi, p)| p.components.iter().enumerate().filter(|(_, c)| c.matches(card)).map(move |(ci, _)| (pi, ci)))
        .collect();
    Feat {
        roles: role_flags(card),
        parts,
        theme: setup.theme_cards.contains(&card.name.to_ascii_lowercase()),
        gc: card.game_changer,
        price: crate::budget::price(card),
        cmc: card.cmc,
        quality: quality(setup, card),
        instr: setup.instructions.hits(card),
    }
}

/// The Shape after swapping `out` for `add` (nonland both), without
/// rechecking the other cards for dead-card patterns.
fn trial(s: &Shape, out: &Feat, add: &Feat, out_dead: bool, add_dead: bool) -> Shape {
    let mut t = s.clone();
    for i in 0..7 {
        t.roles[i] = t.roles[i] + add.roles[i] as u32 - out.roles[i] as u32;
    }
    for &(pi, ci) in &out.parts {
        t.comps[pi][ci] -= 1;
    }
    for &(pi, ci) in &add.parts {
        t.comps[pi][ci] += 1;
    }
    t.theme = t.theme + add.theme as usize - out.theme as usize;
    t.gcs = t.gcs + add.gc as usize - out.gc as usize;
    t.price += add.price - out.price;
    t.mv_sum += add.cmc - out.cmc;
    t.avg_mv = t.mv_sum / t.nonland.max(1) as f64;
    t.big_spells = t.big_spells + (add.cmc >= 7.0) as usize - (out.cmc >= 7.0) as usize;
    t.quality += add.quality - out.quality;
    for (i, c) in t.instr.iter_mut().enumerate() {
        *c = *c + add.instr[i] as u32 - out.instr[i] as u32;
    }
    let mut dead = t.dead.len() as i64 - out_dead as i64 + add_dead as i64;
    if dead < 0 {
        dead = 0;
    }
    t.dead.truncate(0);
    t.dead.extend((0..dead).map(|_| (String::new(), String::new())));
    t
}

const ROLE_NAMES: [&str; 7] = ["ramp", "card draw", "interaction", "board wipes", "protection", "recursion", "tutors"];
const ROLE_WEIGHT: [f64; 7] = [1.5, 1.5, 1.8, 1.0, 0.7, 0.5, 0.5];

fn role_flags(card: &Card) -> [bool; 7] {
    let r = classify_card(card);
    [r.ramp, r.draw, r.removal || r.counter, r.wipe, r.protection, r.recursion, r.tutor]
}

fn targets(setup: &AgentSetup) -> [u32; 7] {
    let t = &setup.role_targets;
    let or = |v: u32, d: u32| if v == 0 { d } else { v };
    [or(t.ramp, 10), or(t.draw, 10), or(t.interaction, 8), or(t.wipe, 1), or(t.protection, 2), or(t.recursion, 1), t.tutor]
}

fn is_land(card: &Card) -> bool {
    card.type_line.to_ascii_lowercase().contains("land")
}

/// 0..~3 quality for one card: this commander's EDHREC numbers, overall
/// rank, play-style and commander fit (from the generator's search rank).
fn quality(setup: &AgentSetup, card: &Card) -> f64 {
    setup.rank.get(&card.name.to_ascii_lowercase()).copied().unwrap_or(0) as f64 / 6_000.0
}

static NONCOMBAT_PAYOFF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"would deal noncombat damage|noncombat damage (to|dealt)").unwrap());
static NONCOMBAT_SOURCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"deals? (\d+|x|that much|damage equal)[^.]{0,30}damage|deals damage to (each|any|target)|damage to each opponent").unwrap()
});
static TYPAL_PAYOFF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:other |each )?([a-z]+?)s? (?:you control )?(?:get \+|have |gain )|\b([a-z]+) spells you cast cost|whenever (?:a|another) ([a-z]+) (?:you control )?(?:enters|dies|attacks)").unwrap()
});

static GEAR_PAYOFF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"whenever you cast an? (aura|equipment|vehicle)|(auras?|equipment|vehicles?) you control|for each (aura|equipment)|equipped creatures you control|enchanted creatures you control|(aura|equipment) (and|or) (aura|equipment) (spells|cards|you)").unwrap()
});

/// Subtypes on a card that are never creature types.
const NOT_CREATURE_TYPES: &[&str] = &[
    "creature", "token", "nontoken", "permanent", "spell", "card", "artifact", "enchantment", "land", "attacking", "blocking", "legendary", "other",
    "equipment", "aura", "vehicle", "saga", "class", "case", "room", "food", "treasure", "clue", "blood", "map", "powerstone", "gold", "shrine",
    "curse", "cartouche", "role", "rune", "background", "adventure", "sorcery", "instant", "lesson", "trap", "arcane", "omen", "attraction",
    "contraption", "fortification", "spacecraft", "planet", "incarnation",
];

/// Creature subtypes on a card (each face whose type line says Creature).
fn creature_subtypes(card: &Card) -> Vec<String> {
    card.type_line
        .to_ascii_lowercase()
        .split(" // ")
        .filter(|face| face.contains("creature"))
        .filter_map(|face| face.split_once('—').map(|(_, sub)| sub.to_string()))
        .flat_map(|sub| sub.split_whitespace().map(|w| w.to_string()).collect::<Vec<_>>())
        .filter(|w| !NOT_CREATURE_TYPES.contains(&w.as_str()))
        .collect()
}

/// Why `card` does little or nothing in this deck, if it's one of the
/// patterns the review knows.
fn dead_reason(card: &Card, deck: &[Card], commanders: &[Card]) -> Option<String> {
    let text = card.oracle_text.to_ascii_lowercase();
    let all = || deck.iter().chain(commanders.iter());
    if NONCOMBAT_PAYOFF.is_match(&text) {
        let sources = all()
            .filter(|c| c.name != card.name && NONCOMBAT_SOURCE.is_match(&c.oracle_text.to_ascii_lowercase()))
            .count();
        if sources < 6 {
            return Some(format!("doubles noncombat damage, and the deck has only {sources} card(s) that deal any"));
        }
    }
    // Equipment / Aura / Vehicle payoffs: counted over every one of those
    // types named in the payoff's sentence (Sram counts Auras, Equipment
    // and Vehicles).
    let ty = card.type_line.to_ascii_lowercase();
    if !ty.contains("equipment") && !ty.contains("aura") {
        if let Some(m) = GEAR_PAYOFF.find(&text) {
            let start = text[..m.start()].rfind(['.', '\n']).map(|i| i + 1).unwrap_or(0);
            let end = text[m.end()..].find(['.', '\n']).map(|i| m.end() + i).unwrap_or(text.len());
            let sentence = &text[start..end];
            let kinds: Vec<&str> = ["equipment", "aura", "vehicle"].into_iter().filter(|k| sentence.contains(k)).collect();
            let n = all().filter(|c| c.name != card.name && kinds.iter().any(|k| c.type_line.to_ascii_lowercase().contains(k))).count();
            if n < 6 {
                return Some(format!("rewards {}, and the deck has {n}", kinds.join(" and ")));
            }
        }
    }
    // Typal payoffs: "Other Goblins get +1/+1", "Dragon spells you cast cost
    // {1} less", "whenever another Elf enters". Only real creature subtypes
    // count: the words after the dash on a creature face, minus artifact and
    // enchantment subtypes (Lizard Blades is an "Equipment Lizard").
    for caps in TYPAL_PAYOFF.captures_iter(&text) {
        let Some(word) = caps.iter().skip(1).flatten().next().map(|m| m.as_str()) else { continue };
        if word.len() < 3 || NOT_CREATURE_TYPES.contains(&word) {
            continue;
        }
        let has_type = |c: &Card| creature_subtypes(c).iter().any(|w| w == word);
        if !all().any(|c| has_type(c)) && !has_type(card) {
            // Not a creature type anywhere in the deck: probably not a type word.
            continue;
        }
        let n = all().filter(|c| c.name != card.name && (has_type(c) || c.oracle_text.to_ascii_lowercase().contains("changeling"))).count();
        if n < 8 {
            return Some(format!("pays off {word}s, and the deck has {n}"));
        }
    }
    None
}

fn shape(setup: &AgentSetup, cards: &[Card]) -> Shape {
    let mut roles = [0u32; 7];
    let mut theme = 0;
    let mut gcs = 0;
    let mut price = 0.0;
    let mut mv = 0.0;
    let mut nonland = 0usize;
    let mut big = 0;
    let mut q = 0.0;
    for c in cards {
        price += crate::budget::price(c);
        if is_land(c) {
            continue;
        }
        for (i, on) in role_flags(c).into_iter().enumerate() {
            roles[i] += on as u32;
        }
        theme += setup.theme_cards.contains(&c.name.to_ascii_lowercase()) as usize;
        gcs += c.game_changer as usize;
        mv += c.cmc;
        nonland += 1;
        big += (c.cmc >= 7.0) as usize;
        q += quality(setup, c);
    }
    let profiles: Vec<_> = setup.themes.iter().map(|st| playstyle::profile_for(st)).collect();
    let comps: Vec<Vec<u32>> = profiles
        .iter()
        .map(|p| p.components.iter().map(|comp| cards.iter().chain(setup.commanders.iter()).filter(|c| comp.matches(c)).count() as u32).collect())
        .collect();
    let dead = cards
        .iter()
        .filter(|c| !is_land(c))
        .filter_map(|c| dead_reason(c, cards, setup.commanders).map(|why| (c.name.clone(), why)))
        .collect();
    let mut sh = Shape {
        roles,
        comps,
        mv_sum: mv,
        nonland,
        style_short: Vec::new(),
        theme,
        gcs,
        price,
        avg_mv: if nonland > 0 { mv / nonland as f64 } else { 0.0 },
        big_spells: big,
        quality: q,
        dead,
        instr: {
            let mut v = vec![0u32; setup.instructions.rules.len()];
            for c in cards.iter().filter(|c| !is_land(c)) {
                for (n, hit) in v.iter_mut().zip(setup.instructions.hits(c)) {
                    *n += hit as u32;
                }
            }
            v
        },
    };
    sh.style_short = style_short(setup, &sh);
    sh
}

/// Core play-style parts under their minimum, with how many are missing.
fn style_short(setup: &AgentSetup, s: &Shape) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    for (pi, style) in setup.themes.iter().enumerate() {
        let p = playstyle::profile_for(style);
        for (ci, comp) in p.components.iter().enumerate() {
            let have = s.comps.get(pi).and_then(|c| c.get(ci)).copied().unwrap_or(0);
            if comp.core && comp.max.is_none() && have < comp.min {
                out.push((format!("{} {}/{}", comp.label, have, comp.min), (comp.min - have) as f64));
            }
        }
    }
    out
}

/// Fast score: higher is better. Gaps cost the most; quality breaks ties.
fn fast_score(setup: &AgentSetup, s: &Shape) -> f64 {
    let t = targets(setup);
    let mut score = 0.0;
    for i in 0..7 {
        let (have, want) = (s.roles[i], t[i]);
        score -= want.saturating_sub(have) as f64 * ROLE_WEIGHT[i] * 2.0;
        // Ramp and draw piled well past the target crowd out the plan.
        if i <= 1 && have > want + 3 {
            score -= (have - want - 3) as f64 * 1.2;
        }
    }
    score -= s.style_short.iter().map(|(_, n)| n * 2.5).sum::<f64>();
    score -= setup.theme_min.saturating_sub(s.theme) as f64 * 4.0;
    score -= s.gcs.saturating_sub(setup.max_game_changers) as f64 * 10.0;
    if let Some(b) = setup.budget.total {
        score -= (s.price - b).max(0.0) / 5.0;
    }
    score -= (s.avg_mv - 3.3).max(0.0) * 10.0;
    score -= s.big_spells.saturating_sub(2) as f64 * 2.0;
    score -= s.dead.len() as f64 * 4.0;
    // The player's own instructions weigh the most.
    score -= setup.instructions.shortfall_counts(&s.instr) * 4.0;
    score + s.quality * 0.5
}

fn cards_of(setup: &AgentSetup, deck: &ParsedDeck) -> Vec<Card> {
    deck.main
        .iter()
        .filter(|e| !setup.commanders.iter().any(|c| c.name == e.name))
        .filter_map(|e| setup.db.get_card(&e.name).ok().flatten())
        .collect()
}

/// Run the review on `deck`. `progress(done, of, detail)` reports each swap.
pub fn run(setup: &AgentSetup, deck: &ParsedDeck, progress: &mut dyn FnMut(usize, usize, String)) -> anyhow::Result<ReviewOutcome> {
    let before_eval = evaluate_report(setup, deck)?;
    let mut current = deck.clone();
    let mut cards = cards_of(setup, &current);
    let mut s = shape(setup, &cards);
    let mut score = fast_score(setup, &s);
    let mut changes: Vec<(String, String, String)> = Vec::new();
    let mut tried_out: HashSet<String> = HashSet::new();
    let mut feats: HashMap<String, Feat> = HashMap::new();
    let t = targets(setup);

    // Candidates once, by quality; the per-round filter adds the gap pull.
    let in_deck = |cards: &[Card], name: &str| cards.iter().any(|c| c.name.eq_ignore_ascii_case(name));
    let mut pool: Vec<&Card> = setup.candidates.iter().copied().filter(|c| !is_land(c)).collect();
    pool.sort_by(|a, b| quality(setup, b).total_cmp(&quality(setup, a)));

    for round in 0..MAX_SWAPS {
        let flags_needed: Vec<bool> = (0..7).map(|i| s.roles[i] < t[i]).collect();
        let style_profiles: Vec<_> = setup.themes.iter().map(|st| playstyle::profile_for(st)).collect();
        let short_parts: Vec<(usize, usize)> = style_profiles
            .iter()
            .enumerate()
            .flat_map(|(pi, p)| {
                let cards = &cards;
                p.components.iter().enumerate().filter_map(move |(ci, comp)| {
                    let have = cards.iter().chain(setup.commanders.iter()).filter(|c| comp.matches(c)).count() as u32;
                    (comp.core && comp.max.is_none() && have < comp.min).then_some((pi, ci))
                })
            })
            .collect();
        let fills_gap = |c: &Card| {
            setup.instructions.helps(c, &cards)
                || role_flags(c).iter().zip(&flags_needed).any(|(on, need)| *on && *need)
                || short_parts.iter().any(|(pi, ci)| style_profiles[*pi].components[*ci].matches(c))
        };

        // Adds: cards that fill a gap first, then the best overall.
        let mut adds: Vec<&Card> = pool.iter().copied().filter(|c| !in_deck(&cards, &c.name) && fills_gap(c)).take(ADDS_PER_ROUND).collect();
        adds.extend(pool.iter().copied().filter(|c| !in_deck(&cards, &c.name) && !fills_gap(c)).take(ADDS_PER_ROUND / 2));

        // Cuts: dead cards first, then the lowest quality.
        let dead: HashSet<String> = s.dead.iter().map(|(n, _)| n.clone()).collect();
        let mut cuts: Vec<&Card> = cards
            .iter()
            .filter(|c| !is_land(c) && !setup.protected.contains(&c.name.to_ascii_lowercase()) && !tried_out.contains(&c.name))
            .collect();
        cuts.sort_by(|a, b| {
            (!dead.contains(&a.name)).cmp(&!dead.contains(&b.name)).then(quality(setup, a).total_cmp(&quality(setup, b)))
        });
        cuts.truncate(CUTS_PER_ROUND);

        let mut best: Option<(String, String, f64)> = None;
        let profiles: Vec<_> = setup.themes.iter().map(|st| playstyle::profile_for(st)).collect();
        let mut feat_of = |c: &Card| feats.entry(c.name.clone()).or_insert_with(|| feat(setup, &profiles, c)).clone();
        let add_feats: Vec<(&Card, Feat, bool)> = adds
            .iter()
            .map(|a| (*a, feat_of(a), dead_reason(a, &cards, setup.commanders).is_some()))
            .collect();
        for cut in &cuts {
            let out_feat = feat_of(cut);
            let out_dead = dead.contains(&cut.name);
            for (add, add_feat, add_dead) in &add_feats {
                if add.game_changer && !cut.game_changer && s.gcs >= setup.max_game_changers {
                    continue;
                }
                let mut t = trial(&s, &out_feat, add_feat, out_dead, *add_dead);
                t.style_short = style_short(setup, &t);
                let gain = fast_score(setup, &t) - score;
                if gain > MIN_GAIN && best.as_ref().is_none_or(|b| gain > b.2) {
                    best = Some((cut.name.clone(), add.name.clone(), gain));
                }
            }
        }
        let Some((out, add, _)) = best else { break };
        let (applied, rejected) = apply_swaps(setup, &mut current, std::slice::from_ref(&out), std::slice::from_ref(&add));
        if applied.is_empty() {
            // The full checks refused it (play-style minimum, budget…): don't
            // offer that cut again.
            let _ = rejected;
            tried_out.insert(out);
            continue;
        }
        let out_card = cards.iter().find(|c| c.name == out).cloned();
        let add_card = setup.db.get_card(&add).ok().flatten();
        cards = cards_of(setup, &current);
        let new_shape = shape(setup, &cards);
        let why = describe(setup, &s, &new_shape, out_card.as_ref(), add_card.as_ref(), &dead);
        progress(round + 1, MAX_SWAPS, format!("{out} → {add}: {why}"));
        changes.push((out, add, why));
        s = new_shape;
        score = fast_score(setup, &s);
    }

    let after_eval = evaluate_report(setup, &current)?;
    let still_short = (0..7)
        .filter(|&i| s.roles[i] < t[i])
        .map(|i| format!("{} {}/{}", ROLE_NAMES[i], s.roles[i], t[i]))
        .chain(s.style_short.iter().map(|(l, _)| l.clone()))
        .collect();
    Ok(ReviewOutcome {
        deck: (!changes.is_empty()).then_some(current),
        changes,
        score_before: before_eval,
        score_after: after_eval,
        still_short,
        dead_left: s.dead.iter().map(|(n, why)| format!("{n} ({why})")).collect(),
    })
}

/// A short reason for one swap: the gaps it closed, a dead card it removed,
/// or the quality step up.
fn describe(setup: &AgentSetup, before: &Shape, after: &Shape, out: Option<&Card>, add: Option<&Card>, dead: &HashSet<String>) -> String {
    let t = targets(setup);
    let mut why = Vec::new();
    for (i, r) in setup.instructions.rules.iter().enumerate() {
        if setup.instructions.rule_shortfall(i, after.instr[i]) < setup.instructions.rule_shortfall(i, before.instr[i]) {
            why.push(format!("your instruction \"{}\"", r.instruction));
        }
    }
    if let Some(out) = out {
        if dead.contains(&out.name) {
            if let Some((_, r)) = before.dead.iter().find(|(n, _)| *n == out.name) {
                why.push(format!("{} {r}", out.name));
            }
        }
    }
    for i in 0..7 {
        if after.roles[i] > before.roles[i] && before.roles[i] < t[i] {
            why.push(format!("{} {}/{}", ROLE_NAMES[i], after.roles[i], t[i]));
        }
    }
    let fixed: Vec<&String> = before
        .style_short
        .iter()
        .map(|(l, _)| l)
        .filter(|l| !after.style_short.iter().any(|(m, _)| m.split(' ').next() == l.split(' ').next() && m == *l))
        .collect();
    for l in fixed {
        why.push(format!("play style: {}", l.split(' ').take_while(|w| !w.contains('/')).collect::<Vec<_>>().join(" ")));
    }
    if why.is_empty() {
        if let (Some(o), Some(a)) = (out, add) {
            let (qo, qa) = (quality(setup, o), quality(setup, a));
            if qa > qo {
                why.push(format!("played more with this commander and fits the deck better ({:.1} vs {:.1})", qa, qo));
            }
        }
    }
    if why.is_empty() {
        why.push("better for the deck overall".into());
    }
    why.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, type_line: &str, text: &str) -> Card {
        Card { name: name.into(), type_line: type_line.into(), oracle_text: text.into(), ..Default::default() }
    }

    #[test]
    fn dead_cards_are_spotted() {
        let solphim = card("Solphim, Mayhem Dominus", "Legendary Creature — Phyrexian Horror", "If a source you control would deal noncombat damage to an opponent or a permanent an opponent controls, it deals double that damage instead.");
        let bolt = card("Lightning Bolt", "Instant", "Lightning Bolt deals 3 damage to any target.");
        let deck = vec![solphim.clone(), bolt];
        assert!(dead_reason(&solphim, &deck, &[]).is_some());

        let king = card("Goblin King", "Creature — Goblin", "Other Goblins get +1/+1 and have mountainwalk.");
        let few = vec![king.clone(), card("Goblin Guide", "Creature — Goblin", "Haste")];
        assert!(dead_reason(&king, &few, &[]).is_some());
        let mut many = few.clone();
        for i in 0..9 {
            many.push(card(&format!("Goblin {i}"), "Creature — Goblin", ""));
        }
        assert!(dead_reason(&king, &many, &[]).is_none());

        let anthem = card("Glorious Anthem", "Enchantment", "Creatures you control get +1/+1.");
        assert!(dead_reason(&anthem, &few, &[]).is_none(), "\"creatures\" isn't a creature type");

        let sram = card("Sram, Senior Edificer", "Legendary Creature — Dwarf Advisor", "Whenever you cast an Aura, Equipment, or Vehicle spell, draw a card.");
        assert!(dead_reason(&sram, &few, &[]).is_some(), "no Auras, Equipment or Vehicles at all");
        let mut kit = few.clone();
        for i in 0..3 {
            kit.push(card(&format!("Sword {i}"), "Artifact — Equipment", "Equipped creature gets +2/+2."));
            kit.push(card(&format!("Aura {i}"), "Enchantment — Aura", "Enchant creature"));
        }
        assert!(dead_reason(&sram, &kit, &[]).is_none(), "3 Equipment + 3 Auras is enough for Sram");

        // Puresteel Paladin in an Equipment deck that also runs an Equipment
        // creature (Lizard Blades): "Equipment" isn't a creature type.
        let puresteel = card("Puresteel Paladin", "Creature — Human Knight", "Whenever an Equipment you control enters, you may draw a card.\nMetalcraft — Equipment you control have equip {0} as long as you control three or more artifacts.");
        let mut gear = vec![puresteel.clone(), card("Lizard Blades", "Artifact Creature — Equipment Lizard", "Double strike\nEquipped creature has double strike.")];
        for i in 0..10 {
            gear.push(card(&format!("Sword {i}"), "Artifact — Equipment", "Equipped creature gets +2/+2."));
        }
        assert!(dead_reason(&puresteel, &gear, &[]).is_none());
        // An adventure's Sorcery half isn't a creature type.
        let dirgur = card("Dirgur Focusmage", "Creature — Orc Wizard // Sorcery — Adventure", "Whenever you cast a sorcery spell, scry 1. // Braingeyser: Target player draws X cards.");
        assert!(dead_reason(&dirgur, &[dirgur.clone()], &[]).is_none());
    }
}
