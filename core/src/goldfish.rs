//! Goldfish simulation: how fast a deck wins against opponents who do nothing.
//!
//! How it fits: [`goldfish`] plays many solo games. Every card is reduced to
//! a [`Gold`] (cost with colors, mana it makes, cards it draws, what it can
//! tutor, how hard it hits) and a simple pilot plays each turn. A game is won
//! when a combo's pieces are all available AND paid for, or when combat has
//! taken out every opponent. [`GoldfishResult`] holds keepable hands, mana,
//! win turns, stats per combo line, and the fastest and a typical game turn
//! by turn. The agent, integrity check, meta race and Analysis tab use it.
//!
//! Things to work on:
//! - Opponents never block, remove or counter anything, so real games are
//!   slower. Removal and counterspells stay in hand.
//! - Not modelled: cost reduction, graveyard play, activated abilities other
//!   than mana and Equip, and card-specific engines.

use crate::{
    analysis::classify_card,
    data::{Card, CardDb},
    deck::ParsedDeck,
    spellbook::ComboReport,
};
use anyhow::{anyhow, Result};
use rand::seq::SliceRandom;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;

/// Turns each game is played to.
const TURNS: usize = 12;
/// Colorless mana's bit in a color mask (W U B R G are 1, 2, 4, 8, 16).
const C: u8 = 32;

/// One combo line for the simulation.
#[derive(Debug, Clone, Default)]
pub struct ComboSpec {
    pub cards: Vec<String>,
    pub result: String,
    /// Ends the game by itself (true when unknown).
    pub finishes: bool,
    /// Mana to run it once the pieces are where they start.
    pub mana_needed: String,
    /// Spellbook's starting zones per card (see `ComboLine::zones`).
    pub zones: Vec<String>,
    /// Prerequisites and steps, to read counters and attacks from.
    pub text: String,
}

/// One turn of a recorded game.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameTurn {
    pub turn: u8,
    /// Mana available this turn.
    pub mana: u32,
    pub plays: Vec<String>,
}

/// A recorded game: how it was won, turn by turn.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GameLog {
    pub win_turn: Option<u8>,
    /// "combo", "combat" or "" (no win).
    pub kind: String,
    /// The combo's cards, when a combo won it.
    pub line: Vec<String>,
    pub result: String,
    pub opening_hand: Vec<String>,
    pub mulligans: u8,
    pub turns: Vec<GameTurn>,
}

/// How one combo line did over all games.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LineStats {
    pub cards: Vec<String>,
    pub result: String,
    pub finishes: bool,
    /// What the whole line costs ("Heliod, Sun-Crowned {2}{W} + …").
    pub cost: String,
    pub total_mana: u32,
    /// Games where it was ready and paid for, and the first and average turn.
    pub games: u64,
    pub earliest: Option<u8>,
    pub average: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GoldfishResult {
    pub runs: u32,
    pub sample_log: Vec<String>,
    pub sample_opening_hand: Vec<String>,
    pub keepable_pct: f64,
    pub three_mana_t3_pct: f64,
    pub four_mana_t4_pct: f64,
    pub five_mana_t5_pct: f64,
    // Combos only: every piece available and paid for.
    pub combo_by_t3_pct: f64,
    pub combo_by_t4_pct: f64,
    pub combo_by_t5_pct: f64,
    pub combo_by_t6_pct: f64,
    pub earliest_combo_turn: Option<u8>,
    pub most_likely_combo_turn: Option<u8>,
    pub median_combo_turn: Option<u8>,
    pub combo_turn_exact_pct: Vec<(u8, f64)>,
    pub combo_by_turn_pct: Vec<(u8, f64)>,
    pub combo_turn_counts: Vec<(u8, u64)>,
    pub no_combo_by_t8_count: u64,
    pub combo_line_hits: Vec<(Vec<String>, u64)>,
    pub combo_lines_checked: usize,
    // Wins by any route: a finishing combo, or combat against every opponent.
    pub turns_simulated: u8,
    pub opponents: u32,
    pub life: u32,
    pub win_turn_counts: Vec<(u8, u64)>,
    pub win_by_turn_pct: Vec<(u8, f64)>,
    pub earliest_win_turn: Option<u8>,
    pub most_likely_win_turn: Option<u8>,
    /// Over all games, so None = most games weren't won in time.
    pub median_win_turn: Option<u8>,
    pub combo_win_pct: f64,
    pub combat_win_pct: f64,
    pub no_win_pct: f64,
    /// The turn combat takes out the first opponent (median over all games).
    pub median_first_knockout: Option<u8>,
    pub average_commander_turn: Option<f64>,
    pub average_mana: Vec<(u8, f64)>,
    pub lines: Vec<LineStats>,
    pub fastest_game: Option<GameLog>,
    pub typical_game: Option<GameLog>,
    /// Creature power is guessed from mana value (old card data).
    pub power_estimated: bool,
    pub caveat: String,
}

// ---------------------------------------------------------------------------
// Cards
// ---------------------------------------------------------------------------

/// A mana cost: generic mana and, per colored pip, the colors that pay it.
#[derive(Debug, Clone, Default)]
struct Cost {
    generic: u32,
    pips: Vec<u8>,
    x: u32,
}

impl Cost {
    /// Parse "{2}{W}{W/U}"; Phyrexian pips are paid with life.
    fn parse(text: &str) -> Self {
        let mut cost = Cost::default();
        for symbol in text.split('{').skip(1).filter_map(|p| p.split('}').next()) {
            if let Ok(n) = symbol.parse::<u32>() {
                cost.generic += n;
            } else if symbol == "X" {
                cost.x += 1;
            } else if symbol == "S" {
                cost.generic += 1;
            } else if symbol.contains('P') {
                // 2 life
            } else {
                match color_mask(symbol) {
                    0 => {}
                    mask => cost.pips.push(mask),
                }
            }
        }
        cost
    }

    fn total(&self) -> u32 {
        self.generic + self.pips.len() as u32
    }

    fn add(&mut self, other: &Cost) {
        self.generic += other.generic;
        self.pips.extend(&other.pips);
    }

    /// With every X paid as `x`.
    fn with_x(&self, x: u32) -> Self {
        Cost { generic: self.generic + self.x * x, pips: self.pips.clone(), x: 0 }
    }

    fn text(&self) -> String {
        let mut out = String::new();
        if self.generic > 0 || self.pips.is_empty() {
            out.push_str(&format!("{{{}}}", self.generic));
        }
        for pip in &self.pips {
            let letters: Vec<String> =
                "WUBRGC".chars().enumerate().filter(|(i, _)| pip & (1 << i) != 0).map(|(_, c)| c.to_string()).collect();
            out.push_str(&format!("{{{}}}", letters.join("/")));
        }
        out
    }
}

/// The colors named in a string of WUBRGC letters.
fn color_mask(letters: &str) -> u8 {
    letters.chars().fold(0, |m, c| m | "WUBRGC".find(c).map(|i| 1 << i).unwrap_or(0))
}

