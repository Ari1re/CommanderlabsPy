//! The AI deck agent: the AI model tests and improves a finished deck, using
//! Commander Lab as its toolset.
//!
//! How it fits: when "Let the AI model help" is on, `generator.rs` builds a
//! complete, validated deck (the AI gave the direction and a first draft
//! earlier), then calls [`run_deck_agent`]. The model works in rounds: each
//! answer is one JSON action — test the deck, search the legal candidates,
//! read cards, swap cards, go back to the best version, or finish — and the
//! app answers with the tool's result. Every swap is checked here (legal,
//! colour identity, bracket, budget, singleton; protected cards can't be
//! cut), and every test plays goldfish games (`goldfish.rs`) so the model
//! sees how the list actually plays, not only what it contains. Each step
//! reports progress so the build never looks frozen.
//!
//! The JSON protocol (not native tool calls) works the same on every
//! provider the app supports: online APIs, Ollama, llama.cpp and the
//! built-in engine.
//!
//! Things to work on:
//! - The score is a fixed blend (mana development, keepable hands, role
//!   targets, curve, combo speed). Weight it by the player's requests
//!   ("faster", "more interaction").
//! - Lands are the app's job; the agent only swaps nonland cards.
//! - Goldfish results are noisy (±2–3%); tests use 500 games to keep that
//!   small, and the agent is told the noise level.

use crate::{
    ai::{BuildBrief, BuildStep, LocalAi},
    analysis::classify_card,
    budget::Budget,
    data::{Card, CardDb},
    deck::{DeckEntry, ParsedDeck},
    intelligence::LearnedRoleTargets,
};
use anyhow::Result;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// Most actions one agent run may take (each is one AI call).
pub const MAX_STEPS: usize = 12;
/// Wall-clock limit for the whole agent run.
const TIME_LIMIT: Duration = Duration::from_secs(300);
/// Goldfish games per test.
const TEST_RUNS: u32 = 500;
/// Most card pairs one swap may change.
const MAX_SWAPS_PER_STEP: usize = 4;

/// Everything the agent's tools need, gathered by the generator.
pub struct AgentSetup<'a> {
    pub db: &'a CardDb,
    pub brief: &'a BuildBrief,
    pub commanders: &'a [Card],
    /// Legal nonland cards the deck may add (format, identity, bracket,
    /// per-card budget, never-use list already applied).
    pub candidates: Vec<&'a Card>,
    /// A short evidence line per card name (lowercase): EDHREC play rate
    /// and synergy, theme / engine fit, Game Changer.
    pub evidence: HashMap<String, String>,
    /// Ranking for search results (higher first), per lowercase name.
    pub rank: HashMap<String, i64>,
    pub role_targets: LearnedRoleTargets,
    /// Cards the agent may not cut (commanders, requested cards, combo
    /// pieces, the bracket's minimum Game Changers), lowercase.
    pub protected: HashSet<String>,
    pub max_game_changers: usize,
    /// Most Permanent Fast Mana Game Changers (none at Clash, 3 at High-Power).
    pub max_fast_mana_game_changers: usize,
    pub budget: Budget,
    /// Known combo lines, for the goldfish combo-turn odds.
    pub combo_lines: Vec<Vec<String>>,
    pub themes: Vec<String>,
    /// Cards (lowercase names) that play the deck's play styles.
    pub theme_cards: HashSet<String>,
    /// The fewest play-style cards the deck may have. With the player's
    /// own play styles, swaps that would go below it are refused.
    pub theme_min: usize,
    pub styles_from_player: bool,
    /// The player's instructions as rules (instructions.rs); the review and
    /// the AI's tests check them.
    pub instructions: crate::instructions::Plan,
}

/// What the agent did.
#[derive(Debug, Clone, Default)]
pub struct AgentOutcome {
    pub deck: Option<ParsedDeck>,
    /// (cut, added, why) for every change kept in the final list.
    pub changes: Vec<(String, String, String)>,
    pub score_before: f64,
    pub score_after: f64,
    pub steps: usize,
    pub summary: String,
    pub model: String,
    /// The last test report, for the build notes.
    pub final_report: String,
}

/// One test of a deck version.
#[derive(Debug, Clone)]
struct Eval {
    score: f64,
    report: String,
    short: String,
}

