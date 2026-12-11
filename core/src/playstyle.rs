//! The play style test: does a deck actually *play* as the play style the
//! player asked for, not just contain cards with the right words on them?
//!
//! How it fits: every play style has a [`Profile`]: the parts the strategy
//! needs to function (a Prison deck needs lock pieces, ways to break their
//! symmetry, protection for them and a way to win; an Aristocrats deck needs
//! sacrifice outlets, fodder and death payoffs…), with a minimum count for
//! each and which parts are *core* (the engine doesn't run without them).
//! [`test_playstyles`] then:
//! 1. counts each part (the commander counts too);
//! 2. finds nonbos: cards that shut off the deck's own engine (Cursed Totem
//!    with a commander whose ability is activated, Rest in Peace in a deck
//!    that recurs creatures, Torpor Orb in an enter-the-battlefield deck…);
//! 3. plays practice games and records how often every core part is in play
//!    (seen and castable with the mana the deck has made) by turn 4 and 6;
//! 4. turns that into a 0–100 score and a verdict.
//!
//! The generator uses it while picking (cards that fill a missing part get a
//! bonus, nonbos are kept out), the AI deck agent sees it in every test, and
//! the build notes show the final result. A style without its own profile
//! gets one built from the style's rules-text matcher (`oracle_search.rs`),
//! so every play style is tested.
//!
//! Things to work on:
//! - Patterns are rules-text regexes; a card the wording misses doesn't
//!   count. Scryfall Tagger tags would be a better source where present.
//! - The practice games use a simple mana model (lands, then cheap ramp);
//!   they don't play the cards' effects.

use crate::{
    analysis::classify_card,
    data::Card,
    oracle_search::ThemeMatcher,
};
use rand::{rngs::StdRng, seq::SliceRandom, SeedableRng};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The rulesets for EDHREC's play style tags, from `core/data/playstyles.json`
/// (written by `scripts/playstyles.py`; edit them there).
static RULESETS: std::sync::LazyLock<Vec<StyleDef>> = std::sync::LazyLock::new(|| {
    #[derive(Deserialize)]
    struct File {
        styles: Vec<StyleDef>,
    }
    serde_json::from_str::<File>(include_str!("../data/playstyles.json"))
        .expect("core/data/playstyles.json is valid")
        .styles
});

#[derive(Debug, Clone, Deserialize)]
struct StyleDef {
    name: String,
    #[serde(default)]
    aliases: Vec<String>,
    plan: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    curve_max: Option<f64>,
    parts: Vec<PartDef>,
    #[serde(default)]
    avoid: Vec<AvoidDef>,
}