/// Pay a cost out of `pool` (one color mask per mana). False (and the pool
/// unchanged) when it can't be paid.
fn pay(pool: &mut Vec<u8>, cost: &Cost) -> bool {
    if (pool.len() as u32) < cost.total() {
        return false;
    }
    let before = pool.clone();
    let mut pips = cost.pips.clone();
    pips.sort_by_key(|p| p.count_ones());
    for pip in pips {
        // The least flexible mana that pays it.
        let pick = (0..pool.len()).filter(|i| pool[*i] & pip != 0).min_by_key(|i| pool[*i].count_ones());
        match pick {
            Some(i) => {
                pool.swap_remove(i);
            }
            None => {
                *pool = before;
                return false;
            }
        }
    }
    for _ in 0..cost.generic {
        let i = (0..pool.len()).min_by_key(|i| (pool[*i] != C, pool[*i].count_ones())).unwrap();
        pool.swap_remove(i);
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum When {
    Always,
    /// Mox Amber: only with a legendary creature or planeswalker.
    Legend,
    /// Gaea's Cradle: one per creature.
    PerCreature,
}

/// Mana a permanent makes each turn.
#[derive(Debug, Clone, Copy)]
struct Mana {
    mask: u8,
    n: u32,
    when: When,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Dest {
    Hand,
    Top,
    Battlefield,
}

/// A card reduced to what the simulation needs.
#[derive(Debug, Clone)]
struct Gold {
    name: String,
    land: bool,
    creature: bool,
    permanent: bool,
    /// Legendary creature or planeswalker.
    legend: bool,
    cost: Cost,
    cmc: f64,
    /// Lands: always enters tapped, or only without what this says ("a
    /// legendary creature", "a plains", "two or more other lands").
    tapped: bool,
    untapped_with: Option<String>,
    types: String,
    mana: Option<Mana>,
    /// One-shot mana: rituals, Lotus Petal, Treasures made on arrival.
    burst: Option<Mana>,
    /// Costs another card from hand (Chrome Mox, Mox Diamond).
    pitch: bool,
    lands_fetched: u32,
    draw: u32,
    draw_each_turn: u32,
    tutor: Option<(Vec<bool>, Dest, Cost)>,
    /// Held back: removal, counterspells, protection.
    reactive: bool,
    power: f64,
    haste: bool,
    double_strike: bool,
    shares_keywords: bool,
    anthem: f64,
    tokens: f64,
    token_count: u32,
    equip: Option<(Cost, f64)>,
    /// Taps for its own (nonmana) ability, so a combo needs it a turn early.
    taps: bool,
}

struct Rx {
    mana_line: Regex,
    ritual: Regex,
    land_search: Regex,
    treasure: Regex,
    draw: Regex,
    draw_each: Regex,
    tutor: Regex,
    transmute: Regex,
    anthem: Regex,
    tokens: Regex,
    equip: Regex,
    equip_bonus: Regex,
    etb: Regex,
    mv_limit: Regex,
    power_limit: Regex,
}

static RX: LazyLock<Rx> = LazyLock::new(|| {
    let r = |s: &str| Regex::new(s).unwrap();
    Rx {
        mana_line: r(r"(?m)^\(?([^:\n]*\{t\}[^:\n]*): add ([^.\n]*)"),
        ritual: r(r"(?m)^add ((?:\{[wubrgc]\})+)"),
        land_search: r(r"search your library for ([^.]*?)(?:land|plains|island|swamp|mountain|forest)[^.]* cards?\b[^.]*onto the battlefield[^.]*"),
        treasure: r(r"create (a|one|two|three|four|five) (?:tapped )?treasure tokens?"),
        draw: r(r"draw (a|one|two|three|four|five|six|seven) (?:additional )?cards?"),
        draw_each: r(r"at the beginning of your (?:upkeep|draw step|end step|precombat main phase)[^.\n]*draw (a|one|two|three|an additional) (?:additional )?cards?"),
        tutor: r(r"search your library for (?:an?|one|two|up to (?:one|two|three)) ([^.]*?)cards?\b([^.]*)(\.[^.]*)?"),
        transmute: r(r"transmute ((?:\{[^}]+\})+)"),
        anthem: r(r"(?:^|\n|, )(?:other )?creatures you control (?:of the chosen (?:color|type) )?get \+(\d+)/"),
        tokens: r(r"create (a|one|two|three|four|five|six) (?:tapped )?(\d+)/\d+[^.]*creature tokens?"),
        equip: r(r"(?m)^equip(?: legendary creature)?[ —-]*((?:\{[^}]+\})+)"),
        equip_bonus: r(r"equipped creature gets \+(\d+)/"),
        etb: r(r"^when(?:ever)? [^,.]*?\benters\b"),
        mv_limit: r(r"mana value (\d+|x) or less"),
        power_limit: r(r"power (\d+) or less"),
    }
});

/// "a", "two"… as a number.
fn number(word: &str) -> u32 {
    match word {
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        _ => 1,
    }
}

/// The amount and colors of an "Add …" text.
fn read_mana(add: &str, identity: u8) -> (u32, u8) {
    let symbols: Vec<u8> = add
        .split('{')
        .skip(1)
        .filter_map(|p| p.split('}').next())
        .map(|s| color_mask(&s.to_uppercase()))
        .filter(|m| *m != 0)
        .collect();
    let any = ["any color", "any one color", "chosen color", "that color", "color identity", "any type", "any combination", "colors"]
        .iter()
        .any(|k| add.contains(k));
    if !symbols.is_empty() {
        let mask = symbols.iter().fold(0, |m, s| m | s);
        let n = if add.contains(" or ") { 1 } else { symbols.len() as u32 };
        return (n, mask);
    }
    let n = add.split_whitespace().find_map(|w| matches!(w, "two" | "three" | "four" | "five").then(|| number(w))).unwrap_or(1);
    (n, if any && identity != 0 { identity | C } else { C })
}

impl Gold {
    fn read(card: &Card, power: Option<f64>, identity: u8) -> Self {
        let front = card.type_line.split("//").next().unwrap_or("").to_lowercase();
        let whole = card.type_line.to_lowercase();
        // MDFCs with a land face count as lands; cards that transform into
        // one (Dowsing Dagger) don't.
        let land = front.contains("land") || (whole.contains("land") && !card.oracle_text.to_lowercase().contains("transform"));
        let creature = front.contains("creature");
        let spell = !land && (front.contains("instant") || front.contains("sorcery"));
        let short = card.name.split([',', '/']).next().unwrap_or(&card.name).trim().to_lowercase();
        let text = card.oracle_text.to_lowercase();
        let text = text.split("\n//\n").next().unwrap_or("").replace(&short, "this");
        let roles = classify_card(card);
        let cost = Cost::parse(card.mana_cost.split("//").next().unwrap_or(""));

        // What it does once when cast: a spell's whole text, or a
        // permanent's enters-the-battlefield lines. "If an opponent controls
        // more lands" doesn't happen in a solo game.
        let once: String = text
            .lines()
            .filter(|l| spell || (RX.etb.is_match(l) && !l.contains("if an opponent")))
            .collect::<Vec<_>>()
            .join("\n");

        let mut mana = None::<Mana>;
        let mut burst = None::<Mana>;
        for m in RX.mana_line.captures_iter(&text) {
            let (price, add) = (&m[1], &m[2]);
            if ["discard", "exile", "remove", "tap an untapped", "tap two", "return", "sacrifice a"].iter().any(|k| price.contains(k)) {
                continue;
            }
            let (n, mask) = read_mana(add, identity);
            let paid = Cost::parse(&price.to_uppercase()).total();
            let once_only = price.contains("sacrifice") || text.contains("doesn't untap during your untap step");
            let when = if add.contains("among legendary") {
                When::Legend
            } else if add.contains("for each creature you control") {
                When::PerCreature
            } else {
                When::Always
            };
            if paid >= n {
                continue;
            }
            let made = Mana { mask, n: n - paid, when };
            let slot = if once_only && !land { &mut burst } else { &mut mana };
            match slot {
                // Painlands: a second ability adds its colors.
                Some(have) => {
                    have.mask |= made.mask;
                    have.n = have.n.max(made.n);
                }
                None => *slot = Some(made),
            }
        }
        if land && mana.is_none() {
            let types = [("plains", 1u8), ("island", 2), ("swamp", 4), ("mountain", 8), ("forest", 16)];
            let mut mask = types.iter().filter(|(t, _)| whole.contains(t)).fold(0, |m, (_, b)| m | b);
            if mask == 0 {
                // Fetch lands and anything unusual.
                mask = if text.contains("search your library") { identity | C } else { color_mask(&card.produced_mana) };
            }
            mana = Some(Mana { mask: if mask == 0 { C } else { mask }, n: 1, when: When::Always });
        }
        if spell {
            if let Some(m) = RX.ritual.captures(&text) {
                let (n, mask) = read_mana(&m[1], identity);
                burst = Some(Mana { mask, n, when: When::Always });
            }
        }
        if let Some(m) = RX.treasure.captures(&once) {
            burst = Some(Mana { mask: identity | C, n: number(&m[1]), when: When::Always });
        }

        let lands_fetched = RX.land_search.find(&once).map_or(0, |m| {
            let t = m.as_str();
            let all = ["put them", "put those", "put both"].iter().any(|k| t.contains(k));
            if t.contains("two") && all { 2 } else { 1 }
        });
        let draw = if lands_fetched > 0 { 0 } else { RX.draw.captures(&once).map_or(0, |m| number(&m[1])) };
        let draw_each_turn = if spell { 0 } else { RX.draw_each.captures(&text).map_or(0, |m| number(&m[1])) };

        let printed = power.unwrap_or(if creature { (card.cmc * 0.8).round().max(1.0) } else { 0.0 });
        let idle = text.contains("defender") || text.contains("isn't a creature") || text.contains("this can't attack");
        let own_keywords: String =
            text.lines().filter(|l| !l.contains("whenever") && !l.contains("you control") && l.len() < 90).collect::<Vec<_>>().join("\n");
        let tokens = RX.tokens.captures(&once);
        Gold {
            name: card.name.clone(),
            land,
            creature,
            permanent: !spell,
            // Theros gods aren't creatures without the devotion.
            legend: front.contains("legendary") && ((creature && !text.contains("isn't a creature")) || front.contains("planeswalker")),
            cmc: card.cmc,
            tapped: land && TAPPED.is_match(&text),
            untapped_with: UNLESS.captures(&text).filter(|_| land).map(|m| m[1].to_string()),
            types: whole.clone(),
            mana,
            burst,
            pitch: text.contains("exile a nonartifact, nonland card from your hand") || text.contains("discard a land card"),
            lands_fetched,
            draw,
            draw_each_turn,
            tutor: None,
            reactive: !creature
                && (roles.removal || roles.counter || roles.wipe || (spell && roles.protection))
                && lands_fetched == 0
                && draw == 0,
            power: if creature && !idle { printed } else { 0.0 },
            haste: creature && own_keywords.contains("haste"),
            double_strike: creature && own_keywords.contains("double strike"),
            shares_keywords: text.contains("the same is true for") && text.contains("double strike"),
            anthem: if spell { 0.0 } else { RX.anthem.captures(&text).map_or(0.0, |m| m[1].parse().unwrap_or(0.0)) },
            token_count: tokens.as_ref().map_or(0, |m| number(&m[1])),
            tokens: tokens.as_ref().map_or(0.0, |m| m[2].parse().unwrap_or(0.0)),
            equip: RX
                .equip
                .captures(&text)
                .map(|m| (Cost::parse(&m[1].to_uppercase()), RX.equip_bonus.captures(&text).map_or(0.0, |b| b[1].parse().unwrap_or(0.0)))),
            taps: creature && text.lines().any(|l| l.split(':').next().is_some_and(|c| l.contains(':') && c.contains("{t}")) && !l.contains(": add ")),
            cost,
        }
    }

}

static TAPPED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"this (?:land )?enters tapped(?:\.|$|\n)|onto the battlefield tapped, then shuffle").unwrap());

static UNLESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"enters tapped unless ([^.\n]*)").unwrap());