/// Run the agent on `deck` (a finished list). `progress(step, of, detail)`
/// is called before and after every action.
pub fn run_deck_agent(
    setup: &AgentSetup,
    deck: &ParsedDeck,
    progress: &mut dyn FnMut(usize, usize, String),
) -> Result<AgentOutcome> {
    let ai = LocalAi::connect()?;
    let model = ai.active_model();
    let system = setup.brief.system(setup.commanders, BuildStep::Review);
    let started = Instant::now();

    let mut current = deck.clone();
    progress(0, MAX_STEPS, "Testing the finished deck (goldfish games, roles, curve)".into());
    let first = evaluate(setup, &current)?;
    let mut best = (current.clone(), first.clone());
    let mut last_eval = first.clone();
    let mut swaps_log: Vec<(String, String, String)> = Vec::new();

    let opening = format!(
        "STEP: the app has built this deck from its research and already reviewed it by rules (roles, play style, \
         cards that do nothing here). Your job is what rules can't do, not suggesting cards you like:\n\
         1. Make the deck follow THE PLAYER'S INSTRUCTIONS. Fix every rule marked ✗ first, and judge the instructions \
            that couldn't be written as rules (flavour, feel, how it should play) by reading the cards.\n\
         2. Then use judgment the rules miss: cards whose condition this deck rarely meets, anti-synergy, a card that's \
            weak with this commander's exact text.\n\
         Every swap's \"why\" names the instruction or test result it fixes. If the instructions are met and nothing is \
         wrong, finish with \"done\" without swapping: changing a good list for taste is worse than leaving it. \
         You have up to {MAX_STEPS} actions.\n\n\
         {tools}\n\n\
         THE DECK (nonland cards; [locked] cards can't be cut):\n{list}\n\n\
         LANDS ({lands}): the app builds and balances the mana base, so leave lands alone.\n\n\
         FIRST TEST:\n{report}\n\n\
         PLAY STYLE: {style_note}\n\n\
         Answer with your first action.",
        tools = TOOLS_HELP,
        list = deck_listing(setup, &current),
        lands = land_count(setup, &current),
        report = first.report,
        style_note = setup.brief.play_style_rule(),
    );
    let mut turns: Vec<(String, String)> = vec![("user".into(), opening)];
    let mut summary = String::new();
    let mut steps = 0;
    let mut bad_answers = 0;

    while steps < MAX_STEPS {
        if started.elapsed() > TIME_LIMIT {
            summary = format!("Stopped at the time limit. {summary}").trim().to_string();
            break;
        }
        steps += 1;
        progress(steps, MAX_STEPS, format!("Round {steps}: the AI is deciding what to test or change"));
        let (value, raw) = ai.chat_json_turns(&system, &trimmed(&turns))?;
        turns.push(("assistant".into(), raw));
        let action = value
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let args = value.get("args").cloned().unwrap_or_else(|| value.clone());
        let thought = value.get("thought").and_then(Value::as_str).unwrap_or("").trim().to_string();

        let (result, detail) = match action.as_str() {
            "test" => {
                let e = evaluate(setup, &current)?;
                let detail = format!("Tested: {}", e.short);
                last_eval = e.clone();
                (e.report, detail)
            }
            "search" => {
                let (text, n, label) = search(setup, &current, &args);
                (text, format!("Searched {label}: {n} cards found"))
            }
            "card" | "cards" => {
                let names = string_list(&args, "names").or_else(|| string_list(&args, "name")).unwrap_or_default();
                (card_info(setup, &names), format!("Read {} card(s): {}", names.len(), names.join(", ")))
            }
            "swap" => {
                let outs = string_list(&args, "out").unwrap_or_default();
                let ins = string_list(&args, "in").unwrap_or_default();
                let why = args.get("why").and_then(Value::as_str).unwrap_or("").to_string();
                let (applied, rejected) = apply_swaps(setup, &mut current, &outs, &ins);
                for (o, i) in &applied {
                    swaps_log.push((o.clone(), i.clone(), why.clone()));
                }
                let mut text = String::new();
                if !applied.is_empty() {
                    text.push_str(&format!(
                        "Swapped: {}\n",
                        applied.iter().map(|(o, i)| format!("{o} -> {i}")).collect::<Vec<_>>().join("; ")
                    ));
                }
                if !rejected.is_empty() {
                    text.push_str(&format!("Not done: {}\n", rejected.join("; ")));
                }
                let detail;
                if applied.is_empty() {
                    detail = "Swap refused (see why in the log)".to_string();
                } else {
                    let e = evaluate(setup, &current)?;
                    text.push_str(&format!(
                        "Score {:.1} -> {:.1} (best so far {:.1}).\n{}",
                        last_eval.score, e.score, best.1.score.max(e.score), e.report
                    ));
                    detail = format!(
                        "Swapped {} • score {:.1} → {:.1}",
                        applied.iter().map(|(o, i)| format!("{o} → {i}")).collect::<Vec<_>>().join(", "),
                        last_eval.score,
                        e.score
                    );
                    last_eval = e;
                }
                (text, detail)
            }
            "revert" => {
                current = best.0.clone();
                last_eval = best.1.clone();
                (
                    format!("Back to the best version (score {:.1}).\n{}", best.1.score, best.1.report),
                    format!("Went back to the best version (score {:.1})", best.1.score),
                )
            }
            "done" | "finish" | "submit" => {
                summary = args
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or(thought.clone());
                progress(steps, MAX_STEPS, format!("The AI is done: {}", if summary.is_empty() { "no notes" } else { &summary }));
                break;
            }
            _ => {
                bad_answers += 1;
                if bad_answers >= 3 {
                    return Err(anyhow::anyhow!("The AI model didn't answer with a valid action three times (last: {action:?})."));
                }
                (
                    format!("Unknown action {action:?}. Answer with one JSON object whose \"action\" is test, search, card, swap, revert or done."),
                    "The AI sent an unknown action; asked again".to_string(),
                )
            }
        };
        if last_eval.score > best.1.score {
            best = (current.clone(), last_eval.clone());
        }
        let detail = if thought.is_empty() { detail } else { format!("{detail} — {}", clip(&thought, 140)) };
        progress(steps, MAX_STEPS, detail);
        turns.push((
            "user".into(),
            format!(
                "{}\n\n[{} of {MAX_STEPS} actions used{}]",
                clip(&result, 4_000),
                steps,
                if steps + 2 >= MAX_STEPS { "; finish soon with \"done\"" } else { "" }
            ),
        ));
    }

    // Keep the model's final version unless an earlier one tested clearly
    // better (more than the goldfish noise).
    let (kept, kept_eval) = if best.1.score > last_eval.score + 1.5 { best } else { (current, last_eval) };
    let changes = diff(deck, &kept, &swaps_log);
    Ok(AgentOutcome {
        deck: if changes.is_empty() { None } else { Some(kept) },
        changes,
        score_before: first.score,
        score_after: kept_eval.score,
        steps,
        summary,
        model,
        final_report: kept_eval.short,
    })
}

