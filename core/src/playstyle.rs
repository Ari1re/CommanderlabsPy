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

/// One part a play style needs.
pub struct Component {
    pub key: &'static str,
    pub label: &'static str,
    /// How many the deck should have.
    pub min: u32,
    /// The engine doesn't run without at least one in play.
    pub core: bool,
    matcher: Matcher,
}

enum Matcher {
    /// Rules-text (or type-line) patterns, case-insensitive.
    Text(Vec<Regex>),
    /// A type-line word (Instant, Equipment…), plus optional text patterns.
    Type(Vec<&'static str>, Vec<Regex>),
    /// The style's own rules-text matcher (fallback profiles).
    Theme(ThemeMatcher),
    /// Big creatures (mana value 6+) or cards that end the game.
    Finisher,
    /// A creature type: creatures of that type.
    Typal(String),
}

impl Component {
    pub fn matches(&self, card: &Card) -> bool {
        let text = format!("{}\n{}", card.type_line, card.oracle_text).to_ascii_lowercase();
        match &self.matcher {
            Matcher::Text(res) => res.iter().any(|r| r.is_match(&text)),
            Matcher::Type(words, res) => {
                let tl = card.type_line.to_ascii_lowercase();
                words.iter().any(|w| tl.contains(w)) || res.iter().any(|r| r.is_match(&text))
            }
            Matcher::Theme(m) => m.matches(card),
            Matcher::Finisher => {
                let tl = card.type_line.to_ascii_lowercase();
                (tl.contains("creature") && card.cmc >= 6.0)
                    || FINISHER.iter().any(|r| r.is_match(&text))
            }
            Matcher::Typal(kind) => {
                let tl = card.type_line.to_ascii_lowercase();
                (tl.contains("creature") || tl.contains("kindred") || tl.contains("tribal"))
                    && (tl.contains(kind.as_str()) || tl.contains(&format!("{kind}s")))
                    || text.contains(&format!("{kind}s you control"))
                    || text.contains("changeling")
            }
        }
    }
}

/// What a play style needs.
pub struct Profile {
    pub style: String,
    pub components: Vec<Component>,
    /// A short line on how the style wins, for the report.
    pub plan: &'static str,
}

fn res(patterns: &[&str]) -> Vec<Regex> {
    patterns.iter().map(|p| Regex::new(&format!("(?i){p}")).expect("playstyle regex")).collect()
}

fn text(key: &'static str, label: &'static str, min: u32, core: bool, patterns: &[&str]) -> Component {
    Component { key, label, min, core, matcher: Matcher::Text(res(patterns)) }
}

fn types(key: &'static str, label: &'static str, min: u32, core: bool, words: &[&'static str], patterns: &[&str]) -> Component {
    Component { key, label, min, core, matcher: Matcher::Type(words.to_vec(), res(patterns)) }
}

fn finisher(min: u32) -> Component {
    Component { key: "wincons", label: "ways to win", min, core: false, matcher: Matcher::Finisher }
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

/// The profile for one play style (any name the Build screen offers; names
/// without their own profile get a fallback from the style's matcher).
pub fn profile_for(style: &str) -> Profile {
    let s = style.trim().to_ascii_lowercase();
    let p = |components: Vec<Component>, plan: &'static str| Profile { style: style.trim().to_string(), components, plan };
    match s.as_str() {
        "prison" | "stax" => p(
            vec![
                Component { key: "locks", label: "lock pieces", min: 10, core: true, matcher: Matcher::Theme(ThemeMatcher::new("Prison")) },
                text("breakers", "symmetry breakers and one-sided locks", 4, false, &[
                    r"(your )?opponents (can't|control)|each opponent (can't|sacrifices)",
                    r"return [^.]{0,30}from your graveyard to the battlefield",
                    r"you may cast [^.]{0,40}from your graveyard",
                    r"create [^.]{0,30}tokens?",
                    r"untap (all|target|each|up to)",
                    r"spells you cast cost|abilities you activate cost",
                ]),
                text("protect", "protection for the lock", 3, false, &[
                    r"\bhexproof\b|\bshroud\b|\bindestructible\b|protection from",
                    r"counter target (spell|noncreature|activated|triggered)",
                    r"can't be countered",
                ]),
                finisher(3),
            ],
            "lock the table down, then win while they can't answer",
        ),
        "aristocrats" | "sacrifice" => p(
            vec![
                text("outlets", "sacrifice outlets", 4, true, &[r"sacrifice (a|another|an?) (creature|artifact|permanent)[^.]{0,20}:", r"sacrifice (any number of|x) creatures"]),
                text("fodder", "fodder (tokens and recursive creatures)", 10, true, &[r"create [^.]{0,40}creature tokens?", r"return [^.]{0,20}from your graveyard to the battlefield", r"\bembalm\b|\beternalize\b|\bpersist\b|\bundying\b"]),
                text("payoffs", "death payoffs", 6, true, &[r"whenever (a|another|one or more) (nontoken )?creatures? (you control )?dies", r"whenever you sacrifice", r"whenever a creature (an opponent controls|you control) dies"]),
                finisher(3),
            ],
            "sacrifice creatures for value and drain the table",
        ),
        "tokens" | "go wide" => p(
            vec![
                text("makers", "token makers", 15, true, &[r"create [^.]{0,40}tokens?"]),
                text("payoffs", "token payoffs and anthems", 6, true, &[r"creatures you control get \+", r"whenever (a|one or more) (creature )?tokens? (you control )?enters?", r"for each creature you control", r"tokens you control"]),
                text("doublers", "token doublers", 2, false, &[r"twice that many|that many plus one|double the number of tokens"]),
                finisher(3),
            ],
            "flood the board, then pump or drain with it",
        ),
        "spellslinger" | "spells" | "storm" => p(
            vec![
                types("spells", "instants and sorceries", 25, true, &["instant", "sorcery"], &[]),
                text("payoffs", "spell payoffs", 6, true, &[r"whenever you cast (an instant|a sorcery|an instant or sorcery|a noncreature)", r"magecraft", r"\bprowess\b"]),
                text("engines", "cost reducers and copiers", 3, false, &[r"instant and sorcery spells you cast cost", r"copy (target|that) (instant|sorcery|spell)"]),
                finisher(3),
            ],
            "chain cheap spells into payoff triggers",
        ),
        "voltron" | "equipment" | "auras" => p(
            vec![
                text("gear", "equipment and auras that grow a creature", 10, true, &[r"equipped creature gets", r"enchanted creature gets", r"\bequip\b"]),
                text("protect", "protection", 6, true, &[r"\bhexproof\b|\bshroud\b|\bindestructible\b|protection from"]),
                text("evasion", "evasion", 3, false, &[r"\bflying\b|\btrample\b|can't be blocked|\bmenace\b"]),
                finisher(1),
            ],
            "suit up the commander and win with commander damage",
        ),
        "reanimator" | "reanimation" | "graveyard" => p(
            vec![
                text("enablers", "ways to fill the graveyard", 6, true, &[r"\bmills?\b", r"discard", r"put [^.]{0,40}into your graveyard", r"\bsurveil\b|\bentomb\b"]),
                text("reanimate", "reanimation", 6, true, &[r"(return|put) [^.]{0,40}creature cards? from (a|your|an opponent's) graveyard (on)?to the battlefield", r"\bunearth\b"]),
                Component { key: "targets", label: "big reanimation targets", min: 5, core: false, matcher: Matcher::Finisher },
            ],
            "fill the graveyard, then bring back huge threats early",
        ),
        "+1/+1 counters" | "counters" => p(
            vec![
                text("makers", "+1/+1 counter makers", 12, true, &[r"\+1/\+1 counters?"]),
                text("payoffs", "counter payoffs", 5, true, &[r"\bproliferate\b", r"with (a|one or more) \+1/\+1 counters? on", r"for each \+1/\+1 counter", r"twice that many \+1/\+1|additional \+1/\+1"]),
                finisher(3),
            ],
            "grow the board with counters, then swing",
        ),
        "landfall" | "lands" => p(
            vec![
                text("triggers", "landfall payoffs", 8, true, &[r"\blandfall\b", r"whenever a land (you control )?enters"]),
                text("ramp", "extra land drops and land ramp", 8, true, &[r"put [^.]{0,30}land cards? [^.]{0,30}onto the battlefield", r"play an additional land|play two additional lands", r"you may play lands from"]),
                finisher(3),
            ],
            "make extra land drops to trigger landfall every turn",
        ),
        "artifacts" => p(
            vec![
                types("artifacts", "artifacts", 25, true, &["artifact"], &[]),
                text("payoffs", "artifact payoffs", 6, true, &[r"whenever (an|another) artifact", r"for each artifact you control", r"artifacts you control"]),
                finisher(3),
            ],
            "build an artifact board that feeds its payoffs",
        ),
        "enchantress" | "enchantments" => p(
            vec![
                types("enchantments", "enchantments", 22, true, &["enchantment"], &[]),
                text("payoffs", "enchantress payoffs", 4, true, &[r"whenever you cast an enchantment", r"\bconstellation\b", r"enchantment spells? you cast"]),
                finisher(3),
            ],
            "draw off every enchantment and lock or overrun the table",
        ),
        "lifegain" | "life gain" => p(
            vec![
                text("gain", "life gain", 12, true, &[r"gain (\d+|x|that much) life", r"\blifelink\b"]),
                text("payoffs", "life gain payoffs", 6, true, &[r"whenever you gain life"]),
                finisher(3),
            ],
            "gain life repeatedly and turn each gain into a threat",
        ),
        "mill" => p(
            vec![
                text("mill", "mill effects", 12, true, &[r"(target|each) (player|opponent) mills", r"put the top [^.]{0,30}into (their|his or her) graveyard"]),
                text("payoffs", "mill payoffs", 3, false, &[r"whenever (an opponent|a player) mills|cards? (are )?put into an opponent's graveyard"]),
            ],
            "empty every library",
        ),
        "burn" | "direct damage" => p(
            vec![
                text("burn", "direct damage", 15, true, &[r"deals? (\d+|x) damage to (any target|each opponent|target player|target opponent|each player)"]),
                text("doublers", "damage boosters", 2, false, &[r"would deal damage[^.]{0,40}(double|plus|instead)", r"deals double"]),
                finisher(2),
            ],
            "burn the table out",
        ),
        "blink" | "flicker" | "etb" => p(
            vec![
                text("blink", "blink effects", 8, true, &[r"exile [^.]{0,60}(then )?return (it|them|that card|those cards) to the battlefield"]),
                text("etb", "creatures with enter effects", 15, true, &[r"when(ever)? [^.]{0,40} enters"]),
                text("doublers", "enter-trigger doublers", 1, false, &[r"triggers an additional time"]),
                finisher(2),
            ],
            "reuse enter-the-battlefield effects over and over",
        ),
        "wheels" | "wheel" => p(
            vec![
                text("wheels", "wheels", 6, true, &[r"each player (discards|shuffles) (their|his or her) hand", r"draws? seven cards"]),
                text("payoffs", "draw punishers", 4, true, &[r"whenever an opponent draws", r"whenever a player draws"]),
                finisher(2),
            ],
            "make everyone draw and punish every card",
        ),
        "superfriends" | "planeswalkers" => p(
            vec![
                types("walkers", "planeswalkers", 12, true, &["planeswalker"], &[]),
                text("support", "proliferate and loyalty support", 4, false, &[r"\bproliferate\b", r"loyalty"]),
                text("protect", "board protection", 4, false, &[r"can't attack you|fog|prevent all combat damage|\bwrath\b|destroy all creatures"]),
            ],
            "protect the walkers and ride their ultimates",
        ),
        "control" => p(
            vec![
                text("answers", "counters and removal", 15, true, &[r"counter target", r"destroy target|exile target"]),
                text("wipes", "board wipes", 4, true, &[r"destroy all|exile all|each creature gets -"]),
                text("draw", "card advantage", 10, false, &[r"draw (two|three|x|\w+) cards|whenever [^.]{0,40}draw a card"]),
                finisher(2),
            ],
            "answer everything, then win late",
        ),
        "group hug" => p(
            vec![
                text("hugs", "symmetric gifts", 8, true, &[r"each player (draws|may draw|may put|gains|adds|creates)"]),
                text("payoffs", "ways to profit more", 3, false, &[r"whenever (a|an) (player|opponent) (draws|casts)"]),
                finisher(2),
            ],
            "give everyone resources and win with the advantage",
        ),
        _ => {
            // Typal: a creature type ("Goblins", "Elves", "Zombies").
            let kind = crate::oracle_search::singular(&s);
            if crate::oracle_search::CREATURE_TYPES.contains(&kind.as_str()) {
                return p(
                    vec![
                        Component { key: "creatures", label: "creatures of the type", min: 25, core: true, matcher: Matcher::Typal(kind.clone()) },
                        text("lords", "typal payoffs", 6, true, &[&format!(r"\b{kind}s?\b[^.]{{0,30}}(you control )?(get|have)|other {kind}"), &format!(r"whenever (a|another) {kind}"), &format!(r"for each {kind}")]),
                        finisher(2),
                    ],
                    "flood the board with the type and pump it",
                );
            }
            // Any other style: its rules-text matcher is the core part.
            p(
                vec![
                    Component { key: "style", label: "cards that play the style", min: 20, core: true, matcher: Matcher::Theme(ThemeMatcher::new(style.trim())) },
                    finisher(3),
                ],
                "play the style's cards and win with them",
            )
        }
    }
}

/// One part's result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartResult {
    pub label: String,
    pub have: u32,
    pub min: u32,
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
                .map(|p| format!("{} {}/{}{}", p.label, p.have, p.min, if p.have < p.min { " (short)" } else { "" }))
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

/// Why `card` would work against this deck's own plan, if it does.
/// `commanders` are the deck's commanders; `deck` the other cards (used to
/// see what the deck relies on: recursion, enter triggers, artifacts…).
pub fn nonbo_reason(card: &Card, commanders: &[Card], deck: &[&Card], styles: &[String]) -> Option<String> {
    let text = card.oracle_text.to_ascii_lowercase();
    let commander_text = commanders.iter().map(|c| c.oracle_text.to_ascii_lowercase()).collect::<Vec<_>>().join("\n");
    let commander_names = commanders.iter().map(|c| c.name.clone()).collect::<Vec<_>>().join(" + ");
    let count = |pred: &dyn Fn(&str) -> bool| deck.iter().filter(|c| pred(&c.oracle_text.to_ascii_lowercase())).count();
    let style_is = |names: &[&str]| styles.iter().any(|s| names.iter().any(|n| s.eq_ignore_ascii_case(n)));
    let commander_activates = Regex::new(r"(?m)^[^\n]*\{[^}]*\}[^\n]*:|^\s*(pay \d+ life|sacrifice [^:\n]+):").unwrap().is_match(&commander_text);

    // Shuts off creatures' activated abilities while the commander has one.
    if Regex::new(r"activated abilities of (creatures|nonland permanents|permanents)[^.]{0,30}can't be activated").unwrap().is_match(&text)
        && commander_activates
    {
        return Some(format!("{} stops {}'s activated ability", card.name, commander_names));
    }
    // Stops enter triggers in a deck built on them.
    if Regex::new(r"(don't|doesn't) cause abilities to trigger").unwrap().is_match(&text) {
        let etb = count(&|t| t.contains("enters") && (t.contains("when ") || t.contains("whenever ")));
        if etb >= 8 || commander_text.contains("enters") || style_is(&["blink", "flicker", "etb"]) {
            return Some(format!("{} stops this deck's own enter-the-battlefield triggers", card.name));
        }
    }
    // Symmetric graveyard hate in a deck that uses its graveyard.
    let symmetric_gy = Regex::new(r"if a card (or token )?would be put into a graveyard from anywhere|cards in graveyards (can't|lose)|can't (enter the battlefield|be cast) from graveyards|players can't cast spells from graveyards").unwrap();
    if symmetric_gy.is_match(&text) && !text.contains("opponent") {
        let recursion = count(&|t| Regex::new(r"from (your|a) graveyard").unwrap().is_match(t));
        let gy_commander = commander_text.contains("graveyard") || commander_text.contains("dies") || commander_text.contains("sacrifice");
        if recursion >= 5 || gy_commander || style_is(&["reanimator", "graveyard", "aristocrats", "sacrifice"]) {
            return Some(format!("{} hoses this deck's own graveyard and recursion", card.name));
        }
    }
    // Shuts off artifacts' activated abilities in an artifact-heavy deck.
    if Regex::new(r"activated abilities of artifacts[^.]{0,30}can't be activated").unwrap().is_match(&text) {
        let rocks = count(&|t| t.contains("{t}: add"));
        if rocks >= 6 || style_is(&["artifacts"]) {
            return Some(format!("{} turns off this deck's own mana rocks and artifacts", card.name));
        }
    }
    // Spell limits in a spell-chaining deck.
    if Regex::new(r"can't cast more than one spell").unwrap().is_match(&text) && style_is(&["spellslinger", "spells", "storm"]) {
        return Some(format!("{} stops this deck from chaining spells", card.name));
    }
    // Draw limits in a draw-heavy deck.
    if Regex::new(r"can't draw more than one card").unwrap().is_match(&text) && style_is(&["wheels", "wheel", "spellslinger", "spells"]) {
        return Some(format!("{} stops this deck's own card draw", card.name));
    }
    // Symmetric creature-type removal of the deck's own type.
    None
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
        .filter_map(|c| nonbo_reason(c, commanders, &others, styles))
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
    for (i, c) in profile.components.iter().enumerate() {
        let w = if c.core { 2.0 } else { 1.0 };
        total += w;
        got += w * (have[i] as f64 / c.min.max(1) as f64).min(1.0);
    }
    let coverage = if total > 0.0 { got / total } else { 0.0 };
    let score = (coverage * 50.0 + t6 * 0.5 - nonbos.len() as f64 * 10.0).clamp(0.0, 100.0);
    let core_short: Vec<&str> = profile
        .components
        .iter()
        .enumerate()
        .filter(|(i, c)| c.core && have[*i] < c.min)
        .map(|(_, c)| c.label)
        .collect();
    let verdict = if score >= 75.0 && core_short.is_empty() && nonbos.is_empty() {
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
            .map(|(i, c)| PartResult { label: c.label.to_string(), have: have[i], min: c.min, core: c.core, examples: examples[i].clone() })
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
    pub profiles: Vec<Profile>,
    pub counts: Vec<Vec<u32>>,
    /// Card name (lowercase) → parts it fills, per profile.
    cache: HashMap<String, Vec<Vec<usize>>>,
}

impl StyleNeeds {
    pub fn new(styles: &[String]) -> Self {
        let profiles: Vec<Profile> = styles.iter().filter(|s| !s.trim().is_empty()).map(|s| profile_for(s)).collect();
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

    /// Short parts, for the log.
    pub fn short(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (pi, p) in self.profiles.iter().enumerate() {
            for (i, c) in p.components.iter().enumerate() {
                if self.counts[pi][i] < c.min {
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
        for s in ["Prison", "Aristocrats", "Tokens", "Spellslinger", "Voltron", "Reanimator", "Landfall", "Goblins", "Elves", "Exploit", "Treasure"] {
            let p = profile_for(s);
            assert!(!p.components.is_empty(), "{s}");
            assert!(p.components.iter().any(|c| c.core), "{s} needs a core part");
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
}