/// What a tutor may find: `qualifier` is the text between "search your
/// library for a" and "card", `rest` what follows. None = can't (or not
/// something the rules here can read).
fn tutor_finds(qualifier: &str, rest: &str, self_mv: f64, target: &Card, target_power: Option<f64>) -> bool {
    let types = target.type_line.to_lowercase();
    if rest.contains("named ") || rest.contains("same name") {
        return false;
    }
    if let Some(m) = RX.mv_limit.captures(rest) {
        if target.cmc > m[1].parse::<f64>().unwrap_or(3.0) {
            return false;
        }
    } else if rest.contains("same mana value") {
        if target.cmc != self_mv {
            return false;
        }
    } else if let Some(m) = RX.power_limit.captures(rest) {
        if target_power.unwrap_or(9.0) > m[1].parse::<f64>().unwrap_or(0.0) {
            return false;
        }
    } else if rest.trim_start().starts_with("with ") {
        return false;
    }
    let q = qualifier.trim().trim_end_matches(',');
    if q.is_empty() {
        return true;
    }
    q.replace(", or ", " or ").replace(", ", " or ").replace("and/or", "or").split(" or ").any(|option| {
        option.split_whitespace().filter(|w| !matches!(*w, "a" | "an")).all(|w| match w {
            "permanent" => !types.contains("instant") && !types.contains("sorcery"),
            "nonland" => !types.contains("land"),
            "noncreature" => !types.contains("creature"),
            "white" => target.mana_cost.contains('W'),
            "blue" => target.mana_cost.contains('U'),
            "black" => target.mana_cost.contains('B'),
            "red" => target.mana_cost.contains('R'),
            "green" => target.mana_cost.contains('G'),
            word => types.split(|c: char| !c.is_alphanumeric() && c != '-').any(|t| t == word),
        })
    })
}

/// How a card tutors, if casting it finds a card.
fn read_tutor(card: &Card, gold: &Gold, all: &[(Card, Option<f64>)]) -> Option<(Vec<bool>, Dest, Cost)> {
    if gold.lands_fetched > 0 || gold.land || !classify_card(card).tutor {
        return None;
    }
    let text = card.oracle_text.to_lowercase();
    let transmute = RX.transmute.captures(&text).map(|m| Cost::parse(&m[1].to_uppercase()));
    let source: String = if transmute.is_some() || !gold.permanent {
        text
    } else {
        text.lines().filter(|l| RX.etb.is_match(l)).collect::<Vec<_>>().join("\n")
    };
    let m = RX.tutor.captures(&source)?;
    let rest = format!("{}{}", &m[2], m.get(3).map_or("", |x| x.as_str()));
    let place = [("into your hand", Dest::Hand), ("on top", Dest::Top), ("onto the battlefield", Dest::Battlefield)]
        .into_iter()
        .filter_map(|(k, d)| rest.find(k).map(|i| (i, d)))
        .min_by_key(|(i, _)| *i)?
        .1;
    let finds: Vec<bool> = all.iter().map(|(t, p)| tutor_finds(&m[1], &m[2], card.cmc, t, *p)).collect();
    Some((finds, place, transmute.unwrap_or_else(|| gold.cost.with_x(3))))
}

/// A combo line resolved to card ids and costs.
struct Line {
    pieces: Vec<Piece>,
    activation: Cost,
    finishes: bool,
    attacks: bool,
}

struct Piece {
    id: usize,
    cost: Cost,
    /// Cast during the combo itself, already counted in the mana it needs.
    included: bool,
}

static COUNTERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(one|two|three|four|five|six|\d+)(?: or more)? (?:\+1/\+1|charge) counters?").unwrap());

fn resolve_line(spec: &ComboSpec, find: &HashMap<String, usize>, cards: &[Gold]) -> Option<Line> {
    if spec.cards.len() < 2 {
        return None;
    }
    let text = spec.text.to_lowercase();
    // X permanents (Walking Ballista) need the counters the combo asks for.
    let counters = COUNTERS.captures(&text).map(|m| m[1].parse().unwrap_or_else(|_| number(&m[1])));
    let needed = Cost::parse(&spec.mana_needed);
    let mut pieces = Vec::new();
    for (i, name) in spec.cards.iter().enumerate() {
        let id = *find.get(&name.to_lowercase())?;
        let card = &cards[id];
        let zone = spec.zones.get(i).map(String::as_str).unwrap_or("");
        let included = !zone.is_empty() && zone.chars().all(|c| c == 'H' || c == 'C') && needed.total() + needed.x > 0;
        let x = if card.permanent { counters.unwrap_or(2) } else { 1 };
        pieces.push(Piece { id, cost: card.cost.with_x(x), included });
    }
    Some(Line {
        pieces,
        activation: needed.with_x(1),
        finishes: spec.finishes,
        attacks: ["attack", "combat damage", "combat phase"].iter().any(|k| text.contains(k)),
    })
}

// ---------------------------------------------------------------------------
// Playing a game
// ---------------------------------------------------------------------------

/// Something that happened, kept compact; written out only for shown games.
#[derive(Debug, Clone, Copy)]
enum Ev {
    Draw(usize),
    Land(usize, bool),
    Cast(usize),
    Commander(usize),
    Tutor(usize, usize),
    Equip(usize),
    Drew(usize, usize),
    Hit(u32),
    Out(u32),
    Combo(usize),
    Mana(u32),
}

struct Table<'a> {
    cards: &'a [Gold],
    lines: &'a [Line],
    /// Card ids of the commanders.
    commanders: &'a [usize],
    opponents: u32,
    life: f64,
    commander_damage: Option<f64>,
}

#[derive(Default)]
struct Game {
    events: Vec<(u8, Ev)>,
    win: Option<(u8, Option<usize>)>,
    first_combo: Option<(u8, usize)>,
    line_turns: Vec<u8>,
    first_knockout: Option<u8>,
    commander_turn: Option<u8>,
    mana: [u32; TURNS + 1],
}

