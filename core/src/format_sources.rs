//! Deck-building evidence for formats other than Commander.
//!
//! - Pauper Commander: PDHREC (pdhrec.com), the PDH counterpart of EDHREC:
//!   per-commander card inclusion and synergy across its tracked decks. Public
//!   Archidekt decks in the "Pauper EDH" format (format 17) feed the reference
//!   corpus (see `references.rs`).
//! - Canadian Highlander: tournament decklists from MTGTop8's Canadian
//!   Highlander section (f=CHL) and the most viewed Moxfield decks in the
//!   "highlanderCanadian" format.
//!
//! Everything is cached under data/format-sources so repeat builds don't hit
//! the sites again.
//!
//! Things to work on:
//! - PDHREC pages are scraped HTML; keep the parser tolerant and log when a
//!   page yields no cards.
//! - Canadian Highlander lists come from MTGTop8 and Moxfield's search; the
//!   same Moxfield filter problem as `references.rs` may apply.

use crate::{
    data::CardDb,
    deck::{parse_deck_text, ParsedDeck},
    edhrec::EdhrecCardSignal,
    format::Format,
    logging,
};
use anyhow::{anyhow, Result};
use regex::Regex;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::OnceLock,
    thread,
    time::{Duration, SystemTime},
};

const CACHE_DIR: &str = "./data/format-sources";
const PDHREC_TTL: Duration = Duration::from_secs(3 * 24 * 3600);
const LIST_TTL: Duration = Duration::from_secs(2 * 24 * 3600);
const UA: &str = concat!("Mozilla/5.0 CommanderLab/", env!("CARGO_PKG_VERSION"), " (deck builder)");

// ---------------------------------------------------------------------------
// Which format the current generation run is gathering evidence for. Set by
// the generator around the commander research so the shared reference code
// (Archidekt search, caches) asks for the right format.
// ---------------------------------------------------------------------------

thread_local! {
    static ACTIVE: Cell<Format> = const { Cell::new(Format::Commander) };
}

/// The format the current build is for (Commander unless a caller set
/// another with `with_format`). Read deep inside research code so PDH
/// builds use PDHREC and Pauper EDH decklists without passing the format
/// through every function.
pub fn active_format() -> Format {
    ACTIVE.with(Cell::get)
}

/// Run `run` with `format` as the active format, then restore the old one.
/// Thread-local, so it only applies to the current job's thread.
pub fn with_format<T>(format: Format, run: impl FnOnce() -> T) -> T {
    let previous = ACTIVE.with(|a| a.replace(format));
    let out = run();
    ACTIVE.with(|a| a.set(previous));
    out
}

// ---------------------------------------------------------------------------
// Small HTTP + cache helpers
// ---------------------------------------------------------------------------

/// HTTP client for these sources (25 s timeout, follows redirects).
fn client() -> Option<Client> {
    Client::builder()
        .timeout(Duration::from_secs(25))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
        .ok()
}

/// Cache file named by kind and a sanitized key (stable across builds,
/// unlike references.rs's hashed names).
fn cache_file(kind: &str, key: &str) -> PathBuf {
    let key: String = key
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(120)
        .collect();
    PathBuf::from(CACHE_DIR).join(format!("{kind}-{key}.json"))
}

/// Is the file younger than `ttl`?
fn fresh(path: &PathBuf, ttl: Duration) -> bool {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|age| age < ttl)
        .unwrap_or(false)
}

/// Read a cache file; with a `ttl`, only if it's fresh enough.
fn read_cache<T: for<'de> Deserialize<'de>>(path: &PathBuf, ttl: Option<Duration>) -> Option<T> {
    if let Some(ttl) = ttl {
        if !fresh(path, ttl) {
            return None;
        }
    }
    fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok())
}

/// Save a cache file (errors ignored: caching is best-effort).
fn write_cache<T: Serialize>(path: &PathBuf, value: &T) {
    let _ = fs::create_dir_all(CACHE_DIR);
    if let Ok(text) = serde_json::to_string(value) {
        let _ = fs::write(path, text);
    }
}

/// GET a page's text, failing on HTTP errors.
fn get_text(client: &Client, url: &str) -> Result<String> {
    let response = client.get(url).header("User-Agent", UA).send()?;
    let status = response.status();
    if !status.is_success() {
        return Err(anyhow!("{url} returned {status}"));
    }
    Ok(response.text()?)
}

