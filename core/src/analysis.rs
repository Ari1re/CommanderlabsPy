//! Deck analysis: roles, curve, mana and what to add or cut.
//!
//! How it fits: [`classify_card`] decides a card's roles (ramp, draw, tutor,
//! removal, counterspell, wipe, recursion, protection) from its rules text.
//! Almost everything uses it: analysis, generation scoring, auto-tag,
//! suggestions, goldfish. `analyze_deck` builds the Analysis tab.
//!
//! Things to work on:
//! - Role detection is substring matching on rules text, so it misreads
//!   some cards: Bojuka Bog counts as removal ("exile target" graveyard);
//!   "Add one mana of any color" wasn't ramp until recently. Add tests for
//!   tricky staples whenever one is found.
//! - No "win condition" or "engine" role yet, which auto-tag and the
//!   generator would both use.

use crate::{
    archetype::{detect_deck_tags, tag_fit_score, ArchetypeTag},
    bracket::{estimate_bracket, BracketEstimate},
    commander::pair_compatible,
    data::{Card, CardDb},
    deck::ParsedDeck,
};
use anyhow::Result;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct TypeStats {
    pub lands: u32,
    pub creatures: u32,
    pub artifacts: u32,
    pub enchantments: u32,
    pub instants: u32,
    pub sorceries: u32,
    pub planeswalkers: u32,
    pub battles: u32,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct RoleStats {
    pub ramp: u32,
    pub draw: u32,
    pub tutors: u32,
    pub removal: u32,
    pub counters: u32,
    pub wipes: u32,
    pub recursion: u32,
    pub protection: u32,
    pub graveyard: u32,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct CardRoles {
    pub ramp: bool,
    pub draw: bool,
    pub tutor: bool,
    pub removal: bool,
    pub counter: bool,
    pub wipe: bool,
    pub recursion: bool,
    pub protection: bool,
    pub graveyard: bool,
}

impl CardRoles {
    /// How many roles a card has (cards with several are more flexible).
    pub fn count(self) -> u32 {
        [
            self.ramp,
            self.draw,
            self.tutor,
            self.removal,
            self.counter,
            self.wipe,
            self.recursion,
            self.protection,
            self.graveyard,
        ]
        .into_iter()
        .filter(|x| *x)
        .count() as u32
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CutCandidate {
    pub card: String,
    pub score: i32,
    pub tag_fit: i32,
    pub reason: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AddSuggestion {
    pub card: String,
    pub role: String,
    pub edhrec_rank: Option<u32>,
    pub tag_fit: i32,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DeckAnalysis {
    pub deck_name: String,
    pub commanders: Vec<String>,
    pub identity: String,
    pub total_cards: u32,
    pub sideboard_count: u32,
    pub known_cards: u32,
    pub unknown_cards: Vec<String>,
    pub legal: bool,
    pub legality_issues: Vec<String>,
    pub types: TypeStats,
    pub roles: RoleStats,
    pub avg_cmc: f64,
    pub curve: [u64; 8],
    pub pip_demand: [u64; 5],
    pub direct_sources: [u64; 5],
    pub fetch_lands: u32,
    pub recommendations: Vec<String>,
    pub cut_candidates: Vec<CutCandidate>,
    pub add_suggestions: Vec<AddSuggestion>,
    pub tags: Vec<ArchetypeTag>,
    pub bracket: BracketEstimate,
    pub total_price_usd: f64,
    pub total_price_eur: f64,
    pub total_price_tix: f64,
    pub sideboard_price_usd: f64,
    pub sideboard_price_eur: f64,
    pub sideboard_price_tix: f64,
    pub unpriced_cards: u32,
}

/// Everything on the Analysis tab, in one pass over the deck:
/// 1. Commander checks: 100 cards, a commander, at most a legal pair, each
///    commander legal and eligible, colors from the commanders.
/// 2. Copies: anything over one copy that its text doesn't allow.
/// 3. Per card: price totals (USD/EUR/tix, sideboard separately), legality
///    and color problems, types, roles, mana curve, colored pip demand vs
///    mana sources.
/// 4. Tags (archetype.rs), bracket (bracket.rs), and advice: structural
///    recommendations, cut candidates and add suggestions.
/// 5. For PDH and Highlander, the Commander-only issues are replaced by
///    that format's own check.
/// Note: commander eligibility here reads the stored flag
/// (`card.commander_eligible`), not `effective_commander_eligible`, so very
/// old databases can still report a false "not eligible".
pub fn analyze_deck(deck: &ParsedDeck, db: &CardDb) -> Result<DeckAnalysis> {
    let mut legality_issues = Vec::new();
    let mut unknown_cards = Vec::new();

    let total_cards = deck
        .commanders
        .iter()
        .chain(deck.main.iter())
        .map(|e| e.quantity)
        .sum::<u32>();

    if total_cards != 100 {
        legality_issues.push(format!(
            "Commander decks must contain exactly 100 cards including commander(s); this list has {total_cards}."
        ));
    }

    if deck.commanders.is_empty() {
        legality_issues.push(
            "No commander was identified. Put the commander under a 'Commander' heading or mark it *CMDR*."
                .to_string(),
        );
    }

    if deck.commanders.len() > 2 {
        legality_issues.push(format!(
            "{} commanders were supplied; normal Commander supports one, or an explicitly legal paired-commanders arrangement.",
            deck.commanders.len()
        ));
    }

    let mut commander_cards = Vec::new();
    let mut identity = String::new();

    for entry in &deck.commanders {
        match db.get_card(&entry.name)? {
            Some(card) => {
                if !card.commander_legal {
                    legality_issues.push(format!("{} is not Commander legal.", card.name));
                }
                if !card.commander_eligible {
                    legality_issues.push(format!(
                        "{} does not appear eligible to be a commander.",
                        card.name
                    ));
                }
                identity = union_identity(&identity, &card.color_identity);
                commander_cards.push(card);
            }
            None => {
                unknown_cards.push(entry.name.clone());
                legality_issues.push(format!(
                    "Commander '{}' was not found in the local card database.",
                    entry.name
                ));
            }
        }
    }

    if commander_cards.len() == 2 && !pair_compatible(&commander_cards[0], &commander_cards[1]) {
        legality_issues.push(
            "Two commanders were supplied, but their pairing ability was not recognized. Verify Partner/Background/Doctor's companion legality manually."
                .to_string(),
        );
    }

    // Step 2: singleton check (basics and "any number of" cards are exempt).
    let mut counts: HashMap<String, u32> = HashMap::new();
    for entry in deck.commanders.iter().chain(deck.main.iter()) {
        *counts.entry(entry.name.to_ascii_lowercase()).or_default() += entry.quantity;
    }

    for (name_lower, qty) in &counts {
        if *qty <= 1 {
            continue;
        }

        if let Some(card) = db.get_card(name_lower)? {
            if !copies_allowed(&card, *qty) {
                legality_issues.push(format!(
                    "{} appears {} times and does not permit that many copies.",
                    card.name, qty
                ));
            }
        }
    }

    // Step 3: walk every card once and add up everything the tab shows.
    let mut types = TypeStats::default();
    let mut roles = RoleStats::default();
    let mut curve = [0u64; 8];
    let mut pip_demand = [0u64; 5];
    let mut direct_sources = [0u64; 5];
    let mut fetch_lands = 0u32;
    let mut cmc_sum = 0.0;
    let mut cmc_count = 0u32;
    let mut known_cards = 0u32;
    let mut total_price_usd = 0.0f64;
    let mut total_price_eur = 0.0f64;
    let mut total_price_tix = 0.0f64;
    let mut sideboard_price_usd = 0.0f64;
    let mut sideboard_price_eur = 0.0f64;
    let mut sideboard_price_tix = 0.0f64;
    let mut unpriced_cards = 0u32;

    let mut candidate_cards = Vec::<(Card, u32, CardRoles)>::new();

    for entry in deck.commanders.iter().chain(deck.main.iter()) {
        let Some(card) = db.get_card(&entry.name)? else {
            if !unknown_cards
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&entry.name))
            {
                unknown_cards.push(entry.name.clone());
            }
            continue;
        };

        known_cards += entry.quantity;

        if let Some(price) = card.price_usd {
            total_price_usd += price * entry.quantity as f64;
        } else if !card.is_basic {
            unpriced_cards += entry.quantity;
        }

        if let Some(price) = card.price_eur {
            total_price_eur += price * entry.quantity as f64;
        }

        if let Some(price) = card.price_tix {
            total_price_tix += price * entry.quantity as f64;
        }

        if !card.commander_legal {
            legality_issues.push(format!("{} is not Commander legal.", card.name));
        }

        if !identity.is_empty() && !identity_subset(&card.color_identity, &identity) {
            legality_issues.push(format!(
                "{} has color identity {} outside commander identity {}.",
                card.name,
                pretty_identity(&card.color_identity),
                pretty_identity(&identity)
            ));
        }

        classify_types(&card, entry.quantity, &mut types);

        let card_roles = classify_card(&card);
        add_roles(&mut roles, card_roles, entry.quantity);

        if card
            .type_line
            .to_ascii_lowercase()
            .contains("land")
            && is_fetch_land(&card)
        {
            fetch_lands += entry.quantity;
        }

        if !card.type_line.to_ascii_lowercase().contains("land") {
            cmc_sum += card.cmc * entry.quantity as f64;
            cmc_count += entry.quantity;

            let bucket = if card.cmc >= 7.0 {
                7
            } else {
                card.cmc.floor().max(0.0) as usize
            };
            curve[bucket] += entry.quantity as u64;

            add_pips(&card.mana_cost, entry.quantity, &mut pip_demand);
        }

        add_sources(&card.produced_mana, entry.quantity, &mut direct_sources);
        candidate_cards.push((card, entry.quantity, card_roles));
    }

for entry in &deck.sideboard {
    let Some(card) = db.get_card(&entry.name)? else {
        continue;
    };

    if let Some(price) = card.price_usd {
        sideboard_price_usd += price * entry.quantity as f64;
    } else if !card.is_basic {
        unpriced_cards += entry.quantity;
    }

    if let Some(price) = card.price_eur {
        sideboard_price_eur += price * entry.quantity as f64;
    }

    if let Some(price) = card.price_tix {
        sideboard_price_tix += price * entry.quantity as f64;
    }
}

    if !unknown_cards.is_empty() {
        legality_issues.push(format!(
            "{} card name(s) could not be resolved, so legality could not be fully validated: {}",
            unknown_cards.len(),
            unknown_cards.join(", ")
        ));
    }

    let avg_cmc = if cmc_count > 0 {
        cmc_sum / cmc_count as f64
    } else {
        0.0
    };

    // Step 4: themes, bracket and advice.
    let tags = detect_deck_tags(deck, db)?;
    let bracket = estimate_bracket(deck, db)?;

    let recommendations =
        build_recommendations(types, roles, avg_cmc, &pip_demand, &direct_sources);

    let cut_candidates =
        build_cut_candidates(deck, &candidate_cards, types, &tags);

    let add_suggestions = build_add_suggestions(
        db,
        &identity,
        deck,
        roles,
        types,
        avg_cmc,
        &tags,
    )?;

    // Pauper Commander, Canadian Highlander and Arena Brawl have their own
    // card pools; the paper Commander checks above don't apply to them.
    if deck.format != crate::format::Format::Commander {
        let commanders: Vec<Card> = deck
            .commanders
            .iter()
            .filter_map(|e| db.get_card(&e.name).ok().flatten())
            .collect();
        let main: Vec<(u32, Card)> = deck
            .main
            .iter()
            .filter_map(|e| db.get_card(&e.name).ok().flatten().map(|c| (e.quantity, c)))
            .collect();
        let identity = crate::commander::combined_identity(&commanders);
        legality_issues = crate::format::check_deck(deck.format, &commanders, &main, &identity).problems;
        for name in &unknown_cards {
            legality_issues.push(format!("Unknown card: {name}."));
        }
    }

    legality_issues.sort();
    legality_issues.dedup();

    Ok(DeckAnalysis {
        deck_name: deck.name.clone(),
        commanders: deck.commanders.iter().map(|x| x.name.clone()).collect(),
        identity,
        total_cards,
        sideboard_count: deck.sideboard.iter().map(|entry| entry.quantity).sum(),
        known_cards,
        unknown_cards,
        legal: legality_issues.is_empty(),
        legality_issues,
        types,
        roles,
        avg_cmc,
        curve,
        pip_demand,
        direct_sources,
        fetch_lands,
        recommendations,
        cut_candidates,
        add_suggestions,
        tags,
        bracket,
        total_price_usd,
        total_price_eur,
        total_price_tix,
        sideboard_price_usd,
        sideboard_price_eur,
        sideboard_price_tix,
        unpriced_cards,
    })
}

/// A card's roles from its rules text (phrase checks plus a few patterns):
/// ramp ("add {", "add one mana…", Treasure, land search), draw, tutor (any
/// search for a nonland card: Goblin Matron, Stoneforge Mystic, Aura
/// tutors, transmute), removal (destroy/exile/bounce/steal, burn that can
/// hit a creature, fight, edicts, Pacifism-style auras), counterspell,
/// board wipe (destroy/exile/bounce all or each, damage to each creature,
/// Cyclonic Rift, Aetherize), recursion, protection, graveyard use.
/// Used everywhere: analysis, generator scores, auto-tag, suggestions,
/// goldfish. The card's own name is replaced by "this" first, so a name
/// can't match a phrase. Known misreads: utility lands (Bojuka Bog counts
/// as removal); cards that draw only conditionally count as draw.
pub fn classify_card(card: &Card) -> CardRoles {
    // The generator asks for the same ~15k candidates' roles many times per
    // build; the answer depends only on the name and rules text.
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    card.name.hash(&mut h);
    card.oracle_text.hash(&mut h);
    card.type_line.hash(&mut h);
    let key = h.finish();
    if let Some(roles) = ROLE_CACHE.read().ok().and_then(|m| m.get(&key).copied()) {
        return roles;
    }
    let roles = classify_uncached(card);
    if let Ok(mut m) = ROLE_CACHE.write() {
        if m.len() > 200_000 {
            m.clear();
        }
        m.insert(key, roles);
    }
    roles
}

static ROLE_CACHE: std::sync::LazyLock<std::sync::RwLock<std::collections::HashMap<u64, CardRoles>>> =
    std::sync::LazyLock::new(Default::default);

fn classify_uncached(card: &Card) -> CardRoles {
    let raw = card.oracle_text.to_ascii_lowercase();
    let oracle = own_name_to_this(&raw, &card.name);
    let oracle = oracle.as_str();
    let type_line = card.type_line.to_ascii_lowercase();

    let is_land = type_line.contains("land");

    let ramp = !is_land
        && (
            oracle.contains("add {")
                // "Add one mana of any color…" (Arcane Signet, Fellwar Stone)
                || oracle.contains("add one mana")
                || oracle.contains("add two mana")
                || oracle.contains("add three mana")
                || oracle.contains("add x mana")
                || oracle.contains("add an amount of")
                || oracle.contains("create a treasure token")
                || oracle.contains("create two treasure tokens")
                || oracle.contains("search your library for a basic land")
                || oracle.contains("search your library for up to two basic land")
                || oracle.contains("search your library for a land card")
                || oracle.contains("put a land card from your hand onto the battlefield")
        );

    let draw = oracle.contains("draw a card")
        || oracle.contains("draw two cards")
        || oracle.contains("draw three cards")
        || oracle.contains("draw four cards")
        || oracle.contains("draw x cards")
        || oracle.contains("draw cards equal")
        || oracle.contains("draw that many cards")
        || oracle.contains("draws a card")
        || oracle.contains("exile the top card of your library")
        || oracle.contains("exile the top two cards of your library");

    // Any search for a nonland card (Goblin Matron, Stoneforge Mystic,
    // Aura tutors); searches for lands are ramp, "card named X" is too narrow.
    let tutor = ROLE_RX.tutor.find_iter(oracle).any(|m| {
        let what = m.as_str();
        !["land", "basic", "plains", "island", "swamp", "mountain", "forest", "named", "gate", "desert"]
            .iter()
            .any(|w| what.contains(w))
    }) || oracle.contains("transmute {");

    // A removal phrase counts unless its sentence only hits graveyard cards
    // or your own permanents (Rescue, Ephemerate, Bojuka-style exile).
    let removal = ROLE_RX.removal.find_iter(oracle).any(|m| {
        let rest = &oracle[m.start()..];
        let sentence = &rest[..rest.find('.').unwrap_or(rest.len())];
        !(sentence.contains("graveyard") || ROLE_RX.own_target.is_match(sentence) || m.as_str().ends_with("target") && rest[m.as_str().len()..].trim_start().starts_with("card"))
    })
        // Pacifism, Arrest, Lignify, Darksteel Mutation: auras that shut
        // a creature off.
        || (type_line.contains("aura") && ROLE_RX.lockdown_aura.is_match(oracle));

    // Overloaded removal (Cyclonic Rift, Vandalblast) is a wipe too.
    let wipe = ROLE_RX.wipe.is_match(oracle) || (removal && oracle.contains("overload {"));

    // "Counter target <anything> spell/ability" in one sentence, so Swan
    // Song ("counter target enchantment, instant, or sorcery spell") and
    // Negate ("noncreature spell") count, not just "counter target spell".
    let counter = oracle.match_indices("counter target").any(|(i, _)| {
        let rest = &oracle[i..];
        let sentence = &rest[..rest.find('.').unwrap_or(rest.len())];
        sentence.contains("spell") || sentence.contains("ability")
    }) || oracle.contains("counter up to one target");

    let recursion = (oracle.contains("from your graveyard")
        && (oracle.contains("return target")
            || oracle.contains("return a ")
            || oracle.contains("return up to")
            || oracle.contains("cast ")
            || oracle.contains("play ")))
        || oracle.contains("return all")
            && oracle.contains("graveyard");

    let protection = oracle.contains("hexproof")
        || oracle.contains("indestructible")
        || oracle.contains("phase out")
        || oracle.contains("protection from")
        || oracle.contains("can't be countered");

    let graveyard = oracle.contains("graveyard")
        || oracle.contains("mill ")
        || oracle.contains("surveil");

    CardRoles {
        ramp,
        draw,
        tutor,
        removal,
        counter,
        wipe,
        recursion,
        protection,
        graveyard,
    }
}

/// `text` with the card's own name (and its short name before a comma,
/// and each face's name) replaced by "this".
fn own_name_to_this(text: &str, name: &str) -> String {
    let mut out = text.to_string();
    let lower = name.to_ascii_lowercase();
    let mut names: Vec<&str> = lower.split(" // ").collect();
    for n in names.clone() {
        if let Some((short, _)) = n.split_once(',') {
            names.push(short);
        }
    }
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    for n in names {
        if n.len() >= 3 {
            out = out.replace(n, "this");
        }
    }
    out
}

struct RolePatterns {
    tutor: regex::Regex,
    wipe: regex::Regex,
    removal: regex::Regex,
    lockdown_aura: regex::Regex,
    own_target: regex::Regex,
}

static ROLE_RX: std::sync::LazyLock<RolePatterns> = std::sync::LazyLock::new(|| RolePatterns {
    // A search for a nonland card (the land check is separate below).
    tutor: regex::Regex::new(r"search your library (and/or graveyard )?for (a|an|any|one|two|three|up to (one|two|three|x)|any number of|x) [^.,]{0,60}?cards?\b").unwrap(),
    wipe: regex::Regex::new(
        r"(destroy|exile) all (creatures|nonland permanents|other creatures|attacking creatures|artifacts|enchantments|permanents|nonland|creatures and)|(destroy|exile) each (creature|nonland permanent|artifact|other creature)|return (all|each) (nonland permanents?|creatures?|attacking creatures|other creatures|permanents?)[^.]{0,40}(you don't control )?[^.]{0,20}to (its|their) owners?'s? hands?|damage to each creature|(all|each) creatures? gets? -|each player sacrifices (all|x|that many|\w+ creatures)|each opponent sacrifices all|all creatures get -|destroy all creatures",
    )
    .unwrap(),
    removal: regex::Regex::new(
        r"(destroy|exile) (up to (one|two|x) )?(x |one |two )?target|return target (creature|nonland permanent|permanent|artifact|enchantment|attacking creature)[^.]{0,40}to (its|their) owner'?s'? hand|put target (creature|nonland permanent|permanent)[^.]{0,30}(on (the )?(top|bottom)|into its owner's library)|owner of target [^.]{0,40}shuffles|damage to (any target|target creature|target attacking|target blocking|target planeswalker|up to (one|two|three) targets?|each of up to|another target|any other target)|choose any target|deals? (damage equal to [^.]{0,40}|x damage |\d+ damage )to (any|target creature|target (attacking|blocking|tapped) creature)|fights? (target|another target|up to one target)|target creature gets -|target creature an opponent controls gets -|(target player|target opponent|each opponent) sacrifices (a|an|two)|target permanent's controller sacrifices|gain control of target|loses all abilities[^.]{0,60}base power and toughness|base power and toughness [^.]{0,30}and loses all abilities",
    )
    .unwrap(),
    own_target: regex::Regex::new(r"target (\w+ ){0,4}(you control|you own)").unwrap(),
    lockdown_aura: regex::Regex::new(
        r"enchanted (creature|permanent) (can't attack|can't block|doesn't untap|loses all abilities|is a [^.]{0,40}with base power and toughness|has base power and toughness)|enchanted creature's activated abilities can't",
    )
    .unwrap(),
});

/// Count a card under every type it has (an artifact creature counts as
/// both).
fn classify_types(card: &Card, qty: u32, stats: &mut TypeStats) {
    let ty = card.type_line.to_ascii_lowercase();

    if ty.contains("land") {
        stats.lands += qty;
    }
    if ty.contains("creature") {
        stats.creatures += qty;
    }
    if ty.contains("artifact") {
        stats.artifacts += qty;
    }
    if ty.contains("enchantment") {
        stats.enchantments += qty;
    }
    if ty.contains("instant") {
        stats.instants += qty;
    }
    if ty.contains("sorcery") {
        stats.sorceries += qty;
    }
    if ty.contains("planeswalker") {
        stats.planeswalkers += qty;
    }
    if ty.contains("battle") {
        stats.battles += qty;
    }
}

/// Add a card's roles (× copies) to the deck's role totals.
fn add_roles(stats: &mut RoleStats, roles: CardRoles, qty: u32) {
    if roles.ramp {
        stats.ramp += qty;
    }
    if roles.draw {
        stats.draw += qty;
    }
    if roles.tutor {
        stats.tutors += qty;
    }
    if roles.removal {
        stats.removal += qty;
    }
    if roles.counter {
        stats.counters += qty;
    }
    if roles.wipe {
        stats.wipes += qty;
    }
    if roles.recursion {
        stats.recursion += qty;
    }
    if roles.protection {
        stats.protection += qty;
    }
    if roles.graveyard {
        stats.graveyard += qty;
    }
}

/// Count colored mana symbols in a cost, per color (demand).
fn add_pips(mana_cost: &str, qty: u32, pips: &mut [u64; 5]) {
    for (i, c) in ['W', 'U', 'B', 'R', 'G'].into_iter().enumerate() {
        pips[i] += mana_cost.chars().filter(|x| *x == c).count() as u64 * qty as u64;
    }
}

/// Count which colors a card can produce (supply).
fn add_sources(produced: &str, qty: u32, sources: &mut [u64; 5]) {
    for (i, c) in ['W', 'U', 'B', 'R', 'G'].into_iter().enumerate() {
        if produced.contains(c) {
            sources[i] += qty as u64;
        }
    }
}

/// Lands that search for other lands (count as fixing).
fn is_fetch_land(card: &Card) -> bool {
    let o = card.oracle_text.to_ascii_lowercase();
    let t = card.type_line.to_ascii_lowercase();

    t.contains("land")
        && o.contains("sacrifice")
        && o.contains("search your library")
        && (o.contains("plains")
            || o.contains("island")
            || o.contains("swamp")
            || o.contains("mountain")
            || o.contains("forest")
            || o.contains("land card"))
}

/// The plain-language checks: land count for the curve, ramp/draw below
/// ~10, interaction below 8, wipes below 2, and colors whose share of mana
/// symbols is 10+ points above their share of sources.
fn build_recommendations(
    types: TypeStats,
    roles: RoleStats,
    avg_cmc: f64,
    pips: &[u64; 5],
    sources: &[u64; 5],
) -> Vec<String> {
    let mut out = Vec::new();

    let land_target = if avg_cmc <= 2.3 {
        (31, 35)
    } else if avg_cmc >= 3.7 {
        (36, 40)
    } else {
        (34, 38)
    };

    if types.lands < land_target.0 {
        out.push(format!(
            "Land count is {}. For this {:.2} average mana value, start testing closer to {}-{} lands.",
            types.lands, avg_cmc, land_target.0, land_target.1
        ));
    } else if types.lands > land_target.1 {
        out.push(format!(
            "Land count is {}. The curve suggests testing whether {}-{} lands is enough.",
            types.lands, land_target.0, land_target.1
        ));
    }

    if roles.ramp < 10 {
        out.push(format!(
            "Only {} cards were detected as ramp. A common Commander baseline is roughly 10-12.",
            roles.ramp
        ));
    }

    if roles.draw < 10 {
        out.push(format!(
            "Only {} cards were detected as repeatable/card-draw effects. Consider increasing card advantage toward 10+ slots.",
            roles.draw
        ));
    }

    let interaction = roles.removal + roles.counters;
    if interaction < 8 {
        out.push(format!(
            "Only {} targeted interaction/counterspell slots were detected. Consider 8-12 depending on pod speed.",
            interaction
        ));
    }

    if roles.wipes < 2 {
        out.push(format!(
            "Only {} broad board wipes were detected. Many mid-power lists want around 2-3.",
            roles.wipes
        ));
    }

    let pip_total: u64 = pips.iter().sum();
    if pip_total > 0 {
        let source_total: u64 = sources.iter().sum();
        if source_total > 0 {
            for i in 0..5 {
                let demand = pips[i] as f64 / pip_total as f64;
                let supply = sources[i] as f64 / source_total as f64;
                if demand - supply > 0.10 {
                    let color = ["White", "Blue", "Black", "Red", "Green"][i];
                    out.push(format!(
                        "{color} mana demand looks materially higher than direct-source share. Check fixing/fetch coverage."
                    ));
                }
            }
        }
    }

    if out.is_empty() {
        out.push(
            "No large structural deficit was detected by the baseline heuristics. Focus next on commander-specific synergy, interaction quality, and win-condition density."
                .to_string(),
        );
    }

    out
}

/// Cards worth reconsidering: weakest-looking non-commander cards (off
/// theme, no role, expensive), lands only when there are more than 38.
fn build_cut_candidates(
    deck: &ParsedDeck,
    cards: &[(Card, u32, CardRoles)],
    types: TypeStats,
    tags: &[ArchetypeTag],
) -> Vec<CutCandidate> {
    let commander_names: HashSet<String> = deck
        .commanders
        .iter()
        .map(|x| x.name.to_ascii_lowercase())
        .collect();

    let mut cuts = Vec::new();

    for (card, qty, roles) in cards {
        if commander_names.contains(&card.name.to_ascii_lowercase()) {
            continue;
        }

        if card.type_line.to_ascii_lowercase().contains("land") {
            if types.lands <= 38 {
                continue;
            }
        }

        let mut score = 50i32;
        let mut reasons = Vec::new();

        let tag_fit = tag_fit_score(card, tags);
        score += tag_fit;

        if tag_fit >= 10 {
            reasons.push("strong fit with the deck's dominant archetype tags");
        } else if tag_fit == 0 && !tags.is_empty() {
            score -= 6;
            reasons.push("little overlap with the deck's dominant archetype tags");
        }

        if card.cmc >= 7.0 {
            score -= 18;
            reasons.push("very high mana value");
        } else if card.cmc >= 5.0 {
            score -= 9;
            reasons.push("high mana value");
        } else if card.cmc <= 2.0 {
            score += 5;
        }

        let role_count = roles.count();
        score += (role_count as i32) * 5;

        if role_count == 0 && !card.type_line.to_ascii_lowercase().contains("land") {
            score -= 12;
            reasons.push("no baseline ramp/draw/interaction/tutor/recursion role detected");
        }

        match card.edhrec_rank {
            Some(rank) if rank <= 1000 => score += 20,
            Some(rank) if rank <= 5000 => score += 12,
            Some(rank) if rank <= 15000 => score += 5,
            Some(rank) if rank >= 50000 => {
                score -= 5;
                reasons.push("low broad Commander usage rank");
            }
            None => {
                score -= 3;
                reasons.push("no EDHREC rank available from Scryfall");
            }
            _ => {}
        }

        if *qty > 1
            && !card.is_basic
            && !has_copy_rule_override(&card)
        {
            reasons.push("multiple copies detected");
        }

        if reasons.is_empty() {
            reasons.push("lower heuristic score than stronger structural slots");
        }

        cuts.push(CutCandidate {
            card: card.name.clone(),
            score,
            tag_fit,
            reason: reasons.join(", "),
        });
    }

    cuts.sort_by_key(|x| x.score);
    cuts.truncate(10);
    cuts
}

/// Cards to add for each shortfall (ramp, draw, interaction, wipes,
/// protection, theme fit): up to 6 per need from the 5,000 most played
/// cards in the deck's colors, by theme fit, popularity and cost.
/// TODO: checks colors but not the deck's format, so a Pauper Commander
/// deck can be offered rares here (the Suggestions tab filters properly).
fn build_add_suggestions(
    db: &CardDb,
    identity: &str,
    deck: &ParsedDeck,
    roles: RoleStats,
    types: TypeStats,
    avg_cmc: f64,
    tags: &[ArchetypeTag],
) -> Result<Vec<AddSuggestion>> {
    let existing: HashSet<String> = deck
        .commanders
        .iter()
        .chain(deck.main.iter())
        .map(|x| x.name.to_ascii_lowercase())
        .collect();

    let mut needs: Vec<(&str, fn(CardRoles) -> bool)> = Vec::new();

    if roles.ramp < 10 {
        needs.push(("Ramp", |r| r.ramp));
    }
    if roles.draw < 10 {
        needs.push(("Card Draw", |r| r.draw));
    }
    if roles.removal + roles.counters < 8 {
        needs.push(("Interaction", |r| r.removal || r.counter));
    }
    if roles.wipes < 2 {
        needs.push(("Board Wipe", |r| r.wipe));
    }
    if roles.protection < 3 {
        needs.push(("Protection", |r| r.protection));
    }

    if needs.is_empty() && types.lands >= 30 && avg_cmc < 5.0 {
        needs.push(("Interaction", |r| r.removal || r.counter));
    }

    if !tags.is_empty() {
        needs.push(("Archetype Fit", |_| true));
    }

    let pool = db.top_ranked_cards(5000)?;
    let mut output = Vec::new();
    let mut used = HashSet::new();

    for (label, predicate) in needs {
        let mut candidates = pool
            .iter()
            .filter(|card| {
                !existing.contains(&card.name.to_ascii_lowercase())
                    && identity_subset(&card.color_identity, identity)
                    && !card.type_line.to_ascii_lowercase().contains("land")
                    && predicate(classify_card(card))
            })
            .map(|card| {
                let tag_fit = tag_fit_score(card, tags);
                let rank_score = match card.edhrec_rank {
                    Some(rank) if rank <= 500 => 25,
                    Some(rank) if rank <= 2_000 => 20,
                    Some(rank) if rank <= 10_000 => 12,
                    Some(rank) if rank <= 30_000 => 6,
                    _ => 0,
                };
                let efficiency = if card.cmc <= 2.0 {
                    8
                } else if card.cmc <= 4.0 {
                    4
                } else {
                    0
                };

                (card, tag_fit + rank_score + efficiency, tag_fit)
            })
            .collect::<Vec<_>>();

        candidates.sort_by(|a, b| b.1.cmp(&a.1));

        for (card, _, tag_fit) in candidates.into_iter().take(6) {
            if used.insert(card.name.to_ascii_lowercase()) {
                output.push(AddSuggestion {
                    card: card.name.clone(),
                    role: label.to_string(),
                    edhrec_rank: card.edhrec_rank,
                    tag_fit,
                });
            }
        }
    }

    Ok(output)
}

/// Cards a deck may run several of: basics, "any number of", "up to seven".
pub fn has_copy_rule_override(card: &Card) -> bool {
    if card.is_basic {
        return true;
    }

    let oracle = card.oracle_text.to_ascii_lowercase();

    oracle.contains("a deck can have any number of cards named")
        || oracle.contains("a deck can have up to seven cards named")
        || oracle.contains("a deck can have up to nine cards named")
}

/// Is this many copies allowed? One, unless the card's text says otherwise.
pub fn copies_allowed(card: &Card, qty: u32) -> bool {
    if card.is_basic {
        return true;
    }

    let oracle = card.oracle_text.to_ascii_lowercase();

    if oracle.contains("a deck can have any number of cards named") {
        return true;
    }

    if oracle.contains("a deck can have up to seven cards named") {
        return qty <= 7;
    }

    if oracle.contains("a deck can have up to nine cards named") {
        return qty <= 9;
    }

    qty <= 1
}


/// Is a card inside the colors? (Every color it has is in the identity.)
pub fn identity_subset(card_identity: &str, commander_identity: &str) -> bool {
    card_identity
        .chars()
        .all(|c| commander_identity.contains(c))
}

/// Combine two color identities, in WUBRG order.
fn union_identity(a: &str, b: &str) -> String {
    let mut s = String::new();
    for c in ['W', 'U', 'B', 'R', 'G'] {
        if a.contains(c) || b.contains(c) {
            s.push(c);
        }
    }
    s
}

/// "Colorless" instead of an empty string.
pub fn pretty_identity(identity: &str) -> String {
    if identity.is_empty() {
        "Colorless".to_string()
    } else {
        identity.to_string()
    }
}

#[cfg(test)]
mod role_tests {
    use super::*;

    fn cards() -> std::collections::HashMap<String, Card> {
        let raw: std::collections::HashMap<String, (String, String)> =
            serde_json::from_str(include_str!("../tests/fixtures/role_cards.json")).unwrap();
        raw.into_iter()
            .map(|(name, (type_line, text))| {
                let card = Card { name: name.clone(), type_line, oracle_text: text, ..Default::default() };
                (name, card)
            })
            .collect()
    }

    #[test]
    fn real_cards_get_the_right_roles() {
        let all = cards();
        let r = |n: &str| classify_card(all.get(n).unwrap_or_else(|| panic!("fixture missing {n}")));
        for n in [
            "Lightning Bolt", "Burst Lightning", "Comet Storm", "Massive Raid", "Abrade", "Chaos Warp", "Arrest", "Lignify",
            "Oppressive Rays", "Pacifism", "Swords to Plowshares", "Vandalblast", "Gempalm Incinerator", "Goblin Sharpshooter",
            "Snap", "Into the Flood Maw", "Curse of the Swine", "Generous Gift", "Beast Within", "Pongify", "Path to Exile",
        ] {
            assert!(r(n).removal, "{n} should be removal");
        }
        for n in ["Blasphemous Act", "Cyclonic Rift", "Aetherize", "Wrath of God", "Winds of Rath"] {
            assert!(r(n).wipe, "{n} should be a board wipe");
        }
        for n in [
            "Goblin Matron", "Goblin Recruiter", "Stoneforge Mystic", "Open the Armory", "Totem-Guide Hartebeest", "Muddle the Mixture",
            "Demonic Tutor", "Steelshaper's Gift", "Gamble", "Shrine Steward",
        ] {
            assert!(r(n).tutor, "{n} should be a tutor");
        }
        for n in ["Rampant Growth", "Cultivate", "Kodama's Reach", "Evolving Wilds", "Sol Ring", "Rancor", "Krenko, Mob Boss", "Goblin King"] {
            assert!(!r(n).tutor, "{n} is not a tutor");
        }
        for n in ["Rancor", "Krenko, Mob Boss", "Goblin King", "Sol Ring", "Rampant Growth"] {
            assert!(!r(n).removal && !r(n).wipe, "{n} is not removal");
        }
        assert!(r("Rampant Growth").ramp && r("Cultivate").ramp);
    }
}