#[derive(Debug, Clone, Deserialize)]
struct PartDef {
    key: String,
    label: String,
    min: u32,
    core: bool,
    #[serde(default)]
    max: Option<u32>,
    any: Vec<AltDef>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct AltDef {
    #[serde(default)]
    text: Vec<String>,
    #[serde(default)]
    types: Vec<String>,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    cost: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
    min_mv: Option<f64>,
    max_mv: Option<f64>,
    parity: Option<String>,
    #[serde(default)]
    multicolor: bool,
    theme: Option<String>,
    #[serde(default)]
    finisher: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct AvoidDef {
    #[serde(default)]
    text: Vec<String>,
    #[serde(default)]
    types: Vec<String>,
    why: String,
}

/// One way a card can fill a part: every field given must match.
struct Alt {
    text: Vec<Regex>,
    types: Vec<String>,
    keywords: Vec<String>,
    cost: Vec<Regex>,
    exclude: Vec<Regex>,
    min_mv: Option<f64>,
    max_mv: Option<f64>,
    parity: Option<bool>,
    multicolor: bool,
    theme: Option<ThemeMatcher>,
    finisher: bool,
    typal: Option<String>,
}

impl Alt {
    fn from_def(d: &AltDef) -> Self {
        Alt {
            text: res(&d.text.iter().map(String::as_str).collect::<Vec<_>>()),
            types: d.types.iter().map(|t| t.to_ascii_lowercase()).collect(),
            keywords: d.keywords.iter().map(|k| k.to_ascii_lowercase()).collect(),
            cost: res(&d.cost.iter().map(String::as_str).collect::<Vec<_>>()),
            exclude: res(&d.exclude.iter().map(String::as_str).collect::<Vec<_>>()),
            min_mv: d.min_mv,
            max_mv: d.max_mv,
            parity: d.parity.as_deref().map(|p| p == "odd"),
            multicolor: d.multicolor,
            theme: d.theme.as_deref().map(ThemeMatcher::new),
            finisher: d.finisher,
            typal: None,
        }
    }

    fn empty() -> Self {
        Alt::from_def(&AltDef::default())
    }

    fn matches(&self, card: &Card, text: &str, type_line: &str) -> bool {
        if !self.text.is_empty() && !self.text.iter().any(|r| r.is_match(text)) {
            return false;
        }
        if !self.types.is_empty() && !self.types.iter().any(|t| type_line.contains(t.as_str())) {
            return false;
        }
        if !self.keywords.is_empty() {
            let kw = card.keywords.to_ascii_lowercase();
            if !self.keywords.iter().any(|k| kw.contains(k.as_str())) {
                return false;
            }
        }
        if !self.cost.is_empty() && !self.cost.iter().any(|r| r.is_match(&card.mana_cost)) {
            return false;
        }
        if self.exclude.iter().any(|r| r.is_match(text)) {
            return false;
        }
        if self.min_mv.is_some_and(|m| card.cmc < m) || self.max_mv.is_some_and(|m| card.cmc > m) {
            return false;
        }
        if let Some(odd) = self.parity {
            if ((card.cmc as i64) % 2 == 1) != odd {
                return false;
            }
        }
        if self.multicolor && card.color_identity.chars().filter(|c| c.is_ascii_alphabetic()).count() < 2 {
            return false;
        }
        if let Some(m) = &self.theme {
            if !m.matches(card) {
                return false;
            }
        }
        if self.finisher {
            let big = type_line.contains("creature") && card.cmc >= 6.0;
            if !big && !FINISHER.iter().any(|r| r.is_match(text)) {
                return false;
            }
        }
        if let Some(kind) = &self.typal {
            let typed = (type_line.contains("creature") || type_line.contains("kindred") || type_line.contains("tribal"))
                && (type_line.contains(kind.as_str()) || type_line.contains(&format!("{kind}s")));
            if !typed && !text.contains(&format!("{kind}s you control")) && !text.contains("changeling") {
                return false;
            }
        }
        true
    }
}

/// One part a play style needs.
pub struct Component {
    pub key: String,
    pub label: String,
    /// How many the deck should have.
    pub min: u32,
    /// A restriction: the deck should have at most this many.
    pub max: Option<u32>,
    /// The engine doesn't run without at least one in play.
    pub core: bool,
    any: Vec<Alt>,
}

impl Component {
    pub fn matches(&self, card: &Card) -> bool {
        let text = format!("{}\n{}", card.type_line, card.oracle_text).to_ascii_lowercase();
        let type_line = card.type_line.to_ascii_lowercase();
        self.any.iter().any(|a| a.matches(card, &text, &type_line))
    }
}

/// What a play style needs.
pub struct Profile {
    pub style: String,
    pub components: Vec<Component>,
    /// How the style wins.
    pub plan: String,
    /// How to build it (the AI reads this).
    pub notes: String,
    /// Average mana value of nonland cards should stay at or under this.
    pub curve_max: Option<f64>,
    /// Cards that work against this style, and why.
    avoid: Vec<(Vec<Regex>, Vec<String>, String)>,
    /// Built from the tag's name, not a written ruleset.
    pub generated: bool,
}

impl Profile {
    /// Why `card` works against this style, if it does.
    pub fn avoid_reason(&self, card: &Card) -> Option<String> {
        let text = format!("{}\n{}", card.type_line, card.oracle_text).to_ascii_lowercase();
        let type_line = card.type_line.to_ascii_lowercase();
        self.avoid
            .iter()
            .find(|(rx, types, _)| {
                (rx.is_empty() || rx.iter().any(|r| r.is_match(&text))) && (types.is_empty() || types.iter().any(|t| type_line.contains(t.as_str())))
            })
            .map(|(_, _, why)| format!("{} {why}", card.name))
    }

    /// The ruleset in words, for the AI's briefing.
    pub fn brief(&self) -> String {
        let needs: Vec<String> = self
            .components
            .iter()
            .filter(|c| c.max.is_none())
            .map(|c| format!("{} {}+{}", c.label, c.min, if c.core { " (core)" } else { "" }))
            .collect();
        let limits: Vec<String> = self
            .components
            .iter()
            .filter_map(|c| c.max.map(|m| format!("{}: at most {m}", c.label)))
            .collect();
        let mut out = format!("{} — wins by: {}. Needs: {}.", self.style, self.plan, if needs.is_empty() { "-".into() } else { needs.join(", ") });
        if !limits.is_empty() {
            out.push_str(&format!(" Restrictions: {}.", limits.join("; ")));
        }
        if let Some(c) = self.curve_max {
            out.push_str(&format!(" Keep the average mana value of nonland cards at or under {c:.1}."));
        }
        if !self.avoid.is_empty() {
            out.push_str(&format!(" Avoid cards that {}.", self.avoid.iter().map(|a| a.2.as_str()).collect::<Vec<_>>().join("; ")));
        }
        if !self.notes.is_empty() {
            out.push_str(&format!(" How to build it: {}", self.notes));
        }
        out
    }
}

fn res(patterns: &[&str]) -> Vec<Regex> {
    patterns.iter().filter_map(|p| Regex::new(&format!("(?i){p}")).ok()).collect()
}

static FINISHER: std::sync::LazyLock<Vec<Regex>> = std::sync::LazyLock::new(|| {
    res(&[
        r"you win the game",
        r"each opponent loses (\d+|x|that much) life",
        r"loses life equal to",
        r"double the damage|deals double",
        r"extra combat",
        r"creatures you control get \+\d+/\+\d+ (and gain|until end of turn)",
        r"each opponent mills|mills? (that many|half)",
        r"infect|toxic \d",
    ])
});

fn finisher_part(min: u32) -> Component {
    Component { key: "wincons".into(), label: "ways to win".into(), min, max: None, core: false, any: vec![Alt { finisher: true, ..Alt::empty() }] }
}

/// Every play style with a written ruleset (names, then aliases).
pub fn ruleset_names() -> Vec<String> {
    RULESETS.iter().map(|s| s.name.clone()).collect()
}

/// Built profiles by lowercase style name: building one compiles dozens of
/// patterns, and the picker asks for the same few styles thousands of times.
static PROFILES: std::sync::LazyLock<std::sync::Mutex<HashMap<String, std::sync::Arc<Profile>>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

/// The profile for one play style (built once, then shared): its written
/// ruleset (by name or alias), a typal profile for a creature type, or one
/// built from the tag's name (EDHREC mechanic tags like "Earthbending").
pub fn profile_for(style: &str) -> std::sync::Arc<Profile> {
    let key = style.trim().to_ascii_lowercase();
    if let Some(p) = PROFILES.lock().ok().and_then(|m| m.get(&key).cloned()) {
        return p;
    }
    let built = std::sync::Arc::new(build_profile(style));
    if let Ok(mut m) = PROFILES.lock() {
        m.insert(key, built.clone());
    }
    built
}

fn build_profile(style: &str) -> Profile {
    let wanted = style.trim();
    let key = wanted.to_ascii_lowercase();
    if let Some(def) = RULESETS
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(&key) || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(&key)))
    {
        return Profile {
            style: wanted.to_string(),
            components: def
                .parts
                .iter()
                .map(|p| Component {
                    key: p.key.clone(),
                    label: p.label.clone(),
                    min: p.min,
                    max: p.max,
                    core: p.core,
                    any: p.any.iter().map(Alt::from_def).collect(),
                })
                .collect(),
            plan: def.plan.clone(),
            notes: def.notes.clone(),
            curve_max: def.curve_max,
            avoid: def
                .avoid
                .iter()
                .map(|a| (res(&a.text.iter().map(String::as_str).collect::<Vec<_>>()), a.types.iter().map(|t| t.to_ascii_lowercase()).collect(), a.why.clone()))
                .collect(),
            generated: false,
        };
    }
    // Typal: a creature type ("Goblins", "Elves", "Zombies"), also as EDHREC
    // names it ("Goblin Typal", "Elf Tribal", "Kindred Zombies").
    let bare = key
        .trim_end_matches(" typal")
        .trim_end_matches(" tribal")
        .trim_end_matches(" kindred")
        .trim_start_matches("kindred ")
        .trim_start_matches("typal ")
        .trim_start_matches("tribal ")
        .trim();
    let kind = crate::oracle_search::singular(bare);
    if crate::oracle_search::CREATURE_TYPES.contains(&kind.as_str()) {
        let lords = res(&[
            &format!(r"\b{kind}s?\b[^.]{{0,30}}(you control )?(get|have)"),
            &format!(r"other {kind}"),
            &format!(r"whenever (a|another) {kind}"),
            &format!(r"for each {kind}"),
        ]);
        return Profile {
            style: wanted.to_string(),
            components: vec![
                Component { key: "creatures".into(), label: "creatures of the type".into(), min: 25, max: None, core: true, any: vec![Alt { typal: Some(kind.clone()), ..Alt::empty() }] },
                Component { key: "lords".into(), label: "typal payoffs".into(), min: 6, max: None, core: true, any: vec![Alt { text: lords, ..Alt::empty() }] },
                finisher_part(2),
            ],
            plan: "flood the board with the type and pump it".into(),
            notes: format!("25+ {kind} creatures, 6+ lords or payoffs that care about {kind}s, and ways to protect and refill the board."),
            curve_max: None,
            avoid: Vec::new(),
            generated: false,
        };
    }
    // Any other tag (usually a mechanic): cards with the mechanic, payoffs
    // that mention it, and the style's rules-text matcher.
    let stem = mechanic_stem(&key);
    let word = regex::escape(&stem);
    Profile {
        style: wanted.to_string(),
        components: vec![
            Component {
                key: "style".into(),
                label: "cards that play the style".into(),
                min: 15,
                max: None,
                core: true,
                any: vec![
                    Alt { keywords: vec![stem.clone()], ..Alt::empty() },
                    Alt { text: res(&[&format!(r"\b{word}")]), ..Alt::empty() },
                    Alt { theme: Some(ThemeMatcher::new(wanted)), ..Alt::empty() },
                ],
            },
            Component {
                key: "payoffs".into(),
                label: "payoffs for it".into(),
                min: 3,
                max: None,
                core: false,
                any: vec![Alt { text: res(&[&format!(r"whenever [^.]{{0,40}}{word}"), &format!(r"for each [^.]{{0,30}}{word}")]), ..Alt::empty() }],
            },
            finisher_part(2),
        ],
        plan: "play the style's cards and win with them".into(),
        notes: format!("Build around {wanted}: as many cards with it as the deck can support, plus payoffs that reward it."),
        curve_max: None,
        avoid: Vec::new(),
        generated: true,
    }
}

