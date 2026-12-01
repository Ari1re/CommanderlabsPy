//! The cEDH metagame, from EDHTop16 (tournament results for competitive
//! Commander), for Bracket 5 builds.
//!
//! How it fits: `references.rs` adds a commander's top-performing
//! tournament lists as Bracket 5 reference decks ([`commander_reference_decks`]),
//! and the generator runs [`meta_report`] to see the field: the most-played
//! commanders, their lists, and the interaction those lists run ("meta
//! answers"), which it favours and the AI draft is told about. The sampled
//! meta lists are also saved where `meta_sim.rs` finds opponents.
//!
//! EDHTop16's GraphQL API only takes persisted query ids taken from the
//! site's JavaScript (they change when the site deploys), so this reads the
//! public pages instead: the home page (commanders by popularity, with meta
//! share and entries), a commander's page (meta share, conversion, links to
//! entries' decklists, best results first) and decklist pages (the cards).
//! Parsing is deliberately loose: a card name only counts when the card
//! database knows it. Pages are cached (the meta for 12 hours, decklists for
//! good), and anything that fails is reported, not fatal.

use crate::{
    analysis::classify_card,
    data::{Card, CardDb},
    logging,
    references::ReferenceDeck,
};
use anyhow::{anyhow, Context, Result};
use regex::Regex;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const SITE: &str = "https://edhtop16.com";
const CACHE_DIR: &str = "./data/source_cache/edhtop16";
/// Where `meta_sim.rs` looks for opponent decks.
const META_DECK_DIR: &str = "./data/source_cache/reference_decks";
const PAGE_HOURS: u64 = 12;

/// One commander in the meta (EDHTop16's home page: last 6 months, events
/// of 50+ players, most played first).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MetaCommander {
    pub name: String,
    /// Share of all tournament entries, in percent.
    pub meta_share: Option<f64>,
    pub entries: Option<u32>,
}

/// How the commander being built does in tournaments.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CommanderStanding {
    pub name: String,
    pub url: String,
    pub meta_share: Option<f64>,
    /// Share of its entries that made top cut, in percent.
    pub conversion: Option<f64>,
    pub entries: Option<u32>,
    /// Decklist pages, best results first.
    pub decklists: Vec<String>,
}

/// What the meta check found, for the generator, the AI draft and the notes.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MetaReport {
    /// The most-played commanders (up to 10).
    pub field: Vec<MetaCommander>,
    /// This commander's tournament record, when it has one.
    pub standing: Option<CommanderStanding>,
    /// Meta lists read (the top decks' tournament lists).
    pub decks_read: usize,
    /// Interaction the meta lists run, in the deck's colours: (card, lists
    /// running it), most played first.
    pub answers: Vec<(String, usize)>,
    /// What couldn't be read.
    pub problems: Vec<String>,
}

impl MetaReport {
    /// One line per point, for the deck notes and the AI draft.
    pub fn summary(&self) -> String {
        let mut out = Vec::new();
        if !self.field.is_empty() {
            let field: Vec<String> = self
                .field
                .iter()
                .take(6)
                .map(|c| match c.meta_share {
                    Some(m) => format!("{} ({m:.1}%)", c.name),
                    None => c.name.clone(),
                })
                .collect();
            out.push(format!("Top decks in the cEDH meta: {}.", field.join(", ")));
        }
        match &self.standing {
            Some(s) if s.entries.unwrap_or(0) > 0 || s.meta_share.is_some() => out.push(format!(
                "This commander in tournaments: {}{}{}.",
                s.entries.map(|e| format!("{e} entries")).unwrap_or_else(|| "on record".into()),
                s.meta_share.map(|m| format!(", {m:.2}% of the meta")).unwrap_or_default(),
                s.conversion.map(|c| format!(", {c:.1}% make top cut")).unwrap_or_default(),
            )),
            _ => out.push("This commander hasn't shown up in recent large cEDH tournaments, so the list leans on the meta's staples rather than proven lists.".into()),
        }
        if !self.answers.is_empty() {
            let answers: Vec<String> = self.answers.iter().take(10).map(|(n, k)| format!("{n} ({k}/{})", self.decks_read)).collect();
            out.push(format!("Most-played interaction in the meta's lists, in these colours: {}.", answers.join(", ")));
        }
        out.join(" ")
    }
}

