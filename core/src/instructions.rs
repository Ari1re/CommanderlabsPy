//! The player's instructions ("No infinite combos. Lean on tokens. Lots of
//! instant-speed interaction.") as rules the builder can follow and check.
//!
//! With an AI model, its job for instructions is to turn the player's words
//! into these rules ([`crate::ai::instruction_rules`]); without one, a small
//! parser here understands the common phrasings. Either way the rules are
//! then enforced by the app, not left to the model's taste:
//!
//! - **hard rules** keep cards out of the pool: cards to avoid (by name,
//!   rules text or type), a mana value cap, no Game Changers;
//! - **targets** steer the build and the deck review: at least or at most N
//!   of a role (interaction, draw, ramp, wipes, tutors…), at least N cards
//!   matching a description (tokens, instant-speed, Pirates…);
//! - **no infinite combos** stops combo seeding (the player's own requested
//!   combos still go in).
//!
//! Every rule keeps the player's own words, and [`check`] reports each one as
//! met or not with the count, for the deck notes and the AI's review.

use crate::{analysis::classify_card, data::Card};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Roles a count rule can be about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Ramp,
    Draw,
    Interaction,
    Wipes,
    Protection,
    Recursion,
    Tutors,
    Creatures,
    /// Instants and cards with flash.
    Instants,
    /// Interaction you can use at instant speed (instants and flash).
    InstantInteraction,
}

impl Role {
    fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().replace(['_', '-'], " ").as_str() {
            "ramp" | "mana" | "mana rocks" => Role::Ramp,
            "draw" | "card draw" | "card advantage" => Role::Draw,
            "interaction" | "removal" | "answers" => Role::Interaction,
            "wipes" | "board wipes" | "wipe" | "sweepers" => Role::Wipes,
            "protection" => Role::Protection,
            "recursion" => Role::Recursion,
            "tutors" | "tutor" => Role::Tutors,
            "creatures" | "creature" => Role::Creatures,
            "instants" | "instant speed" | "instant" | "flash" => Role::Instants,
            "instant interaction" | "instant speed interaction" | "instant removal" => Role::InstantInteraction,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Role::Ramp => "ramp",
            Role::Draw => "card draw",
            Role::Interaction => "interaction",
            Role::Wipes => "board wipes",
            Role::Protection => "protection",
            Role::Recursion => "recursion",
            Role::Tutors => "tutors",
            Role::Creatures => "creatures",
            Role::Instants => "instant-speed cards",
            Role::InstantInteraction => "instant-speed interaction",
        }
    }

    pub fn has(self, card: &Card) -> bool {
        let r = classify_card(card);
        let ty = card.type_line.to_ascii_lowercase();
        match self {
            Role::Ramp => r.ramp,
            Role::Draw => r.draw,
            Role::Interaction => r.removal || r.counter,
            Role::Wipes => r.wipe,
            Role::Protection => r.protection,
            Role::Recursion => r.recursion,
            Role::Tutors => r.tutor,
            Role::Creatures => ty.contains("creature"),
            Role::Instants => ty.contains("instant") || card.keywords.to_ascii_lowercase().contains("flash"),
            Role::InstantInteraction => {
                (r.removal || r.counter) && (ty.contains("instant") || card.keywords.to_ascii_lowercase().contains("flash"))
            }
        }
    }
}

/// Which cards a "prefer" or "avoid" rule is about. A card matches when it
/// matches any part that's set.
#[derive(Debug, Clone, Default)]
pub struct Matcher {
    /// Exact card names (lowercase).
    pub cards: Vec<String>,
    /// Rules-text pattern (case-insensitive regex).
    pub text: Option<Regex>,
    /// Words on the type line ("Pirate", "Dragon", "Equipment").
    pub types: Vec<String>,
}