/// "Earthbending" → "earthbend", "Rad Counters" → "rad counter".
fn mechanic_stem(tag: &str) -> String {
    let t = tag.trim().to_ascii_lowercase();
    let t = t.strip_suffix(" matters").unwrap_or(&t).to_string();
    for suffix in ["ing", "s"] {
        if let Some(stem) = t.strip_suffix(suffix) {
            if stem.len() >= 4 {
                return stem.to_string();
            }
        }
    }
    t
}

/// One part's result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartResult {
    pub label: String,
    pub have: u32,
    pub min: u32,
    /// A restriction: at most this many.
    #[serde(default)]
    pub max: Option<u32>,
    pub core: bool,
    pub examples: Vec<String>,
}

/// The test result for one play style.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleReport {
    pub style: String,
    pub plan: String,
    pub parts: Vec<PartResult>,
    /// Practice games where every core part was in play by turn 4 / 6 (%).
    pub online_t4: f64,
    pub online_t6: f64,
    pub nonbos: Vec<String>,
    /// 0–100.
    pub score: f64,
    pub verdict: String,
}

impl StyleReport {
    /// One line for the build log.
    pub fn line(&self) -> String {
        format!(
            "{} {:.0}/100 ({}) • {} • core online by turn 4 in {:.0}% of games, by turn 6 in {:.0}%{}",
            self.style,
            self.score,
            self.verdict,
            self.parts
                .iter()
                .map(|p| match p.max {
                    Some(m) => format!("{} {}/{m} max{}", p.label, p.have, if p.have > m { " (over)" } else { "" }),
                    None => format!("{} {}/{}{}", p.label, p.have, p.min, if p.have < p.min { " (short)" } else { "" }),
                })
                .collect::<Vec<_>>()
                .join(", "),
            self.online_t4,
            self.online_t6,
            if self.nonbos.is_empty() { String::new() } else { format!(" • works against itself: {}", self.nonbos.join("; ")) }
        )
    }
}