fn client() -> Result<Client> {
    Client::builder()
        .user_agent("CommanderLab/1.0 (deck builder; reads public EDHTop16 pages)")
        .timeout(Duration::from_secs(20))
        .build()
        .context("Couldn't set up the EDHTop16 connection")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn cache_path(url: &str) -> PathBuf {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in url.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    PathBuf::from(CACHE_DIR).join(format!("{hash:016x}.html"))
}

/// A page, from the cache when it's fresh enough (`max_hours`, or forever
/// when None); a stale copy is used if the site can't be reached.
fn get_page(client: &Client, url: &str, max_hours: Option<u64>) -> Result<String> {
    let path = cache_path(url);
    let cached = fs::read_to_string(&path).ok();
    let fresh = fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map(|age| max_hours.map_or(true, |h| age.as_secs() < h * 3600))
        .unwrap_or(false);
    if let (true, Some(text)) = (fresh, &cached) {
        return Ok(text.clone());
    }
    std::thread::sleep(Duration::from_millis(350));
    let fetched = client
        .get(url)
        .header(reqwest::header::ACCEPT, "text/html")
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text());
    match fetched {
        Ok(text) => {
            let _ = fs::create_dir_all(CACHE_DIR);
            let _ = fs::write(&path, &text);
            Ok(text)
        }
        Err(err) => match cached {
            Some(text) => {
                logging::record("EDHTOP16", format!("STALE CACHE • {url} • {err}"));
                Ok(text)
            }
            None => {
                logging::record("EDHTOP16", format!("FETCH FAILED • {url} • {err}"));
                Err(anyhow!("EDHTop16 couldn't be reached"))
            }
        },
    }
}

/// EDHTop16's name for a commander pair: the names in alphabetical order,
/// joined with " / " ("Kraum, Ludevic's Opus / Tymna the Weaver").
pub fn edhtop16_name(commanders: &[String]) -> String {
    let mut names: Vec<String> = commanders.iter().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
    names.sort_by_key(|n| n.to_ascii_lowercase());
    names.join(" / ")
}

/// The commander page's address, encoded the way the site writes its own
/// links ("Kraum%2C%20Ludevic's%20Opus%20%2F%20Tymna%20the%20Weaver").
pub fn commander_url(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'\'' | b'!' | b'(' | b')' | b'*' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    format!("{SITE}/commander/{out}")
}

fn decode_entities(text: &str) -> String {
    let mut out = text
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&rsquo;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ");
    // Numeric entities left over.
    let re = Regex::new(r"&#(x?)([0-9a-fA-F]+);").expect("entity pattern");
    out = re
        .replace_all(&out, |c: &regex::Captures| {
            let n = if &c[1] == "x" { u32::from_str_radix(&c[2], 16) } else { c[2].parse() };
            n.ok().and_then(char::from_u32).map(String::from).unwrap_or_default()
        })
        .into_owned();
    out
}

/// The page as plain text, one text node per line.
fn text_nodes(html: &str) -> Vec<String> {
    let no_scripts = Regex::new(r"(?is)<(script|style)[^>]*>.*?</(script|style)>").expect("script pattern").replace_all(html, " ");
    Regex::new(r"<[^>]+>")
        .expect("tag pattern")
        .split(&no_scripts)
        .map(|t| decode_entities(t).split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty())
        .collect()
}

fn url_decode(s: &str) -> String {
    urlencoding::decode(s).map(|c| c.into_owned()).unwrap_or_else(|_| s.to_string())
}

fn number_before(text: &str, label: &str) -> Option<f64> {
    let re = Regex::new(&format!(r"(?i)(\d[\d,]*(?:\.\d+)?)\s*%?\s*{label}")).ok()?;
    re.captures(text).and_then(|c| c[1].replace(',', "").parse().ok())
}

/// A whole number right before a label ("1,353 Entries"), never the end of
/// a percentage ("7.79% Entries:" isn't 79 entries).
fn count_before(text: &str, label: &str) -> Option<u32> {
    let re = Regex::new(&format!(r"(?i)(?:^|[^\d.,])(\d[\d,]*)\s*{label}")).ok()?;
    re.captures(text).and_then(|c| c[1].replace(',', "").parse().ok())
}

