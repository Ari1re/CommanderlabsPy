//! Your card collection, kept only on this device (`data/collection.json`):
//! cards (with printing, foil and quantity) sorted into folders.
//!
//! - Cards are added by name (search) or by scanning: the camera's OCR text
//!   is matched to a card name with [`identify`], forgiving OCR mistakes.
//! - Phones and PCs sync directly over the local network (no server): one
//!   shows a QR code ([`crate::lan::Host`]), the other scans it, and both
//!   [`merge`] what the other has. Every card and folder has an id and an
//!   `updated` time, and deletions leave a tombstone, so merging in either
//!   order gives the same result and nothing deleted comes back.

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;

pub const PATH: &str = "./data/collection.json";
/// Deletions are remembered this long so a sync can't bring them back.
const TOMBSTONE_DAYS: i64 = 180;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub set_code: Option<String>,
    #[serde(default)]
    pub collector_number: Option<String>,
    #[serde(default)]
    pub foil: bool,
    pub qty: u32,
    /// Folder id; None = Unsorted.
    #[serde(default)]
    pub folder: Option<String>,
    pub added: i64,
    pub updated: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: String,
    pub updated: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Tombstone {
    pub id: String,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Collection {
    #[serde(default)]
    pub entries: Vec<Entry>,
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub deleted: Vec<Tombstone>,
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn new_id() -> String {
    format!("{:016x}", rand::random::<u64>())
}

pub fn load() -> Collection {
    fs::read_to_string(PATH).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(c: &Collection) -> Result<()> {
    // Write then rename, so a crash never leaves half a collection.
    let tmp = format!("{PATH}.tmp");
    fs::write(&tmp, serde_json::to_vec(c)?)?;
    fs::rename(&tmp, PATH)?;
    Ok(())
}

/// What to add: a card, optionally a specific printing, foil, how many and where.
#[derive(Debug, Clone, Deserialize)]
pub struct NewCard {
    pub name: String,
    #[serde(default)]
    pub set_code: Option<String>,
    #[serde(default)]
    pub collector_number: Option<String>,
    #[serde(default)]
    pub foil: bool,
    #[serde(default)]
    pub qty: Option<u32>,
    #[serde(default)]
    pub folder: Option<String>,
}

impl Collection {
    /// Add cards. The same printing, finish and folder stacks onto one entry.
    pub fn add(&mut self, card: NewCard) -> Result<&Entry> {
        let qty = card.qty.unwrap_or(1).max(1);
        if card.name.trim().is_empty() {
            bail!("Which card?");
        }
        if let Some(f) = &card.folder {
            if !self.folders.iter().any(|x| &x.id == f) {
                bail!("That folder doesn't exist any more.");
            }
        }
        let set = card.set_code.map(|s| s.to_ascii_uppercase()).filter(|s| !s.is_empty());
        let num = card.collector_number.filter(|s| !s.is_empty());
        let now = now_ms();
        if let Some(i) = self.entries.iter().position(|e| {
            e.name.eq_ignore_ascii_case(&card.name) && e.set_code == set && e.collector_number == num && e.foil == card.foil && e.folder == card.folder
        }) {
            self.entries[i].qty += qty;
            self.entries[i].updated = now;
            return Ok(&self.entries[i]);
        }
        self.entries.push(Entry {
            id: new_id(),
            name: card.name,
            set_code: set,
            collector_number: num,
            foil: card.foil,
            qty,
            folder: card.folder,
            added: now,
            updated: now,
        });
        Ok(self.entries.last().unwrap())
    }

    /// Change quantity, folder, finish or printing. Quantity 0 removes it.
    pub fn update(&mut self, id: &str, patch: &serde_json::Value) -> Result<()> {
        let folders: Vec<String> = self.folders.iter().map(|f| f.id.clone()).collect();
        let e = self.entries.iter_mut().find(|e| e.id == id).ok_or_else(|| anyhow!("That card isn't in your collection any more."))?;
        if let Some(q) = patch.get("qty").and_then(|v| v.as_u64()) {
            if q == 0 {
                return self.remove(id);
            }
            e.qty = q as u32;
        }
        if let Some(f) = patch.get("folder") {
            let f = f.as_str().map(String::from);
            if let Some(id) = &f {
                if !folders.contains(id) {
                    bail!("That folder doesn't exist any more.");
                }
            }
            e.folder = f;
        }
        if let Some(b) = patch.get("foil").and_then(|v| v.as_bool()) {
            e.foil = b;
        }
        if let Some(s) = patch.get("set_code") {
            e.set_code = s.as_str().map(|s| s.to_ascii_uppercase()).filter(|s| !s.is_empty());
        }
        if let Some(n) = patch.get("collector_number") {
            e.collector_number = n.as_str().map(String::from).filter(|s| !s.is_empty());
        }
        e.updated = now_ms();
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        if before == self.entries.len() {
            bail!("That card isn't in your collection any more.");
        }
        self.deleted.push(Tombstone { id: id.to_string(), at: now_ms() });
        Ok(())
    }

    pub fn add_folder(&mut self, name: &str, color: &str) -> Result<&Folder> {
        let name = name.trim();
        if name.is_empty() {
            bail!("Give the folder a name.");
        }
        if self.folders.iter().any(|f| f.name.eq_ignore_ascii_case(name)) {
            bail!("You already have a folder called {name}.");
        }
        self.folders.push(Folder { id: new_id(), name: name.chars().take(60).collect(), color: color.to_string(), updated: now_ms() });
        Ok(self.folders.last().unwrap())
    }

    pub fn update_folder(&mut self, id: &str, name: Option<&str>, color: Option<&str>) -> Result<()> {
        if let Some(n) = name.map(str::trim) {
            if n.is_empty() {
                bail!("Give the folder a name.");
            }
            if self.folders.iter().any(|f| f.id != id && f.name.eq_ignore_ascii_case(n)) {
                bail!("You already have a folder called {n}.");
            }
        }
        let f = self.folders.iter_mut().find(|f| f.id == id).ok_or_else(|| anyhow!("That folder doesn't exist any more."))?;
        if let Some(n) = name {
            f.name = n.trim().chars().take(60).collect();
        }
        if let Some(c) = color {
            f.color = c.to_string();
        }
        f.updated = now_ms();
        Ok(())
    }

    /// Delete a folder; its cards move to `move_to` (None = Unsorted).
    pub fn delete_folder(&mut self, id: &str, move_to: Option<String>) -> Result<()> {
        if !self.folders.iter().any(|f| f.id == id) {
            bail!("That folder doesn't exist any more.");
        }
        let now = now_ms();
        for e in self.entries.iter_mut().filter(|e| e.folder.as_deref() == Some(id)) {
            e.folder = move_to.clone();
            e.updated = now;
        }
        self.folders.retain(|f| f.id != id);
        self.deleted.push(Tombstone { id: id.to_string(), at: now });
        Ok(())
    }
}

/// What a merge brought in from the other device.
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct MergeReport {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub folders: usize,
}

/// Merge `other` into `mine`: the newer version of every card and folder
/// wins, deletions win over older edits. Merging A into B and B into A
/// ends with the same collection on both.
pub fn merge(mine: &mut Collection, other: &Collection) -> MergeReport {
    let mut report = MergeReport::default();
    let cutoff = now_ms() - TOMBSTONE_DAYS * 24 * 3600 * 1000;
    let mut tombs: HashMap<String, i64> = HashMap::new();
    for t in mine.deleted.iter().chain(other.deleted.iter()) {
        let at = tombs.entry(t.id.clone()).or_insert(t.at);
        *at = (*at).max(t.at);
    }

    // Cards: newest `updated` wins (ties: the larger id-sorted JSON, so both
    // sides pick the same one).
    let mut entries: HashMap<String, Entry> = mine.entries.iter().map(|e| (e.id.clone(), e.clone())).collect();
    let mut added = Vec::new();
    for e in &other.entries {
        match entries.get(&e.id) {
            None => {
                entries.insert(e.id.clone(), e.clone());
                added.push(e.id.clone());
            }
            Some(cur) if newer(e.updated, cur.updated, e, cur) => {
                entries.insert(e.id.clone(), e.clone());
                report.updated += 1;
            }
            _ => {}
        }
    }
    let mine_ids: std::collections::HashSet<&str> = mine.entries.iter().map(|e| e.id.as_str()).collect();
    entries.retain(|id, e| tombs.get(id).map_or(true, |&at| at < e.updated));
    report.added = added.iter().filter(|id| entries.contains_key(*id)).count();
    report.removed = mine_ids.iter().filter(|id| !entries.contains_key(**id)).count();

    let mut folders: HashMap<String, Folder> = mine.folders.iter().map(|f| (f.id.clone(), f.clone())).collect();
    for f in &other.folders {
        match folders.get(&f.id) {
            None => {
                folders.insert(f.id.clone(), f.clone());
                report.folders += 1;
            }
            Some(cur) if newer(f.updated, cur.updated, f, cur) => {
                folders.insert(f.id.clone(), f.clone());
            }
            _ => {}
        }
    }
    folders.retain(|id, f| tombs.get(id).map_or(true, |&at| at < f.updated));
    // Cards in a folder that was deleted elsewhere go to Unsorted.
    for e in entries.values_mut() {
        if e.folder.as_ref().is_some_and(|f| !folders.contains_key(f)) {
            e.folder = None;
        }
    }

    let mut entries: Vec<Entry> = entries.into_values().collect();
    entries.sort_by(|a, b| a.added.cmp(&b.added).then_with(|| a.id.cmp(&b.id)));
    let mut folders: Vec<Folder> = folders.into_values().collect();
    folders.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    let mut deleted: Vec<Tombstone> = tombs.into_iter().filter(|(_, at)| *at > cutoff).map(|(id, at)| Tombstone { id, at }).collect();
    deleted.sort_by(|a, b| a.id.cmp(&b.id));
    *mine = Collection { entries, folders, deleted };
    report
}

fn newer<T: Serialize>(a_time: i64, b_time: i64, a: &T, b: &T) -> bool {
    a_time > b_time || (a_time == b_time && serde_json::to_string(a).unwrap_or_default() > serde_json::to_string(b).unwrap_or_default())
}

/// A printing read off the card's bottom-left corner ("123/287 R" over
/// "SET • EN"): (set code, collector number). OCR'd text, so loose.
pub fn read_collector_line(text: &str) -> Option<(String, String)> {
    let up = text.to_ascii_uppercase().replace(['O'], "0");
    let num = regex::Regex::new(r"\b0*(\d{1,4})\s*/\s*\d{1,4}\b|\b0*(\d{1,4})\s+[CURMLST]\b").ok()?;
    let caps = num.captures(&up)?;
    let n = caps.get(1).or_else(|| caps.get(2))?.as_str().to_string();
    // Set codes sit before the language code: "SLD • EN", "MH3 EN".
    let raw = text.to_ascii_uppercase();
    let set = regex::Regex::new(r"\b([A-Z0-9]{3,5})\s*[•·*.\-]?\s*(EN|JA|DE|FR|IT|ES|PT|RU|KO|ZHS|ZHT|PH)\b").ok()?;
    let s = set.captures(&raw)?.get(1)?.as_str().to_string();
    Some((s, n))
}

// ---------------------------------------------------------------------------
// Scanning: OCR text → card name
// ---------------------------------------------------------------------------

/// Letters and digits only, lowercase, accents folded: how OCR text and
/// card names are compared.
pub fn normalize(s: &str) -> String {
    crate::data::fold_name(s).chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase()
}

/// A guess at which card the camera sees.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Match {
    pub name: String,
    /// 0–1: how close the OCR text was to the name.
    pub confidence: f64,
}

/// Edit distance between `name` and the best-matching stretch of `text`
/// (free to skip text before and after it): the title line usually has
/// mana symbols, frame edges or set symbols around the name.
fn substring_distance(name: &[u8], text: &[u8]) -> usize {
    // Columns: text positions; rows: name characters. Row 0 is all zeros,
    // so the match can start anywhere in the text.
    let mut prev = vec![0usize; text.len() + 1];
    let mut cur = vec![0usize; text.len() + 1];
    for (i, &nc) in name.iter().enumerate() {
        cur[0] = i + 1;
        for (j, &tc) in text.iter().enumerate() {
            cur[j + 1] = (prev[j] + (nc != tc) as usize).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev.into_iter().min().unwrap_or(name.len())
}

/// Match OCR text (a few lines from the card's title area) against card
/// names. Each line, and each pair of neighbouring lines (long names wrap
/// or split), is searched for every name, allowing a few misread letters
/// and junk around it. `names` is (normalized, real name).
pub fn identify(text: &str, names: &[(String, String)]) -> Vec<Match> {
    // Cap each line: the title area never holds more than a name and a cost.
    let lines: Vec<String> = text.lines().map(normalize).filter(|l| l.len() >= 3).map(|l| l.chars().take(60).collect()).collect();
    let mut tries: Vec<String> = lines.clone();
    for w in lines.windows(2) {
        tries.push(format!("{}{}", w[0], w[1]));
    }
    let mut best: HashMap<&str, f64> = HashMap::new();
    // Letter pairs (a–z, 0–9) present in a string, as a bitset: a cheap
    // first check before the edit distance.
    let slot = |c: u8| -> usize { if c.is_ascii_digit() { (c - b'0') as usize + 26 } else { (c - b'a') as usize } };
    let pairs = |b: &[u8]| -> Vec<usize> { b.windows(2).map(|w| slot(w[0]) * 36 + slot(w[1])).collect() };
    for t in &tries {
        let tb = t.as_bytes();
        let mut seen = vec![false; 36 * 36];
        for p in pairs(tb) {
            seen[p] = true;
        }
        for (norm, real) in names {
            let nb = norm.as_bytes();
            // Very short names would match inside any junk; and a name much
            // longer than the line can't be in it.
            if nb.len() < 4 || nb.len() > tb.len() + nb.len() / 3 + 1 {
                continue;
            }
            // At least ~40% of the name's letter pairs must be in the text.
            let ps = pairs(nb);
            if ps.iter().filter(|&&p| seen[p]).count() * 5 < ps.len() * 2 {
                continue;
            }
            let d = substring_distance(nb, tb);
            let conf = 1.0 - d as f64 / nb.len() as f64;
            if conf >= 0.6 {
                let e = best.entry(real.as_str()).or_insert(0.0);
                *e = e.max(conf);
            }
        }
    }
    let mut out: Vec<Match> = best.into_iter().map(|(name, confidence)| Match { name: name.to_string(), confidence }).collect();
    // Best first; on a tie the longer name wins ("Lightning Bolt" over
    // "Lightning" when both are fully in the text).
    out.sort_by(|a, b| b.confidence.partial_cmp(&a.confidence).unwrap().then_with(|| b.name.len().cmp(&a.name.len())));
    out.truncate(5);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str) -> NewCard {
        NewCard { name: name.into(), set_code: None, collector_number: None, foil: false, qty: None, folder: None }
    }

    #[test]
    fn stacks_and_folders() {
        let mut c = Collection::default();
        c.add(card("Sol Ring")).unwrap();
        c.add(card("Sol Ring")).unwrap();
        assert_eq!(c.entries.len(), 1);
        assert_eq!(c.entries[0].qty, 2);
        let fid = c.add_folder("Binder", "#c9a45c").unwrap().id.clone();
        c.add(NewCard { folder: Some(fid.clone()), ..card("Sol Ring") }).unwrap();
        assert_eq!(c.entries.len(), 2, "a different folder is a different stack");
        c.delete_folder(&fid, None).unwrap();
        assert!(c.entries.iter().all(|e| e.folder.is_none()));
    }

    #[test]
    fn merge_both_ways_agrees_and_keeps_deletions() {
        let mut a = Collection::default();
        a.add(card("Sol Ring")).unwrap();
        let ring = a.entries[0].id.clone();
        a.add(card("Arcane Signet")).unwrap();
        let mut b = a.clone();
        // A removes the signet; B adds a card and changes the ring later.
        let signet = a.entries[1].id.clone();
        a.remove(&signet).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        b.add(card("Command Tower")).unwrap();
        b.update(&ring, &serde_json::json!({ "qty": 4 })).unwrap();

        let mut a2 = a.clone();
        let mut b2 = b.clone();
        let ra = merge(&mut a2, &b);
        merge(&mut b2, &a);
        assert_eq!(a2, b2, "both devices end with the same collection");
        assert_eq!(ra.added, 1);
        assert!(a2.entries.iter().all(|e| e.name != "Arcane Signet"), "deleted stays deleted");
        assert_eq!(a2.entries.iter().find(|e| e.id == ring).unwrap().qty, 4, "newer edit wins");
    }

    #[test]
    fn reads_collector_line() {
        assert_eq!(read_collector_line("0123/0287 R\nSLD • EN  Artist Name"), Some(("SLD".into(), "123".into())));
        assert_eq!(read_collector_line("045 M\nMH3 · EN"), Some(("MH3".into(), "45".into())));
        assert_eq!(read_collector_line("nothing useful"), None);
    }

    #[test]
    fn identifies_ocr_text() {
        let names: Vec<(String, String)> = ["Sol Ring", "Lightning Bolt", "Lightning Greaves", "Rhystic Study", "Smothering Tithe"]
            .iter()
            .map(|n| (normalize(n), n.to_string()))
            .collect();
        let m = identify("Lightnmg Bo1t\n{R}", &names);
        assert_eq!(m[0].name, "Lightning Bolt");
        let m = identify("~ SMOTHERING TlTHE ~", &names);
        assert_eq!(m[0].name, "Smothering Tithe");
        assert!(identify("zzzzqqqq", &names).is_empty());
        // Junk around the name: frame edge, mana symbols, a second line.
        let m = identify("| Rhystic Studv  @1U\nEnchantment", &names);
        assert_eq!(m[0].name, "Rhystic Study");
        let m = identify("ee Sol Ring ®1\n", &names);
        assert_eq!(m[0].name, "Sol Ring");
        // "Lightning Greaves" isn't confused with Lightning Bolt.
        let m = identify("Lightning Greaves 2", &names);
        assert_eq!(m[0].name, "Lightning Greaves");

        // Fast enough with a full card list (~30,000 names).
        let mut big = names.clone();
        for i in 0..30_000 {
            let n = format!("Card Number {i} of the Multiverse");
            big.push((normalize(&n), n));
        }
        let t = std::time::Instant::now();
        let m = identify("| Rhystic Studv  @1U\nEnchantment\nwhenever an opponent", &big);
        assert_eq!(m[0].name, "Rhystic Study");
        eprintln!("identify over 30k names: {:?}", t.elapsed());
    }
}