/// Which parts of `profile` a card fills (indices).
pub fn parts_of(profile: &Profile, card: &Card) -> Vec<usize> {
    profile.components.iter().enumerate().filter(|(_, c)| c.matches(card)).map(|(i, _)| i).collect()
}

/// The nonbo checks' patterns, compiled once.
struct NonboPatterns {
    commander_activates: Regex,
    creature_abilities: Regex,
    no_triggers: Regex,
    artifact_abilities: Regex,
    one_spell: Regex,
    one_draw: Regex,
    recursion: Regex,
    symmetric_gy: Regex,
}

static NONBO: std::sync::LazyLock<NonboPatterns> = std::sync::LazyLock::new(|| NonboPatterns {
    commander_activates: Regex::new(r"(?m)^[^\n]*\{[^}]*\}[^\n]*:|^\s*(pay \d+ life|sacrifice [^:\n]+):").unwrap(),
    creature_abilities: Regex::new(r"activated abilities of (creatures|nonland permanents|permanents)[^.]{0,30}can't be activated").unwrap(),
    no_triggers: Regex::new(r"(don't|doesn't) cause abilities to trigger").unwrap(),
    artifact_abilities: Regex::new(r"activated abilities of artifacts[^.]{0,30}can't be activated").unwrap(),
    one_spell: Regex::new(r"can't cast more than one spell").unwrap(),
    one_draw: Regex::new(r"can't draw more than one card").unwrap(),
    recursion: Regex::new(r"from (your|a) graveyard").unwrap(),
    symmetric_gy: Regex::new(r"if a card (or token )?would be put into a graveyard from anywhere|cards in graveyards (can't|lose)|can't (enter the battlefield|be cast) from graveyards|players can't cast spells from graveyards").unwrap(),
});

