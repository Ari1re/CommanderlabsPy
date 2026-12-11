//! Tag every card in a Scryfall JSONL(.gz) dump and print role counts plus
//! random samples, to audit the rules-text role tagger.
//! cargo run -p commander-lab-core --example role_audit -- pool.jsonl.gz
use commander_lab_core::analysis::classify_card;
use commander_lab_core::data::Card;
use std::io::BufRead;

fn main() {
    let path = std::env::args().nth(1).expect("path to a Scryfall JSONL(.gz) dump");
    let file = std::fs::File::open(&path).unwrap();
    let reader: Box<dyn BufRead> = if path.ends_with(".gz") {
        Box::new(std::io::BufReader::new(flate2::read::GzDecoder::new(file)))
    } else {
        Box::new(std::io::BufReader::new(file))
    };
    let mut by_role: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
    for line in reader.lines() {
        let v: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        let text = v["oracle_text"].as_str().map(String::from).unwrap_or_else(|| {
            v["card_faces"].as_array().map(|f| f.iter().filter_map(|x| x["oracle_text"].as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default()
        });
        let card = Card { name: v["name"].as_str().unwrap_or("").into(), type_line: v["type_line"].as_str().unwrap_or("").into(), oracle_text: text, ..Default::default() };
        let r = classify_card(&card);
        for (k, on) in [("ramp", r.ramp), ("draw", r.draw), ("tutor", r.tutor), ("removal", r.removal), ("counter", r.counter), ("wipe", r.wipe)] {
            if on {
                by_role.entry(k).or_default().push(card.name.clone());
            }
        }
    }
    let sample = std::env::args().nth(2).unwrap_or_default();
    for (k, v) in &by_role {
        println!("{k}: {}", v.len());
        if sample == *k {
            let step = (v.len() / 60).max(1);
            for n in v.iter().step_by(step) {
                println!("   {n}");
            }
        }
    }
}