impl Matcher {
    pub fn matches(&self, card: &Card) -> bool {
        let name = card.name.to_ascii_lowercase();
        if self.cards.iter().any(|n| *n == name || name.split(" // ").next() == Some(n.as_str())) {
            return true;
        }
        if let Some(rx) = &self.text {
            if rx.is_match(&card.oracle_text.to_ascii_lowercase()) {
                return true;
            }
        }
        let ty = card.type_line.to_ascii_lowercase();
        self.types.iter().any(|t| ty.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').any(|w| w == t))
    }

    fn is_empty(&self) -> bool {
        self.cards.is_empty() && self.text.is_none() && self.types.is_empty()
    }
}

#[derive(Debug, Clone)]
pub enum Kind {
    /// At least `count` cards with the role.
    RoleMin(Role, u32),
    /// At most `count` cards with the role (0 = none).
    RoleMax(Role, u32),
    /// At least `min` cards matching (tokens, Pirates, instant-speed…).
    Prefer(Matcher, u32),
    /// No cards matching (hard: kept out of the build).
    Avoid(Matcher),
    /// No nonland card above this mana value (hard).
    MaxMv(f64),
    /// No two-card infinite combos added by the builder.
    NoInfiniteCombos,
    /// No Game Changers (hard).
    NoGameChangers,
}

#[derive(Debug, Clone)]
pub struct Rule {
    /// The player's words this rule comes from.
    pub instruction: String,
    pub kind: Kind,
}

/// The rules for one build, and the parts of the instructions that couldn't
/// be turned into a rule (kept in the notes and given to the AI's review).
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub rules: Vec<Rule>,
    pub unclear: Vec<String>,
    /// "AI model" or "Commander Lab" (the built-in parser).
    pub source: String,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty() && self.unclear.is_empty()
    }

    /// A card the instructions keep out of the deck, and why.
    pub fn forbids(&self, card: &Card) -> Option<&str> {
        let is_land = card.type_line.to_ascii_lowercase().contains("land");
        self.rules.iter().find_map(|r| {
            let hit = match &r.kind {
                Kind::Avoid(m) => m.matches(card),
                Kind::MaxMv(mv) => !is_land && card.cmc > *mv,
                Kind::NoGameChangers => card.game_changer,
                Kind::RoleMax(role, 0) => !is_land && role.has(card),
                _ => false,
            };
            hit.then_some(r.instruction.as_str())
        })
    }

    pub fn no_infinite_combos(&self) -> bool {
        self.rules.iter().any(|r| matches!(r.kind, Kind::NoInfiniteCombos))
    }

    pub fn no_game_changers(&self) -> bool {
        self.rules.iter().any(|r| matches!(r.kind, Kind::NoGameChangers))
    }

    /// Raise or lower the learned role targets to what the player asked for.
    pub fn adjust_targets(&self, t: &mut crate::intelligence::LearnedRoleTargets) {
        for r in &self.rules {
            let (role, n, min) = match r.kind {
                Kind::RoleMin(role, n) => (role, n, true),
                Kind::RoleMax(role, n) => (role, n, false),
                _ => continue,
            };
            let slot = match role {
                Role::Ramp => &mut t.ramp,
                Role::Draw => &mut t.draw,
                Role::Interaction => &mut t.interaction,
                Role::Wipes => &mut t.wipe,
                Role::Protection => &mut t.protection,
                Role::Recursion => &mut t.recursion,
                Role::Tutors => &mut t.tutor,
                Role::Creatures | Role::Instants | Role::InstantInteraction => continue,
            };
            *slot = if min { (*slot).max(n) } else { (*slot).min(n) };
        }
    }

    /// Whether `card` counts toward each rule (same order as `rules`).
    pub fn hits(&self, card: &Card) -> Vec<bool> {
        let is_land = card.type_line.to_ascii_lowercase().contains("land");
        self.rules
            .iter()
            .map(|r| match &r.kind {
                Kind::RoleMin(role, _) | Kind::RoleMax(role, _) => !is_land && role.has(card),
                Kind::Prefer(m, _) => m.matches(card),
                _ => false,
            })
            .collect()
    }

    /// Pull for one candidate while building: positive for cards that help
    /// an unmet "at least" rule, negative past an "at most" rule. `counts`
    /// holds how many cards in the deck so far count toward each rule.
    pub fn pick_bonus(&self, card: &Card, counts: &[u32]) -> i32 {
        let mut bonus = 0;
        for ((r, hit), have) in self.rules.iter().zip(self.hits(card)).zip(counts) {
            if !hit {
                continue;
            }
            match &r.kind {
                Kind::Prefer(_, min) => bonus += if have < min { 220 } else { 40 },
                Kind::RoleMin(_, n) if have < n => bonus += 160,
                Kind::RoleMax(_, n) if have >= n => bonus -= 2_000,
                _ => {}
            }
        }
        bonus
    }

    /// How far `counts` (per rule, as from [`Plan::hits`]) are from the
    /// count rules, in cards.
    pub fn shortfall_counts(&self, counts: &[u32]) -> f64 {
        counts.iter().enumerate().map(|(i, have)| self.rule_shortfall(i, *have)).sum()
    }

    /// How far one rule is from met, given how many cards count toward it.
    pub fn rule_shortfall(&self, i: usize, have: u32) -> f64 {
        match self.rules.get(i).map(|r| &r.kind) {
            Some(Kind::RoleMin(_, n) | Kind::Prefer(_, n)) => n.saturating_sub(have) as f64,
            Some(Kind::RoleMax(_, n)) => have.saturating_sub(*n) as f64,
            _ => 0.0,
        }
    }

    /// How far the deck is from the count rules, in cards (for the review's
    /// score). Hard rules are already enforced on the pool.
    pub fn shortfall(&self, cards: &[Card]) -> f64 {
        self.rules
            .iter()
            .map(|r| match &r.kind {
                Kind::RoleMin(role, n) => n.saturating_sub(count_role(cards, *role)) as f64,
                Kind::RoleMax(role, n) => count_role(cards, *role).saturating_sub(*n) as f64,
                Kind::Prefer(m, min) => min.saturating_sub(cards.iter().filter(|c| m.matches(c)).count() as u32) as f64,
                _ => 0.0,
            })
            .sum()
    }

    /// Whether a card helps an unmet count rule (the review tries these first).
    pub fn helps(&self, card: &Card, cards: &[Card]) -> bool {
        self.rules.iter().any(|r| match &r.kind {
            Kind::RoleMin(role, n) => role.has(card) && count_role(cards, *role) < *n,
            Kind::Prefer(m, min) => m.matches(card) && (cards.iter().filter(|c| m.matches(c)).count() as u32) < *min,
            _ => false,
        })
    }

    /// Count for a rule over `cards` (nonland for roles).
    pub fn count(&self, kind: &Kind, cards: &[Card]) -> u32 {
        match kind {
            Kind::RoleMin(role, _) | Kind::RoleMax(role, _) => count_role(cards, *role),
            Kind::Prefer(m, _) => cards.iter().filter(|c| m.matches(c)).count() as u32,
            _ => 0,
        }
    }
}