/// Why `card` would work against this deck's own plan, if it does.
/// `commanders` are the deck's commanders; `deck` the other cards (used to
/// see what the deck relies on: recursion, enter triggers, artifacts…).
pub fn nonbo_reason(card: &Card, commanders: &[Card], deck: &[&Card], styles: &[String]) -> Option<String> {
    let text = card.oracle_text.to_ascii_lowercase();
    let commander_text = commanders.iter().map(|c| c.oracle_text.to_ascii_lowercase()).collect::<Vec<_>>().join("\n");
    let commander_names = commanders.iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(" + ");
    let count = |pred: &dyn Fn(&str) -> bool| deck.iter().filter(|c| pred(&c.oracle_text.to_ascii_lowercase())).count();
    let style_is = |names: &[&str]| styles.iter().any(|s| names.iter().any(|n| s.eq_ignore_ascii_case(n)));
    let commander_activates = NONBO.commander_activates.is_match(&commander_text);

    // Shuts off creatures' activated abilities while the commander has one.
    if NONBO.creature_abilities.is_match(&text)
        && commander_activates
    {
        return Some(format!("{} stops {}'s activated ability", card.name, commander_names));
    }
    // Stops enter triggers in a deck built on them.
    if NONBO.no_triggers.is_match(&text) {
        let etb = count(&|t| t.contains("enters") && (t.contains("when ") || t.contains("whenever ")));
        if etb >= 8 || commander_text.contains("enters") || style_is(&["blink", "flicker", "etb"]) {
            return Some(format!("{} stops this deck's own enter-the-battlefield triggers", card.name));
        }
    }
    // Symmetric graveyard hate in a deck that uses its graveyard.
    let symmetric_gy = &NONBO.symmetric_gy;
    if symmetric_gy.is_match(&text) && !text.contains("opponent") {
        let recursion = count(&|t| NONBO.recursion.is_match(t));
        let gy_commander = commander_text.contains("graveyard") || commander_text.contains("dies") || commander_text.contains("sacrifice");
        if recursion >= 5 || gy_commander || style_is(&["reanimator", "graveyard", "aristocrats", "sacrifice"]) {
            return Some(format!("{} hoses this deck's own graveyard and recursion", card.name));
        }
    }
    // Shuts off artifacts' activated abilities in an artifact-heavy deck.
    if NONBO.artifact_abilities.is_match(&text) {
        let rocks = count(&|t| t.contains("{t}: add"));
        if rocks >= 6 || style_is(&["artifacts"]) {
            return Some(format!("{} turns off this deck's own mana rocks and artifacts", card.name));
        }
    }
    // Spell limits in a spell-chaining deck.
    if NONBO.one_spell.is_match(&text) && style_is(&["spellslinger", "spells", "storm"]) {
        return Some(format!("{} stops this deck from chaining spells", card.name));
    }
    // Draw limits in a draw-heavy deck.
    if NONBO.one_draw.is_match(&text) && style_is(&["wheels", "wheel", "spellslinger", "spells"]) {
        return Some(format!("{} stops this deck's own card draw", card.name));
    }
    // The styles' own avoid rules (playstyles.json).
    styles.iter().find_map(|s| profile_for(s).avoid_reason(card))
}

/// Run the play style test for `styles` on a deck (`cards` = the main deck
/// with lands, `commanders` separately). Practice games: `runs`, seeded so
/// two tests of the same list agree.
pub fn test_playstyles(cards: &[Card], commanders: &[Card], styles: &[String], runs: u32) -> Vec<StyleReport> {
    styles
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(|style| test_one(&profile_for(style), cards, commanders, styles, runs))
        .collect()
}

fn is_land(card: &Card) -> bool {
    card.type_line.to_ascii_lowercase().contains("land")
}