/// Everything on our side of the table during one game.
struct State<'a> {
    t: &'a Table<'a>,
    library: &'a mut Vec<usize>,
    pos: usize,
    hand: Vec<usize>,
    /// Permanents with the turn they arrived.
    board: Vec<(usize, u8)>,
    in_command: Vec<usize>,
    /// Untapped mana this turn, one color mask each.
    pool: Vec<u8>,
    /// One-shot mana kept until used (Treasures, Lotus Petal).
    bank: Vec<u8>,
    made: u32,
    extra_lands: Vec<(u8, u8)>,
    token_power: Vec<(f64, u8)>,
    equipped: Vec<usize>,
    amber: Vec<(u8, u32)>,
    turn: u8,
    out: Game,
}

impl State<'_> {
    fn log(&mut self, ev: Ev) {
        self.out.events.push((self.turn, ev));
    }

    fn on_board(&self, id: usize) -> Option<u8> {
        self.board.iter().find(|(c, _)| *c == id).map(|(_, t)| *t)
    }

    /// Whether a land would enter tapped right now.
    fn enters_tapped(&self, id: usize) -> bool {
        let cards = self.t.cards;
        let card = &cards[id];
        let Some(needs) = &card.untapped_with else { return card.tapped };
        let lands = || self.board.iter().map(|(c, _)| &cards[*c]).filter(|c| c.land);
        let count = lands().count() + self.extra_lands.len();
        let basics = lands().filter(|c| c.types.contains("basic")).count() + self.extra_lands.len();
        if needs.contains("legendary creature") {
            !self.board.iter().any(|(c, _)| cards[*c].legend && cards[*c].creature)
        } else if needs.contains("or fewer other lands") {
            count > 2
        } else if needs.contains("or more basic lands") {
            basics < 2
        } else if needs.contains("or more other lands") {
            count < 2
        } else if needs.contains("opponents") {
            self.t.opponents < 2
        } else {
            // "a Plains or an Island"; anything else (paying life) is met.
            let named: Vec<&str> =
                ["plains", "island", "swamp", "mountain", "forest"].into_iter().filter(|t| needs.contains(t)).collect();
            !named.is_empty() && !lands().any(|c| named.iter().any(|t| c.types.contains(t)))
        }
    }

    fn creatures(&self) -> u32 {
        self.board.iter().filter(|(c, _)| self.t.cards[*c].creature).count() as u32 + self.token_power.len() as u32
    }

    fn add_mana(&mut self, mana: Mana) {
        let n = match mana.when {
            When::Always => mana.n,
            When::PerCreature => self.creatures(),
            When::Legend => {
                if !self.board.iter().any(|(c, _)| self.t.cards[*c].legend) {
                    self.amber.push((mana.mask, mana.n));
                    return;
                }
                mana.n
            }
        };
        self.made += n;
        self.pool.extend(std::iter::repeat_n(mana.mask, n as usize));
    }

    fn draw(&mut self) -> Option<usize> {
        let id = *self.library.get(self.pos)?;
        self.pos += 1;
        self.hand.push(id);
        Some(id)
    }

    /// A permanent (or spell) resolves: mana, lands, cards, tokens.
    fn resolve(&mut self, id: usize) {
        let card = &self.t.cards[id];
        let tapped = self.enters_tapped(id);
        if card.permanent {
            self.board.push((id, self.turn));
            if let Some(mana) = card.mana {
                if !tapped && (!card.creature || card.haste) {
                    self.add_mana(mana);
                }
            }
            if card.legend {
                for (mask, n) in std::mem::take(&mut self.amber) {
                    self.made += n;
                    self.pool.extend(std::iter::repeat_n(mask, n as usize));
                }
            }
        }
        if let Some(b) = card.burst {
            if card.permanent {
                self.bank.extend(std::iter::repeat_n(b.mask, b.n as usize));
            } else {
                self.pool.extend(std::iter::repeat_n(b.mask, b.n as usize));
            }
        }
        for _ in 0..card.lands_fetched {
            // A basic from the library, tapped.
            let cards = self.t.cards;
            if let Some(i) = (self.pos..self.library.len()).find(|i| cards[self.library[*i]].land) {
                let land = self.library.remove(i);
                self.extra_lands.push((cards[land].mana.map_or(C, |m| m.mask), self.turn));
            }
        }
        for _ in 0..card.token_count {
            self.token_power.push((card.tokens, self.turn));
        }
        for _ in 0..card.draw {
            if let Some(drawn) = self.draw() {
                self.log(Ev::Drew(id, drawn));
            }
        }
    }

    /// Pay from this turn's mana, then with one-shot mana if `spend_bank`.
    fn pay(&mut self, cost: &Cost, spend_bank: bool) -> bool {
        if pay(&mut self.pool, cost) {
            return true;
        }
        if !spend_bank || self.bank.is_empty() {
            return false;
        }
        let mut all = self.pool.clone();
        all.extend(&self.bank);
        if !pay(&mut all, cost) {
            return false;
        }
        // Whatever is left over keeps its one-shot mana banked.
        let left = all.len().min(self.bank.len());
        self.bank = all.split_off(all.len() - left);
        self.pool = all;
        true
    }

    fn can_pay(&self, cost: &Cost) -> bool {
        self.pool.len() as u32 >= cost.total() && pay(&mut self.pool.clone(), cost)
    }

    /// Where a piece is: Some(true) on the battlefield, Some(false) castable
    /// from hand or the command zone, None not found yet.
    fn piece(&self, id: usize) -> Option<bool> {
        if self.on_board(id).is_some() {
            Some(true)
        } else if self.hand.contains(&id) || self.in_command.contains(&id) {
            Some(false)
        } else {
            None
        }
    }

    fn missing(&self, line: &Line) -> usize {
        line.pieces.iter().filter(|p| self.piece(p.id).is_none()).count()
    }

    /// Go for a combo: every piece available, not summoning sick where that
    /// matters, and all of it payable right now (rituals in hand help).
    fn try_combo(&mut self) -> bool {
        for (index, line) in self.t.lines.iter().enumerate() {
            if self.out.line_turns[index] != 0 || self.missing(line) > 0 {
                continue;
            }
            let cards = self.t.cards;
            let mut cost = line.activation.clone();
            let mut ready = true;
            for p in &line.pieces {
                let arrived = self.on_board(p.id);
                let card = &cards[p.id];
                if card.taps && !card.haste && arrived.is_none_or(|t| t >= self.turn) {
                    ready = false;
                }
                if arrived.is_none() && !p.included {
                    cost.add(&p.cost);
                }
            }
            if line.attacks
                && !self.board.iter().any(|(c, t)| cards[*c].creature && cards[*c].power > 0.0 && (*t < self.turn || cards[*c].haste))
            {
                ready = false;
            }
            if !ready {
                continue;
            }
            let mut pool = self.pool.clone();
            pool.extend(&self.bank);
            let mut used = Vec::new();
            let mut paid = pay(&mut pool.clone(), &cost);
            if !paid {
                for &id in &self.hand {
                    let card = &cards[id];
                    if card.permanent || line.pieces.iter().any(|p| p.id == id) {
                        continue;
                    }
                    if let Some(b) = card.burst {
                        if b.n > card.cost.total() && pay(&mut pool, &card.cost) {
                            pool.extend(std::iter::repeat_n(b.mask, b.n as usize));
                            used.push(id);
                        }
                    }
                }
                paid = !used.is_empty() && pay(&mut pool, &cost);
            }
            if !paid {
                continue;
            }
            self.out.line_turns[index] = self.turn;
            if self.out.first_combo.is_none() {
                self.out.first_combo = Some((self.turn, index));
            }
            if line.finishes {
                for id in used {
                    self.log(Ev::Cast(id));
                }
                for p in &line.pieces {
                    if self.on_board(p.id).is_none() {
                        self.log(if self.in_command.contains(&p.id) { Ev::Commander(p.id) } else { Ev::Cast(p.id) });
                    }
                }
                self.log(Ev::Combo(index));
                self.out.win = Some((self.turn, Some(index)));
                return true;
            }
        }
        false
    }

    /// Cast the best thing the pilot can afford. False when done.
    fn cast_something(&mut self) -> bool {
        let cards = self.t.cards;
        // Closest combo: how many pieces are missing, and which cards are in it.
        let closest = self.t.lines.iter().filter(|l| l.finishes).map(|l| self.missing(l)).min();
        let wanted = |s: &Self, id: usize| s.t.lines.iter().any(|l| l.finishes && l.pieces.iter().any(|p| p.id == id));

        // 1. Mana that's repeatable or free, cheapest first.
        let mana = self
            .hand
            .iter()
            .copied()
            .filter(|&id| {
                let c = &cards[id];
                !c.land
                    && (c.mana.is_some() || c.lands_fetched > 0 || (c.burst.is_some() && c.permanent))
                    && c.cost.x == 0
                    && c.cost.total() <= 5
                    && (!c.pitch || self.hand.len() > 2)
                    && self.can_pay(&c.cost)
            })
            .min_by_key(|&id| cards[id].cost.total());
        if let Some(id) = mana {
            let cost = cards[id].cost.clone();
            self.pay(&cost, false);
            self.leave_hand(id);
            if cards[id].pitch {
                let spare = self.hand.iter().copied().filter(|&h| !wanted(self, h)).max_by_key(|&h| cards[h].cost.total());
                if let Some(spare) = spare {
                    self.leave_hand(spare);
                }
            }
            self.log(Ev::Cast(id));
            self.resolve(id);
            return true;
        }

        // 2. Tutor for a missing combo piece.
        for i in 0..self.hand.len() {
            let id = self.hand[i];
            let Some((finds, dest, cost)) = &cards[id].tutor else { continue };
            if !self.can_pay(cost) {
                continue;
            }
            let target = self
                .t
                .lines
                .iter()
                .filter(|l| l.finishes)
                .filter_map(|l| {
                    let t = l.pieces.iter().find(|p| finds[p.id] && self.piece(p.id).is_none())?;
                    Some((self.missing(l), t.id))
                })
                .min();
            let Some((_, target)) = target else { continue };
            let Some(at) = (self.pos..self.library.len()).find(|i| self.library[*i] == target) else { continue };
            self.pay(cost, false);
            self.leave_hand(id);
            self.library.remove(at);
            self.log(Ev::Tutor(id, target));
            match dest {
                Dest::Hand => self.hand.push(target),
                Dest::Top => self.library.insert(self.pos, target),
                Dest::Battlefield => self.resolve(target),
            }
            if cards[id].creature {
                self.resolve(id);
            }
            return true;
        }

        // 3. A combo piece that can go down early, once the line is close.
        if closest.is_some_and(|m| m <= 1) {
            let piece = self
                .t
                .lines
                .iter()
                .filter(|l| l.finishes && self.missing(l) == closest.unwrap_or(0))
                .flat_map(|l| {
                    let done = self.missing(l) == 0;
                    l.pieces.iter().filter(move |p| !p.included && (done || cards[p.id].cost.x == 0))
                })
                .filter(|p| cards[p.id].permanent && !cards[p.id].land && self.piece(p.id) == Some(false) && self.can_pay(&p.cost))
                .min_by_key(|p| p.cost.total())
                .map(|p| (p.id, p.cost.clone()));
            if let Some((id, cost)) = piece {
                self.pay(&cost, false);
                self.cast_from_anywhere(id);
                return true;
            }
        }

        // 4. The commander.
        let commander = self.in_command.iter().copied().find(|&id| {
            let mut all = self.pool.clone();
            all.extend(&self.bank);
            pay(&mut all, &cards[id].cost.with_x(0))
        });
        if let Some(id) = commander {
            let cost = cards[id].cost.with_x(0);
            self.pay(&cost, true);
            self.cast_from_anywhere(id);
            return true;
        }

        // 5. Cards, then the biggest threat or Equipment.
        let spell = self
            .hand
            .iter()
            .copied()
            .filter(|&id| {
                let c = &cards[id];
                !c.land
                    && !c.reactive
                    && c.cost.x == 0
                    && (c.permanent || c.draw > 0 || c.token_count > 0)
                    && !(c.pitch)
                    && self.can_pay(&c.cost)
            })
            .max_by_key(|&id| (cards[id].draw > 0 || cards[id].draw_each_turn > 0, cards[id].cost.total()));
        if let Some(id) = spell {
            let cost = cards[id].cost.clone();
            self.pay(&cost, false);
            self.leave_hand(id);
            self.log(Ev::Cast(id));
            self.resolve(id);
            return true;
        }

        // 6. Equip.
        if self.creatures() > 0 {
            let gear = self.board.iter().map(|(c, _)| *c).find(|c| {
                !self.equipped.contains(c) && cards[*c].equip.as_ref().is_some_and(|(cost, bonus)| *bonus > 0.0 && self.can_pay(cost))
            });
            if let Some(id) = gear {
                let cost = cards[id].equip.as_ref().unwrap().0.clone();
                self.pay(&cost, false);
                self.equipped.push(id);
                self.log(Ev::Equip(id));
                return true;
            }
        }
        false
    }

    fn leave_hand(&mut self, id: usize) {
        if let Some(i) = self.hand.iter().position(|c| *c == id) {
            self.hand.swap_remove(i);
        }
    }

    fn cast_from_anywhere(&mut self, id: usize) {
        if let Some(i) = self.in_command.iter().position(|c| *c == id) {
            self.in_command.remove(i);
            self.out.commander_turn.get_or_insert(self.turn);
            self.log(Ev::Commander(id));
        } else {
            self.leave_hand(id);
            self.log(Ev::Cast(id));
        }
        self.resolve(id);
    }

    /// Unblocked combat damage this turn: (all of it, the commander's share).
    fn combat(&self) -> (f64, f64) {
        let cards = self.t.cards;
        let shares = self.board.iter().any(|(c, _)| cards[*c].shares_keywords);
        let all_haste = shares && self.board.iter().any(|(c, _)| cards[*c].haste);
        let all_double = shares && self.board.iter().any(|(c, _)| cards[*c].double_strike);
        let anthem: f64 = self.board.iter().map(|(c, _)| cards[*c].anthem).sum();
        let bonus: f64 = self.equipped.iter().map(|c| cards[*c].equip.as_ref().map_or(0.0, |e| e.1)).sum();
        // The commander carries Equipment, or else the biggest attacker.
        let mut attackers: Vec<(f64, bool, bool)> = Vec::new();
        for (c, arrived) in &self.board {
            let card = &cards[*c];
            // Mana creatures stay home.
            if card.creature && card.power > 0.0 && card.mana.is_none() && (*arrived < self.turn || card.haste || all_haste) {
                attackers.push((card.power + anthem - card.anthem, card.double_strike || all_double, self.t.commanders.contains(c)));
            }
        }
        for (power, arrived) in &self.token_power {
            if *arrived < self.turn || all_haste {
                attackers.push((power + anthem, all_double, false));
            }
        }
        let carrier = (0..attackers.len()).max_by(|a, b| {
            let key = |i: usize| (attackers[i].2 as u8 as f64) * 100.0 + attackers[i].0 * if attackers[i].1 { 2.0 } else { 1.0 };
            key(*a).total_cmp(&key(*b))
        });
        let (mut total, mut commander) = (0.0, 0.0);
        for (i, (power, double, is_commander)) in attackers.iter().enumerate() {
            let hit = (power.max(0.0) + if Some(i) == carrier { bonus } else { 0.0 }) * if *double { 2.0 } else { 1.0 };
            total += hit;
            if *is_commander {
                commander += hit;
            }
        }
        (total, commander)
    }
}