fn number_after(text: &str, label: &str) -> Option<f64> {
    let re = Regex::new(&format!(r"(?i){label}\s*:?\s*(\d[\d,]*(?:\.\d+)?)")).ok()?;
    re.captures(text).and_then(|c| c[1].replace(',', "").parse().ok())
}

/// The home page's commander list, most played first.
pub fn parse_meta_home(html: &str) -> Vec<MetaCommander> {
    let link = Regex::new(r#"href="(?:https://edhtop16\.com)?/commander/([^"?#]+)""#).expect("commander link pattern");
    let hits: Vec<(usize, String)> = link.captures_iter(html).map(|c| (c.get(0).map_or(0, |m| m.start()), url_decode(&c[1]))).collect();
    let mut out: Vec<MetaCommander> = Vec::new();
    for (i, (start, name)) in hits.iter().enumerate() {
        let name = decode_entities(name);
        if out.iter().any(|c| c.name.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let end = hits.get(i + 1).map_or(html.len().min(start + 4000), |(s, _)| *s);
        let text = text_nodes(&html[*start..end]).join(" ");
        let meta_share = number_after(&text, "Meta Share").or_else(|| number_before(&text, "Meta")).or_else(|| {
            Regex::new(r"(\d+(?:\.\d+)?)\s*%").ok()?.captures(&text).and_then(|c| c[1].parse().ok())
        });
        let entries = count_before(&text, "Entries").or_else(|| number_after(&text, "Entries").map(|n| n as u32));
        out.push(MetaCommander { name, meta_share, entries });
    }
    out
}

/// A commander page: (meta share, conversion, entries, decklist links in
/// page order, which is best results first).
pub fn parse_commander_page(html: &str) -> (Option<f64>, Option<f64>, Option<u32>, Vec<String>) {
    let text = text_nodes(html).join(" ");
    let meta = number_before(&text, "Meta").or_else(|| number_after(&text, "Meta%?"));
    let conversion = number_before(&text, "Conversion").or_else(|| number_after(&text, "Conversion"));
    let entries = count_before(&text, "Entries").or_else(|| number_after(&text, "Entries").map(|n| n as u32));
    let re = Regex::new(r#"(?:https://edhtop16\.com)?/tournament/[A-Za-z0-9_-]+/decklist/[A-Za-z0-9_-]+"#).expect("decklist link pattern");
    let mut seen = HashSet::new();
    let lists = re
        .find_iter(html)
        .map(|m| {
            let path = m.as_str().trim_start_matches(SITE);
            format!("{SITE}{path}")
        })
        .filter(|u| seen.insert(u.clone()))
        .collect();
    (meta, conversion, entries, lists)
}

fn same_name(a: &str, b: &str) -> bool {
    let fold = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let (a, b) = (fold(a), fold(b));
    !a.is_empty() && a == b
}

/// A decklist page's cards. Every text node (and JSON "name" value) that is
/// exactly a card's name counts; section headers and labels don't match
/// any card, so they drop out.
pub fn parse_decklist(html: &str, db: &CardDb) -> Vec<String> {
    let mut candidates = text_nodes(html);
    if let Ok(re) = Regex::new(r#""name"\s*:\s*"([^"]{2,120})""#) {
        candidates.extend(re.captures_iter(html).map(|c| decode_entities(&c[1].replace("\\u0027", "'"))));
    }
    let mut seen = HashSet::new();
    let mut cards = Vec::new();
    for text in candidates {
        if text.len() < 2 || text.len() > 120 || !seen.insert(text.to_ascii_lowercase()) {
            continue;
        }
        let Ok(Some(card)) = db.get_card(&text) else { continue };
        let front = card.name.split(" // ").next().unwrap_or(&card.name);
        if (same_name(&card.name, &text) || same_name(front, &text)) && !cards.contains(&card.name) {
            cards.push(card.name);
        }
    }
    cards
}

/// The commander's tournament record and its decklist links.
pub fn commander_standing(client: &Client, commanders: &[String]) -> Result<CommanderStanding> {
    let name = edhtop16_name(commanders);
    let url = commander_url(&name);
    let html = get_page(client, &url, Some(PAGE_HOURS))?;
    let (meta_share, conversion, entries, decklists) = parse_commander_page(&html);
    Ok(CommanderStanding { name, url, meta_share, conversion, entries, decklists })
}

/// A decklist as a reference deck (cached for good: tournament lists don't
/// change).
fn read_decklist(client: &Client, url: &str, commander: &str, db: &CardDb) -> Option<ReferenceDeck> {
    let html = get_page(client, url, None).ok()?;
    let cards = parse_decklist(&html, db);
    if cards.len() < 60 {
        logging::record("EDHTOP16", format!("DECKLIST UNREADABLE • {url} • {} cards found", cards.len()));
        return None;
    }
    Some(ReferenceDeck {
        source: "cEDH tournament (EDHTop16)".into(),
        title: format!("{commander} tournament list"),
        url: url.to_string(),
        cards,
        combos: Vec::new(),
        combo_scan_complete: false,
    })
}

/// Bracket 5 reference decks: the commander's best tournament lists on
/// EDHTop16 (up to `limit`). Empty when it has none or the site can't be
/// reached.
pub fn commander_reference_decks(commanders: &[String], limit: usize) -> Vec<ReferenceDeck> {
    let Ok(db) = CardDb::open(crate::api::DB_PATH) else { return Vec::new() };
    let Ok(client) = client() else { return Vec::new() };
    let standing = match commander_standing(&client, commanders) {
        Ok(s) => s,
        Err(err) => {
            logging::record("EDHTOP16", format!("COMMANDER PAGE FAILED • {err:#}"));
            return Vec::new();
        }
    };
    let decks: Vec<ReferenceDeck> = standing
        .decklists
        .iter()
        .take(limit)
        .filter_map(|u| read_decklist(&client, u, &standing.name, &db))
        .collect();
    logging::record(
        "EDHTOP16",
        format!("COMMANDER LISTS • {} • {} links • {} read", standing.name, standing.decklists.len(), decks.len()),
    );
    decks
}

/// The meta check: the field, this commander's record, and the interaction
/// the top decks' lists run in `identity`'s colours. `per_deck` lists are
/// read for each of the top `top` commanders.
pub fn meta_report(commanders: &[String], identity: &str, db: &CardDb, top: usize, per_deck: usize) -> MetaReport {
    let mut report = MetaReport::default();
    let client = match client() {
        Ok(c) => c,
        Err(err) => {
            report.problems.push(format!("{err:#}"));
            return report;
        }
    };
    match get_page(&client, SITE, Some(PAGE_HOURS)) {
        Ok(html) => {
            report.field = parse_meta_home(&html);
            if report.field.is_empty() {
                report.problems.push("EDHTop16's home page had no commanders (the site may have changed)".into());
                let _ = fs::create_dir_all("./data/debug");
                let _ = fs::write("./data/debug/edhtop16-home.html", &html);
            }
            report.field.truncate(10);
        }
        Err(err) => report.problems.push(format!("{err:#}")),
    }
    match commander_standing(&client, commanders) {
        Ok(s) => report.standing = Some(s),
        Err(err) => report.problems.push(format!("{err:#}")),
    }

    // The field's lists: a few of each top deck's best lists.
    let own = edhtop16_name(commanders);
    let mut meta_decks: Vec<ReferenceDeck> = Vec::new();
    for commander in report.field.clone().iter().filter(|c| !same_name(&c.name, &own)).take(top) {
        let names: Vec<String> = commander.name.split(" / ").map(str::to_string).collect();
        let Ok(standing) = commander_standing(&client, &names) else { continue };
        for url in standing.decklists.iter().take(per_deck) {
            if let Some(deck) = read_decklist(&client, url, &commander.name, db) {
                meta_decks.push(deck);
            }
        }
    }
    report.decks_read = meta_decks.len();
    report.problems.dedup();

    // Save them where the matchup simulation finds opponents.
    let _ = fs::create_dir_all(META_DECK_DIR);
    for deck in &meta_decks {
        let file = PathBuf::from(META_DECK_DIR).join(format!("edhtop16-{}.json", deck.url.rsplit('/').next().unwrap_or("deck")));
        if let Ok(text) = serde_json::to_string(deck) {
            let _ = fs::write(file, text);
        }
    }

    // Interaction they run that fits these colours.
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut cards: HashMap<String, Card> = HashMap::new();
    for deck in &meta_decks {
        for name in &deck.cards {
            let card = match cards.get(name) {
                Some(c) => c.clone(),
                None => match db.get_card(name) {
                    Ok(Some(c)) => {
                        cards.insert(name.clone(), c.clone());
                        c
                    }
                    _ => continue,
                },
            };
            if card.type_line.to_ascii_lowercase().contains("land")
                || !crate::analysis::identity_subset(&card.color_identity, identity)
            {
                continue;
            }
            let roles = classify_card(&card);
            if roles.counter || roles.removal || roles.wipe || roles.protection {
                *counts.entry(card.name.clone()).or_default() += 1;
            }
        }
    }
    let min = if report.decks_read >= 6 { 2 } else { 1 };
    let mut answers: Vec<(String, usize)> = counts.into_iter().filter(|(_, n)| *n >= min).collect();
    answers.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    answers.truncate(25);
    report.answers = answers;
    logging::record(
        "EDHTOP16",
        format!(
            "META CHECK • field={} • decks={} • answers={} • problems={} • at {}",
            report.field.len(),
            report.decks_read,
            report.answers.len(),
            report.problems.len(),
            now()
        ),
    );
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_urls_match_the_site() {
        assert_eq!(
            edhtop16_name(&["Tymna the Weaver".into(), "Kraum, Ludevic's Opus".into()]),
            "Kraum, Ludevic's Opus / Tymna the Weaver"
        );
        assert_eq!(
            commander_url("Kraum, Ludevic's Opus / Tymna the Weaver"),
            "https://edhtop16.com/commander/Kraum%2C%20Ludevic's%20Opus%20%2F%20Tymna%20the%20Weaver"
        );
        assert_eq!(
            commander_url("Etali, Primal Conqueror // Etali, Primal Sickness"),
            "https://edhtop16.com/commander/Etali%2C%20Primal%20Conqueror%20%2F%2F%20Etali%2C%20Primal%20Sickness"
        );
    }

    #[test]
    fn reads_the_home_page_list() {
        let html = r#"<div><a href="/commander/Kraum%2C%20Ludevic's%20Opus%20%2F%20Tymna%20the%20Weaver"><span>Kraum, Ludevic&#x27;s Opus / Tymna the Weaver</span></a>
            <div><span>Meta Share:</span> <span>7.79%</span></div><div><span>Entries:</span> <span>1,353</span></div></div>
            <div><a href="https://edhtop16.com/commander/Kinnan%2C%20Bonder%20Prodigy">Kinnan, Bonder Prodigy</a><p>6.74%</p><p>1170 Entries</p></div>"#;
        let field = parse_meta_home(html);
        assert_eq!(field.len(), 2);
        assert_eq!(field[0].name, "Kraum, Ludevic's Opus / Tymna the Weaver");
        assert_eq!(field[0].meta_share, Some(7.79));
        assert_eq!(field[0].entries, Some(1353));
        assert_eq!(field[1].name, "Kinnan, Bonder Prodigy");
        assert_eq!(field[1].meta_share, Some(6.74));
        assert_eq!(field[1].entries, Some(1170));
    }

    #[test]
    fn reads_a_commander_page() {
        let html = r#"<h1>Etali</h1><div>350 Entries</div><div>1.97% Meta%</div><div>14.00% Conversion</div>
            <a href="/tournament/baked-ziti-3/decklist/B1yctEd4MvYogwWDAwqY53tLT4K2">Decklist</a>
            <a href="https://edhtop16.com/tournament/the-quest-part-1/decklist/mOBunvnDL7ganJlc7RSas8LNWdq1">Decklist</a>
            <a href="/tournament/baked-ziti-3/decklist/B1yctEd4MvYogwWDAwqY53tLT4K2">again</a>"#;
        let (meta, conv, entries, lists) = parse_commander_page(html);
        assert_eq!((meta, conv, entries), (Some(1.97), Some(14.0), Some(350)));
        assert_eq!(lists.len(), 2);
        assert_eq!(lists[0], "https://edhtop16.com/tournament/baked-ziti-3/decklist/B1yctEd4MvYogwWDAwqY53tLT4K2");
    }
}