fn test_one(profile: &Profile, cards: &[Card], commanders: &[Card], styles: &[String], runs: u32) -> StyleReport {
    let n = profile.components.len();
    let mut have = vec![0u32; n];
    let mut examples: Vec<Vec<String>> = vec![Vec::new(); n];
    // Which parts each library card fills.
    let fills: Vec<Vec<usize>> = cards.iter().map(|c| if is_land(c) { Vec::new() } else { parts_of(profile, c) }).collect();
    for (card, parts) in cards.iter().zip(&fills) {
        for &i in parts {
            have[i] += 1;
            if examples[i].len() < 4 {
                examples[i].push(card.name.clone());
            }
        }
    }
    let commander_parts: Vec<(f64, Vec<usize>)> = commanders.iter().map(|c| (c.cmc, parts_of(profile, c))).collect();
    for (_, parts) in &commander_parts {
        for &i in parts {
            have[i] += 1;
        }
    }

    let others: Vec<&Card> = cards.iter().collect();
    let mut nonbos: Vec<String> = cards
        .iter()
        .filter_map(|c| nonbo_reason(c, commanders, &others, styles).or_else(|| profile.avoid_reason(c)))
        .collect();
    nonbos.dedup();

    // Practice games: draw 7 (one mulligan for 0–1 or 6+ lands), then a card
    // a turn; play a land a turn and cheap ramp; a card is "in play" once
    // it's been drawn and the mana on some turn since covers its cost.
    let core: Vec<usize> = (0..n).filter(|&i| profile.components[i].core).collect();
    let ramp: Vec<bool> = cards.iter().map(|c| !is_land(c) && classify_card(c).ramp && c.cmc <= 3.0).collect();
    let mut online4 = 0u32;
    let mut online6 = 0u32;
    let mut rng = StdRng::seed_from_u64(0xC0FFEE ^ cards.len() as u64);
    let mut order: Vec<usize> = (0..cards.len()).collect();
    let runs = runs.max(1);
    for _ in 0..runs {
        order.shuffle(&mut rng);
        let lands_in = |hand: &[usize]| hand.iter().filter(|&&i| is_land(&cards[i])).count();
        let mut drawn = 7.min(order.len());
        if (lands_in(&order[..drawn]) <= 1 || lands_in(&order[..drawn]) >= 6) && order.len() > 14 {
            order.shuffle(&mut rng);
            drawn = 7.min(order.len());
        }
        let mut lands = 0u32;
        let mut extra_mana = 0u32;
        let mut played_land: Vec<bool> = vec![false; cards.len()];
        let mut cast: Vec<bool> = vec![false; cards.len()];
        let mut done: Vec<bool> = vec![false; n];
        for turn in 1..=6u32 {
            if turn > 1 && drawn < order.len() {
                drawn += 1;
            }
            // Land drop.
            if let Some(&i) = order[..drawn].iter().find(|&&i| is_land(&cards[i]) && !played_land[i]) {
                played_land[i] = true;
                lands += 1;
            }
            let mut mana = lands + extra_mana;
            // Cheap ramp first.
            for &i in &order[..drawn] {
                if ramp[i] && !cast[i] && (cards[i].cmc as u32) <= mana {
                    cast[i] = true;
                    mana -= cards[i].cmc as u32;
                    extra_mana += 1;
                }
            }
            let available = lands + extra_mana;
            for &i in &order[..drawn] {
                if !fills[i].is_empty() && (cards[i].cmc as u32) <= available {
                    for &p in &fills[i] {
                        done[p] = true;
                    }
                }
            }
            for (cmc, parts) in &commander_parts {
                if (*cmc as u32) <= available {
                    for &p in parts {
                        done[p] = true;
                    }
                }
            }
            let online = core.iter().all(|&p| done[p]);
            if online && turn <= 4 {
                online4 += 1;
                online6 += 1;
                break;
            }
            if online && turn <= 6 {
                online6 += 1;
                break;
            }
        }
    }
    let t4 = online4 as f64 * 100.0 / runs as f64;
    let t6 = online6 as f64 * 100.0 / runs as f64;

    // Score: half from having each part (core parts weigh double), half from
    // how often the core comes online by turn 6; nonbos cost 10 each.
    let (mut got, mut total) = (0.0, 0.0);
    let mut over = 0u32;
    for (i, c) in profile.components.iter().enumerate() {
        if let Some(max) = c.max {
            over += have[i].saturating_sub(max);
            continue;
        }
        let w = if c.core { 2.0 } else { 1.0 };
        total += w;
        got += w * (have[i] as f64 / c.min.max(1) as f64).min(1.0);
    }
    let coverage = if total > 0.0 { got / total } else { 1.0 };
    // Curve limit (Aggro, Weenies…).
    let nonland: Vec<&Card> = cards.iter().filter(|c| !is_land(c)).collect();
    let avg_mv = if nonland.is_empty() { 0.0 } else { nonland.iter().map(|c| c.cmc).sum::<f64>() / nonland.len() as f64 };
    let curve_over = profile.curve_max.map(|m| (avg_mv - m).max(0.0)).unwrap_or(0.0);
    if curve_over > 0.0 {
        nonbos.push(format!("average mana value {avg_mv:.2} is over this style's {:.1}", profile.curve_max.unwrap_or_default()));
    }
    let score = (coverage * 50.0 + t6 * 0.5 - nonbos.len() as f64 * 10.0 - over as f64 * 8.0 - curve_over * 20.0).clamp(0.0, 100.0);
    let core_short: Vec<&str> = profile
        .components
        .iter()
        .enumerate()
        .filter(|(i, c)| c.core && have[*i] < c.min)
        .map(|(_, c)| c.label.as_str())
        .collect();
    let verdict = if score >= 75.0 && core_short.is_empty() && nonbos.is_empty() && over == 0 {
        format!("plays as {}", profile.style)
    } else if score >= 50.0 {
        format!("partly plays as {}", profile.style)
    } else {
        format!("doesn't play as {} yet", profile.style)
    };
    StyleReport {
        style: profile.style.clone(),
        plan: profile.plan.to_string(),
        parts: profile
            .components
            .iter()
            .enumerate()
            .map(|(i, c)| PartResult { label: c.label.clone(), have: have[i], min: c.min, max: c.max, core: c.core, examples: examples[i].clone() })
            .collect(),
        online_t4: t4,
        online_t6: t6,
        nonbos,
        score,
        verdict,
    }
}

/// For the picker: how many cards each part of each style has so far.
pub struct StyleNeeds {
    pub profiles: Vec<std::sync::Arc<Profile>>,
    pub counts: Vec<Vec<u32>>,
    /// Card name (lowercase) → parts it fills, per profile.
    cache: HashMap<String, Vec<Vec<usize>>>,
}

impl StyleNeeds {
    pub fn new(styles: &[String]) -> Self {
        let profiles: Vec<std::sync::Arc<Profile>> = styles.iter().filter(|s| !s.trim().is_empty()).map(|s| profile_for(s)).collect();
        let counts = profiles.iter().map(|p| vec![0; p.components.len()]).collect();
        Self { profiles, counts, cache: HashMap::new() }
    }

    fn parts(&mut self, card: &Card) -> Vec<Vec<usize>> {
        let key = card.name.to_ascii_lowercase();
        if let Some(p) = self.cache.get(&key) {
            return p.clone();
        }
        let parts: Vec<Vec<usize>> = if is_land(card) { self.profiles.iter().map(|_| Vec::new()).collect() } else { self.profiles.iter().map(|p| parts_of(p, card)).collect() };
        self.cache.insert(key, parts.clone());
        parts
    }