const TOOLS_HELP: &str = "TOOLS (one per answer, as JSON):\n\
- {\"thought\": \"why\", \"action\": \"test\"} — play 500 goldfish games and check the list: score, keepable hands, \
mana by turn 3/4, combo turn, roles against this commander's targets, curve, Game Changers against the bracket \
limit, price against the budget. Goldfish results vary by about ±2% between tests.\n\
- {\"thought\": \"…\", \"action\": \"search\", \"args\": {\"text\": \"sacrifice\", \"role\": \"ramp\", \"type\": \"creature\", \
\"max_mv\": 3, \"limit\": 15}} — legal cards not in the deck (every field optional; text matches name, type and rules \
text; roles: ramp, draw, tutor, interaction, removal, counter, wipe, protection, recursion). Results show evidence \
and price, best-supported first.\n\
- {\"thought\": \"…\", \"action\": \"card\", \"args\": {\"names\": [\"Card A\", \"Card B\"]}} — full rules text and evidence.\n\
- {\"thought\": \"…\", \"action\": \"swap\", \"args\": {\"out\": [\"Cut 1\", \"Cut 2\"], \"in\": [\"Add 1\", \"Add 2\"], \
\"why\": \"short reason\"}} — swap pairs in order (up to 4). The app checks each added card (legal, colour identity, \
bracket, budget, not already in the deck) and refuses cutting [locked] cards, then tests the new list.\n\
- {\"thought\": \"…\", \"action\": \"revert\"} — go back to the best-scoring version so far.\n\
- {\"thought\": \"…\", \"action\": \"done\", \"args\": {\"summary\": \"one or two sentences on what you changed and why\"}} — finish.\n\
The score is a guide, not the goal. Order of work: the player's instructions (✗ rules, then the ones you judge), \
then the PLAY STYLE TEST (fill parts marked short, cut anything listed as working against the deck), then missing roles \
and the curve. Don't swap a card only because you'd pick a different one.";

/// Test a deck version: roles, curve, Game Changers, price, goldfish.
/// The agent's full test score (goldfish games included), for the rules
/// review's before/after numbers.
pub(crate) fn evaluate_report(setup: &AgentSetup, deck: &ParsedDeck) -> Result<f64> {
    Ok(evaluate(setup, deck)?.score)
}