fn count_role(cards: &[Card], role: Role) -> u32 {
    cards
        .iter()
        .filter(|c| !c.type_line.to_ascii_lowercase().contains("land") && role.has(c))
        .count() as u32
}

/// One rule's result on the finished deck.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub instruction: String,
    pub met: bool,
    pub detail: String,
}

impl Status {
    pub fn line(&self) -> String {
        format!("{} \"{}\": {}", if self.met { "✓" } else { "✗" }, self.instruction, self.detail)
    }
}

/// Check every rule against the finished deck (main deck cards, commanders
/// excluded) and the combos it ended up with.
pub fn check(plan: &Plan, cards: &[Card], infinite_combos: &[Vec<String>]) -> Vec<Status> {
    let mut out = Vec::new();
    for r in &plan.rules {
        let (met, detail) = match &r.kind {
            Kind::RoleMin(role, n) => {
                let have = count_role(cards, *role);
                (have >= *n, format!("{have} {} (asked for at least {n})", role.label()))
            }
            Kind::RoleMax(role, n) => {
                let have = count_role(cards, *role);
                (have <= *n, if *n == 0 { format!("{have} {}", role.label()) } else { format!("{have} {} (asked for at most {n})", role.label()) })
            }
            Kind::Prefer(m, min) => {
                let have = cards.iter().filter(|c| m.matches(c)).count() as u32;
                (have >= *min, format!("{have} cards (asked for at least {min})"))
            }
            Kind::Avoid(m) => {
                let hits: Vec<&str> = cards.iter().filter(|c| m.matches(c)).map(|c| c.name.as_str()).collect();
                (hits.is_empty(), if hits.is_empty() { "none in the deck".into() } else { format!("still in: {}", hits.join(", ")) })
            }
            Kind::MaxMv(mv) => {
                let over: Vec<&str> = cards.iter().filter(|c| !c.type_line.to_ascii_lowercase().contains("land") && c.cmc > *mv).map(|c| c.name.as_str()).collect();
                (over.is_empty(), if over.is_empty() { format!("nothing above mana value {mv}") } else { format!("above mana value {mv}: {}", over.join(", ")) })
            }
            Kind::NoGameChangers => {
                let gcs: Vec<&str> = cards.iter().filter(|c| c.game_changer).map(|c| c.name.as_str()).collect();
                (gcs.is_empty(), if gcs.is_empty() { "no Game Changers".into() } else { format!("Game Changers: {}", gcs.join(", ")) })
            }
            Kind::NoInfiniteCombos => (
                infinite_combos.is_empty(),
                if infinite_combos.is_empty() {
                    "no infinite combo found in the deck".into()
                } else {
                    format!("found: {}", infinite_combos.iter().map(|c| c.join(" + ")).collect::<Vec<_>>().join("; "))
                },
            ),
        };
        out.push(Status { instruction: r.instruction.clone(), met, detail });
    }
    out
}

