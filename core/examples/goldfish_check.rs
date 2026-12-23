//! Goldfish a decklist file: `goldfish_check <cards.sqlite> <deck.txt> <runs> [combos.json]`.
use commander_lab_core::{data::CardDb, deck::parse_deck_text, goldfish::goldfish, spellbook::ComboReport};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let db = CardDb::open(&a[1]).unwrap();
    let deck = parse_deck_text("t", &std::fs::read_to_string(&a[2]).unwrap()).unwrap();
    let combos: Option<ComboReport> = a.get(4).map(|p| serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap());
    let start = std::time::Instant::now();
    let mut r = goldfish(&deck, &db, combos.as_ref(), a[3].parse().unwrap()).unwrap();
    eprintln!("{:?}", start.elapsed());
    r.sample_log.clear();
    println!("{}", serde_json::to_string(&r).unwrap());
}