    /// Count a card that went into the deck (or a commander).
    pub fn add(&mut self, card: &Card) {
        for (pi, parts) in self.parts(card).into_iter().enumerate() {
            for i in parts {
                self.counts[pi][i] += 1;
            }
        }
    }

    /// Picker bonus for a candidate: it fills a part the deck is still short
    /// of (core parts more).
    pub fn bonus(&mut self, card: &Card) -> i32 {
        let mut bonus = 0;
        for (pi, parts) in self.parts(card).into_iter().enumerate() {
            for i in parts {
                let c = &self.profiles[pi].components[i];
                if let Some(max) = c.max {
                    // A restriction (companion rules): keep the card out.
                    if self.counts[pi][i] >= max {
                        bonus -= 600;
                    }
                    continue;
                }
                if self.counts[pi][i] < c.min {
                    bonus += if c.core { 140 } else { 70 };
                } else if c.core && self.counts[pi][i] * 2 < c.min * 3 {
                    // Past the minimum, core parts still want some density
                    // so the engine comes together in most games.
                    bonus += 50;
                }
            }
        }
        bonus
    }

    /// Cards still missing from core parts, summed over all styles.
    pub fn core_shortfall(&self) -> u32 {
        let mut total = 0;
        for (pi, p) in self.profiles.iter().enumerate() {
            for (i, c) in p.components.iter().enumerate() {
                if c.core {
                    total += c.min.saturating_sub(self.counts[pi][i]);
                }
            }
        }
        total
    }

    /// The card fills a core part that's still short.
    pub fn fills_short_core(&mut self, card: &Card) -> bool {
        let parts = self.parts(card);
        parts.iter().enumerate().any(|(pi, idx)| {
            idx.iter().any(|&i| self.profiles[pi].components[i].core && self.counts[pi][i] < self.profiles[pi].components[i].min)
        })
    }

    /// Picker penalty for a card above the styles' curve limit.
    pub fn curve_penalty(&self, card: &Card) -> i32 {
        self.profiles
            .iter()
            .filter_map(|p| p.curve_max)
            .map(|m| ((card.cmc - (m + 1.0)).max(0.0) * 40.0) as i32)
            .max()
            .unwrap_or(0)
    }

    /// The rulesets in words, for the AI.
    pub fn briefs(&self) -> Vec<String> {
        self.profiles.iter().map(|p| p.brief()).collect()
    }