// ---- Reading rules: from the AI model's JSON, or the built-in parser ----

fn rx(pattern: &str) -> Option<Regex> {
    let p = pattern.trim();
    if p.is_empty() || p.len() > 200 {
        return None;
    }
    Regex::new(&format!("(?i){p}")).ok()
}

fn matcher_from(v: &Value) -> Matcher {
    let list = |key: &str| -> Vec<String> {
        match v.get(key) {
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect(),
            Some(Value::String(s)) if !s.trim().is_empty() => vec![s.trim().to_ascii_lowercase()],
            _ => Vec::new(),
        }
    };
    Matcher { cards: list("cards"), text: v.get("text").and_then(Value::as_str).and_then(rx), types: list("types") }
}

/// Rules from the AI model's answer:
/// `{"rules": [{"instruction": "...", "kind": "role_min", "role": "interaction", "count": 12}, …], "unclear": ["..."]}`.
/// Anything malformed is dropped (and its words go to `unclear`).
pub fn from_ai(v: &Value) -> Plan {
    let mut plan = Plan { source: "AI model".into(), ..Default::default() };
    for item in v.get("rules").and_then(Value::as_array).into_iter().flatten() {
        let instruction = item.get("instruction").and_then(Value::as_str).unwrap_or("").trim().to_string();
        let kind_name = item.get("kind").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
        let count = item.get("count").and_then(Value::as_u64).map(|n| n.min(99) as u32);
        let role = item.get("role").and_then(Value::as_str).and_then(Role::parse);
        let kind = match kind_name.as_str() {
            "role_min" => role.zip(count).map(|(r, n)| Kind::RoleMin(r, n)),
            "role_max" => role.zip(count).map(|(r, n)| Kind::RoleMax(r, n)),
            "prefer" => {
                let m = matcher_from(item);
                (!m.is_empty()).then(|| Kind::Prefer(m, count.unwrap_or(12).max(1)))
            }
            "avoid" => {
                let m = matcher_from(item);
                (!m.is_empty()).then_some(Kind::Avoid(m))
            }
            "max_mv" => item.get("count").and_then(Value::as_f64).filter(|n| *n >= 1.0).map(Kind::MaxMv),
            "no_infinite_combos" => Some(Kind::NoInfiniteCombos),
            "no_game_changers" => Some(Kind::NoGameChangers),
            _ => None,
        };
        match kind {
            Some(kind) => plan.rules.push(Rule { instruction: if instruction.is_empty() { kind_name } else { instruction }, kind }),
            None if !instruction.is_empty() => plan.unclear.push(instruction),
            None => {}
        }
    }
    for u in v.get("unclear").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if !u.trim().is_empty() {
            plan.unclear.push(u.trim().to_string());
        }
    }
    plan
}