fn evaluate(setup: &AgentSetup, deck: &ParsedDeck) -> Result<Eval> {
    let db = setup.db;
    let mut ramp = 0;
    let mut draw = 0;
    let mut tutor = 0;
    let mut interaction = 0;
    let mut wipe = 0;
    let mut protection = 0;
    let mut recursion = 0;
    let mut gcs = Vec::new();
    let mut mv_sum = 0.0;
    let mut nonland = 0;
    let mut curve = [0u32; 7];
    let mut lands = 0;
    let mut price = 0.0;
    let mut theme = 0usize;
    let mut main_cards: Vec<Card> = Vec::new();
    for entry in deck.commanders.iter().chain(deck.main.iter()) {
        let Some(card) = db.get_card(&entry.name)? else { continue };
        price += crate::budget::price(&card) * entry.quantity as f64;
        if deck.commanders.iter().any(|c| c.name == entry.name) {
            continue;
        }
        main_cards.push(card.clone());
        if card.type_line.to_ascii_lowercase().contains("land") {
            lands += entry.quantity;
            continue;
        }
        let r = classify_card(&card);
        ramp += r.ramp as u32;
        draw += r.draw as u32;
        tutor += r.tutor as u32;
        interaction += (r.removal || r.counter) as u32;
        wipe += r.wipe as u32;
        protection += r.protection as u32;
        recursion += r.recursion as u32;
        if card.game_changer {
            gcs.push(card.name.clone());
        }
        if setup.theme_cards.contains(&card.name.to_ascii_lowercase()) {
            theme += 1;
        }
        nonland += 1;
        mv_sum += card.cmc;
        curve[(card.cmc as usize).min(6)] += 1;
    }
    let avg_mv = if nonland > 0 { mv_sum / nonland as f64 } else { 0.0 };
    let t = &setup.role_targets;
    let target = |v: u32, fallback: u32| if v == 0 { fallback } else { v };
    let roles: [(&str, u32, u32, f64); 7] = [
        ("ramp", ramp, target(t.ramp, 10), 1.5),
        ("card draw", draw, target(t.draw, 10), 1.5),
        ("interaction", interaction, target(t.interaction, 8), 1.5),
        ("board wipes", wipe, target(t.wipe, 2), 1.0),
        ("protection", protection, target(t.protection, 2), 0.7),
        ("recursion", recursion, target(t.recursion, 2), 0.5),
        ("tutors", tutor, t.tutor, 0.5),
    ];
    let role_gap: f64 = roles.iter().map(|(_, have, want, w)| want.saturating_sub(*have) as f64 * w).sum();

    let gold = crate::goldfish::goldfish_with_combo_lines(deck, db, &setup.combo_lines, TEST_RUNS)?;
    let mana = 0.35 * gold.three_mana_t3_pct + 0.35 * gold.four_mana_t4_pct + 0.30 * gold.keepable_pct;
    let curve_penalty = ((avg_mv - 3.3).max(0.0)) * 10.0;
    let combo_bonus = if setup.combo_lines.is_empty() { 0.0 } else { 0.15 * gold.combo_by_t6_pct };
    let gc_over = gcs.len().saturating_sub(setup.max_game_changers) as f64 * 10.0;
    let budget_over = setup.budget.total.map(|b| ((price - b).max(0.0) / 5.0)).unwrap_or(0.0);
    let theme_short = setup.theme_min.saturating_sub(theme) as f64 * 4.0;
    // The play style test: the deck has to play as its style, so it weighs
    // as much as mana development.
    let styles = crate::playstyle::test_playstyles(&main_cards, setup.commanders, &setup.themes, 600);
    let style_score = if styles.is_empty() { 0.0 } else { styles.iter().map(|r| r.score).sum::<f64>() / styles.len() as f64 };
    let style_lines = styles.iter().map(|r| r.line()).collect::<Vec<_>>().join("\n");
    // The player's instructions, as rules (instructions.rs): each one met
    // or not, with the count. Unmet ones cost the most.
    let instr_status = crate::instructions::check(&setup.instructions, &main_cards, &[]);
    let instr_short = setup.instructions.shortfall(&main_cards);
    let instr_lines = instr_status.iter().map(|st| st.line()).collect::<Vec<_>>().join("\n");
    let score = 0.6 * mana + 0.6 * style_score + combo_bonus - 2.0 * role_gap - curve_penalty - gc_over - budget_over - theme_short - 4.0 * instr_short;

    let role_line = roles
        .iter()
        .map(|(name, have, want, _)| format!("{name} {have}/{want}{}", if have >= want { "" } else { " (short)" }))
        .collect::<Vec<_>>()
        .join(", ");
    let combo_line = if setup.combo_lines.is_empty() {
        "no known combo lines in the deck".to_string()
    } else {
        format!(
            "a known combo assembled by turn 6 in {:.0}% of games{}",
            gold.combo_by_t6_pct,
            gold.median_combo_turn
                .map(|t| format!(" (in the games where it came together, usually by turn {t})"))
                .unwrap_or_else(|| ", never by turn 8".into())
        )
    };
    let report = format!(
        "SCORE {score:.1}\n\
         THE PLAYER'S INSTRUCTIONS (as rules the app checks; fix ✗ first):\n{instr}\n\
         Goldfish ({runs} games): keepable opening hands {keep:.0}%, 3 mana on turn 3 {t3:.0}%, 4 mana on turn 4 {t4:.0}%, \
         5 mana on turn 5 {t5:.0}%; {combo_line}.\n\
         Play style ({styles}): {theme} cards play it (keep at least {theme_min}{player}).\n\
         PLAY STYLE TEST (parts the style needs, how often its core is in play by turn 4/6 in practice games, \
         cards that work against the deck): {style_lines}\n\
         Roles (have/target for this commander): {role_line}.\n\
         Curve (nonland, mana value 0-1/2/3/4/5/6+): {c01}/{c2}/{c3}/{c4}/{c5}/{c6}; average {avg_mv:.2}; {lands} lands.\n\
         Game Changers {gc}/{max_gc}{gc_list}. Price ${price:.0}{budget}.",
        runs = gold.runs,
        keep = gold.keepable_pct,
        t3 = gold.three_mana_t3_pct,
        t4 = gold.four_mana_t4_pct,
        t5 = gold.five_mana_t5_pct,
        c01 = curve[0] + curve[1],
        c2 = curve[2],
        c3 = curve[3],
        c4 = curve[4],
        c5 = curve[5],
        c6 = curve[6],
        gc = gcs.len(),
        max_gc = setup.max_game_changers,
        gc_list = if gcs.is_empty() { String::new() } else { format!(" ({})", gcs.join(", ")) },
        budget = setup.budget.total.map(|b| format!(" (budget ${b:.0})")).unwrap_or_default(),
        styles = setup.themes.join(" + "),
        instr = if instr_lines.is_empty() {
            if setup.instructions.unclear.is_empty() { "none given".to_string() } else { String::new() }
        } else {
            instr_lines.clone()
        } + &if setup.instructions.unclear.is_empty() {
            String::new()
        } else {
            format!("\nNot written as rules, so judge these yourself: {}", setup.instructions.unclear.join("; "))
        },
        style_lines = if style_lines.is_empty() { "no play style chosen".to_string() } else { style_lines.clone() },
        theme_min = setup.theme_min,
        player = if setup.styles_from_player { "; the player chose this play style, so it's required" } else { "" },
    );
    let short = format!(
        "score {score:.1} • play style {style_score:.0}/100 • {theme} {styles} cards • keepable {:.0}% • 3 mana T3 {:.0}% • 4 mana T4 {:.0}% • avg MV {avg_mv:.2}{}",
        gold.keepable_pct,
        gold.three_mana_t3_pct,
        gold.four_mana_t4_pct,
        roles
            .iter()
            .filter(|(_, have, want, _)| have < want)
            .map(|(name, have, want, _)| format!(" • {name} {have}/{want}"))
            .collect::<String>(),
        styles = setup.themes.join(" + "),
    );
    Ok(Eval { score, report, short })
}