    /// Short parts, for the log.
    pub fn short(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (pi, p) in self.profiles.iter().enumerate() {
            for (i, c) in p.components.iter().enumerate() {
                if c.max.is_none() && self.counts[pi][i] < c.min {
                    out.push(format!("{} {}/{}", c.label, self.counts[pi][i], c.min));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str, type_line: &str, cmc: f64, text: &str) -> Card {
        Card {
            name: name.into(),
            type_line: type_line.into(),
            cmc,
            oracle_text: text.into(),
            ..Default::default()
        }
    }

    fn yawgmoth() -> Card {
        card(
            "Yawgmoth, Thran Physician",
            "Legendary Creature — Human Cleric",
            4.0,
            "Protection from Humans\nPay 1 life, Sacrifice another creature: Put a -1/-1 counter on up to one target creature and draw a card.\n{B}{B}, Discard a card: Proliferate.",
        )
    }

    #[test]
    fn every_style_gets_a_profile() {
        for s in ["Prison", "Stax", "Aristocrats", "Tokens", "Spellslinger", "Voltron", "Reanimator", "Landfall", "Goblins", "Elves", "Exploit", "Treasure", "Earthbending", "Squad", "Lurrus Companion", "Good Stuff", "Superfriends"] {
            let p = profile_for(s);
            assert!(!p.components.is_empty(), "{s}");
            assert!(p.components.iter().any(|c| c.core || c.max.is_some()) || s == "Good Stuff", "{s} needs a core part or a restriction");
        }
    }

    #[test]
    fn cursed_totem_is_a_nonbo_with_yawgmoth() {
        let totem = card("Cursed Totem", "Artifact", 2.0, "Activated abilities of creatures can't be activated.");
        let why = nonbo_reason(&totem, &[yawgmoth()], &[], &["Prison".into()]);
        assert!(why.unwrap().contains("Yawgmoth"));
        let rip = card("Rest in Peace", "Enchantment", 2.0, "When Rest in Peace enters, exile all graveyards.\nIf a card or token would be put into a graveyard from anywhere, exile it instead.");
        assert!(nonbo_reason(&rip, &[yawgmoth()], &[], &["Prison".into()]).is_some());
        let sphere = card("Sphere of Resistance", "Artifact", 2.0, "Spells cost {1} more to cast.");
        assert!(nonbo_reason(&sphere, &[yawgmoth()], &[], &["Prison".into()]).is_none());
    }

    #[test]
    fn prison_test_prefers_a_real_prison_deck() {
        let lands: Vec<Card> = (0..36).map(|i| card(&format!("Swamp {i}"), "Basic Land — Swamp", 0.0, "")).collect();
        let lock = |i: usize| card(&format!("Lock {i}"), "Artifact", 2.0, "Spells your opponents cast cost {1} more to cast.");
        let drain = |i: usize| card(&format!("Drain {i}"), "Creature — Vampire", 3.0, "Whenever another creature dies, each opponent loses 1 life.");
        let filler = |i: usize| card(&format!("Filler {i}"), "Creature — Bear", 2.0, "");
        let prison: Vec<Card> = lands.iter().cloned().chain((0..14).map(lock)).chain((0..5).map(drain)).chain((0..44).map(filler)).collect();
        let aristocrats: Vec<Card> = lands.iter().cloned().chain((0..2).map(lock)).chain((0..20).map(drain)).chain((0..41).map(filler)).collect();
        let styles = vec!["Prison".to_string()];
        let a = &test_playstyles(&prison, &[yawgmoth()], &styles, 300)[0];
        let b = &test_playstyles(&aristocrats, &[yawgmoth()], &styles, 300)[0];
        assert!(a.score > b.score + 20.0, "prison {} vs aristocrats {}", a.score, b.score);
        assert!(a.online_t6 > b.online_t6);
        assert!(b.verdict.contains("doesn't") || b.verdict.contains("partly"));
    }

    #[test]
    fn rulesets_load_and_compile() {
        let names = ruleset_names();
        assert!(names.len() > 150, "{} rulesets", names.len());
        for n in &names {
            let p = profile_for(n);
            assert!(!p.generated, "{n} should use its written ruleset");
            assert!(!p.brief().is_empty());
        }
        // Generated rules for unlisted mechanic tags.
        let earth = profile_for("Earthbending");
        assert!(earth.generated);
        assert!(earth.components[0].matches(&card("Toph", "Legendary Creature — Human", 3.0, "Whenever you earthbend, draw a card.")));
    }

    #[test]
    fn every_ruleset_pattern_compiles_in_rust() {
        for def in RULESETS.iter() {
            let patterns = def
                .parts
                .iter()
                .flat_map(|p| p.any.iter())
                .flat_map(|a| a.text.iter().chain(a.cost.iter()).chain(a.exclude.iter()))
                .chain(def.avoid.iter().flat_map(|a| a.text.iter()));
            for p in patterns {
                assert!(Regex::new(&format!("(?i){p}")).is_ok(), "{}: {p}", def.name);
            }
        }
    }

    #[test]
    fn companion_restriction_counts_as_over() {
        let lands: Vec<Card> = (0..36).map(|i| card(&format!("Swamp {i}"), "Basic Land — Swamp", 0.0, "")).collect();
        let deck: Vec<Card> = lands.into_iter().chain((0..60).map(|i| card(&format!("C{i}"), "Creature — Rat", if i < 5 { 4.0 } else { 2.0 }, ""))).collect();
        let r = &test_playstyles(&deck, &[], &["Lurrus Companion".into()], 50)[0];
        assert_eq!(r.parts[0].have, 5);
        assert!(r.verdict.contains("doesn't") || r.verdict.contains("partly"), "{}", r.verdict);
    }

    #[test]
    fn aggro_curve_limit() {
        let p = profile_for("Aggro");
        assert_eq!(p.curve_max, Some(3.0));
        assert!(p.brief().contains("at or under 3.0"));
    }

    #[test]
    fn edhrec_typal_names_build_a_typal_profile() {
        for name in ["Goblin Typal", "Goblins", "Goblin Tribal", "Kindred Goblins"] {
            let p = profile_for(name);
            assert!(p.components.iter().any(|c| c.key == "lords"), "{name} should be typal");
        }
        let king = card("Goblin King", "Creature — Goblin", 3.0, "Other Goblins get +1/+1 and have mountainwalk.");
        let p = profile_for("Goblin Typal");
        let lords = p.components.iter().position(|c| c.key == "lords").unwrap();
        assert!(parts_of(&p, &king).contains(&lords), "Goblin King is a typal payoff");
    }

    #[test]
    fn aura_and_equipment_decks_need_creatures() {
        for style in ["Auras", "Equipment", "Voltron"] {
            let p = profile_for(style);
            assert!(p.components.iter().any(|c| c.key == "bodies" && c.core), "{style} needs a creature floor");
        }
        let heroic = card("Akroan Skyguard", "Creature — Human Soldier", 2.0, "Flying\nHeroic — Whenever you cast a spell that targets this creature, put a +1/+1 counter on this creature.");
        let p = profile_for("Auras");
        let payoffs = p.components.iter().position(|c| c.key == "payoffs").unwrap();
        assert!(parts_of(&p, &heroic).contains(&payoffs), "heroic creatures are aura payoffs");
        let pacifism = card("Pacifism", "Enchantment — Aura", 2.0, "Enchant creature\nEnchanted creature can't attack or block.");
        let auras = p.components.iter().position(|c| c.key == "auras").unwrap();
        assert!(!parts_of(&p, &pacifism).contains(&auras), "Pacifism doesn't grow your own creature");
        let ephemerate = card("Ephemerate", "Instant", 1.0, "Exile target creature you control, then return it to the battlefield under its owner's control.\nRebound");
        assert!(p.avoid_reason(&ephemerate).is_some(), "blinking knocks your own auras off");
    }
}