/// The built-in parser: common phrasings, one sentence at a time. What it
/// doesn't recognize goes to `unclear` (the AI model can read those).
pub fn parse(text: &str) -> Plan {
    let mut plan = Plan { source: "Commander Lab".into(), ..Default::default() };
    for sentence in text.split(['.', '\n', ';', '!']).map(str::trim).filter(|s| !s.is_empty()) {
        let s = sentence.to_ascii_lowercase();
        let mut found = Vec::new();
        let more = r"(lots of|plenty of|more|heavy on|extra|a lot of|tons of|loads of|focus on|lean on|lean into|prioriti[sz]e)";
        let none = r"(no|without|avoid|skip|zero|don't (run|use|play|want|include)|do not (run|use|play|include)|never)";
        let m = |p: &str| Regex::new(p).unwrap().is_match(&s);
        if m(&format!(r"\b{none}\b[^.]*\b(infinite|combos?)\b")) {
            found.push(Kind::NoInfiniteCombos);
        }
        if m(&format!(r"\b{none}\b[^.]*\btutors?\b")) {
            found.push(Kind::RoleMax(Role::Tutors, 0));
        }
        if m(&format!(r"\b{none}\b[^.]*\bgame ?changers?\b")) {
            found.push(Kind::NoGameChangers);
        }
        if m(&format!(r"\b{none}\b[^.]*\b(board ?wipes?|wraths?|sweepers?)\b")) {
            found.push(Kind::RoleMax(Role::Wipes, 0));
        }
        let instant = m(r"instant[- ]speed|at instant speed|\bflash\b") && !m(&format!(r"\b{none}\b"));
        let answers = m(r"\b(removal|interaction|answers|counterspells?)\b");
        if instant && answers {
            found.push(Kind::RoleMin(Role::InstantInteraction, 10));
        } else if instant {
            found.push(Kind::RoleMin(Role::Instants, 15));
        }
        if m(&format!(r"\b{more}\b[^.]*\b(removal|interaction|answers)\b")) {
            found.push(Kind::RoleMin(Role::Interaction, 12));
        }
        if m(&format!(r"\b{more}\b[^.]*\b(card draw|draw|card advantage)\b")) {
            found.push(Kind::RoleMin(Role::Draw, 12));
        }
        if m(&format!(r"\b{more}\b[^.]*\bramp\b")) {
            found.push(Kind::RoleMin(Role::Ramp, 12));
        }
        if m(&format!(r"\b{more}\b[^.]*\bcreatures\b")) {
            found.push(Kind::RoleMin(Role::Creatures, 30));
        }
        if let Some(c) = Regex::new(r"(nothing|no cards?|no spells?) (over|above|costing more than) (\d+)|(max(imum)?|cap) (mana value|mv|cmc) (of )?(\d+)").unwrap().captures(&s) {
            if let Some(n) = c.get(3).or(c.get(8)).and_then(|m| m.as_str().parse::<f64>().ok()) {
                found.push(Kind::MaxMv(n));
            }
        } else if m(r"\blow (curve|to the ground)\b|\bcheap spells\b") {
            found.push(Kind::MaxMv(5.0));
        }
        // "lean on tokens", "more dragons": a known play style or creature type.
        if let Some(c) = Regex::new(&format!(r"\b{more}\s+(the\s+)?([a-z+/0-9 -]+?)(\s+(over|than|and|instead)\b|$)")).unwrap().captures(&s) {
            let what = c.get(3).map(|m| m.as_str().trim()).unwrap_or("");
            let one = crate::oracle_search::singular(what);
            if !what.is_empty() && !["removal", "interaction", "answers", "draw", "card draw", "card advantage", "ramp", "creatures"].contains(&what) {
                if crate::oracle_search::CREATURE_TYPES.contains(&one.as_str()) {
                    found.push(Kind::Prefer(Matcher { types: vec![one], ..Default::default() }, 15));
                } else if let Some(pattern) = theme_pattern(what) {
                    found.push(Kind::Prefer(Matcher { text: rx(pattern), ..Default::default() }, 15));
                }
            }
        }
        if found.is_empty() {
            plan.unclear.push(sentence.to_string());
        }
        for kind in found {
            plan.rules.push(Rule { instruction: sentence.to_string(), kind });
        }
    }
    plan
}