// ---------------------------------------------------------------------------
// PDHREC
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PdhrecCard {
    pub name: String,
    pub synergy: f64,
    pub decks: u64,
    pub type_line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PdhrecPage {
    pub url: String,
    pub decks: u64,
    pub cards: Vec<PdhrecCard>,
}

impl PdhrecPage {
    /// The same shape EDHREC data has, so the generator can use it as-is.
    pub fn signals(&self) -> Vec<EdhrecCardSignal> {
        self.cards
            .iter()
            .map(|c| {
                let share = if self.decks == 0 { 0.0 } else { c.decks as f64 / self.decks as f64 };
                EdhrecCardSignal {
                    name: c.name.clone(),
                    synergy: c.synergy,
                    inclusion: c.decks,
                    potential_decks: self.decks,
                    category: if c.synergy >= 0.25 {
                        "highsynergycards".into()
                    } else if share >= 0.4 {
                        "topcards".into()
                    } else {
                        "pdhrec".into()
                    },
                }
            })
            .collect()
    }
}

/// PDHREC's page name for a commander (pair): lower case, words joined by
/// hyphens, partners' names one after the other.
pub fn pdhrec_slug(names: &[String]) -> String {
    let joined = names
        .iter()
        .map(|n| n.split(" // ").next().unwrap_or(n).to_string())
        .collect::<Vec<_>>()
        .join(" ");
    let mut slug = String::new();
    let mut dash = false;
    for c in joined.to_lowercase().chars() {
        if c == '\'' || c == '’' || c == ',' || c == '.' {
            continue;
        }
        if c.is_alphanumeric() {
            slug.push(c);
            dash = false;
        } else if !dash && !slug.is_empty() {
            slug.push('-');
            dash = true;
        }
    }
    slug.trim_matches('-').to_string()
}

/// Parse a PDHREC commander page: each card is
/// `<a class="gallery-item" synergy=".." popularity="N" typeline=".."><img alt="Name"`.
pub fn parse_pdhrec(html: &str, url: &str) -> PdhrecPage {
    static CARD: OnceLock<Regex> = OnceLock::new();
    static DECKS: OnceLock<Regex> = OnceLock::new();
    let card_re = CARD.get_or_init(|| {
        Regex::new(r#"(?s)class="gallery-item"\s+synergy="([-0-9.eE]+)"\s+popularity="(\d+)"\s+typeline="([^"]*)"\s*>\s*<img[^>]*?alt="([^"]+)""#)
            .expect("pdhrec card pattern")
    });
    let decks_re = DECKS.get_or_init(|| Regex::new(r"(?s)<br>\s*In (\d+) decks\.").expect("pdhrec decks pattern"));
    let decks = decks_re
        .captures(html)
        .and_then(|c| c[1].parse().ok())
        .unwrap_or(0);
    let mut seen = std::collections::HashSet::new();
    let cards = card_re
        .captures_iter(html)
        .filter_map(|c| {
            let name = html_unescape(&c[4]);
            seen.insert(name.to_ascii_lowercase()).then(|| PdhrecCard {
                name,
                synergy: c[1].parse().unwrap_or(0.0),
                decks: c[2].parse().unwrap_or(0),
                type_line: html_unescape(&c[3]),
            })
        })
        .collect();
    PdhrecPage { url: url.to_string(), decks, cards }
}

/// Undo the few HTML entities PDHREC uses in card names.
fn html_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// PDHREC data for a commander (pair), cached for three days.
pub fn pdhrec_commander(names: &[String]) -> Option<PdhrecPage> {
    let slug = pdhrec_slug(names);
    if slug.is_empty() {
        return None;
    }
    let path = cache_file("pdhrec", &slug);
    if let Some(page) = read_cache::<PdhrecPage>(&path, Some(PDHREC_TTL)) {
        return Some(page);
    }
    let url = format!("https://pdhrec.com/commander/{slug}/");
    let result = client().ok_or_else(|| anyhow!("no client")).and_then(|c| get_text(&c, &url));
    match result {
        Ok(html) => {
            let page = parse_pdhrec(&html, &url);
            logging::record("PDHREC", format!("{url} • decks={} • cards={}", page.decks, page.cards.len()));
            if page.cards.is_empty() {
                return read_cache(&path, None);
            }
            write_cache(&path, &page);
            Some(page)
        }
        Err(err) => {
            logging::record("PDHREC", format!("{url} failed: {err:#}"));
            // Stale data beats none.
            read_cache(&path, None)
        }
    }
}

// ---------------------------------------------------------------------------
// Canadian Highlander decklists
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HighlanderDeck {
    pub source: String,
    pub title: String,
    pub url: String,
    /// Archetype or deck name, used to match play styles.
    pub archetype: String,
    pub cards: Vec<String>,
    pub colors: String,
}

#[derive(Debug, Clone, Default)]
pub struct HighlanderEvidence {
    pub decks: Vec<HighlanderDeck>,
    /// Total weight behind the play rates: exact color matches count 1,
    /// looser ones less. Tells how far to trust the numbers.
    pub strength: f64,
    /// Share of matching decks that play each card (lowercase name), weighted
    /// toward decks that fit the requested play styles.
    pub share: HashMap<String, f64>,
}

impl HighlanderEvidence {
    /// Weighted share of matching Highlander decks that play this card.
    pub fn share_of(&self, name: &str) -> f64 {
        self.share.get(&name.to_ascii_lowercase()).copied().unwrap_or(0.0)
    }
}

/// Colors an archetype name implies ("Jeskai Midrange" → WUR), if any.
fn archetype_colors(name: &str) -> Option<String> {
    let n = name.to_ascii_lowercase();
    let table: &[(&str, &str)] = &[
        ("5c", "WUBRG"), ("five", "WUBRG"), ("4c", ""), ("jeskai", "WUR"), ("esper", "WUB"),
        ("grixis", "UBR"), ("jund", "BRG"), ("naya", "WRG"), ("bant", "WUG"), ("abzan", "WBG"),
        ("temur", "URG"), ("mardu", "WBR"), ("sultai", "UBG"), ("azorius", "WU"), ("dimir", "UB"),
        ("rakdos", "BR"), ("gruul", "RG"), ("selesnya", "WG"), ("orzhov", "WB"), ("izzet", "UR"),
        ("golgari", "BG"), ("boros", "WR"), ("simic", "UG"), ("red deck", "R"), ("mono-red", "R"),
        ("mono red", "R"), ("mono-white", "W"), ("mono-blue", "U"), ("mono-black", "B"),
        ("mono-green", "G"), ("rg ", "RG"), ("ub ", "UB"), ("ur ", "UR"), ("bg ", "BG"),
        ("wr ", "WR"), ("wu ", "WU"), ("goblins", "R"), ("elfball", "G"),
    ];
    let padded = format!("{n} ");
    table
        .iter()
        .find(|(k, _)| padded.contains(k))
        .and_then(|(_, c)| (!c.is_empty()).then(|| c.to_string()))
}

/// A deck's colors from its cards, in WUBRG order.
fn colors_of(cards: &[String], db: &CardDb) -> String {
    let mut seen = String::new();
    for name in cards {
        if let Ok(Some(card)) = db.get_card(name) {
            if card.type_line.contains("Land") {
                continue;
            }
            for c in card.color_identity.chars() {
                if !seen.contains(c) {
                    seen.push(c);
                }
            }
        }
    }
    ['W', 'U', 'B', 'R', 'G'].iter().filter(|c| seen.contains(**c)).collect()
}

/// Are all of `colors` inside `of`?
fn subset(colors: &str, of: &str) -> bool {
    colors.chars().all(|c| of.contains(c))
}

/// Every card name in a deck (main and command zone).
fn deck_cards(deck: &ParsedDeck) -> Vec<String> {
    deck.commanders
        .iter()
        .chain(deck.main.iter())
        .filter(|e| !crate::format::is_basic_land_name(&e.name))
        .map(|e| e.name.clone())
        .collect()
}

/// MTGTop8 Canadian Highlander archetypes: (id, meta, name).
fn mtgtop8_archetypes(client: &Client) -> Vec<(String, String, String)> {
    let path = cache_file("mtgtop8", "chl-archetypes");
    if let Some(list) = read_cache::<Vec<(String, String, String)>>(&path, Some(LIST_TTL)) {
        return list;
    }
    let Ok(html) = get_text(client, "https://www.mtgtop8.com/format?f=CHL") else {
        return read_cache(&path, None).unwrap_or_default();
    };
    let re = Regex::new(r"archetype\?a=(\d+)&meta=(\d+)&f=CHL[^>]*>([^<]{2,40})</a>").expect("mtgtop8 archetype pattern");
    let mut out: Vec<(String, String, String)> = Vec::new();
    for c in re.captures_iter(&html) {
        let name = html_unescape(c[3].trim());
        if name.ends_with('%') || out.iter().any(|(id, _, _)| *id == c[1]) {
            continue;
        }
        out.push((c[1].to_string(), c[2].to_string(), name));
    }
    if !out.is_empty() {
        write_cache(&path, &out);
    }
    out
}

/// Recent deck ids for an MTGTop8 archetype: (event, deck, name).
fn mtgtop8_archetype_decks(client: &Client, id: &str, meta: &str) -> Vec<(String, String, String)> {
    let path = cache_file("mtgtop8", &format!("chl-arch-{id}"));
    if let Some(list) = read_cache::<Vec<(String, String, String)>>(&path, Some(LIST_TTL)) {
        return list;
    }
    let url = format!("https://www.mtgtop8.com/archetype?a={id}&meta={meta}&f=CHL");
    let Ok(html) = get_text(client, &url) else {
        return read_cache(&path, None).unwrap_or_default();
    };
    let re = Regex::new(r"event\?e=(\d+)&d=(\d+)&f=CHL>([^<]{1,60})</a>").expect("mtgtop8 deck pattern");
    let mut out: Vec<(String, String, String)> = Vec::new();
    for c in re.captures_iter(&html) {
        if !out.iter().any(|(_, d, _)| *d == c[2]) {
            out.push((c[1].to_string(), c[2].to_string(), html_unescape(c[3].trim())));
        }
    }
    write_cache(&path, &out);
    out
}

/// One MTGTop8 deck as a list (cached forever: tournament lists don't change).
fn mtgtop8_deck(client: &Client, event: &str, deck: &str, archetype: &str, db: &CardDb) -> Option<HighlanderDeck> {
    let path = cache_file("mtgtop8-deck", deck);
    if let Some(cached) = read_cache::<HighlanderDeck>(&path, None) {
        return Some(cached);
    }
    let text = get_text(client, &format!("https://www.mtgtop8.com/mtgo?d={deck}")).ok()?;
    let parsed = parse_deck_text(archetype, &text).ok()?;
    let cards = deck_cards(&parsed);
    if cards.len() < 40 {
        return None;
    }
    let out = HighlanderDeck {
        source: "MTGTop8".into(),
        title: format!("{archetype} (MTGTop8)"),
        url: format!("https://www.mtgtop8.com/event?e={event}&d={deck}&f=CHL"),
        archetype: archetype.to_string(),
        colors: colors_of(&cards, db),
        cards,
    };
    write_cache(&path, &out);
    Some(out)
}

/// Most viewed Moxfield Canadian Highlander decks: (public id, name, colors).
fn moxfield_highlander_list(client: &Client) -> Vec<(String, String, String)> {
    let path = cache_file("moxfield", "chl-top");
    if let Some(list) = read_cache::<Vec<(String, String, String)>>(&path, Some(LIST_TTL)) {
        return list;
    }
    let mut out = Vec::new();
    for page in 1..=3 {
        let url = format!(
            "https://api2.moxfield.com/v2/decks/search?pageNumber={page}&pageSize=64&sortType=Views&sortDirection=Descending&fmt=highlanderCanadian"
        );
        let Ok(text) = get_text(client, &url) else { break };
        let Ok(value) = serde_json::from_str::<Value>(&text) else { break };
        for d in value.get("data").and_then(Value::as_array).cloned().unwrap_or_default() {
            let id = d.get("publicId").and_then(Value::as_str).unwrap_or_default().to_string();
            let name = d.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            let colors: String = d
                .get("colorIdentity")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if !id.is_empty() {
                out.push((id, name, colors));
            }
        }
        thread::sleep(Duration::from_millis(400));
    }
    if !out.is_empty() {
        write_cache(&path, &out);
    } else {
        return read_cache(&path, None).unwrap_or_default();
    }
    out
}

/// Import one Moxfield Canadian Highlander deck as Highlander evidence.
fn moxfield_deck(id: &str, name: &str, db: &CardDb) -> Option<HighlanderDeck> {
    let path = cache_file("moxfield-deck", id);
    if let Some(cached) = read_cache::<HighlanderDeck>(&path, Some(Duration::from_secs(30 * 24 * 3600))) {
        return Some(cached);
    }
    let url = format!("https://www.moxfield.com/decks/{id}");
    let parsed = crate::moxfield::import_moxfield(&url).ok()?;
    let cards = deck_cards(&parsed);
    if cards.len() < 40 {
        return None;
    }
    let out = HighlanderDeck {
        source: "Moxfield".into(),
        title: format!("{name} (Moxfield)"),
        url,
        archetype: name.to_string(),
        colors: colors_of(&cards, db),
        cards,
    };
    write_cache(&path, &out);
    Some(out)
}

/// Play-style words a deck's archetype or title should contain to count as
/// the same kind of deck.
fn theme_words(themes: &[String]) -> Vec<String> {
    themes
        .iter()
        .flat_map(|t| {
            let t = t.to_ascii_lowercase();
            let extra: &[&str] = match t.as_str() {
                "aggro" => &["aggro", "red deck", "burn", "zoo", "goblins", "white weenie"],
                "burn" => &["burn", "red deck"],
                "control" => &["control"],
                "tempo" => &["tempo", "delver"],
                "midrange" => &["midrange", "rocks", "jund", "blood"],
                "ramp" => &["ramp", "elfball", "rocks", "big"],
                "combo" => &["combo", "storm", "breach", "oracle", "pattern"],
                "reanimator" => &["reanimator", "rector", "reanimate"],
                "storm" => &["storm"],
                "artifacts" => &["artifact", "welder", "academy", "affinity", "eggs"],
                _ => &[],
            };
            std::iter::once(t.clone()).chain(extra.iter().map(|s| s.to_string())).collect::<Vec<_>>()
        })
        .collect()
}

/// Canadian Highlander decks in (a subset of) `colors`, from MTGTop8
/// tournament results and popular Moxfield lists, and how often each card
/// appears in them. `budget` caps new deck downloads this run; everything is
/// cached, so the evidence grows with each build.
pub fn highlander_evidence(colors: &str, themes: &[String], db: &CardDb, budget: usize, mut progress: impl FnMut(String)) -> HighlanderEvidence {
    let Some(client) = client() else { return HighlanderEvidence::default() };
    let mut decks: Vec<HighlanderDeck> = Vec::new();
    let mut fetched = 0usize;

    // MTGTop8: archetypes whose colors fit (or can't be told from the name).
    let archetypes = mtgtop8_archetypes(&client);
    progress(format!("MTGTop8: {} Canadian Highlander archetypes", archetypes.len()));
    for (id, meta, name) in &archetypes {
        if let Some(c) = archetype_colors(name) {
            if !subset(&c, colors) {
                continue;
            }
        }
        let list = mtgtop8_archetype_decks(&client, id, meta);
        for (event, deck, _) in list.iter().take(6) {
            let cached = cache_file("mtgtop8-deck", deck).exists();
            if !cached {
                if fetched >= budget {
                    continue;
                }
                fetched += 1;
                thread::sleep(Duration::from_millis(250));
            }
            if let Some(d) = mtgtop8_deck(&client, event, deck, name, db) {
                decks.push(d);
            }
        }
    }

    // Moxfield: most viewed lists whose color identity fits.
    let list = moxfield_highlander_list(&client);
    progress(format!("Moxfield: {} popular Canadian Highlander decks to compare", list.len()));
    for (id, name, deck_colors) in list.iter() {
        if !deck_colors.is_empty() && !subset(deck_colors, colors) {
            continue;
        }
        let cached = cache_file("moxfield-deck", id).exists();
        if !cached {
            if fetched >= budget + budget / 2 {
                continue;
            }
            fetched += 1;
            thread::sleep(Duration::from_millis(400));
        }
        if let Some(d) = moxfield_deck(id, name, db) {
            decks.push(d);
        }
    }

    // Keep decks inside the colors; weight exact color matches and decks of
    // the requested play style higher.
    decks.retain(|d| subset(&d.colors, colors) && !d.colors.is_empty() || colors.is_empty() && d.colors.is_empty());
    let words = theme_words(themes);
    let mut weight_total = 0.0;
    let mut share: HashMap<String, f64> = HashMap::new();
    // Lists in fewer colors (mono-red Goblins for an Izzet request) are only
    // loosely related; they count for much less than exact color matches.
    for d in &decks {
        let missing = colors.len().saturating_sub(d.colors.len());
        let mut w = match missing {
            0 => 1.0,
            1 if d.colors.len() >= 2 => 0.35,
            _ => 0.1,
        };
        let label = format!("{} {}", d.archetype, d.title).to_ascii_lowercase();
        if words.iter().any(|t| label.contains(t.as_str())) {
            w *= 1.8;
        }
        weight_total += w;
        for card in &d.cards {
            *share.entry(card.to_ascii_lowercase()).or_default() += w;
        }
    }
    if weight_total > 0.0 {
        for v in share.values_mut() {
            *v /= weight_total;
        }
    }
    logging::record(
        "HIGHLANDER",
        format!("colors={colors} • decks={} • new downloads={fetched}", decks.len()),
    );
    HighlanderEvidence { decks, share, strength: weight_total }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_match_pdhrec() {
        assert_eq!(pdhrec_slug(&["Murmuring Mystic".into()]), "murmuring-mystic");
        assert_eq!(
            pdhrec_slug(&["Breeches, Brazen Plunderer".into(), "Malcolm, Keen-Eyed Navigator".into()]),
            "breeches-brazen-plunderer-malcolm-keen-eyed-navigator"
        );
        assert_eq!(pdhrec_slug(&["Gut, True-Soul Zealot".into()]), "gut-true-soul-zealot");
    }

    #[test]
    fn parses_pdhrec_cards() {
        let html = r#"<div class="big-gallery-item">
              Murmuring Mystic <br> In 193 decks.
            </div>
  <a
    class="gallery-item"
    synergy="0.6619235240731903"
    popularity="130"
    typeline="Sorcery"
    >
    <img
      loading="lazy"
      alt="Airborne Aid"
      src="x.jpg">
  </a>
  <a class="gallery-item" synergy="-0.05" popularity="172" typeline="Instant"><img alt="Opt" src="y"></a>"#;
        let page = parse_pdhrec(html, "u");
        assert_eq!(page.decks, 193);
        assert_eq!(page.cards.len(), 2);
        assert_eq!(page.cards[0].name, "Airborne Aid");
        assert_eq!(page.cards[0].decks, 130);
        assert!((page.cards[1].synergy + 0.05).abs() < 1e-9);
        let s = page.signals();
        assert_eq!(s[0].category, "highsynergycards");
        assert!((s[1].inclusion_pct() - 172.0 / 193.0).abs() < 1e-9);
    }

    #[test]
    fn archetype_names_give_colors() {
        assert_eq!(archetype_colors("Jeskai Midrange").as_deref(), Some("WUR"));
        assert_eq!(archetype_colors("Red Deck Wins").as_deref(), Some("R"));
        assert_eq!(archetype_colors("Other - Control"), None);
        assert_eq!(archetype_colors("4c Blood"), None);
        assert!(subset("UR", "WUR") && !subset("BG", "WUR"));
    }
}

// ---------------------------------------------------------------------------
// Most played commanders (Build screen's commander finder)
// ---------------------------------------------------------------------------

/// One commander (or partner pair) and how many decks play it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopularCommander {
    /// Card names; two for partners.
    pub names: Vec<String>,
    pub decks: u64,
}

/// Where a popularity list came from ("EDHREC · past year").
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PopularList {
    pub source: String,
    pub url: String,
    pub commanders: Vec<PopularCommander>,
}

const POPULAR_TTL: Duration = Duration::from_secs(24 * 3600);

/// EDHREC's top commanders: `period` is "year" (most played) or "week"
/// (trending). From `json.edhrec.com/pages/commanders/{period}.json`,
/// `container.json_dict.cardlists[0].cardviews[]` with `name` (or `names`
/// for partners) and `num_decks`. Cached for a day; stale beats none.
pub fn edhrec_top_commanders(period: &str) -> Result<PopularList> {
    let period = if period == "week" { "week" } else { "year" };
    let path = cache_file("edhrec-top", period);
    if let Some(list) = read_cache::<PopularList>(&path, Some(POPULAR_TTL)) {
        return Ok(list);
    }
    let url = format!("https://json.edhrec.com/pages/commanders/{period}.json");
    let fetched = client()
        .ok_or_else(|| anyhow!("no HTTP client"))
        .and_then(|c| get_text(&c, &url))
        .and_then(|t| Ok(serde_json::from_str::<Value>(&t)?));
    match fetched {
        Ok(value) => {
            let list = PopularList {
                source: format!("EDHREC · {}", if period == "week" { "trending this week" } else { "past year" }),
                url: format!("https://edhrec.com/commanders/{period}"),
                commanders: parse_edhrec_top(&value),
            };
            logging::record("EDHREC", format!("{url} • {} commanders", list.commanders.len()));
            if list.commanders.is_empty() {
                return read_cache(&path, None).ok_or_else(|| anyhow!("EDHREC's commander list was empty"));
            }
            write_cache(&path, &list);
            Ok(list)
        }
        Err(err) => {
            logging::record("EDHREC", format!("{url} failed: {err:#}"));
            read_cache(&path, None).ok_or(err)
        }
    }
}

fn parse_edhrec_top(value: &Value) -> Vec<PopularCommander> {
    let mut out = Vec::new();
    let lists = value.pointer("/container/json_dict/cardlists").and_then(Value::as_array).cloned().unwrap_or_default();
    for list in lists.iter().take(1) {
        for v in list.get("cardviews").and_then(Value::as_array).cloned().unwrap_or_default() {
            let names: Vec<String> = match v.get("names").and_then(Value::as_array) {
                Some(n) if !n.is_empty() => n.iter().filter_map(Value::as_str).map(str::to_string).collect(),
                _ => v.get("name").and_then(Value::as_str).map(|n| vec![n.to_string()]).unwrap_or_default(),
            };
            let decks = v.get("num_decks").and_then(Value::as_u64).unwrap_or(0);
            if !names.is_empty() {
                out.push(PopularCommander { names, decks });
            }
        }
    }
    out
}

/// PDHREC's commanders by deck count: its home page lists them most played
/// first, 24-odd a page (`/` is page 1, `/1/` page 2, `/2/` page 3…), each a link to
/// `/commander/{slug}/` followed by "In N decks". Slugs are turned back into
/// card names with the card database. Cached for a day.
pub fn pdhrec_top_commanders(db: &CardDb, pages: usize) -> Result<PopularList> {
    let path = cache_file("pdhrec-top", &format!("home-{pages}"));
    if let Some(list) = read_cache::<PopularList>(&path, Some(POPULAR_TTL)) {
        return Ok(list);
    }
    let client = client().ok_or_else(|| anyhow!("no HTTP client"))?;
    let mut found: Vec<(String, u64)> = Vec::new();
    let mut seen = HashSet::new();
    let mut last_err = None;
    for page in 0..pages.max(1) {
        let url = if page == 0 { "https://www.pdhrec.com/".to_string() } else { format!("https://www.pdhrec.com/{page}/") };
        match get_text(&client, &url) {
            Ok(html) => {
                let before = found.len();
                for (slug, decks) in parse_pdhrec_home(&html) {
                    if seen.insert(slug.clone()) {
                        found.push((slug, decks));
                    }
                }
                if found.len() == before {
                    break;
                }
            }
            Err(e) => {
                last_err = Some(e);
                break;
            }
        }
        thread::sleep(Duration::from_millis(300));
    }
    if found.is_empty() {
        logging::record("PDHREC", format!("top commanders failed: {:?}", last_err.as_ref().map(|e| format!("{e:#}"))));
        return read_cache(&path, None).ok_or_else(|| last_err.unwrap_or_else(|| anyhow!("PDHREC's commander list was empty")));
    }
    // Slug → card name for every card, so pairs can be split too.
    let mut by_slug: HashMap<String, String> = HashMap::new();
    for name in db.scan_names().unwrap_or_default() {
        by_slug.entry(pdhrec_slug(std::slice::from_ref(&name))).or_insert(name);
    }
    let mut commanders = Vec::new();
    for (slug, decks) in found {
        if let Some(name) = by_slug.get(&slug) {
            commanders.push(PopularCommander { names: vec![name.clone()], decks });
            continue;
        }
        // Partners: "{a}-{b}" where both halves are card slugs.
        let pair = slug.match_indices('-').find_map(|(i, _)| {
            let (a, b) = (&slug[..i], &slug[i + 1..]);
            Some(vec![by_slug.get(a)?.clone(), by_slug.get(b)?.clone()])
        });
        if let Some(names) = pair {
            commanders.push(PopularCommander { names, decks });
        }
    }
    commanders.sort_by(|a, b| b.decks.cmp(&a.decks));
    let list = PopularList { source: "PDHREC · decks by commander".into(), url: "https://www.pdhrec.com/".into(), commanders };
    logging::record("PDHREC", format!("top commanders • {}", list.commanders.len()));
    write_cache(&path, &list);
    Ok(list)
}

/// (slug, decks) pairs from a PDHREC home page, in page order: each
/// commander link followed by its "In N decks".
fn parse_pdhrec_home(html: &str) -> Vec<(String, u64)> {
    let token = Regex::new(r#"/commander/([a-z0-9-]+)/|In\s+([\d,]+)\s+decks?"#).expect("regex");
    let mut out = Vec::new();
    let mut pending: Option<String> = None;
    for cap in token.captures_iter(html) {
        if let Some(slug) = cap.get(1) {
            pending = Some(slug.as_str().to_string());
        } else if let (Some(n), Some(slug)) = (cap.get(2), pending.take()) {
            if let Ok(decks) = n.as_str().replace(',', "").parse::<u64>() {
                out.push((slug, decks));
            }
        }
    }
    out
}

#[cfg(test)]
mod popular_tests {
    use super::*;

    #[test]
    fn pdhrec_home_pairs_links_with_counts() {
        let html = r#"<a href="https://www.pdhrec.com/commander/fynn-the-fangbearer/"><img alt="Fynn"></a>
            <div>In 1,148 decks.</div>
            <a href="/commander/breeches-brazen-plunderer-malcolm-keen-eyed-navigator/">x</a><a href="/commander/breeches-brazen-plunderer-malcolm-keen-eyed-navigator/">y</a>
            <p>In 624 decks</p>"#;
        let got = parse_pdhrec_home(html);
        assert_eq!(got, vec![("fynn-the-fangbearer".to_string(), 1148), ("breeches-brazen-plunderer-malcolm-keen-eyed-navigator".to_string(), 624)]);
    }

    #[test]
    fn edhrec_top_reads_names_and_partners() {
        let v: Value = serde_json::from_str(r#"{"container":{"json_dict":{"cardlists":[{"cardviews":[
            {"name":"Edgar Markov","num_decks":53615},
            {"name":"Tymna the Weaver + Kraum","names":["Tymna the Weaver","Kraum, Ludevic's Opus"],"num_decks":900}]}]}}}"#).unwrap();
        let got = parse_edhrec_top(&v);
        assert_eq!(got[0].names, vec!["Edgar Markov"]);
        assert_eq!(got[1].names.len(), 2);
        assert_eq!(got[1].decks, 900);
    }
}