fn is_land(card: &Card) -> bool {
    card.type_line.to_ascii_lowercase().contains("land")
}

fn role_names(card: &Card) -> String {
    let r = classify_card(card);
    let list: Vec<&str> = [
        (r.ramp, "ramp"),
        (r.draw, "draw"),
        (r.tutor, "tutor"),
        (r.removal, "removal"),
        (r.counter, "counter"),
        (r.wipe, "wipe"),
        (r.protection, "protection"),
        (r.recursion, "recursion"),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .map(|(_, n)| *n)
    .collect();
    if list.is_empty() { "-".into() } else { list.join(",") }
}

/// One card as a line for the model: name | mana value | type | roles |
/// evidence | price | rules text (clipped to `text_len`).
fn card_line(setup: &AgentSetup, card: &Card, text_len: usize) -> String {
    let key = card.name.to_ascii_lowercase();
    format!(
        "{} | {} | {} | {} | {} | ${:.2} | {}",
        card.name,
        card.cmc,
        card.type_line,
        role_names(card),
        setup.evidence.get(&key).map(String::as_str).unwrap_or("-"),
        crate::budget::price(card),
        clip(&card.oracle_text.replace('\n', " "), text_len)
    )
}

fn deck_listing(setup: &AgentSetup, deck: &ParsedDeck) -> String {
    let mut lines = Vec::new();
    for entry in &deck.main {
        let Ok(Some(card)) = setup.db.get_card(&entry.name) else { continue };
        if is_land(&card) {
            continue;
        }
        let lock = if setup.protected.contains(&card.name.to_ascii_lowercase()) { "[locked] " } else { "" };
        lines.push(format!("{lock}{}", card_line(setup, &card, 90)));
    }
    lines.join("\n")
}

fn land_count(setup: &AgentSetup, deck: &ParsedDeck) -> u32 {
    deck.main
        .iter()
        .filter(|e| setup.db.get_card(&e.name).ok().flatten().map(|c| is_land(&c)).unwrap_or(false))
        .map(|e| e.quantity)
        .sum()
}

fn in_deck(deck: &ParsedDeck, name: &str) -> bool {
    deck.main.iter().chain(deck.commanders.iter()).any(|e| e.name.eq_ignore_ascii_case(name))
}

/// The search tool: legal candidates not in the deck, best-supported first.
fn search(setup: &AgentSetup, deck: &ParsedDeck, args: &Value) -> (String, usize, String) {
    let text = args.get("text").or_else(|| args.get("query")).and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    let words: Vec<&str> = text.split_whitespace().collect();
    let role = args.get("role").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    let kind = args.get("type").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    let max_mv = args.get("max_mv").and_then(Value::as_f64);
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(15).clamp(1, 25) as usize;
    let mut found: Vec<&Card> = setup
        .candidates
        .iter()
        .copied()
        .filter(|card| !in_deck(deck, &card.name))
        .filter(|card| {
            let hay = format!("{} {} {}", card.name, card.type_line, card.oracle_text).to_ascii_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .filter(|card| kind.is_empty() || card.type_line.to_ascii_lowercase().contains(&kind))
        .filter(|card| max_mv.map(|m| card.cmc <= m).unwrap_or(true))
        .filter(|card| {
            if role.is_empty() {
                return true;
            }
            let r = classify_card(card);
            match role.as_str() {
                "ramp" => r.ramp,
                "draw" | "card draw" => r.draw,
                "tutor" | "tutors" => r.tutor,
                "interaction" => r.removal || r.counter,
                "removal" => r.removal,
                "counter" | "counterspell" => r.counter,
                "wipe" | "board wipe" | "wipes" => r.wipe,
                "protection" => r.protection,
                "recursion" => r.recursion,
                _ => true,
            }
        })
        .collect();
    found.sort_by_key(|c| std::cmp::Reverse(setup.rank.get(&c.name.to_ascii_lowercase()).copied().unwrap_or(0)));
    let total = found.len();
    let label = [
        (!text.is_empty()).then(|| format!("\"{text}\"")),
        (!role.is_empty()).then(|| role.clone()),
        (!kind.is_empty()).then(|| kind.clone()),
        max_mv.map(|m| format!("MV ≤ {m}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    let label = if label.is_empty() { "all candidates".to_string() } else { label };
    if found.is_empty() {
        return (format!("No legal cards outside the deck match {label}. Try fewer or broader words."), 0, label);
    }
    let lines: Vec<String> = found.iter().take(limit).map(|c| card_line(setup, c, 140)).collect();
    (
        format!(
            "{total} legal cards outside the deck match {label}; the best-supported {} (name | MV | type | roles | evidence | price | rules text):\n{}",
            lines.len(),
            lines.join("\n")
        ),
        total,
        label,
    )
}

fn card_info(setup: &AgentSetup, names: &[String]) -> String {
    if names.is_empty() {
        return "Give \"names\": [\"Card Name\"].".into();
    }
    names
        .iter()
        .take(8)
        .map(|n| match setup.db.get_card(n) {
            Ok(Some(card)) => {
                let legal = setup.candidates.iter().any(|c| c.name.eq_ignore_ascii_case(&card.name));
                format!(
                    "{}{}",
                    card_line(setup, &card, 700),
                    if legal || setup.protected.contains(&card.name.to_ascii_lowercase()) { "" } else { " | (not a legal choice for this deck)" }
                )
            }
            _ => format!("{n}: no card with that exact name."),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Apply swap pairs that pass every check; say why the others didn't.
pub(crate) fn apply_swaps(setup: &AgentSetup, deck: &mut ParsedDeck, outs: &[String], ins: &[String]) -> (Vec<(String, String)>, Vec<String>) {
    let mut applied = Vec::new();
    let mut rejected = Vec::new();
    if outs.len() != ins.len() {
        rejected.push(format!("give the same number of cards out ({}) and in ({}); only pairs are swapped", outs.len(), ins.len()));
    }
    for (out, add) in outs.iter().zip(ins.iter()).take(MAX_SWAPS_PER_STEP) {
        let Some(pos) = deck.main.iter().position(|e| e.name.eq_ignore_ascii_case(out)) else {
            rejected.push(format!("{out} isn't in the deck"));
            continue;
        };
        let out_name = deck.main[pos].name.clone();
        if setup.protected.contains(&out_name.to_ascii_lowercase()) {
            rejected.push(format!("{out_name} is locked (commander, requested card, combo piece or required Game Changer)"));
            continue;
        }
        let out_card = setup.db.get_card(&out_name).ok().flatten();
        if out_card.as_ref().map(is_land).unwrap_or(false) {
            rejected.push(format!("{out_name} is a land; the app handles lands"));
            continue;
        }
        let Some(card) = setup.candidates.iter().copied().find(|c| c.name.eq_ignore_ascii_case(add)) else {
            let why = match setup.db.get_card(add) {
                Ok(Some(_)) => "isn't a legal choice for this deck (format, colour identity, bracket, budget or the player's never-use list)",
                _ => "isn't a card name the app knows (use the exact English name)",
            };
            rejected.push(format!("{add} {why}"));
            continue;
        };
        if in_deck(deck, &card.name) {
            rejected.push(format!("{} is already in the deck", card.name));
            continue;
        }
        if let Some(why) = crate::playstyle::nonbo_reason(card, setup.commanders, &[], &setup.themes) {
            rejected.push(format!("{why}, so it works against this deck"));
            continue;
        }
        // Don't break a core part of the play style: cutting a card that
        // fills one, for a card that doesn't, when the deck is at the minimum.
        if let Some(out) = out_card.as_ref() {
            let mut broken = None;
            for style in &setup.themes {
                let profile = crate::playstyle::profile_for(style);
                let out_parts = crate::playstyle::parts_of(&profile, out);
                let in_parts = crate::playstyle::parts_of(&profile, card);
                for &i in out_parts.iter().filter(|i| !in_parts.contains(i)) {
                    let part = &profile.components[i];
                    if !part.core {
                        continue;
                    }
                    let have = deck
                        .main
                        .iter()
                        .filter_map(|e| setup.db.get_card(&e.name).ok().flatten())
                        .filter(|c| part.matches(c))
                        .count() as u32;
                    if have <= part.min {
                        broken = Some(format!("{} is one of the deck's {} {} ({}/{} needed for {})", out.name, have, part.label, have, part.min, style));
                    }
                }
            }
            if let Some(why) = broken {
                rejected.push(format!("{why}; swap it for a card that does the same job"));
                continue;
            }
        }
        // The play style stays: don't trade a play-style card for one that
        // isn't when the deck is at its minimum.
        let is_theme = |n: &str| setup.theme_cards.contains(&n.to_ascii_lowercase());
        if is_theme(&out_name) && !is_theme(&card.name) {
            let now = deck.main.iter().filter(|e| is_theme(&e.name)).count();
            if now <= setup.theme_min {
                rejected.push(format!(
                    "cutting {out_name} for {} would leave fewer than {} {} cards{}; swap it for another {} card",
                    card.name,
                    setup.theme_min,
                    setup.themes.join(" + "),
                    if setup.styles_from_player { " (the player chose this play style)" } else { "" },
                    setup.themes.join(" + ")
                ));
                continue;
            }
        }
        if card.game_changer && !out_card.as_ref().map(|c| c.game_changer).unwrap_or(false) {
            let gcs = deck
                .main
                .iter()
                .filter(|e| setup.db.get_card(&e.name).ok().flatten().map(|c| c.game_changer).unwrap_or(false))
                .count();
            if gcs + 1 > setup.max_game_changers {
                rejected.push(format!("{} would go over the bracket's Game Changer limit ({})", card.name, setup.max_game_changers));
                continue;
            }
            if crate::game_changers::is_fast_mana_game_changer(&card.name) {
                let fast_now = deck
                    .main
                    .iter()
                    .filter(|e| e.name != *out && crate::game_changers::is_fast_mana_game_changer(&e.name))
                    .count();
                if fast_now + 1 > setup.max_fast_mana_game_changers {
                    rejected.push(format!(
                        "{} is a Permanent Fast Mana Game Changer; this bracket allows {}",
                        card.name,
                        if setup.max_fast_mana_game_changers == 0 { "none".to_string() } else { format!("at most {}", setup.max_fast_mana_game_changers) }
                    ));
                    continue;
                }
            }
        }
        if let Some(total) = setup.budget.total {
            let now = crate::budget::deck_price(deck, setup.db);
            let delta = crate::budget::price(card) - out_card.as_ref().map(crate::budget::price).unwrap_or(0.0);
            if now + delta > total + 0.01 {
                rejected.push(format!("{} would put the deck over the ${total:.0} budget", card.name));
                continue;
            }
        }
        deck.main[pos] = DeckEntry { quantity: 1, name: card.name.clone(), ..Default::default() };
        applied.push((out_name, card.name.clone()));
    }
    (applied, rejected)
}

/// The changes between the original and kept list, with the model's reasons.
fn diff(before: &ParsedDeck, after: &ParsedDeck, log: &[(String, String, String)]) -> Vec<(String, String, String)> {
    let names = |d: &ParsedDeck| d.main.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    let (b, a) = (names(before), names(after));
    let cut: Vec<String> = b.iter().filter(|n| !a.contains(n)).cloned().collect();
    let added: Vec<String> = a.iter().filter(|n| !b.contains(n)).cloned().collect();
    let mut out = Vec::new();
    let mut unpaired_cut: Vec<String> = cut.clone();
    for add in &added {
        // Prefer the pairing the model made.
        let pair = log.iter().rev().find(|(_, i, _)| i == add);
        let (cut_name, why) = match pair {
            Some((o, _, w)) if unpaired_cut.contains(o) => (o.clone(), w.clone()),
            _ => (unpaired_cut.first().cloned().unwrap_or_default(), pair.map(|p| p.2.clone()).unwrap_or_default()),
        };
        unpaired_cut.retain(|c| *c != cut_name);
        out.push((cut_name, add.clone(), why));
    }
    out
}

fn string_list(args: &Value, key: &str) -> Option<Vec<String>> {
    match args.get(key)? {
        Value::Array(items) => Some(items.iter().filter_map(|v| v.as_str().map(|s| s.trim().to_string())).filter(|s| !s.is_empty()).collect()),
        Value::String(s) => Some(vec![s.trim().to_string()]),
        _ => None,
    }
}

/// The conversation sent each round: the opening (deck, tools, first test)
/// plus the latest exchanges, so long runs stay within the model's context.
fn trimmed(turns: &[(String, String)]) -> Vec<(String, String)> {
    const KEEP: usize = 10;
    if turns.len() <= KEEP + 1 {
        return turns.to_vec();
    }
    let mut out = vec![turns[0].clone()];
    let mut tail = turns[turns.len() - KEEP..].to_vec();
    // The tail must start with the model's turn, after the opening user turn.
    if tail.first().map(|t| t.0 == "user").unwrap_or(false) {
        tail.remove(0);
    }
    out.push(("assistant".into(), "{\"action\": \"test\"}".into()));
    out.push(("user".into(), "(Earlier rounds trimmed to save space; the latest follow.)".into()));
    out.extend(tail);
    out
}

fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(max).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimmed_keeps_opening_and_alternates() {
        let mut turns = vec![("user".to_string(), "opening".to_string())];
        for i in 0..15 {
            turns.push(("assistant".into(), format!("a{i}")));
            turns.push(("user".into(), format!("u{i}")));
        }
        let t = trimmed(&turns);
        assert_eq!(t[0].1, "opening");
        for pair in t.windows(2) {
            assert_ne!(pair[0].0, pair[1].0, "roles must alternate");
        }
        assert_eq!(t.last().unwrap().1, "u14");
    }

    #[test]
    fn diff_pairs_with_model_reasons() {
        let deck = |names: &[&str]| ParsedDeck {
            main: names.iter().map(|n| DeckEntry { quantity: 1, name: n.to_string(), ..Default::default() }).collect(),
            ..Default::default()
        };
        let before = deck(&["A", "B", "C"]);
        let after = deck(&["A", "X", "Y"]);
        let log = vec![("C".to_string(), "X".to_string(), "faster".to_string()), ("B".to_string(), "Y".to_string(), "draw".to_string())];
        let d = diff(&before, &after, &log);
        assert!(d.contains(&("C".into(), "X".into(), "faster".into())));
        assert!(d.contains(&("B".into(), "Y".into(), "draw".into())));
    }

    #[test]
    fn string_list_accepts_string_or_array() {
        let v: Value = serde_json::json!({"out": "A", "in": ["B", " C "]});
        assert_eq!(string_list(&v, "out").unwrap(), vec!["A"]);
        assert_eq!(string_list(&v, "in").unwrap(), vec!["B", "C"]);
    }
}