/// Rules-text patterns for play styles the parser knows by name.
fn theme_pattern(what: &str) -> Option<&'static str> {
    Some(match crate::oracle_search::singular(what).as_str() {
        "token" => r"create[^.]*tokens?",
        "+1/+1 counter" | "counter" => r"\+1/\+1 counter",
        "treasure" => r"treasure",
        "sacrifice" | "aristocrat" => r"sacrifice (a|another|an)|whenever [^.]*dies",
        "lifegain" | "life gain" => r"gain[s]? [^.]{0,10}life|whenever you gain life",
        "landfall" => r"landfall|whenever a land enters",
        "graveyard" | "reanimation" | "reanimator" => r"from (a|your) graveyard",
        "artifact" => r"artifacts?",
        "enchantment" => r"enchantments?",
        "spellslinger" | "spell" => r"instant or sorcery|noncreature spell",
        "flyer" | "flying" => r"flying",
        "blink" | "flicker" => r"exile (target|another|up to)[^.]*return",
        "equipment" => r"equip|equipment",
        "aura" => r"enchant creature|aura",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_parser_reads_common_phrasings() {
        let p = parse("Lean on tokens over counters. No infinite combos. Keep lots of instant-speed interaction. No tutors. Nothing over 6.");
        let has = |f: &dyn Fn(&Kind) -> bool| p.rules.iter().any(|r| f(&r.kind));
        assert!(has(&|k| matches!(k, Kind::NoInfiniteCombos)));
        assert!(has(&|k| matches!(k, Kind::RoleMax(Role::Tutors, 0))));
        assert!(has(&|k| matches!(k, Kind::RoleMin(Role::Interaction, _))));
        assert!(has(&|k| matches!(k, Kind::RoleMin(Role::InstantInteraction, _))));
        assert!(!has(&|k| matches!(k, Kind::RoleMin(Role::Instants, _))), "instant-speed interaction is one rule, not any instant");
        assert!(has(&|k| matches!(k, Kind::Prefer(..))), "tokens");
        assert!(has(&|k| matches!(k, Kind::MaxMv(n) if *n == 6.0)));
        let p = parse("Make it feel like a pirate crew sailing the seas");
        assert!(p.rules.is_empty() && p.unclear.len() == 1, "flavour the parser can't read is left for the AI");
    }

    #[test]
    fn ai_rules_are_read_and_checked() {
        let v: Value = serde_json::json!({"rules": [
            {"instruction": "Pirates matter", "kind": "prefer", "types": ["Pirate"], "count": 2},
            {"instruction": "no Sol Ring", "kind": "avoid", "cards": ["Sol Ring"]},
            {"instruction": "at least 2 wipes", "kind": "role_min", "role": "wipes", "count": 2},
            {"instruction": "nonsense", "kind": "teleport"}
        ], "unclear": ["make it fun"]});
        let plan = from_ai(&v);
        assert_eq!(plan.rules.len(), 3);
        assert_eq!(plan.unclear, vec!["nonsense".to_string(), "make it fun".to_string()]);
        let card = |n: &str, t: &str, o: &str| Card { name: n.into(), type_line: t.into(), oracle_text: o.into(), ..Default::default() };
        let sol = card("Sol Ring", "Artifact", "{T}: Add {C}{C}.");
        assert!(plan.forbids(&sol).is_some());
        let deck = vec![card("Captain Lannery Storm", "Legendary Creature — Human Pirate", "Haste"), card("Wrath of God", "Sorcery", "Destroy all creatures.")];
        let s = check(&plan, &deck, &[]);
        assert!(!s[0].met && s[1].met && !s[2].met, "{s:?}");
    }
}