/// The EDHREC tag a few typed words mean ("voltron", "elves", "+1/+1
/// counters"): exact name first, then singular/plural, then the most played
/// tag whose name contains every word.
pub fn match_edhrec_tag(words: &str) -> Option<crate::edhrec::EdhrecTag> {
    let w = words.trim().to_lowercase();
    if w.is_empty() {
        return None;
    }
    let tags = crate::edhrec::all_tags();
    let norm = |s: &str| s.to_lowercase().replace(['+', '/', '-'], " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let want = norm(&w);
    // "elves"/"elf", "zombies"/"zombie", "faeries"/"faerie", "tokens"/"token".
    let stems = |x: &str| -> Vec<String> {
        let mut v = vec![x.to_string()];
        for (end, with) in [("ves", "f"), ("ies", "y"), ("es", ""), ("s", "")] {
            if let Some(base) = x.strip_suffix(end) {
                if base.len() > 1 {
                    v.push(format!("{base}{with}"));
                }
            }
        }
        v
    };
    let same = |a: &str, b: &str| {
        let (sa, sb) = (stems(a), stems(b));
        sa.iter().any(|x| sb.contains(x))
    };
    if let Some(t) = tags.iter().filter(|t| same(&norm(&t.name), &want)).max_by_key(|t| t.deck_count) {
        return Some(t.clone());
    }
    let parts: Vec<String> = want.split(' ').filter(|p| p.len() > 2).map(str::to_string).collect();
    if parts.is_empty() {
        return None;
    }
    tags.iter()
        .filter(|t| {
            let words: Vec<String> = norm(&t.name).split(' ').map(str::to_string).collect();
            parts.iter().all(|p| words.iter().any(|w| same(w, p)))
        })
        .max_by_key(|t| t.deck_count)
        .cloned()
}

/// EDHREC's top commanders for a tag (its "Top Commanders" list), most
/// played first. Cached for a day.
pub fn edhrec_tag_commanders(tag: &crate::edhrec::EdhrecTag) -> Result<PopularList> {
    let path = cache_file("edhrec-tag-top", &tag.slug);
    if let Some(list) = read_cache::<PopularList>(&path, Some(POPULAR_TTL)) {
        return Ok(list);
    }
    let url = format!("https://json.edhrec.com/pages/tags/{}.json", tag.slug);
    let fetched = client()
        .ok_or_else(|| anyhow!("no HTTP client"))
        .and_then(|c| get_text(&c, &url))
        .and_then(|t| Ok(serde_json::from_str::<Value>(&t)?));
    match fetched {
        Ok(value) => {
            let lists = value.pointer("/container/json_dict/cardlists").and_then(Value::as_array).cloned().unwrap_or_default();
            // "Top Commanders" (tag topcommanders); else the longest list.
            let top = lists
                .iter()
                .find(|l| l.get("tag").and_then(Value::as_str) == Some("topcommanders"))
                .or_else(|| lists.iter().max_by_key(|l| l.get("cardviews").and_then(Value::as_array).map(Vec::len).unwrap_or(0)))
                .cloned();
            let wrapped = json!({ "container": { "json_dict": { "cardlists": top.into_iter().collect::<Vec<_>>() } } });
            let mut commanders = parse_edhrec_top(&wrapped);
            commanders.sort_by(|a, b| b.decks.cmp(&a.decks));
            let list = PopularList {
                source: format!("EDHREC · {} commanders", tag.name),
                url: format!("https://edhrec.com/tags/{}", tag.slug),
                commanders,
            };
            if list.commanders.is_empty() {
                return read_cache(&path, None).ok_or_else(|| anyhow!("EDHREC has no commanders for {}", tag.name));
            }
            write_cache(&path, &list);
            Ok(list)
        }
        Err(err) => {
            logging::record("EDHREC", format!("{url} failed: {err:#}"));
            read_cache(&path, None).ok_or(err)
        }
    }
}

/// Does this commander lead `style` (a theme like "Voltron", "Auras",
/// "Control")? Judged from the commander's own card, for lists with no theme
/// data (PDHREC): what the commander does or rewards, not merely mentions.
pub fn commander_fits_theme(style: &str, card: &crate::data::Card) -> bool {
    let text = card.oracle_text.to_lowercase();
    let type_line = card.type_line.to_lowercase();
    let s = style.to_lowercase();
    let any = |patterns: &[&str]| patterns.iter().any(|p| Regex::new(p).map(|r| r.is_match(&text)).unwrap_or(false));
    let rules: &[(&[&str], &[&str])] = &[
        (&["voltron"], &[r"equipped|enchanted creature|\bauras?\b|equipment|\battach", r"double strike", r"(this creature|~) deals combat damage to a player", r"commander damage"]),
        (&["aura", "enchantress"], &[r"\baura", r"enchanted creature", r"enchantment spell"]),
        (&["equipment"], &[r"equipment|equipped|\battach|\bequip\b"]),
        (&["control"], &[r"counter target", r"instant or sorcery", r"instants? and sorcer", r"\bflash\b", r"return target [^.]* to (its|their) owner's hand", r"\btap target", r"(destroy|exile) (all|each) (other )?(creatures|nonland|permanents|artifacts|enchantments)", r"opponents? can't"]),
        (&["stax", "prison"], &[r"can't (attack|block|untap|cast)", r"don't untap", r"costs? \{\d\} more", r"\btap target"]),
        (&["token"], &[r"create[^.]*token", r"\bpopulate\b"]),
        (&["aristocrat", "sacrifice"], &[r"sacrifice (a|another)", r"whenever [^.]*dies", r"each opponent loses"]),
        (&["+1/+1", "counter"], &[r"\+1/\+1 counter", r"\bproliferate\b"]),
        (&["artifact"], &[r"\bartifacts?\b"]),
        (&["enchantment"], &[r"\benchantments?\b"]),
        (&["spellslinger", "spell"], &[r"instant or sorcery", r"noncreature spell", r"\bcopy\b[^.]*spell"]),
        (&["lifegain", "life gain"], &[r"gain[s]? [^.]*life", r"whenever you gain life", r"\blifelink\b"]),
        (&["landfall", "land"], &[r"landfall|whenever a land[^.]*enters", r"play (an )?additional land"]),
        (&["mill"], &[r"\bmills?\b", r"put the top [^.]* into [^.]*graveyard"]),
        (&["reanimat", "graveyard"], &[r"from (a|your) graveyard", r"return[^.]*graveyard to the battlefield"]),
        (&["blink", "flicker"], &[r"exile (another )?target[^.]*return (it|that card)", r"enters the battlefield|when [^.]* enters"]),
        (&["group hug"], &[r"each player (draws|may)", r"each (other )?player"]),
        (&["ramp"], &[r"add \{", r"search your library for (a|up to [^.]*) (basic )?land"]),
        (&["draw", "card advantage"], &[r"draw[s]? (a|two|three|that many) cards?"]),
        (&["burn"], &[r"deals? \d+ damage to (each|any|target) (opponent|player)"]),
        (&["wheel"], &[r"discard[s]? (their|your) hand"]),
        (&["treasure"], &[r"\btreasure\b"]),
        (&["clue", "investigate"], &[r"\bclue\b|\binvestigate\b"]),
        (&["flying", "flier"], &[r"creatures? (you control )?with flying", r"\bflying\b"]),
        (&["infect", "poison"], &[r"\binfect\b|\btoxic\b|poison counter"]),
    ];
    for (keys, patterns) in rules {
        if keys.iter().any(|k| s.contains(k)) {
            return any(patterns);
        }
    }
    // Typal ("Elves", "Zombies") and anything else: the theme's word in the
    // card's type line or name, or the play style's core pieces.
    let mut stems = vec![s.clone()];
    for (end, with) in [("ves", "f"), ("ies", "y"), ("es", ""), ("s", "")] {
        if let Some(base) = s.strip_suffix(end) {
            stems.push(format!("{base}{with}"));
        }
    }
    let name = card.name.to_lowercase();
    if stems.iter().filter(|st| st.len() > 2).any(|st| type_line.contains(st.as_str()) || name.contains(st.as_str()) || text.contains(&format!("{s} you control"))) {
        return true;
    }
    let profile = crate::playstyle::profile_for(style);
    profile.components.iter().any(|c| c.core && c.matches(card))
}

#[cfg(test)]
mod theme_fit_tests {
    use super::*;
    fn card(name: &str, t: &str, text: &str) -> crate::data::Card {
        crate::data::Card { name: name.into(), type_line: t.into(), oracle_text: text.into(), ..Default::default() }
    }
    #[test]
    fn voltron_and_control_need_the_real_thing() {
        let sram = card("Sram", "Creature — Dwarf", "Whenever you cast an Aura, Equipment, or Vehicle spell, draw a card.");
        let bear = card("Bear", "Creature — Bear", "Creatures you control get +1/+0.");
        let looter = card("Looter", "Creature — Human Wizard", "Counter target spell unless its controller pays {2}.");
        assert!(commander_fits_theme("Voltron", &sram));
        assert!(!commander_fits_theme("Voltron", &bear));
        assert!(!commander_fits_theme("Control", &bear), "'you control' isn't control");
        assert!(commander_fits_theme("Control", &looter));
        let ranger = card("Quirion Ranger", "Creature — Elf", "Return a Forest you control to its owner's hand: Untap target creature.");
        assert!(!commander_fits_theme("Control", &ranger), "untap isn't tap");
        assert!(commander_fits_theme("Auras", &sram));
        let elf = card("Elf Lord", "Creature — Elf Druid", "Other Elves you control get +1/+1.");
        assert!(commander_fits_theme("Elves", &elf));
    }
}