/// Play one game. `library` is shuffled; `hand` is the kept opening hand.
fn play(t: &Table, library: &mut Vec<usize>, pos: usize, hand: Vec<usize>) -> Game {
    let mut s = State {
        t,
        library,
        pos,
        hand,
        board: Vec::with_capacity(24),
        in_command: t.commanders.to_vec(),
        pool: Vec::with_capacity(24),
        bank: Vec::new(),
        made: 0,
        extra_lands: Vec::new(),
        token_power: Vec::new(),
        equipped: Vec::new(),
        amber: Vec::new(),
        turn: 0,
        out: Game { line_turns: vec![0; t.lines.len()], events: Vec::with_capacity(64), ..Default::default() },
    };
    let mut life = t.life;
    let mut commander_hits = 0.0;
    let mut alive = t.opponents;

    for turn in 1..=TURNS as u8 {
        s.turn = turn;
        s.pool.clear();
        s.amber.clear();
        s.made = 0;
        for i in 0..s.board.len() {
            if let Some(mana) = t.cards[s.board[i].0].mana {
                s.add_mana(mana);
            }
        }
        for i in 0..s.extra_lands.len() {
            let mask = s.extra_lands[i].0;
            s.pool.push(mask);
            s.made += 1;
        }

        // In multiplayer everyone draws on turn 1.
        if t.opponents > 1 || turn > 1 {
            if let Some(id) = s.draw() {
                s.log(Ev::Draw(id));
            }
        }
        let extra: u32 = s.board.iter().map(|(c, _)| t.cards[*c].draw_each_turn).sum();
        for _ in 0..extra {
            if let Some(id) = s.draw() {
                s.log(Ev::Draw(id));
            }
        }

        // Land: a new color first, then one that's usable now.
        let have = s.pool.iter().fold(0u8, |m, p| m | p);
        let land = s.hand.iter().copied().filter(|&id| t.cards[id].land).max_by_key(|&id| {
            let c = &t.cards[id];
            let mana = c.mana.map_or((0, 0), |m| (((m.mask & !C) & !have).count_ones(), m.n));
            (mana.0.min(1), !s.enters_tapped(id), mana.1, mana.0)
        });
        if let Some(id) = land {
            s.leave_hand(id);
            let tapped = s.enters_tapped(id);
            s.log(Ev::Land(id, tapped));
            s.resolve(id);
        }

        loop {
            if s.try_combo() || !s.cast_something() {
                break;
            }
        }
        s.out.mana[turn as usize] = s.made;
        let made = s.made;
        s.log(Ev::Mana(made));
        if s.out.win.is_some() {
            break;
        }

        let (hit, commander) = s.combat();
        if hit > 0.0 {
            s.log(Ev::Hit(hit as u32));
            life -= hit;
            commander_hits += commander;
            if life <= 0.0 || t.commander_damage.is_some_and(|d| commander_hits >= d) {
                alive -= 1;
                s.log(Ev::Out(t.opponents - alive));
                s.out.first_knockout.get_or_insert(turn);
                life = t.life;
                commander_hits = 0.0;
                if alive == 0 {
                    s.out.win = Some((turn, None));
                    break;
                }
            }
        }
    }
    s.out
}

// ---------------------------------------------------------------------------
// The simulation
// ---------------------------------------------------------------------------

/// Goldfish a deck using the complete combos from a Spellbook report.
pub fn goldfish(
    deck: &ParsedDeck,
    db: &CardDb,
    combos: Option<&ComboReport>,
    runs: u32,
) -> Result<GoldfishResult> {
    let specs = combos
        .map(|report| {
            report
                .variants
                .iter()
                .filter(|line| !line.almost && line.cards.len() >= 2)
                .map(|line| ComboSpec {
                    cards: line.cards.clone(),
                    result: line.result.clone(),
                    finishes: line.finishes.unwrap_or(true),
                    mana_needed: line.mana_needed.clone(),
                    zones: line.zones.clone(),
                    text: line.prerequisites.iter().chain(&line.steps).cloned().collect::<Vec<_>>().join("\n"),
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    goldfish_specs(deck, db, &specs, runs)
}

/// Goldfish with combo lines known only by their cards (each counts as a
/// win once its pieces are paid for).
pub fn goldfish_with_combo_lines(
    deck: &ParsedDeck,
    db: &CardDb,
    combo_lines: &[Vec<String>],
    runs: u32,
) -> Result<GoldfishResult> {
    let specs: Vec<ComboSpec> =
        combo_lines.iter().map(|cards| ComboSpec { cards: cards.clone(), finishes: true, ..Default::default() }).collect();
    goldfish_specs(deck, db, &specs, runs)
}

/// The turn by which half of `runs` games got there; None if they didn't.
fn median_turn(counts: &[u64], total: u64) -> Option<u8> {
    let mut seen = 0;
    counts.iter().enumerate().find_map(|(turn, n)| {
        seen += n;
        (total > 0 && seen * 2 >= total && seen > 0).then_some(turn as u8)
    })
}

/// Play `runs` solo games of up to 12 turns.
///
/// Opening hands: 2–5 lands keep; otherwise a free seven, then one to six.
/// Each turn: untap, draw, land, then the pilot goes for a combo it can pay
/// for, or casts mana, tutors, combo pieces, the commander, card draw,
/// threats and Equip, and attacks. Nobody blocks or interacts.
pub fn goldfish_specs(deck: &ParsedDeck, db: &CardDb, specs: &[ComboSpec], runs: u32) -> Result<GoldfishResult> {
    let mut all: Vec<(Card, Option<f64>)> = Vec::new();
    let mut find: HashMap<String, usize> = HashMap::new();
    let mut library = Vec::<usize>::new();
    let mut commanders = Vec::<usize>::new();
    let mut identity = 0u8;
    let mut power_estimated = false;
    for (entry, is_commander) in deck.commanders.iter().map(|e| (e, true)).chain(deck.main.iter().map(|e| (e, false))) {
        let Some(card) = db.get_card(&entry.name)? else { continue };
        let id = match find.get(&card.name.to_lowercase()) {
            Some(id) => *id,
            None => {
                let id = all.len();
                find.insert(card.name.to_lowercase(), id);
                if let Some((front, _)) = card.name.split_once(" // ") {
                    find.insert(front.to_lowercase(), id);
                }
                find.insert(entry.name.to_lowercase(), id);
                identity |= color_mask(&card.color_identity);
                let power = db.power(&card.oracle_id);
                power_estimated |= power.is_none() && card.type_line.contains("Creature");
                all.push((card, power));
                id
            }
        };
        if is_commander {
            commanders.push(id);
        } else {
            library.extend(std::iter::repeat_n(id, entry.quantity as usize));
        }
    }
    if library.len() < 70 {
        return Err(anyhow!("The parsed main deck is too small for a useful goldfish run."));
    }

    let mut cards: Vec<Gold> = all.iter().map(|(c, p)| Gold::read(c, *p, identity)).collect();
    for (i, (card, _)) in all.iter().enumerate() {
        cards[i].tutor = read_tutor(card, &cards[i], &all);
    }
    let resolved: Vec<(usize, Line)> =
        specs.iter().enumerate().filter_map(|(i, s)| Some((i, resolve_line(s, &find, &cards)?))).collect();
    let (spec_of, lines): (Vec<usize>, Vec<Line>) = resolved.into_iter().unzip();

    let opponents = if deck.format.commander_damage().is_some() { 3 } else { 1 };
    let table = Table {
        cards: &cards,
        lines: &lines,
        commanders: &commanders,
        opponents,
        life: deck.format.starting_life() as f64,
        commander_damage: deck.format.commander_damage().map(f64::from),
    };

    let mut keepable = 0u64;
    let mut mana_hits = [0u64; 3];
    let mut combo_counts = [0u64; TURNS + 1];
    let mut win_counts = [0u64; TURNS + 1];
    let mut knockouts = [0u64; TURNS + 1];
    let (mut combo_wins, mut combat_wins) = (0u64, 0u64);
    let mut first_line_hits = vec![0u64; lines.len()];
    let mut line_games = vec![(0u64, 0u64, 0u8); lines.len()];
    let (mut commander_games, mut commander_turns) = (0u64, 0u64);
    let mut mana_sum = [(0u64, 0u64); TURNS + 1];
    // The first game seen for each win turn (0 = no win), to show.
    type Kept = (Game, Vec<usize>, u8);
    let mut kept: Vec<Option<Kept>> = (0..=TURNS).map(|_| None).collect();
    let mut sample: Option<GameLog> = None;

    let mut rng = rand::rng();
    let deck_order = library.clone();
    for run in 0..runs {
        library.clone_from(&deck_order);
        library.shuffle(&mut rng);
        let mut mulligans = 0u8;
        let keep = |lib: &[usize]| (2..=5).contains(&lib[..7].iter().filter(|c| cards[**c].land).count());
        if keep(&library) {
            keepable += 1;
        } else {
            while mulligans < 2 && !keep(&library) {
                library.shuffle(&mut rng);
                mulligans += 1;
            }
        }
        let mut hand = library[..7].to_vec();
        if mulligans == 2 {
            // The first mulligan is free; this one puts a card back.
            let lands = hand.iter().filter(|c| cards[**c].land).count();
            let i = (0..7)
                .max_by_key(|i| {
                    let c = &cards[hand[*i]];
                    if c.land { if lands > 4 { 99 } else { 0 } } else { c.cmc as i32 + 1 }
                })
                .unwrap_or(0);
            let back = hand.swap_remove(i);
            library.push(back);
        }
        let opening = hand.clone();
        let game = play(&table, &mut library, 7, hand);

        for (slot, turn) in [3usize, 4, 5].into_iter().enumerate() {
            let won_before = game.win.is_some_and(|(t, _)| (t as usize) < turn);
            if won_before || game.mana[turn] as usize >= turn {
                mana_hits[slot] += 1;
            }
        }
        let last = game.win.map_or(TURNS, |(t, _)| t as usize);
        for turn in 1..=last {
            mana_sum[turn].0 += game.mana[turn] as u64;
            mana_sum[turn].1 += 1;
        }
        if let Some((turn, line)) = game.first_combo {
            combo_counts[turn as usize] += 1;
            first_line_hits[line] += 1;
        }
        for (i, turn) in game.line_turns.iter().enumerate().filter(|(_, t)| **t > 0) {
            let l = &mut line_games[i];
            l.0 += 1;
            l.1 += *turn as u64;
            l.2 = if l.2 == 0 { *turn } else { l.2.min(*turn) };
        }
        if let Some(turn) = game.first_knockout {
            knockouts[turn as usize] += 1;
        }
        if let Some(turn) = game.commander_turn {
            commander_games += 1;
            commander_turns += turn as u64;
        }
        if let Some((turn, line)) = game.win {
            win_counts[turn as usize] += 1;
            if line.is_some() { combo_wins += 1 } else { combat_wins += 1 }
        }
        if run == 0 {
            sample = Some(write_game(&game, &opening, mulligans, &cards, &lines, &spec_of, specs));
        }
        let slot = &mut kept[game.win.map_or(0, |(t, _)| t as usize)];
        if slot.is_none() {
            *slot = Some((game, opening, mulligans));
        }
    }

    let total = runs.max(1) as u64;
    let pct = |n: u64| n as f64 / total as f64 * 100.0;
    let by_turn = |counts: &[u64], last: u8| -> Vec<(u8, f64)> {
        let mut sum = 0;
        (1..=last)
            .map(|t| {
                sum += counts[t as usize];
                (t, pct(sum))
            })
            .collect()
    };
    let earliest = |counts: &[u64]| (1..counts.len()).find(|t| counts[*t] > 0).map(|t| t as u8);
    let likely = |counts: &[u64]| {
        (1..counts.len()).rev().max_by_key(|t| counts[*t]).filter(|t| counts[*t] > 0).map(|t| t as u8)
    };
    let combo_early = &combo_counts[..9];
    let combo_by = by_turn(combo_early, 8);
    let combo_total: u64 = combo_early.iter().sum();
    let earliest_win_turn = earliest(&win_counts);
    let median_win_turn = median_turn(&win_counts, total);

    let show = |slot: Option<u8>| {
        kept.get(slot.unwrap_or(0) as usize)
            .and_then(Option::as_ref)
            .map(|(g, hand, m)| write_game(g, hand, *m, &cards, &lines, &spec_of, specs))
    };
    let fastest_game = earliest_win_turn.and_then(|t| show(Some(t)));
    let typical_game = show(median_win_turn);

    let mut line_stats: Vec<LineStats> = lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let spec = &specs[spec_of[i]];
            let mut parts: Vec<String> = line
                .pieces
                .iter()
                .filter(|p| !p.included)
                .map(|p| {
                    let c = &cards[p.id];
                    let x = c.cost.x;
                    let x_note = if x > 0 { format!(" (X={})", (p.cost.generic - c.cost.generic) / x) } else { String::new() };
                    format!("{} {}{x_note}", c.name, p.cost.text())
                })
                .collect();
            if line.activation.total() > 0 {
                parts.push(format!("{} to run it", line.activation.text()));
            }
            let (games, sum, first) = line_games[i];
            LineStats {
                cards: spec.cards.clone(),
                result: spec.result.clone(),
                finishes: line.finishes,
                cost: parts.join(" + "),
                total_mana: line.activation.total() + line.pieces.iter().filter(|p| !p.included).map(|p| p.cost.total()).sum::<u32>(),
                games,
                earliest: (first > 0).then_some(first),
                average: (games > 0).then(|| sum as f64 / games as f64),
            }
        })
        .collect();
    line_stats.sort_by(|a, b| b.finishes.cmp(&a.finishes).then(b.games.cmp(&a.games)));

    let sample = sample.unwrap_or_default();
    let mut sample_log = vec![format!("Opening hand: {}", sample.opening_hand.join(", "))];
    sample_log.extend(sample.turns.iter().flat_map(|t| t.plays.iter().map(move |p| format!("T{}: {p}", t.turn))));

    Ok(GoldfishResult {
        runs,
        sample_log,
        sample_opening_hand: sample.opening_hand,
        keepable_pct: pct(keepable),
        three_mana_t3_pct: pct(mana_hits[0]),
        four_mana_t4_pct: pct(mana_hits[1]),
        five_mana_t5_pct: pct(mana_hits[2]),
        combo_by_t3_pct: combo_by[2].1,
        combo_by_t4_pct: combo_by[3].1,
        combo_by_t5_pct: combo_by[4].1,
        combo_by_t6_pct: combo_by[5].1,
        earliest_combo_turn: earliest(combo_early),
        most_likely_combo_turn: likely(combo_early),
        median_combo_turn: median_turn(combo_early, combo_total),
        combo_turn_exact_pct: (1..=8u8).map(|t| (t, pct(combo_early[t as usize]))).collect(),
        combo_by_turn_pct: combo_by,
        combo_turn_counts: (1..=8u8).map(|t| (t, combo_early[t as usize])).collect(),
        no_combo_by_t8_count: runs as u64 - combo_total,
        combo_line_hits: spec_of
            .iter()
            .zip(&first_line_hits)
            .filter(|(_, n)| **n > 0)
            .map(|(s, n)| (specs[*s].cards.clone(), *n))
            .collect(),
        combo_lines_checked: lines.len(),
        turns_simulated: TURNS as u8,
        opponents,
        life: deck.format.starting_life(),
        win_turn_counts: (1..=TURNS as u8).map(|t| (t, win_counts[t as usize])).collect(),
        win_by_turn_pct: by_turn(&win_counts, TURNS as u8),
        earliest_win_turn,
        most_likely_win_turn: likely(&win_counts),
        median_win_turn,
        combo_win_pct: pct(combo_wins),
        combat_win_pct: pct(combat_wins),
        no_win_pct: pct(total - (combo_wins + combat_wins).min(total)),
        median_first_knockout: median_turn(&knockouts, total),
        average_commander_turn: (commander_games > 0).then(|| commander_turns as f64 / commander_games as f64),
        average_mana: (1..=8u8)
            .map(|t| (t, mana_sum[t as usize].0 as f64 / mana_sum[t as usize].1.max(1) as f64))
            .collect(),
        lines: line_stats,
        fastest_game,
        typical_game,
        power_estimated,
        caveat: "Solo games: nobody blocks, removes or counters anything, so real games are slower. Token makers and other engines that need activating aren't played out, so those decks can be faster in combat than shown."
            .to_string(),
    })
}

/// Write a game's events out turn by turn.
fn write_game(
    game: &Game,
    opening: &[usize],
    mulligans: u8,
    cards: &[Gold],
    lines: &[Line],
    spec_of: &[usize],
    specs: &[ComboSpec],
) -> GameLog {
    let name = |id: usize| cards[id].name.as_str();
    let mut turns: Vec<GameTurn> = Vec::new();
    for (turn, ev) in &game.events {
        if turns.last().is_none_or(|t| t.turn != *turn) {
            turns.push(GameTurn { turn: *turn, ..Default::default() });
        }
        let t = turns.last_mut().unwrap();
        let text = match *ev {
            Ev::Mana(n) => {
                t.mana = n;
                continue;
            }
            Ev::Draw(id) => format!("Draw {}", name(id)),
            Ev::Land(id, tapped) => format!("Play {}{}", name(id), if tapped { " (tapped)" } else { "" }),
            Ev::Cast(id) => format!("Cast {}", name(id)),
            Ev::Commander(id) => format!("Cast {} from the command zone", name(id)),
            Ev::Tutor(id, found) => format!("{} finds {}", name(id), name(found)),
            Ev::Equip(id) => format!("Equip {}", name(id)),
            Ev::Drew(id, card) => format!("{} draws {}", name(id), name(card)),
            Ev::Hit(n) => format!("Attack for {n}"),
            Ev::Out(n) => format!("Opponent {n} is out"),
            Ev::Combo(i) => {
                let need = &lines[i].activation;
                let result = &specs[spec_of[i]].result;
                format!(
                    "{}{}",
                    if need.total() > 0 { format!("Pay {} and combo", need.text()) } else { "Combo".to_string() },
                    if result.is_empty() { String::new() } else { format!(": {result}") }
                )
            }
        };
        t.plays.push(text);
    }
    let line = game.win.and_then(|(_, l)| l).map(|i| &specs[spec_of[i]]);
    GameLog {
        win_turn: game.win.map(|(t, _)| t),
        kind: match game.win {
            Some((_, Some(_))) => "combo",
            Some((_, None)) => "combat",
            None => "",
        }
        .to_string(),
        line: line.map(|s| s.cards.clone()).unwrap_or_default(),
        result: line.map(|s| s.result.clone()).unwrap_or_default(),
        opening_hand: opening.iter().map(|id| name(*id).to_string()).collect(),
        mulligans,
        turns,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::DeckEntry;

    fn card(name: &str, cost: &str, cmc: f64, types: &str, text: &str) -> Card {
        Card {
            oracle_id: name.into(),
            name: name.into(),
            mana_cost: cost.into(),
            cmc,
            type_line: types.into(),
            oracle_text: text.into(),
            color_identity: "W".into(),
            produced_mana: String::new(),
            commander_legal: true,
            edhrec_rank: None,
            keywords: String::new(),
            is_basic: false,
            commander_eligible: false,
            image_uri: String::new(),
            price_usd: None,
            price_usd_foil: None,
            price_eur: None,
            price_eur_foil: None,
            price_tix: None,
            tcgplayer_uri: String::new(),
            cardmarket_uri: String::new(),
            cardhoarder_uri: String::new(),
            game_changer: false,
            game_changer_category: String::new(),
            rarity: String::new(),
            pdh_legal: String::new(),
            vintage_legal: String::new(),
            pdh_commander: false,
            brawl_legal: String::new(),
        }
    }

    fn plains() -> Card {
        card("Plains", "", 0.0, "Basic Land — Plains", "({T}: Add {W}.)")
    }
    fn ballista() -> Card {
        card(
            "Walking Ballista",
            "{X}{X}",
            0.0,
            "Artifact Creature — Construct",
            "This creature enters with X +1/+1 counters on it.\n{4}: Put a +1/+1 counter on this creature.\nRemove a +1/+1 counter from this creature: It deals 1 damage to any target.",
        )
    }
    fn heliod() -> Card {
        card(
            "Heliod, Sun-Crowned",
            "{2}{W}",
            3.0,
            "Legendary Enchantment Creature — God",
            "Indestructible\nAs long as your devotion to white is less than five, Heliod isn't a creature.\n{1}{W}: Another target creature gains lifelink until end of turn.",
        )
    }

    fn simulate(cards: &[(Card, u32)], spec: ComboSpec, runs: u32) -> GoldfishResult {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("cl-gold-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        let db = CardDb::open(dir.join("cards.sqlite")).unwrap();
        let mut deck = ParsedDeck::default();
        for (c, n) in cards {
            db.insert_for_test(c, "0");
            deck.main.push(DeckEntry { name: c.name.clone(), quantity: *n, ..Default::default() });
        }
        let result = goldfish_specs(&deck, &db, &[spec], runs).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    fn heliod_ballista() -> ComboSpec {
        ComboSpec {
            cards: vec!["Heliod, Sun-Crowned".into(), "Walking Ballista".into()],
            result: "Infinite damage".into(),
            finishes: true,
            mana_needed: "{1}{W}".into(),
            zones: vec!["B".into(), "B".into()],
            text: "Walking Ballista has at least two +1/+1 counters on it.".into(),
        }
    }

    /// Drawing both pieces isn't a win: with one land a turn, Heliod (3) on
    /// turn 3, Ballista for X=2 (4) on turn 4 and {1}{W} on turn 5.
    #[test]
    fn combos_have_to_be_paid_for() {
        let r = simulate(&[(plains(), 60), (heliod(), 20), (ballista(), 19)], heliod_ballista(), 3000);
        assert_eq!(r.earliest_combo_turn, Some(5));
        assert_eq!(r.earliest_win_turn, Some(5));
        assert_eq!(r.lines[0].total_mana, 9);
        assert_eq!(r.lines[0].cost, "Heliod, Sun-Crowned {2}{W} + Walking Ballista {4} (X=2) + {1}{W} to run it");
        let game = r.fastest_game.unwrap();
        assert_eq!((game.win_turn, game.kind.as_str()), (Some(5), "combo"));
        assert!(game.turns.last().unwrap().plays.last().unwrap().starts_with("Pay {1}{W} and combo"));
    }

    #[test]
    fn value_loops_are_not_wins() {
        let spec = ComboSpec { finishes: false, ..heliod_ballista() };
        let r = simulate(&[(plains(), 60), (heliod(), 20), (ballista(), 19)], spec, 500);
        assert!(r.earliest_combo_turn.is_some());
        assert_eq!(r.earliest_win_turn, None);
        assert!(r.fastest_game.is_none());
    }

    #[test]
    fn paying_costs_needs_the_right_colors() {
        let mut pool = vec![1, C, C];
        assert!(!pay(&mut pool, &Cost::parse("{W}{W}")));
        assert_eq!(pool.len(), 3, "a failed payment changes nothing");
        assert!(pay(&mut pool, &Cost::parse("{2}{W}")));
        assert!(pool.is_empty());
        // The flexible source is kept for the pip that needs it.
        let mut pool = vec![1 | 2, 1];
        assert!(pay(&mut pool, &Cost::parse("{W}{U}")));
    }

    #[test]
    fn reads_mana_and_tutors() {
        let ring = Gold::read(&card("Sol Ring", "{1}", 1.0, "Artifact", "{T}: Add {C}{C}."), None, 1);
        assert_eq!(ring.mana.map(|m| (m.n, m.mask)), Some((2, C)));
        let dagger = card("Dowsing Dagger // Lost Vale", "{2}", 2.0, "Artifact — Equipment // Land", "Equipped creature gets +2/+1.\nWhenever equipped creature deals combat damage to a player, you may transform this.\nEquip {2}\n//\n{T}: Add three mana of any one color.");
        assert!(!Gold::read(&dagger, None, 1).land);
        let vault = Gold::read(&card("Mana Vault", "{1}", 1.0, "Artifact", "This artifact doesn't untap during your untap step.\n{T}: Add {C}{C}{C}."), None, 1);
        assert!(vault.mana.is_none() && vault.burst.is_some_and(|b| b.n == 3));

        assert!(tutor_finds("", "", 2.0, &heliod(), None));
        assert!(tutor_finds("artifact or enchantment ", "", 1.0, &heliod(), None));
        assert!(!tutor_finds("instant or sorcery ", "", 1.0, &heliod(), None));
        assert!(!tutor_finds("artifact ", " with mana value 1 or less", 1.0, &card("X", "{3}", 3.0, "Artifact", ""), None));
    }

    #[test]
    fn conditional_lands_check_their_condition() {
        // Heliod isn't a creature yet, so Minas Tirith comes in tapped.
        let god = Gold::read(&heliod(), None, 1);
        assert!(god.creature && !god.legend);
        let minas = card("Minas Tirith", "", 0.0, "Legendary Land", "Minas Tirith enters tapped unless you control a legendary creature.\n{T}: Add {W}.");
        // Alone it can never enter untapped, so everything is a turn later.
        let r = simulate(&[(minas, 60), (heliod(), 20), (ballista(), 19)], heliod_ballista(), 3000);
        assert_eq!(r.earliest_combo_turn, Some(6));
    }

    #[test]
    fn results_that_end_the_game() {
        use crate::spellbook::result_finishes as f;
        assert!(f("Infinite damage") && f("Win the game") && f("Infinite turns") && f("Near-infinite mill"));
        assert!(!f("Infinite colorless mana") && !f("Infinite damage triggers") && !f("Infinite self-mill"));
    }
}
