//! JSON API used by every Commander Lab front end.
//!
//! One entry point: [`Engine::call`]`(command, args) -> JSON`. The Tauri app
//! forwards `invoke("api", { cmd, args })` here and the web server forwards
//! `POST /api/<cmd>` here, so both run exactly the same logic.
//!
//! All file paths are relative to the data directory; [`Engine::new`] makes it
//! the process working directory, which is what the engine modules expect
//! (`./decks`, `./data`, `./exports`).
//!
//! How it fits: the engine owns the open card database, the AI runtime and
//! cached MPC orders. Long work (generation, combos, MPC, AI) starts a
//! background job (`jobs.rs`) and the UI polls `job` for progress. Decks are
//! text files under `decks/` with sidecars next to them (`.plan.json`,
//! `.combos.json`, `.sources.json`, agent history); every save is a version
//! in History (`versions.rs`).
//!
//! Finding things: search for the command name in [`Engine::call`]'s `match`
//! to get to its handler. `deck()` builds the deck screen; `edit_deck`,
//! `edit_deck_bulk` and `auto_tag` change decks.
//!
//! Things to work on:
//! - ~2,900 lines. Split by area (deck library, editing, generation, MPC,
//!   AI, agent) into submodules; the `match` can stay as the routing table.
//! - The working-directory switch makes tests and two engines in one process
//!   awkward; passing the root to each module would remove it.
//! - Background jobs open their own `CardDb` instead of sharing the engine's.
//! - Command names are plain strings on both sides; a shared list (or
//!   generated TypeScript types) would catch typos at build time.

use crate::{
    ai::{model_presets, AgentChatMessage, AiConfig, AiProvider},
    ai_runtime::LocalAiRuntime,
    analysis::{analyze_deck, classify_card, identity_subset, CardRoles},
    archidekt::import_archidekt,
    bracket::refine_with_combo_report,
    commander::{commander_name_suggestions, resolve_generation_commanders},
    data::{Card, CardDb},
    deck::{
        deck_to_moxfield_text, deck_to_text, load_deck_files, parse_deck_file, parse_deck_text,
        safe_deck_filename, write_deck_file, DeckEntry, ExportPrinting, ParsedDeck,
    },
    deck_history::{delete_history, load_history, render_history_lines, save_agent_session},
    deep_agent::{run_optimization_agent, OptimizationGoal},
    deep_learn::{simulate_deep_learn_games, TestingIntensity},
    edhrec::commander_build_cards,
    generator::{
        game_plan_markdown, generate_ai_upgrade, generate_deck_with_options, resolve_pdh_commanders,
        suggest_generation_themes, GamePlan, GeneratedDeck, GenerationBracket, GenerationOptions,
    },
    format::{check_deck, Format, CANLANDER_MAX_POINTS, CANLANDER_POINTS, CANLANDER_POINTS_DATE},
    highlander::{generate_highlander, HIGHLANDER_THEMES},
    oracle_search::deep_search_excluding,
    guide::build_guide,
    share,
    spellbook::ComboReport,
    versions,
    jobs::Jobs,
    moxfield::import_moxfield,
    mpc::{MpcClient, MpcConfig, MpcOrder, OrderLine},
    simulation::run_draw_simulation,
    sources::{
        delete_sources_sidecar, load_sources_for_deck, save_sources_for_deck,
        sources_for_existing_deck, DeckSource,
    },
    spellbook::{find_my_combos_where, search_combos, ComboLine},
    user_reference::import_user_reference,
};
use anyhow::{anyhow, bail, Context, Result};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Map, Value};
use std::time::Duration;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::UNIX_EPOCH,
};

pub const DB_PATH: &str = "./data/cards.sqlite";
const DECKS_DIR: &str = "./decks";
const EXPORTS_DIR: &str = "./exports";
const SETTINGS_PATH: &str = "./data/ui_settings.json";
const GAMES_PATH: &str = "./data/games.json";

/// The engine behind every command. `db` is the shared card database
/// (behind a Mutex: one command uses it at a time), `jobs` the background
/// jobs, `mpc_orders` the open proxy orders per deck (memory only), and
/// `ai_runtime` the running local AI, if started.
pub struct Engine {
    root: PathBuf,
    platform: String,
    db: Mutex<CardDb>,
    /// Library entries by deck file, reused while the file's time and size
    /// haven't changed (emptied when card data changes).
    summaries: Mutex<HashMap<PathBuf, (u128, u64, DeckSummary)>>,
    jobs: Arc<Jobs>,
    mpc_orders: Mutex<HashMap<String, MpcOrder>>,
    ai_runtime: Mutex<Option<LocalAiRuntime>>,
    /// The Game tab's table link while this device is sharing its table.
    lan_host: Mutex<Option<crate::lan::Host>>,
    /// The game table (table.rs) while one is open on this device.
    table: Mutex<Option<Arc<crate::table::Table>>>,
    /// Collection sync: this device showing its sync QR code, and the
    /// version of the collection it last published.
    sync_host: Mutex<Option<(crate::lan::Host, u64)>>,
    /// Card names for matching scans: (normalized, real), built on first use.
    scan_names: Mutex<Option<Arc<Vec<(String, String)>>>>,
}

/// Settings → "Allow rule 0 cards": banned and other not-legal cards count
/// as legal in Commander builds and checks.
pub fn allow_rule0() -> bool {
    read_settings().get("allow_rule0").and_then(Value::as_bool).unwrap_or(false)
}

/// A required argument from the command's JSON; a clear error if missing.
fn arg<T: DeserializeOwned>(args: &Value, key: &str) -> Result<T> {
    let value = args.get(key).cloned().unwrap_or(Value::Null);
    serde_json::from_value(value).with_context(|| format!("Missing or invalid argument '{key}'"))
}

/// An optional argument (missing, null or the wrong type all mean None).
fn opt<T: DeserializeOwned>(args: &Value, key: &str) -> Option<T> {
    args.get(key)
        .cloned()
        .filter(|v| !v.is_null())
        .and_then(|v| serde_json::from_value(v).ok())
}

/// Serialize a result for the front end.
fn to_value<T: Serialize>(value: T) -> Result<Value> {
    serde_json::to_value(value).map_err(Into::into)
}

// ---------------------------------------------------------------------------
// View models
// ---------------------------------------------------------------------------

/// A card as the front end sees it: the card data plus its roles, its
/// group ("Creature", "Land"…) and its default printing.
#[derive(Debug, Clone, Serialize)]
pub struct CardView {
    #[serde(flatten)]
    pub card: Card,
    pub roles: CardRoles,
    pub kind: &'static str,
    pub set_code: Option<String>,
    pub collector_number: Option<String>,
    pub double_faced: bool,
}

/// One line of a deck as the deck screen shows it: quantity, zone, the
/// card (None if the name isn't in the card database), printing, foil, tags.
#[derive(Debug, Clone, Serialize)]
pub struct EntryView {
    pub quantity: u32,
    pub name: String,
    pub zone: &'static str,
    pub card: Option<CardView>,
    pub set_code: Option<String>,
    pub collector_number: Option<String>,
    pub foil: bool,
    pub tags: Vec<String>,
}

/// Price a deck line as the player owns it: the chosen printing's prices
/// (from the cached printing list, if the picker loaded it) and, for a foil,
/// the foil price. A foil with no foil price, or a printing that isn't
/// cached, keeps the price we have, so a line is never priced at nothing.
fn price_entry(card: &mut Card, entry: &crate::deck::DeckEntry) {
    // "0.00" is a printing with no market data, not a free card.
    let parse = |p: &Option<String>| p.as_deref().and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0);
    if let (Some(set), Some(num)) = (&entry.set_code, &entry.collector_number) {
        let printing = crate::printings::cached(&card.name)
            .into_iter()
            .find(|p| p.set_code.eq_ignore_ascii_case(set) && p.collector_number.eq_ignore_ascii_case(num));
        if let Some(p) = printing {
            let (usd, usd_foil, eur) = (parse(&p.price_usd), parse(&p.price_usd_foil), parse(&p.price_eur));
            // Foil-only printings have no regular price; Scryfall still knows
            // what they cost.
            if usd.is_some() || usd_foil.is_some() {
                card.price_usd = usd;
                card.price_usd_foil = usd_foil;
            }
            if eur.is_some() {
                card.price_eur = eur;
                card.price_eur_foil = None;
            }
        }
    }
    if entry.foil {
        card.price_usd = card.price_usd_foil.or(card.price_usd);
        card.price_eur = card.price_eur_foil.or(card.price_eur);
    } else if card.price_usd.is_none() {
        card.price_usd = card.price_usd_foil;
    }
}

/// Auto-tag roles for a land: "Mana Fixing" (two or more colours,
/// any colour, or fetches), "Fetch Land", "Ramp" (taps for two or more mana:
/// Ancient Tomb, Gaea's Cradle) and "Utility Land" (does something besides
/// making mana and entering tapped: Bojuka Bog, Reliquary Tower). A land with
/// none of these, basics included, is "Mana Base".
fn land_tags(card: &Card) -> Vec<String> {
    let oracle = card.oracle_text.to_ascii_lowercase();
    let colors = card.produced_mana.chars().filter(|c| "WUBRG".contains(*c)).count();
    // "Search your library for a Swamp or Mountain card" names no "land".
    let fetch = oracle.contains("search your library for") && (oracle.contains("land card") || oracle.contains("sacrifice"));
    let mut tags = Vec::new();
    if colors >= 2 || oracle.contains("any color") || oracle.contains("any type") || fetch {
        tags.push("Mana Fixing");
    }
    if fetch {
        tags.push("Fetch Land");
    }
    let double = oracle.contains("add {c}{c}")
        || oracle.contains("add an amount of")
        || oracle.contains("for each")
            && oracle.contains("add {")
        || oracle.contains("add two mana")
        || oracle.contains("add three mana");
    if double {
        tags.push("Ramp");
    }
    let utility = oracle.lines().any(|line| {
        // Reminder text out, then skip mana abilities and tapped clauses.
        let line = match line.find('(') {
            Some(i) => &line[..i],
            None => line,
        }
        .trim();
        !line.is_empty()
            && !line.contains("add {")
            && !line.contains("add one mana")
            && !line.contains("enters tapped")
            && !line.contains("enters the battlefield tapped")
            && !line.contains("pay 2 life")
            && !(fetch && line.contains("search your library"))
    });
    if utility {
        tags.push("Utility Land");
    }
    if tags.is_empty() {
        tags.push("Mana Base");
    }
    tags.into_iter().map(str::to_string).collect()
}

/// Cards that end the game on their own or say they win it.
fn wins_games(card: &Card) -> bool {
    let oracle = card.oracle_text.to_ascii_lowercase();
    oracle.contains("you win the game")
        || oracle.contains("loses the game")
        || oracle.contains("each opponent loses") && !oracle.contains("each opponent loses 1 life")
        || oracle.contains("additional combat phase")
        || oracle.contains("extra turn")
}

/// Competitive (cEDH / cPDH) staples by what they do: fast mana (nonland,
/// noncreature, one mana or less, makes mana), tutors at two mana or less,
/// and interaction that's free or costs one (Force of Will, Fierce
/// Guardianship, Swan Song). Cards seen in most cached competitive lists are
/// added in `auto_tag`.
fn competitive_card(card: &Card, roles: &CardRoles) -> bool {
    let oracle = card.oracle_text.to_ascii_lowercase();
    let ty = card.type_line.to_ascii_lowercase();
    let land = ty.contains("land");
    let makes_mana = oracle.contains("add {") || oracle.contains("add one mana") || oracle.contains("add three mana");
    let fast_mana = !land && !ty.contains("creature") && card.cmc <= 1.0 && makes_mana;
    let cheap_tutor = roles.tutor && card.cmc <= 2.0;
    let interaction = roles.counter || roles.removal || roles.protection;
    let free = oracle.contains("rather than pay this spell's mana cost")
        || oracle.contains("without paying its mana cost") && oracle.contains("if you control a commander")
        || card.mana_cost.contains("/P}");
    let cheap_interaction = interaction && (free || card.cmc <= 1.0 && (roles.counter || ty.contains("instant")));
    fast_mana || cheap_tutor || cheap_interaction
}

/// One deck in the Library list.
#[derive(Debug, Clone, Serialize)]
pub struct DeckSummary {
    pub name: String,
    pub commanders: Vec<String>,
    pub identity: String,
    pub cards: u32,
    pub image: String,
    pub modified_ms: u128,
    pub has_plan: bool,
    pub price_usd: f64,
    pub format: String,
}

/// Primary card type used for grouping, Moxfield-style.
pub fn card_kind(type_line: &str) -> &'static str {
    let front = type_line.split("//").next().unwrap_or(type_line).to_ascii_lowercase();
    if front.contains("creature") {
        "Creature"
    } else if front.contains("planeswalker") {
        "Planeswalker"
    } else if front.contains("battle") {
        "Battle"
    } else if front.contains("instant") {
        "Instant"
    } else if front.contains("sorcery") {
        "Sorcery"
    } else if front.contains("land") {
        "Land"
    } else if front.contains("artifact") {
        "Artifact"
    } else if front.contains("enchantment") {
        "Enchantment"
    } else {
        "Other"
    }
}

impl Engine {
    /// Create the engine with `root` as the data directory (decks, card
    /// database, exports, settings).
    /// Phones (Android and iPhone): no Forge/Java, no MPC Autofill browser,
    /// decks kept in the app's own storage.
    pub fn is_mobile(&self) -> bool {
        matches!(self.platform.as_str(), "android" | "ios")
    }

    pub fn new(root: impl Into<PathBuf>, platform: &str) -> Result<Arc<Self>> {
        let root = root.into();
        fs::create_dir_all(&root).with_context(|| format!("Could not create {}", root.display()))?;
        std::env::set_current_dir(&root)
            .with_context(|| format!("Could not enter {}", root.display()))?;
        for dir in [DECKS_DIR, "./data", "./data/images", EXPORTS_DIR] {
            fs::create_dir_all(dir)?;
        }
        // Research saved by older versions (see storage::clear_research).
        crate::storage::clear_research();

        let db = CardDb::open(DB_PATH)?;
        // Commander legality house rules (new Secret Lair cards, Rule 0).
        if !db.legality_current(allow_rule0()) {
            let _ = db.apply_legality(allow_rule0());
        }
        // Started after an update: the downloaded APK / installer has done
        // its job, so delete it.
        let freed = crate::updater::clean_installed_downloads(platform);
        if freed > 0 {
            crate::logging::record("updater", format!("Removed {:.1} MB of installed update downloads", freed as f64 / 1e6));
        }

        Ok(Arc::new(Self {
            root,
            platform: platform.to_string(),
            db: Mutex::new(db),
            summaries: Mutex::new(HashMap::new()),
            jobs: Arc::new(Jobs::default()),
            mpc_orders: Mutex::new(HashMap::new()),
            ai_runtime: Mutex::new(None),
            lan_host: Mutex::new(None),
            table: Mutex::new(None),
            sync_host: Mutex::new(None),
            scan_names: Mutex::new(None),
        }))
    }

    /// The data folder this engine opened.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Stop the local AI (called when the app closes).
    pub fn shutdown(&self) {
        if let Some(runtime) = self.ai_runtime.lock().unwrap().as_mut() {
            runtime.shutdown();
        }
    }

    /// Dispatch one API command.
    pub fn call(self: &Arc<Self>, cmd: &str, args: Value) -> Result<Value> {
        let a = &args;
        match cmd {
            // --- app ----------------------------------------------------------
            "status" => self.status(),
            "settings_get" => Ok(read_settings()),
            "settings_set" => self.settings_set(a),
            "legality_summary" => to_value(self.apply_legality()?),

            // --- jobs ---------------------------------------------------------
            "job" => {
                let id: u64 = arg(a, "id")?;
                to_value(self.jobs.get(id).ok_or_else(|| anyhow!("Unknown job {id}"))?)
            }
            "jobs" => to_value(self.jobs.list()),

            // --- card data ------------------------------------------------------
            "update_cards" => Ok(json!({ "job": self.start_update_cards() })),
            "update_check" => to_value(crate::updater::check(&self.platform, opt(a, "force").unwrap_or(false))?),
            "update_install" => {
                let platform = self.platform.clone();
                Ok(json!({ "job": self.jobs.spawn("update_install", "", move |job| {
                    job.progress(1, "Updating", "");
                    let outcome = crate::updater::install(&platform, |pct, detail| job.progress(pct, "Updating", detail))?;
                    to_value(outcome)
                }) }))
            }
            "import_cards_file" => {
                let path: String = arg(a, "path")?;
                let engine = self.clone();
                Ok(json!({ "job": self.jobs.spawn("update_cards", "", move |job| {
                    job.progress(10, "Importing card file", path.clone());
                    let mut db = CardDb::open(DB_PATH)?;
                    let count = db.import_file(Path::new(&path))?;
                    *engine.db.lock().unwrap() = CardDb::open(DB_PATH)?;
                    engine.apply_legality()?;
                    Ok(json!({ "cards": count }))
                }) }))
            }
            "card" => self.card(&arg::<String>(a, "name")?),
            "search_cards" => self.search_cards(&arg::<String>(a, "query")?, opt(a, "limit").unwrap_or(20)),
            "scryfall_search" => self.scryfall_search(a),
            "commander_suggestions" => self.commander_suggestions(&arg::<String>(a, "query")?, &opt::<String>(a, "format").unwrap_or_default()),
            "deep_search" => self.deep_search_cards(a),
            "formats" => Ok(formats_json()),

            // --- deck library --------------------------------------------------
            "list_decks" => self.list_decks(),
            "deck" => self.deck(&arg::<String>(a, "name")?),
            "deck_text" => {
                let deck = self.load(&arg::<String>(a, "name")?)?;
                Ok(json!({ "text": deck_to_text(&deck) }))
            }
            "set_target_bracket" => self.set_target_bracket(&arg::<String>(a, "name")?, opt(a, "bracket")),
            "save_deck_text" => self.save_deck_text(&arg::<String>(a, "name")?, &arg::<String>(a, "text")?, opt(a, "overwrite").unwrap_or(false)),
            "import_url" => Ok(json!({ "job": self.start_import_url(arg(a, "url")?, opt(a, "name")) })),
            "precons" => to_value(crate::precons::list()?),
            "import_precon" => Ok(json!({ "job": self.start_import_precon(arg(a, "file")?, opt(a, "name")) })),
            "delete_deck" => self.delete_deck(&arg::<String>(a, "name")?),
            "rename_deck" => self.rename_deck(&arg::<String>(a, "name")?, &arg::<String>(a, "new_name")?),
            "duplicate_deck" => self.duplicate_deck(&arg::<String>(a, "name")?, &arg::<String>(a, "new_name")?),
            "edit_deck" => self.edit_deck(&arg::<String>(a, "name")?, a),
            "edit_deck_bulk" => self.edit_deck_bulk(&arg::<String>(a, "name")?, a),
            "auto_tag" => self.auto_tag(&arg::<String>(a, "name")?),
            "storage" => to_value(crate::storage::report()),
            "storage_clean" => self.storage_clean(&opt::<Vec<String>>(a, "ids").unwrap_or_default(), opt(a, "compact").unwrap_or(false)),
            "set_commanders" => self.set_commanders(
                &arg::<String>(a, "name")?,
                &arg::<Vec<String>>(a, "commanders")?,
                &opt::<String>(a, "old_to").unwrap_or_else(|| "main".into()),
            ),
            "apply_suggestion" => self.apply_suggestion(&arg::<String>(a, "name")?, opt(a, "cut"), opt(a, "add")),
            "printings" => to_value(crate::printings::printings_with(
                &self.canonical(&arg::<String>(a, "card")?),
                opt(a, "refresh").unwrap_or(false),
            )?),
            "set_printing" => self.set_printing(&arg::<String>(a, "name")?, a),

            // --- history ------------------------------------------------------
            "versions" => self.versions(&arg::<String>(a, "name")?),
            "version_text" => Ok(json!({ "text": versions::text(&arg::<String>(a, "name")?, arg(a, "id")?)? })),
            "restore_version" => self.restore_version(&arg::<String>(a, "name")?, arg(a, "id")?),

            // --- sharing --------------------------------------------------------
            "share" => self.share(&arg::<String>(a, "name")?, opt(a, "extras").unwrap_or(false)),
            "share_preview" => {
                let (name, text) = share::decode(&arg::<String>(a, "code")?)?;
                let deck = parse_deck_text(&name, &text)?;
                Ok(json!({
                    "name": name,
                    "commanders": deck.commanders.iter().map(|e| e.name.clone()).collect::<Vec<_>>(),
                    "cards": deck.commanders.iter().chain(deck.main.iter()).map(|e| e.quantity).sum::<u32>(),
                }))
            }
            "import_share" => self.import_share(&arg::<String>(a, "code")?, opt(a, "name")),

            // --- improvement --------------------------------------------------
            "guide" => self.guide(&arg::<String>(a, "name")?),
            "recommendations" => Ok(json!({ "job": self.start_recommendations(arg(a, "name")?) })),
            "popular_commanders" => self.popular_commanders(
                opt(a, "format").unwrap_or_default(),
                opt(a, "period").unwrap_or_default(),
                opt(a, "words").unwrap_or_default(),
                opt(a, "colors").unwrap_or_default(),
                opt(a, "exact").unwrap_or(false),
            ),
            "wizard" => Ok(json!({ "job": self.start_wizard(
                arg(a, "name")?,
                opt(a, "weights").unwrap_or_default(),
                opt::<f64>(a, "budget").filter(|b| b.is_finite() && *b > 0.0),
                opt(a, "bracket"),
                opt(a, "max_swaps").unwrap_or(10),
            ) })),
            "apply_swaps" => self.apply_swaps(&arg::<String>(a, "name")?, &arg::<Vec<(String, String)>>(a, "swaps")?),
            "upgrade" => Ok(json!({ "job": self.start_upgrade(
                arg(a, "name")?,
                opt(a, "bracket").unwrap_or(3),
                opt::<String>(a, "direction").filter(|d| !d.trim().is_empty()),
            )? })),
            "win_speed" => Ok(json!({ "job": self.start_win_speed(arg(a, "name")?) })),

            // --- game tracker -------------------------------------------------
            "games" => Ok(read_games()),
            // --- collection ---------------------------------------------------
            "collection" => self.collection_view(),
            "collection_add" => {
                let card: crate::collection::NewCard = arg(a, "card")?;
                self.edit_collection(|c| c.add(card).map(|_| ()))
            }
            "collection_update" => {
                let id: String = arg(a, "id")?;
                let patch = args.get("patch").cloned().unwrap_or(Value::Null);
                self.edit_collection(|c| c.update(&id, &patch))
            }
            "collection_remove" => {
                let id: String = arg(a, "id")?;
                self.edit_collection(|c| c.remove(&id))
            }
            "folder_create" => {
                let name: String = arg(a, "name")?;
                let color: String = opt(a, "color").unwrap_or_default();
                self.edit_collection(|c| c.add_folder(&name, &color).map(|_| ()))
            }
            "folder_update" => {
                let id: String = arg(a, "id")?;
                let name: Option<String> = opt(a, "name");
                let color: Option<String> = opt(a, "color");
                self.edit_collection(|c| c.update_folder(&id, name.as_deref(), color.as_deref()))
            }
            "folder_delete" => {
                let id: String = arg(a, "id")?;
                let move_to: Option<String> = opt(a, "move_to");
                self.edit_collection(|c| c.delete_folder(&id, move_to))
            }
            "collection_identify" => self.collection_identify(a),
            "collection_sync_start" => self.collection_sync_start(),
            "collection_sync_poll" => self.collection_sync_poll(),
            "collection_sync_stop" => {
                self.sync_host.lock().unwrap().take();
                Ok(json!({ "stopped": true }))
            }
            "collection_sync_join" => self.collection_sync_join(&arg::<String>(a, "link")?, &opt::<String>(a, "device").unwrap_or_else(|| "device".into())),

            "variant_cards" => {
                let db = self.db.lock().unwrap();
                let cards = db.variant_cards(&arg::<String>(a, "kind")?)?;
                Ok(Value::Array(
                    cards
                        .into_iter()
                        .map(|c| json!({ "name": c.name, "type_line": c.type_line, "oracle_text": c.oracle_text, "image_uri": c.image_uri }))
                        .collect(),
                ))
            }

            // --- table link: other phones join this game over the network ------
            "lan_host_start" => {
                let mut host = self.lan_host.lock().unwrap();
                if host.is_none() {
                    *host = Some(crate::lan::Host::start()?);
                }
                let info = host.as_ref().unwrap().info();
                let svg = share::qr_svg(info["link"].as_str().unwrap_or_default()).ok();
                Ok(json!({ "info": info, "svg": svg }))
            }
            "lan_host_stop" => {
                self.lan_host.lock().unwrap().take();
                Ok(json!({ "stopped": true }))
            }
            "lan_host_sync" => {
                let host = self.lan_host.lock().unwrap();
                let host = host.as_ref().ok_or_else(|| anyhow!("The table isn't being shared."))?;
                if let (Some(version), Some(state)) = (opt::<u64>(a, "version"), args.get("state").filter(|v| !v.is_null())) {
                    host.publish(version, state.clone());
                }
                Ok(json!({ "messages": host.take(), "guests": host.guests() }))
            }
            "lan_join" => {
                let (addr, token) = crate::lan::connect(&arg::<String>(a, "link")?)?;
                Ok(json!({ "addr": addr, "token": token }))
            }
            "lan_fetch" => crate::lan::fetch(
                &arg::<String>(a, "addr")?,
                &arg::<String>(a, "token")?,
                &arg::<String>(a, "guest")?,
                opt(a, "since").unwrap_or(0),
            ),
            "lan_send" => {
                crate::lan::send(
                    &arg::<String>(a, "addr")?,
                    &arg::<String>(a, "token")?,
                    &arg::<String>(a, "guest")?,
                    &args.get("msg").cloned().unwrap_or(Value::Null),
                )?;
                Ok(json!({ "ok": true }))
            }
            "game_record" => {
                let mut games = read_games();
                let mut record = args.get("game").cloned().ok_or_else(|| anyhow!("Missing game"))?;
                record["id"] = json!(chrono::Utc::now().timestamp_millis());
                if let Some(list) = games.as_array_mut() {
                    list.insert(0, record);
                    list.truncate(1000);
                }
                fs::write(GAMES_PATH, serde_json::to_string(&games)?)?;
                Ok(json!({ "saved": true }))
            }
            "game_delete" => {
                let id: i64 = arg(a, "id")?;
                let mut games = read_games();
                if let Some(list) = games.as_array_mut() {
                    list.retain(|g| g.get("id").and_then(Value::as_i64) != Some(id));
                }
                fs::write(GAMES_PATH, serde_json::to_string(&games)?)?;
                Ok(games)
            }

            // --- analysis ---------------------------------------------------------
            "analyze" => self.analyze(&arg::<String>(a, "name")?),
            // Forge (forge.rs): real games with a full rules engine.
            "forge_status" => to_value(self.forge_status()),
            "forge_install" => Ok(json!({ "job": self.start_forge_install(opt(a, "update").unwrap_or(false))? })),
            "forge_update_check" => {
                if self.is_mobile() {
                    return Ok(Value::Null);
                }
                let settings = read_settings();
                to_value(crate::forge::update_info(settings.get("forge_path").and_then(Value::as_str)))
            }
            "forge_test" => Ok(json!({ "job": self.start_forge_test(
                arg(a, "name")?,
                opt(a, "opponents").unwrap_or_default(),
                opt(a, "generate").unwrap_or(0),
                opt(a, "bracket").unwrap_or(3),
                opt(a, "games").unwrap_or(3),
                opt(a, "clock").unwrap_or(600),
            )? })),
            "forge_tests" => self.forge_tests(&arg::<String>(a, "name")?),
            "forge_play" => self.forge_play(&arg::<String>(a, "name")?, opt(a, "opponents").unwrap_or_default()),
            // The game table: Commander games in the app, Forge as rules engine (table.rs).
            "table_new" => self.table_new(arg(a, "deck")?, opt(a, "opponents").unwrap_or_default()),
            "table_add" => {
                let seat = self.table_seat(opt(a, "kind").unwrap_or_else(|| "ai".into()), opt(a, "deck"))?;
                self.current_table()?.add_seat(seat)?;
                Ok(json!({ "ok": true }))
            }
            "table_set" => {
                let seat = self.table_seat(opt(a, "kind").unwrap_or_else(|| "ai".into()), opt(a, "deck"))?;
                self.current_table()?.set_seat(arg(a, "index")?, seat)?;
                Ok(json!({ "ok": true }))
            }
            "table_remove" => {
                self.current_table()?.remove_seat(arg(a, "index")?)?;
                Ok(json!({ "ok": true }))
            }
            "table_generate" => Ok(json!({ "job": self.start_table_generate(opt(a, "bracket").unwrap_or(3), opt(a, "index"))? })),
            "table_online" => self.current_table()?.open_online(),
            "table_start" => {
                let setup = self.forge_ready()?;
                let settings = read_settings();
                let bridge = crate::table::bridge_jar(settings.get("forge_bridge").and_then(Value::as_str))?;
                self.current_table()?.start(&setup, bridge, args.get("stops").cloned())?;
                Ok(json!({ "ok": true, "warning": crate::table::version_warning(&setup) }))
            }
            "table_view" => {
                let table = self.table.lock().unwrap().clone();
                match table {
                    Some(t) => Ok(t.view(0, opt(a, "since").unwrap_or(0), Duration::from_millis(opt::<u64>(a, "wait").unwrap_or(0).min(15_000)))),
                    None => Ok(Value::Null),
                }
            }
            "table_act" => {
                self.current_table()?.act(0, &arg::<String>(a, "kind")?, opt(a, "id"))?;
                Ok(json!({ "ok": true }))
            }
            "table_reply" => {
                self.current_table()?.reply(0, arg(a, "id")?, args.get("value").cloned().unwrap_or(Value::Null))?;
                Ok(json!({ "ok": true }))
            }
            "table_stops" => {
                self.current_table()?.stops(0, opt(a, "own").unwrap_or_default(), opt(a, "others").unwrap_or_default())?;
                Ok(json!({ "ok": true }))
            }
            "table_log" => to_value(self.current_table()?.log()),
            "table_close" => {
                if let Some(t) = self.table.lock().unwrap().take() {
                    t.stop();
                }
                Ok(json!({ "ok": true }))
            }
            // Joining a friend's table: the deck in Forge's format to send with the join.
            "table_deck" => {
                let name: String = arg(a, "deck")?;
                let deck = self.load(&name)?;
                let db = self.db.lock().unwrap();
                Ok(json!({
                    "deck": name,
                    "commander": deck.commanders.first().map(|c| c.name.clone()),
                    "dck": crate::forge::to_dck(&deck, &name, &db),
                }))
            }
            "card_images" => {
                let names: Vec<String> = arg(a, "names")?;
                let db = self.db.lock().unwrap();
                let mut out = serde_json::Map::new();
                for n in names.into_iter().take(400) {
                    let front = n.split(" // ").next().unwrap_or(&n).to_string();
                    if let Ok(Some(c)) = db.get_card(&n).or_else(|_| db.get_card(&front)) {
                        out.insert(n, json!(c.image_uri));
                    } else if let Ok(Some(c)) = db.get_card(&front) {
                        out.insert(n, json!(c.image_uri));
                    }
                }
                Ok(Value::Object(out))
            }
            "forge_lobby" => self.forge_lobby(opt(a, "name"), opt(a, "host").unwrap_or(true)),
            "simulate" => self.simulate(&arg::<String>(a, "name")?, opt(a, "runs").unwrap_or(50_000)),
            "combos" => Ok(json!({ "job": self.start_combos(arg(a, "name")?) })),
            "legal_combos" => Ok(json!({ "job": self.start_legal_combos(arg(a, "name")?, opt(a, "bracket")) })),
            "history" => {
                let path = self.deck_path(&arg::<String>(a, "name")?)?;
                Ok(json!({ "lines": render_history_lines(&path) }))
            }

            // --- sources ----------------------------------------------------------
            "sources" => self.sources(&arg::<String>(a, "name")?),
            "add_reference" => Ok(json!({ "job": self.start_add_reference(arg(a, "name")?, arg(a, "url")?) })),
            "remove_reference" => self.remove_reference(&arg::<String>(a, "name")?, &arg::<String>(a, "url")?),

            // --- generation -------------------------------------------------------
            "archetypes" => Ok(json!({ "archetypes": crate::archetype::catalog() })),
            "generation_themes" => self.generation_themes(
                &opt::<String>(a, "commander").unwrap_or_default(),
                &opt::<String>(a, "format").unwrap_or_default(),
                opt::<bool>(a, "ai").unwrap_or(false),
            ),
            "generate" => Ok(json!({ "job": self.start_generate(
                opt(a, "commander").unwrap_or_default(),
                opt(a, "theme").unwrap_or_default(),
                opt(a, "bracket").unwrap_or(3),
                GenerationOptions {
                    format: Format::parse(&opt::<String>(a, "format").unwrap_or_default()),
                    deep_search: opt(a, "deep_search").unwrap_or(false),
                    budget: crate::budget::Budget::new(opt(a, "budget_total"), opt(a, "budget_card")),
                    ai_assist: opt(a, "ai_assist").unwrap_or(false),
                    // Settings → Deck generation, unless the request names one.
                    engine: crate::deep_generation::GenerationEngine::parse(
                        &opt::<String>(a, "engine")
                            .unwrap_or_else(|| read_settings().get("generation").and_then(Value::as_str).unwrap_or_default().to_string()),
                    ),
                    requests: opt(a, "requests").unwrap_or_default(),
                    unique: opt(a, "unique").unwrap_or(false),
                    land_price_cap: opt::<f64>(a, "land_price_cap").filter(|p| p.is_finite() && *p > 0.0),
                },
                opt(a, "colors").unwrap_or_default(),
                WizardBuild {
                    name: opt::<String>(a, "name").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()),
                    no_game_changers: opt(a, "no_game_changers").unwrap_or(false),
                    tune: opt(a, "tune"),
                },
            )? })),
            "set_format" => self.set_format(&arg::<String>(a, "name")?, &arg::<String>(a, "format")?),

            // --- exports ----------------------------------------------------------
            "export_moxfield" => self.export_moxfield(&arg::<String>(a, "name")?),
            "export_archidekt" => {
                let name: String = arg(a, "name")?;
                let deck = self.load(&name)?;
                let text = crate::tts::deck_to_archidekt_text(&deck, &self.db.lock().unwrap());
                let path = PathBuf::from(EXPORTS_DIR).join(format!("{}.archidekt.txt", safe_deck_filename(&name)));
                fs::write(&path, &text)?;
                Ok(json!({ "text": text, "path": self.root.join(&path).display().to_string() }))
            }
            "export_tts" => self.export_tts(&arg::<String>(a, "name")?),
            "export_arena" => {
                let name: String = arg(a, "name")?;
                let deck = self.load(&name)?;
                let db = self.db.lock().unwrap();
                let (text, not_on_arena) = deck_to_arena_text(&deck, &db);
                let path = PathBuf::from(EXPORTS_DIR).join(format!("{}.arena.txt", safe_deck_filename(&name)));
                fs::write(&path, &text)?;
                Ok(json!({
                    "text": text,
                    "path": self.root.join(&path).display().to_string(),
                    "not_on_arena": not_on_arena,
                    "arena_data": db.has_arena_data(),
                }))
            }

            // --- MPC ----------------------------------------------------------------
            "mpc_config" => to_value(MpcConfig::load_or_create()),
            "mpc_config_set" => self.mpc_config_set(a),
            "mpc_order" => self.mpc_order(&arg::<String>(a, "name")?, opt(a, "rebuild").unwrap_or(false)),
            "mpc_search" => Ok(json!({ "job": self.start_mpc_search(arg(a, "name")?)? })),
            "mpc_select" => self.mpc_select(&arg::<String>(a, "name")?, arg(a, "index")?, opt(a, "back").unwrap_or(false), arg(a, "selected")?),
            "mpc_export" => Ok(json!({ "job": self.start_mpc_export(arg(a, "name")?) })),
            "mpc_autofill_status" => Ok(json!({
                "supported": crate::mpc_autofill::supported() && !self.is_mobile(),
                "installed": crate::mpc_autofill::installed_executable().is_some(),
                "version": crate::mpc_autofill::TOOL_VERSION,
                "sites": crate::mpc_autofill::SITES,
                "browsers": crate::mpc_autofill::BROWSERS,
            })),
            "mpc_autofill" => Ok(json!({ "job": self.start_mpc_autofill(arg(a, "name")?) })),
            "mpc_more" => self.mpc_more(&arg::<String>(a, "name")?, arg(a, "index")?, opt(a, "back").unwrap_or(false)),

            // --- AI -----------------------------------------------------------------
            "ai_status" => self.ai_status(),
            "ai_config_set" => self.ai_config_set(a),
            "ai_start" => Ok(json!({ "job": self.start_ai_runtime() })),
            "ai_test" => crate::ai::test_connection(),
            "ai_api_models" => {
                let config = AiConfig::load_or_create();
                let base = opt::<String>(a, "api_base_url").unwrap_or(config.api_base_url);
                let key = opt::<String>(a, "api_key").filter(|k| !k.is_empty()).unwrap_or(config.api_key);
                Ok(json!({ "models": crate::ai::list_api_models(&base, &key)? }))
            }
            "ai_model_download" => Ok(json!({ "job": self.start_model_download(arg(a, "model")?)? })),
            "ai_model_delete" => {
                let id: String = arg(a, "model")?;
                let preset = crate::local_llm::preset(&id).ok_or_else(|| anyhow!("Unknown model {id}"))?;
                if let Some(mut runtime) = self.ai_runtime.lock().unwrap().take() {
                    runtime.shutdown();
                }
                crate::local_llm::delete(preset)?;
                self.ai_status()
            }
            "ai_stop" => {
                if let Some(mut runtime) = self.ai_runtime.lock().unwrap().take() {
                    runtime.shutdown();
                }
                self.ai_status()
            }
            "agent_state" => self.agent_state(&arg::<String>(a, "name")?),
            "agent_run" => Ok(json!({ "job": self.start_agent(a)? })),
            "highlander_rebuild" => Ok(json!({ "job": self.start_highlander_rebuild(arg(a, "name")?, opt(a, "power").unwrap_or(3), opt(a, "message").unwrap_or_default()) })),
            "agent_chat" => Ok(json!({ "job": self.start_chat(arg(a, "name")?, arg(a, "message")?)? })),
            "agent_chat_clear" => self.chat_clear(&arg::<String>(a, "name")?),
            "agent_save" => self.agent_save(&arg::<String>(a, "name")?, opt(a, "iteration")),

            other => bail!("Unknown command '{other}'"),
        }
    }

    // -----------------------------------------------------------------------
    // App
    // -----------------------------------------------------------------------

    /// App status for the header and first-run checks: version, build,
    /// platform, card database size, whether format data is present, decks,
    /// whether AI is running.
    fn status(&self) -> Result<Value> {
        let cards = self.db.lock().unwrap().card_count().unwrap_or(0);
        let decks = load_deck_files(DECKS_DIR).map(|d| d.len()).unwrap_or(0);
        Ok(json!({
            "version": crate::VERSION,
            "build": crate::updater::current_build(),
            "format_data_ready": self.db.lock().unwrap().has_format_data(),
            "platform": self.platform,
            "os": std::env::consts::OS,
            // Linux desktop: the renderer the app started with (Settings → Graphics).
            "graphics": std::env::var("COMMANDERLAB_GRAPHICS").ok(),
            "data_dir": self.root.display().to_string(),
            "cards": cards,
            "card_data_ready": cards > 1000,
            "decks": decks,
            "ai_running": self.ai_runtime.lock().unwrap().is_some(),
        }))
    }

    /// Merge a settings patch into `data/ui_settings.json` (theme, currency,
    /// deck generation engine…) and return all settings.
    fn settings_set(&self, args: &Value) -> Result<Value> {
        let mut settings = read_settings();
        if let (Some(target), Some(patch)) = (settings.as_object_mut(), args.get("settings").and_then(Value::as_object)) {
            for (k, v) in patch {
                target.insert(k.clone(), v.clone());
            }
        }
        fs::write(SETTINGS_PATH, serde_json::to_string_pretty(&settings)?)?;
        if args.get("settings").and_then(|p| p.get("allow_rule0")).is_some() {
            self.apply_legality()?;
        }
        Ok(settings)
    }

    /// Re-run the Commander legality rules (after new card data, or when
    /// "Allow rule 0 cards" changes).
    fn apply_legality(&self) -> Result<crate::data::LegalitySummary> {
        // New card data: the scan name list is rebuilt on next use.
        self.scan_names.lock().unwrap().take();
        self.summaries.lock().unwrap().clear();
        self.db.lock().unwrap().apply_legality(allow_rule0())
    }

    // -----------------------------------------------------------------------
    // Collection (kept on this device; synced phone to phone)
    // -----------------------------------------------------------------------

    /// The collection with each card's art, type, colors and price.
    fn collection_view(&self) -> Result<Value> {
        let c = crate::collection::load();
        let db = self.db.lock().unwrap();
        let mut value = 0.0;
        let mut count = 0u32;
        let entries: Vec<Value> = c
            .entries
            .iter()
            .map(|e| {
                let card = db.get_card(&e.name).ok().flatten();
                let price = card.as_ref().and_then(|k| if e.foil { k.price_usd_foil.or(k.price_usd) } else { k.price_usd });
                value += price.unwrap_or(0.0) * e.qty as f64;
                count += e.qty;
                // A specific printing's art straight from Scryfall.
                let image = match (&e.set_code, &e.collector_number) {
                    (Some(set), Some(num)) => format!(
                        "https://api.scryfall.com/cards/{}/{}?format=image&version=normal",
                        set.to_ascii_lowercase(),
                        urlencoding::encode(num)
                    ),
                    _ => card.as_ref().map(|k| k.image_uri.clone()).unwrap_or_default(),
                };
                let mut v = serde_json::to_value(e).unwrap_or(Value::Null);
                v["image"] = json!(image);
                v["type_line"] = json!(card.as_ref().map(|k| k.type_line.clone()).unwrap_or_default());
                v["colors"] = json!(card.as_ref().map(|k| k.color_identity.clone()).unwrap_or_default());
                v["cmc"] = json!(card.as_ref().map(|k| k.cmc).unwrap_or(0.0));
                v["price"] = json!(price);
                v["known"] = json!(card.is_some());
                v
            })
            .collect();
        Ok(json!({
            "entries": entries,
            "folders": c.folders,
            "cards": count,
            "value": (value * 100.0).round() / 100.0,
        }))
    }

    fn edit_collection(&self, f: impl FnOnce(&mut crate::collection::Collection) -> Result<()>) -> Result<Value> {
        let mut c = crate::collection::load();
        f(&mut c)?;
        crate::collection::save(&c)?;
        self.republish_collection(&c);
        self.collection_view()
    }

    /// Match OCR text from the camera to a card (and printing, if the
    /// bottom-left collector line was readable and Scryfall answers).
    fn collection_identify(&self, a: &Value) -> Result<Value> {
        let text: String = opt(a, "text").unwrap_or_default();
        let bottom: String = opt(a, "bottom").unwrap_or_default();
        let names = {
            let mut cache = self.scan_names.lock().unwrap();
            if cache.is_none() {
                let list = self.db.lock().unwrap().scan_names()?;
                *cache = Some(Arc::new(list.into_iter().map(|n| (crate::collection::normalize(&n), n)).collect()));
            }
            cache.as_ref().unwrap().clone()
        };
        let matches = crate::collection::identify(&text, &names);
        // The printing, when the corner is readable: Scryfall knows which
        // card that set and number is (and that beats a blurry title).
        let mut printing = Value::Null;
        if let Some((set, num)) = crate::collection::read_collector_line(&bottom) {
            if let Ok(client) = reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(4))
                .user_agent(concat!("CommanderLab/", env!("CARGO_PKG_VERSION")))
                .build()
            {
                let url = format!("https://api.scryfall.com/cards/{}/{}", set.to_ascii_lowercase(), num);
                if let Ok(card) = client.get(url).send().and_then(|r| r.error_for_status()).and_then(|r| r.json::<Value>()) {
                    let name = card.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                    let title_agrees = matches.is_empty() || matches.iter().any(|m| m.name.eq_ignore_ascii_case(&name));
                    if !name.is_empty() && title_agrees {
                        printing = json!({
                            "name": name,
                            "set_code": set,
                            "collector_number": num,
                            "set_name": card.get("set_name"),
                            "image": card.get("image_uris").and_then(|u| u.get("normal"))
                                .or_else(|| card.pointer("/card_faces/0/image_uris/normal")),
                        });
                    }
                }
            }
        }
        Ok(json!({ "matches": matches, "printing": printing }))
    }

    /// Show this device's collection to another one (sync QR code).
    fn collection_sync_start(&self) -> Result<Value> {
        let mut slot = self.sync_host.lock().unwrap();
        if slot.is_none() {
            let host = crate::lan::Host::start()?;
            let c = crate::collection::load();
            host.publish(1, serde_json::to_value(&c)?);
            *slot = Some((host, 1));
        }
        let info = slot.as_ref().unwrap().0.info_for("collection/sync");
        let svg = share::qr_svg(info["link"].as_str().unwrap_or_default()).ok();
        Ok(json!({ "info": info, "svg": svg }))
    }

    /// Take what other devices sent, merge it, publish the result.
    fn collection_sync_poll(&self) -> Result<Value> {
        let messages = {
            let slot = self.sync_host.lock().unwrap();
            let (host, _) = slot.as_ref().ok_or_else(|| anyhow!("Sync isn't running."))?;
            host.take()
        };
        let mut reports = Vec::new();
        for m in messages {
            if m.get("kind").and_then(Value::as_str) != Some("collection") {
                continue;
            }
            let Ok(theirs) = serde_json::from_value::<crate::collection::Collection>(m["data"].clone()) else { continue };
            let mut mine = crate::collection::load();
            let report = crate::collection::merge(&mut mine, &theirs);
            crate::collection::save(&mine)?;
            self.republish_collection(&mine);
            reports.push(json!({ "from": m.get("name"), "report": report }));
        }
        let guests = self.sync_host.lock().unwrap().as_ref().map(|(h, _)| h.guests()).unwrap_or_default();
        Ok(json!({ "merged": reports, "devices": guests }))
    }

    fn republish_collection(&self, c: &crate::collection::Collection) {
        if let Some((host, version)) = self.sync_host.lock().unwrap().as_mut() {
            *version += 1;
            host.publish(*version, serde_json::to_value(c).unwrap_or(Value::Null));
        }
    }

    /// Scan another device's sync QR code: get its collection, merge it
    /// here, send the merged one back so both end the same.
    fn collection_sync_join(&self, link: &str, device: &str) -> Result<Value> {
        let (addr, token) = crate::lan::connect(link)?;
        let got = crate::lan::fetch(&addr, &token, device, 0)?;
        let theirs: crate::collection::Collection = serde_json::from_value(got["state"].clone())
            .map_err(|_| anyhow!("The other device didn't send a collection. Scan its Collection → Sync code."))?;
        let mut mine = crate::collection::load();
        let report = crate::collection::merge(&mut mine, &theirs);
        crate::collection::save(&mine)?;
        crate::lan::send(&addr, &token, device, &json!({ "kind": "collection", "name": device, "data": mine }))?;
        Ok(json!({ "report": report, "cards": mine.entries.iter().map(|e| e.qty).sum::<u32>() }))
    }

    // -----------------------------------------------------------------------
    // Card data
    // -----------------------------------------------------------------------

    /// Wrap a card with its roles, group and default printing for the UI.
    fn card_view(&self, db: &CardDb, card: Card) -> CardView {
        let printing = db.printing(&card.name).ok().flatten();
        CardView {
            roles: classify_card(&card),
            kind: card_kind(&card.type_line),
            set_code: printing.as_ref().map(|p| p.set_code.clone()),
            collector_number: printing.as_ref().map(|p| p.collector_number.clone()),
            double_faced: printing.map(|p| p.double_faced).unwrap_or(false),
            card,
        }
    }

    /// One card by name (the card sheet).
    fn card(&self, name: &str) -> Result<Value> {
        let db = self.db.lock().unwrap();
        let card = db.get_card(name)?.ok_or_else(|| anyhow!("'{name}' is not in the card database."))?;
        to_value(self.card_view(&db, card))
    }

    /// Name search for add-card boxes (at most 60 results).
    fn search_cards(&self, query: &str, limit: usize) -> Result<Value> {
        let db = self.db.lock().unwrap();
        let cards = db.search_cards(query, limit.clamp(1, 60))?;
        to_value(cards.into_iter().map(|c| self.card_view(&db, c)).collect::<Vec<_>>())
    }

    /// Search Scryfall with its own syntax (what the Scryfall and Moxfield
    /// search boxes accept). Results carry the local card data when we have it.
    fn scryfall_search(&self, a: &Value) -> Result<Value> {
        let q: String = arg(a, "q")?;
        if q.trim().is_empty() {
            bail!("Type a search, for example t:creature o:\"draw a card\" mv<=3");
        }
        let order: String = opt(a, "order").unwrap_or_else(|| "name".into());
        let dir: String = opt(a, "dir").unwrap_or_else(|| "auto".into());
        let unique: String = opt(a, "unique").unwrap_or_else(|| "cards".into());
        let page: u32 = opt(a, "page").unwrap_or(1).max(1);
        // The deck's "fits this deck" filter comes separately, so it can be
        // grouped with the search and dropped where the search overrides it.
        let filter: String = opt(a, "filter").unwrap_or_default();
        let full = crate::scryfall_search::compose(&q, &filter);
        let client = crate::scryfall_search::client()?;
        let nothing = |warning: Option<String>| {
            let suggestions = if page == 1 { crate::scryfall_search::suggestions(&client, &q, &filter) } else { Vec::new() };
            json!({ "total": 0, "has_more": false, "cards": [], "warnings": warning.into_iter().collect::<Vec<_>>(), "query": full, "suggestions": suggestions })
        };
        let body = match crate::scryfall_search::search_page(&client, &full, &order, &dir, &unique, page) {
            Ok(Some(body)) => body,
            Ok(None) => return Ok(nothing(None)),
            // Scryfall rejects searches it can't read ("All of your terms were
            // ignored"): say why, and still offer searches that work.
            Err(err) if !format!("{err}").contains("reach Scryfall") => return Ok(nothing(Some(format!("{err}")))),
            Err(err) => return Err(err),
        };
        let db = self.db.lock().unwrap();
        let face_image = |c: &Value| -> String {
            c.get("image_uris")
                .and_then(|u| u.get("normal"))
                .or_else(|| c.get("card_faces").and_then(|f| f.get(0)).and_then(|f| f.get("image_uris")).and_then(|u| u.get("normal")))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let cards: Vec<Value> = body
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|c| {
                let name = c.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                let local = db.get_card(&name).ok().flatten().map(|card| self.card_view(&db, card));
                let s = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                json!({
                    "name": name,
                    "image": face_image(c),
                    "mana_cost": if s("mana_cost").is_empty() {
                        c.get("card_faces").and_then(|f| f.get(0)).and_then(|f| f.get("mana_cost")).and_then(Value::as_str).unwrap_or_default().to_string()
                    } else { s("mana_cost") },
                    "type_line": s("type_line"),
                    "set": s("set").to_ascii_uppercase(),
                    "set_name": s("set_name"),
                    "collector_number": s("collector_number"),
                    "rarity": s("rarity"),
                    "price_usd": c.get("prices").and_then(|p| p.get("usd")).and_then(Value::as_str),
                    "card": local,
                })
            })
            .collect();
        Ok(json!({
            "total": body.get("total_cards").and_then(Value::as_u64).unwrap_or(cards.len() as u64),
            "has_more": body.get("has_more").and_then(Value::as_bool).unwrap_or(false),
            "warnings": body.get("warnings").cloned().unwrap_or(json!([])),
            "cards": cards,
            "query": full,
        }))
    }

    /// Commander search for Build and "change commander", with Pauper
    /// Commander's own commander rule when the format is PDH.
    fn commander_suggestions(&self, query: &str, format: &str) -> Result<Value> {
        let db = self.db.lock().unwrap();
        let cards = if Format::parse(format) == Format::Pdh {
            if !db.has_format_data() {
                bail!("Update card data (Settings → Update card data) to search Pauper Commander commanders.");
            }
            db.search_pdh_commanders(query, 12)?
        } else if Format::parse(format) == Format::Brawl {
            if !db.has_arena_data() {
                bail!("Update card data (Settings → Update card data) to search MTG Arena commanders.");
            }
            db.search_brawl_commanders(query, 12)?
        } else {
            commander_name_suggestions(query, &db, 12)?
        };
        to_value(cards.into_iter().map(|c| self.card_view(&db, c)).collect::<Vec<_>>())
    }

    /// Settings → Update card data: rebuild the card database from Scryfall's
    /// bulk file in a job, then swap the engine's open database for the new one.
    /// Only one update runs at a time.
    fn start_update_cards(self: &Arc<Self>) -> u64 {
        if let Some(id) = self.jobs.running("update_cards", "") {
            return id;
        }
        let engine = self.clone();
        self.jobs.spawn("update_cards", "", move |job| {
            job.progress(5, "Downloading Scryfall card data", "This takes a minute or two.");
            let mut db = CardDb::open(DB_PATH)?;
            let count = db.update_from_scryfall()?;
            job.progress(95, "Reloading card database", format!("{count} cards"));
            *engine.db.lock().unwrap() = CardDb::open(DB_PATH)?;
            engine.apply_legality()?;
            Ok(json!({ "cards": count }))
        })
    }

    // -----------------------------------------------------------------------
    // Deck library
    // -----------------------------------------------------------------------

    /// Check a deck against its format's construction rules.
    fn format_check(&self, db: &CardDb, deck: &ParsedDeck) -> crate::format::FormatCheck {
        let commanders: Vec<Card> = deck
            .commanders
            .iter()
            .filter_map(|e| db.get_card(&e.name).ok().flatten())
            .collect();
        let identity = crate::commander::combined_identity(&commanders);
        let main: Vec<(u32, Card)> = deck
            .main
            .iter()
            .filter_map(|e| db.get_card(&e.name).ok().flatten().map(|c| (e.quantity, c)))
            .collect();
        let mut check = check_deck(deck.format, &commanders, &main, &identity);
        if deck.format.needs_format_data() && !db.has_format_data() {
            check.problems.insert(0, "Update card data to check this format's rules exactly.".into());
        }
        if deck.format.is_arena() && !db.has_arena_data() {
            check.problems.insert(0, "Update card data to check which cards are on MTG Arena.".into());
        }
        check
    }

    /// Change a deck's format. Going to Canadian Highlander moves the commander
    /// into the deck (no command zone).
    /// Note: going back from Highlander doesn't move a card back to the command
    /// zone; the player picks one with "change commander".
    fn set_format(&self, name: &str, format: &str) -> Result<Value> {
        let mut deck = self.load(name)?;
        let format = Format::parse(format);
        if deck.format == format {
            return self.deck(name);
        }
        if format == Format::Canlander {
            // No command zone: the commander joins the deck.
            let moved = std::mem::take(&mut deck.commanders);
            deck.main.splice(0..0, moved);
        }
        deck.format = format;
        self.save(name, &deck, &format!("Changed format to {}", format.label()))?;
        self.deck(name)
    }

    /// Search every card's rules text for cards that fit themes.
    fn deep_search_cards(&self, a: &Value) -> Result<Value> {
        let db = self.db.lock().unwrap();
        let themes: Vec<String> = match a.get("themes") {
            Some(Value::Array(list)) => list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            _ => crate::archetype::theme_list(&opt::<String>(a, "theme").unwrap_or_default()),
        };
        if themes.is_empty() {
            bail!("Name a play style or card ability to search for.");
        }
        let mut format = Format::parse(&opt::<String>(a, "format").unwrap_or_default());
        let mut identity: Option<String> = opt(a, "identity");
        let mut exclude = std::collections::HashSet::<String>::new();
        if let Some(name) = opt::<String>(a, "deck") {
            let deck = self.load(&name)?;
            format = deck.format;
            let commanders: Vec<Card> = deck.commanders.iter().filter_map(|e| db.get_card(&e.name).ok().flatten()).collect();
            if format.has_commander() && !commanders.is_empty() {
                identity = Some(crate::commander::combined_identity(&commanders));
            } else if identity.is_none() {
                let mut colors = String::new();
                for e in &deck.main {
                    if let Ok(Some(c)) = db.get_card(&e.name) {
                        for ch in c.color_identity.chars() {
                            if !colors.contains(ch) {
                                colors.push(ch);
                            }
                        }
                    }
                }
                identity = Some(colors);
            }
            exclude.extend(
                deck.commanders
                    .iter()
                    .chain(deck.main.iter())
                    .map(|e| db.get_card(&e.name).ok().flatten().map(|c| c.name).unwrap_or_else(|| e.name.clone()).to_lowercase()),
            );
        }
        let limit: usize = opt(a, "limit").unwrap_or(40);
        let finds = deep_search_excluding(&db, &themes, identity.as_deref(), format, limit, &exclude)?;
        let out: Vec<Value> = finds
            .into_iter()
            .filter_map(|f| {
                let card = db.get_card(&f.name).ok().flatten()?;
                Some(json!({ "find": f, "card": self.card_view(&db, card) }))
            })
            .collect();
        Ok(json!({ "themes": themes, "results": out }))
    }

    /// The file behind a deck name.
    /// TODO: lists and parses the whole decks folder on every call, and most
    /// commands call it; with hundreds of decks a name → path index would help.
    fn deck_path(&self, name: &str) -> Result<PathBuf> {
        load_deck_files(DECKS_DIR)?
            .into_iter()
            .find(|d| d.name == name)
            .map(|d| d.path)
            .ok_or_else(|| anyhow!("Deck '{name}' was not found."))
    }

    /// Read a deck by name (its name comes from the file, not the text).
    fn load(&self, name: &str) -> Result<ParsedDeck> {
        let mut deck = parse_deck_file(&self.deck_path(name)?)?;
        deck.name = name.to_string();
        Ok(deck)
    }

    /// Write a deck and record a version with `message`. If the deck has no
    /// history yet, its previous contents are kept as the starting version.
    fn commit(&self, name: &str, path: &Path, deck: &ParsedDeck, message: &str) -> Result<()> {
        if versions::list(name).is_empty() && path.exists() {
            if let Ok(previous) = parse_deck_file(path) {
                let _ = versions::record(name, &previous, "Starting version");
            }
        }
        write_deck_file(path, deck)?;
        let _ = versions::record(name, deck, message);
        self.mpc_orders.lock().unwrap().remove(name);
        Ok(())
    }

    /// Save an existing deck as a new version (see `commit`).
    fn save(&self, name: &str, deck: &ParsedDeck, message: &str) -> Result<()> {
        let path = self.deck_path(name)?;
        self.commit(name, &path, deck, message)
    }

    /// A file-safe name no other deck uses: "Name", else "Name (2)", "(3)"…
    fn unique_name(&self, wanted: &str) -> Result<String> {
        let base = safe_deck_filename(wanted);
        let existing: Vec<String> = load_deck_files(DECKS_DIR)?.into_iter().map(|d| d.name).collect();
        if !existing.iter().any(|n| n.eq_ignore_ascii_case(&base)) {
            return Ok(base);
        }
        for i in 2.. {
            let candidate = format!("{base} ({i})");
            if !existing.iter().any(|n| n.eq_ignore_ascii_case(&candidate)) {
                return Ok(candidate);
            }
        }
        unreachable!()
    }

    /// The Library: every deck with its commanders, colors (commanders' colors,
    /// or the cards' colors for Highlander), card count, cover image, format,
    /// price and last change, newest first.
    /// Note: the cover comment says "priciest nonland card" but the code takes
    /// the first nonland card it finds.
    /// TODO: parses every deck and looks up every card each time the Library
    /// opens; cache summaries by file modification time.
    fn list_decks(&self) -> Result<Value> {
        let db = self.db.lock().unwrap();
        let mut known = self.summaries.lock().unwrap();
        let mut out = Vec::new();
        for file in load_deck_files(DECKS_DIR)? {
            let info = fs::metadata(&file.path).ok();
            let size = info.as_ref().map_or(0, |m| m.len());
            let modified_ms = info
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let has_plan = file.path.with_extension("plan.json").exists();
            if let Some((ms, bytes, summary)) = known.get(&file.path) {
                if *ms == modified_ms && *bytes == size {
                    out.push(DeckSummary { has_plan, ..summary.clone() });
                    continue;
                }
            }
            let Ok(deck) = parse_deck_file(&file.path) else { continue };
            let commanders: Vec<Card> = deck
                .commanders
                .iter()
                .filter_map(|e| db.get_card(&e.name).ok().flatten())
                .collect();
            let mut identity = String::new();
            let mut price = 0.0;
            let mut cover: Option<String> = None;
            let mut main_colors = String::new();
            for entry in deck.commanders.iter().chain(deck.main.iter()) {
                if let Ok(Some(mut card)) = db.get_card(&entry.name) {
                    price_entry(&mut card, entry);
                    price += card.price_usd.unwrap_or(0.0) * entry.quantity as f64;
                    main_colors.push_str(&card.color_identity);
                    // Highlander decks have no commander: show the priciest
                    // nonland card as the cover.
                    if cover.is_none() && !card.type_line.contains("Land") && !card.image_uri.is_empty() {
                        cover = Some(card.image_uri.clone());
                    }
                }
            }
            for c in ['W', 'U', 'B', 'R', 'G'] {
                let has = if commanders.is_empty() {
                    main_colors.contains(c)
                } else {
                    commanders.iter().any(|card| card.color_identity.contains(c))
                };
                if has {
                    identity.push(c);
                }
            }
            let summary = DeckSummary {
                name: file.name.clone(),
                commanders: deck.commanders.iter().map(|e| e.name.clone()).collect(),
                identity,
                cards: deck.commanders.iter().chain(deck.main.iter()).map(|e| e.quantity).sum(),
                image: commanders.first().map(|c| c.image_uri.clone()).or(cover).unwrap_or_default(),
                format: deck.format.id().to_string(),
                modified_ms,
                has_plan,
                price_usd: (price * 100.0).round() / 100.0,
            };
            known.insert(file.path.clone(), (modified_ms, size, summary.clone()));
            out.push(summary);
        }
        out.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms));
        to_value(out)
    }

    /// Everything the deck page needs: every entry with its card data (all
    /// zones), the saved game plan (and its Markdown), the format and the
    /// format check (size, legality, colors…).
    fn deck(&self, name: &str) -> Result<Value> {
        let deck = self.load(name)?;
        let path = self.deck_path(name)?;
        let db = self.db.lock().unwrap();

        let mut entries = Vec::new();
        for (zone, list) in [("commander", &deck.commanders), ("main", &deck.main), ("sideboard", &deck.sideboard), ("considering", &deck.considering)] {
            for entry in list {
                let card = db.get_card(&entry.name).ok().flatten().map(|mut c| {
                    price_entry(&mut c, entry);
                    self.card_view(&db, c)
                });
                entries.push(EntryView {
                    quantity: entry.quantity,
                    name: card.as_ref().map(|c| c.card.name.clone()).unwrap_or_else(|| entry.name.clone()),
                    zone,
                    card,
                    set_code: entry.set_code.clone(),
                    collector_number: entry.collector_number.clone(),
                    foil: entry.foil,
                    tags: entry.tags.clone(),
                });
            }
        }

        let plan: Option<GamePlan> = fs::read_to_string(path.with_extension("plan.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok());

        let check = self.format_check(&db, &deck);

        Ok(json!({
            "name": name,
            "entries": entries,
            "plan": plan,
            "plan_markdown": fs::read_to_string(path.with_extension("plan.md")).ok(),
            "format": deck.format.id(),
            "format_label": deck.format.label(),
            "format_check": check,
            "target_bracket": deck.target_bracket,
        }))
    }

    /// Create a deck from pasted text, or (with `overwrite`) replace an existing
    /// deck's list when edited as text. Refuses lists with no recognised cards.
    /// Set (or clear) the bracket a deck is meant for.
    fn set_target_bracket(&self, name: &str, bracket: Option<u8>) -> Result<Value> {
        let bracket = bracket.filter(|b| (1..=5).contains(b));
        let mut deck = self.load(name)?;
        deck.target_bracket = bracket;
        let message = match bracket {
            Some(b) => format!("Target bracket set to {b} ({})", crate::game_changers::rules(b).name),
            None => "Target bracket cleared".to_string(),
        };
        self.save(name, &deck, &message)?;
        self.deck(name)
    }

    fn save_deck_text(&self, name: &str, text: &str, overwrite: bool) -> Result<Value> {
        let name = name.trim();
        if name.is_empty() {
            bail!("Give the deck a name.");
        }
        let mut deck = parse_deck_text(name, text)?;
        if deck.main.is_empty() && deck.commanders.is_empty() {
            bail!("No cards were recognised in that list.");
        }
        let final_name = if overwrite && self.deck_path(name).is_ok() {
            safe_deck_filename(name)
        } else {
            self.unique_name(name)?
        };
        let existed = overwrite && final_name == safe_deck_filename(name);
        deck.name = final_name.clone();
        let path = PathBuf::from(DECKS_DIR).join(format!("{final_name}.txt"));
        self.commit(&final_name, &path, &deck, if existed { "Edited the decklist as text" } else { "Created from a pasted list" })?;
        Ok(json!({ "name": final_name }))
    }

    /// Import from a Moxfield or Archidekt link in a job (network), saved
    /// under the deck's own name unless one is given.
    fn start_import_url(self: &Arc<Self>, url: String, name: Option<String>) -> u64 {
        let engine = self.clone();
        self.jobs.spawn("import_url", &url.clone(), move |job| {
            job.progress(20, "Importing deck", url.clone());
            let lower = url.to_ascii_lowercase();
            let deck = if lower.contains("moxfield.com") {
                import_moxfield(&url)?
            } else if lower.contains("archidekt.com") {
                import_archidekt(&url)?
            } else {
                bail!("Paste a Moxfield or Archidekt deck link.");
            };
            let wanted = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| deck.name.clone());
            let final_name = engine.unique_name(&wanted)?;
            let mut deck = deck;
            deck.name = final_name.clone();
            let source = if lower.contains("moxfield") { "Moxfield" } else { "Archidekt" };
            engine.commit(&final_name, &PathBuf::from(DECKS_DIR).join(format!("{final_name}.txt")), &deck, &format!("Imported from {source}"))?;
            Ok(json!({ "name": final_name }))
        })
    }

    /// Import a precon from MTGJSON by its file name (precons.rs).
    fn start_import_precon(self: &Arc<Self>, file: String, name: Option<String>) -> u64 {
        let engine = self.clone();
        self.jobs.spawn("import_precon", &file.clone(), move |job| {
            job.progress(20, "Downloading the precon list", file.clone());
            let mut deck = crate::precons::load(&file)?;
            let wanted = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| deck.name.clone());
            let final_name = engine.unique_name(&wanted)?;
            deck.name = final_name.clone();
            engine.commit(&final_name, &PathBuf::from(DECKS_DIR).join(format!("{final_name}.txt")), &deck, "Imported precon from MTGJSON")?;
            Ok(json!({ "name": final_name }))
        })
    }

    /// Files that belong to a deck besides the list itself (plan and combos);
    /// sources and history have their own helpers.
    fn sidecars(path: &Path) -> Vec<PathBuf> {
        vec![
            path.with_extension("plan.md"),
            path.with_extension("plan.json"),
            path.with_extension("combos.json"),
        ]
    }

    /// Delete a deck and everything that belongs to it: plan, combos, sources,
    /// agent history, version history and any open proxy order.
    fn delete_deck(&self, name: &str) -> Result<Value> {
        let path = self.deck_path(name)?;
        fs::remove_file(&path)?;
        delete_sources_sidecar(&path);
        delete_history(&path);
        for extra in Self::sidecars(&path) {
            let _ = fs::remove_file(extra);
        }
        versions::delete(name);
        self.mpc_orders.lock().unwrap().remove(name);
        Ok(json!({ "deleted": name }))
    }

    /// Copy a deck (plan, combos, sources and version history come along);
    /// with `keep_original` false this is a rename (the old one is deleted).
    /// TODO: the agent chat/history sidecar isn't copied, so renaming a deck
    /// loses its AI Agent chat.
    fn copy_deck(&self, name: &str, new_name: &str, keep_original: bool) -> Result<Value> {
        let from = self.deck_path(name)?;
        let final_name = self.unique_name(new_name)?;
        let to = PathBuf::from(DECKS_DIR).join(format!("{final_name}.txt"));
        let mut deck = parse_deck_file(&from)?;
        deck.name = final_name.clone();
        write_deck_file(&to, &deck)?;
        for (a, b) in Self::sidecars(&from).into_iter().zip(Self::sidecars(&to)) {
            if a.exists() {
                let _ = fs::copy(&a, &b);
            }
        }
        if let Ok(Some(sources)) = load_sources_for_deck(&from) {
            let _ = save_sources_for_deck(&to, &sources);
        }
        versions::rename(name, &final_name, true);
        let _ = versions::record(
            &final_name,
            &deck,
            &if keep_original { format!("Duplicated from {name}") } else { format!("Renamed from {name}") },
        );
        if !keep_original {
            self.delete_deck(name)?;
        }
        Ok(json!({ "name": final_name }))
    }

    /// Rename = copy under the new name, then delete the old one.
    fn rename_deck(&self, name: &str, new_name: &str) -> Result<Value> {
        if new_name.trim().is_empty() {
            bail!("Give the deck a name.");
        }
        self.copy_deck(name, new_name, false)
    }

    /// Duplicate = copy and keep the original.
    fn duplicate_deck(&self, name: &str, new_name: &str) -> Result<Value> {
        self.copy_deck(name, new_name, true)
    }

    /// The list for a zone name the front end sends.
    fn zone_mut<'a>(deck: &'a mut ParsedDeck, zone: &str) -> Result<&'a mut Vec<DeckEntry>> {
        Ok(match zone {
            "commander" => &mut deck.commanders,
            "main" => &mut deck.main,
            "sideboard" => &mut deck.sideboard,
            "considering" => &mut deck.considering,
            other => bail!("Unknown zone '{other}'"),
        })
    }

    /// The card database's spelling of a name (accents, capitals, full
    /// double-faced names), or the name as typed if unknown.
    fn canonical(&self, name: &str) -> String {
        self.db
            .lock()
            .unwrap()
            .get_card(name)
            .ok()
            .flatten()
            .map(|c| c.name)
            .unwrap_or_else(|| name.trim().to_string())
    }

    /// Remove up to `qty` copies (all if None); returns how many were removed.
    /// Use `take_entry` when the printing and tags should travel with the card.
    fn take(list: &mut Vec<DeckEntry>, card: &str, qty: Option<u32>) -> u32 {
        let Some(index) = list.iter().position(|e| e.name.eq_ignore_ascii_case(card)) else {
            return 0;
        };
        let take = qty.unwrap_or(list[index].quantity).min(list[index].quantity);
        list[index].quantity -= take;
        if list[index].quantity == 0 {
            list.remove(index);
        }
        take
    }

    /// Take up to `qty` copies (all if None) as an entry that keeps the
    /// card's printing and tags.
    fn take_entry(list: &mut Vec<DeckEntry>, card: &str, qty: Option<u32>) -> Option<DeckEntry> {
        let index = list.iter().position(|e| e.name.eq_ignore_ascii_case(card))?;
        let take = qty.unwrap_or(list[index].quantity).min(list[index].quantity);
        let mut taken = list[index].clone();
        taken.quantity = take;
        list[index].quantity -= take;
        if list[index].quantity == 0 {
            list.remove(index);
        }
        Some(taken).filter(|e| e.quantity > 0)
    }

    /// Add an entry, merging copies and tags into one already there.
    fn put_entry(list: &mut Vec<DeckEntry>, entry: DeckEntry) {
        if entry.quantity == 0 {
            return;
        }
        if let Some(existing) = list.iter_mut().find(|e| e.name.eq_ignore_ascii_case(&entry.name)) {
            existing.quantity += entry.quantity;
            for tag in entry.tags {
                if !existing.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                    existing.tags.push(tag);
                }
            }
        } else {
            list.push(entry);
        }
    }

    /// Add copies of a card by name (merging with an existing line).
    fn put(list: &mut Vec<DeckEntry>, card: &str, qty: u32) {
        if qty == 0 {
            return;
        }
        if let Some(entry) = list.iter_mut().find(|e| e.name.eq_ignore_ascii_case(card)) {
            entry.quantity += qty;
        } else {
            list.push(DeckEntry { quantity: qty, name: card.to_string(), ..Default::default() });
        }
    }

    /// Give a deck a new commander (or partner pair), for example to rebuild a
    /// precon around another legend. The new commanders leave the deck's other
    /// zones; the old ones go to `old_to` ("main", "sideboard", "considering"
    /// or "remove"). Cards outside the new colors stay, and the legality check
    /// lists them.
    fn set_commanders(&self, name: &str, wanted: &[String], old_to: &str) -> Result<Value> {
        let mut deck = self.load(name)?;
        if !deck.format.has_commander() {
            bail!("{} decks don't have a commander.", deck.format.label());
        }
        let wanted: Vec<String> = wanted.iter().map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect();
        if wanted.is_empty() || wanted.len() > 2 {
            bail!("Choose one commander, or two that can be partners.");
        }
        let spec = wanted.join(" + ");
        let new_cards = {
            let db = self.db.lock().unwrap();
            if deck.format == Format::Pdh {
                resolve_pdh_commanders(&spec, &db)?
            } else {
                resolve_generation_commanders(&spec, &db)?
            }
        };
        let new_names: Vec<String> = new_cards.iter().map(|c| c.name.clone()).collect();
        let old: Vec<String> = deck.commanders.iter().map(|e| e.name.clone()).collect();
        for zone in ["main", "sideboard", "considering"] {
            let list = Self::zone_mut(&mut deck, zone)?;
            for n in &new_names {
                Self::take(list, n, None);
            }
        }
        deck.commanders = new_names.iter().map(|n| DeckEntry { quantity: 1, name: n.clone(), ..Default::default() }).collect();
        let moved: Vec<&String> = old.iter().filter(|o| !new_names.iter().any(|n| n.eq_ignore_ascii_case(o))).collect();
        if old_to != "remove" {
            for o in &moved {
                Self::put(Self::zone_mut(&mut deck, old_to)?, o, 1);
            }
        }
        let message = if old.is_empty() {
            format!("Commander set to {}", new_names.join(" + "))
        } else {
            format!("Commander changed from {} to {}", old.join(" + "), new_names.join(" + "))
        };
        self.save(name, &deck, &message)?;
        self.deck(name)
    }

    /// Clean storage categories and/or compact the card database. Decks,
    /// settings and the game log are never touched.
    fn storage_clean(&self, ids: &[String], compact: bool) -> Result<Value> {
        let busy: Vec<String> = self
            .jobs
            .list()
            .into_iter()
            .filter(|j| matches!(j.status, crate::jobs::JobStatus::Running))
            .map(|j| j.step.clone())
            .collect();
        if !busy.is_empty() {
            bail!("Wait until the running task finishes ({}), then clean.", busy.join(", "));
        }
        let before = crate::storage::report();
        let (_, mut problems) = crate::storage::clean(ids)?;
        if compact {
            if let Err(err) = self.db.lock().unwrap().compact() {
                problems.push(format!("Compacting the card database: {err}"));
            }
        }
        let after = crate::storage::report();
        Ok(json!({
            "freed": before.total.saturating_sub(after.total),
            "problems": problems,
            "storage": after,
        }))
    }

    /// Moxfield-style editing: add, remove, set quantity, move between zones.
    fn edit_deck(&self, name: &str, args: &Value) -> Result<Value> {
        let mut deck = self.load(name)?;
        let action: String = arg(args, "action")?;
        let card_arg: String = arg(args, "card")?;
        let card = self.canonical(&card_arg);
        let zone: String = opt(args, "zone").unwrap_or_else(|| "main".to_string());
        let qty: Option<u32> = opt(args, "qty");

        let zone_label = |z: &str| match z {
            "commander" => "the command zone",
            "sideboard" => "the sideboard",
            "considering" => "Considering",
            _ => "the deck",
        };
        let message = match action.as_str() {
            "add" => format!("Added {} {card}", qty.unwrap_or(1)),
            "remove" => match qty {
                Some(n) => format!("Removed {n} {card}"),
                None => format!("Removed {card}"),
            },
            "set_qty" => format!("Set {card} to {}", qty.unwrap_or(0)),
            "move" => format!("Moved {card} to {}", zone_label(&opt::<String>(args, "to").unwrap_or_default())),
            "tags" => format!("Tagged {card}"),
            _ => action.clone(),
        };

        match action.as_str() {
            "add" => Self::put(Self::zone_mut(&mut deck, &zone)?, &card, qty.unwrap_or(1)),
            "remove" => {
                let list = Self::zone_mut(&mut deck, &zone)?;
                if Self::take(list, &card, qty) == 0 {
                    Self::take(list, &card_arg, qty);
                }
            }
            "set_qty" => {
                // In place, so the printing and tags stay.
                let list = Self::zone_mut(&mut deck, &zone)?;
                let n = qty.unwrap_or(0);
                match list.iter().position(|e| e.name.eq_ignore_ascii_case(&card) || e.name.eq_ignore_ascii_case(&card_arg)) {
                    Some(i) if n == 0 => {
                        list.remove(i);
                    }
                    Some(i) => list[i].quantity = n,
                    None => Self::put(list, &card, n),
                }
            }
            "move" => {
                let to: String = arg(args, "to")?;
                let taken = Self::take_entry(Self::zone_mut(&mut deck, &zone)?, &card, qty)
                    .or_else(|| Self::take_entry(Self::zone_mut(&mut deck, &zone).ok()?, &card_arg, qty));
                let Some(mut moved) = taken else {
                    bail!("{card} is not in the {zone}.");
                };
                if to == "commander" {
                    moved.quantity = 1;
                }
                Self::put_entry(Self::zone_mut(&mut deck, &to)?, moved);
            }
            "tags" => {
                // Replace the card's tags.
                let tags: Vec<String> = opt(args, "tags").unwrap_or_default();
                let list = Self::zone_mut(&mut deck, &zone)?;
                let entry = list
                    .iter_mut()
                    .find(|e| e.name.eq_ignore_ascii_case(&card) || e.name.eq_ignore_ascii_case(&card_arg))
                    .ok_or_else(|| anyhow!("{card} is not in the {zone}."))?;
                entry.tags = clean_tags(tags);
            }
            other => bail!("Unknown edit action '{other}'"),
        }

        self.save(name, &deck, &message)?;
        self.deck(name)
    }

    /// One edit to many cards, saved as one history step: `op` is
    /// "add_tag", "remove_tag", "move" (to `to`) or "remove".
    fn edit_deck_bulk(&self, name: &str, args: &Value) -> Result<Value> {
        #[derive(serde::Deserialize)]
        struct Target {
            card: String,
            zone: String,
        }
        let mut deck = self.load(name)?;
        let targets: Vec<Target> = arg(args, "cards")?;
        let op: String = arg(args, "op")?;
        let tag = clean_tags(vec![opt::<String>(args, "tag").unwrap_or_default()]).pop();
        let to: Option<String> = opt(args, "to");
        if targets.is_empty() {
            bail!("Select some cards first.");
        }
        let mut changed = 0;
        for t in &targets {
            match op.as_str() {
                "add_tag" | "remove_tag" => {
                    let tag = tag.as_ref().ok_or_else(|| anyhow!("Name the tag first."))?;
                    if let Some(entry) = Self::zone_mut(&mut deck, &t.zone)?.iter_mut().find(|e| e.name.eq_ignore_ascii_case(&t.card)) {
                        if op == "add_tag" {
                            if !entry.tags.iter().any(|x| x.eq_ignore_ascii_case(tag)) {
                                entry.tags.push(tag.clone());
                                changed += 1;
                            }
                        } else {
                            let before = entry.tags.len();
                            entry.tags.retain(|x| !x.eq_ignore_ascii_case(tag));
                            changed += usize::from(entry.tags.len() != before);
                        }
                    }
                }
                "move" => {
                    let to = to.as_deref().ok_or_else(|| anyhow!("Choose where to move the cards."))?;
                    if to == t.zone {
                        continue;
                    }
                    if let Some(mut moved) = Self::take_entry(Self::zone_mut(&mut deck, &t.zone)?, &t.card, None) {
                        if to == "commander" {
                            moved.quantity = 1;
                        }
                        Self::put_entry(Self::zone_mut(&mut deck, to)?, moved);
                        changed += 1;
                    }
                }
                "remove" => {
                    if Self::take_entry(Self::zone_mut(&mut deck, &t.zone)?, &t.card, None).is_some() {
                        changed += 1;
                    }
                }
                other => bail!("Unknown bulk edit '{other}'"),
            }
        }
        if changed > 0 {
            let message = match op.as_str() {
                "add_tag" => format!("Tagged {changed} card(s) #{}", tag.unwrap_or_default()),
                "remove_tag" => format!("Untagged {changed} card(s) #{}", tag.unwrap_or_default()),
                "move" => format!("Moved {changed} card(s) to {}", to.unwrap_or_default()),
                _ => format!("Removed {changed} card(s)"),
            };
            self.save(name, &deck, &message)?;
        }
        self.deck(name)
    }

    /// Tag every card by what it does: its roles (Ramp, Card Draw, Removal…),
    /// Game Changer, combo pieces, and the deck's play styles. Adds to the
    /// player's own tags; never removes them.
    fn auto_tag(&self, name: &str) -> Result<Value> {
        let mut deck = self.load(name)?;
        let db = self.db.lock().unwrap();
        let combo_cards: std::collections::HashSet<String> = self
            .cached_combos(name)
            .map(|r| r.variants.iter().filter(|v| !v.almost).flat_map(|v| v.cards.iter().map(|c| c.to_ascii_lowercase())).collect())
            .unwrap_or_default();
        // The deck's play styles: the saved game plan's, else read from the
        // cards themselves, so decks without a plan still get theme tags.
        let mut theme_names = self.cached_plan(name).map(|p| p.primary_tags).unwrap_or_default();
        if theme_names.is_empty() {
            theme_names = crate::archetype::detect_deck_tags(&deck, &db)
                .map(|tags| tags.into_iter().map(|t| t.name).collect())
                .unwrap_or_default();
        }
        let themes: Vec<crate::oracle_search::ThemeMatcher> =
            theme_names.iter().take(3).map(|t| crate::oracle_search::ThemeMatcher::new(t)).collect();
        // Cards most competitive lists we've downloaded run (needs at least
        // three lists, so one odd list can't tag a card).
        let (lists, competitive_counts) = crate::references::competitive_card_counts();
        let in_competitive_lists = |card: &Card| {
            lists >= 3 && {
                let n = competitive_counts.get(&card.name.to_ascii_lowercase()).copied().unwrap_or(0) as usize;
                n >= 2 && n * 5 >= lists * 2
            }
        };
        let mut tagged = 0;
        for entry in deck.commanders.iter_mut().chain(deck.main.iter_mut()).chain(deck.sideboard.iter_mut()).chain(deck.considering.iter_mut()) {
            let Ok(Some(card)) = db.get_card(&entry.name) else { continue };
            // Lands get land roles (fixing, fetch, utility…) instead of the
            // spell roles, which read utility lands oddly (Bojuka Bog
            // "removes" a graveyard).
            let land = card.type_line.to_ascii_lowercase().contains("land");
            let roles = if land { crate::analysis::CardRoles::default() } else { classify_card(&card) };
            let mut tags: Vec<String> = if land { land_tags(&card) } else { Vec::new() };
            for (on, tag) in [
                (roles.ramp, "Ramp"),
                (roles.draw, "Card Draw"),
                (roles.tutor, "Tutor"),
                (roles.removal, "Removal"),
                (roles.counter, "Counterspell"),
                (roles.wipe, "Board Wipe"),
                (roles.protection, "Protection"),
                (roles.recursion, "Recursion"),
                (card.game_changer, "Game Changer"),
                (combo_cards.contains(&card.name.to_ascii_lowercase()), "Combo"),
                (!land && wins_games(&card), "Win Condition"),
                (competitive_card(&card, &roles) || (!land && in_competitive_lists(&card)), "Competitive"),
            ] {
                if on {
                    tags.push(tag.to_string());
                }
            }
            for m in themes.iter().filter(|_| !land) {
                if m.matches(&card) {
                    tags.push(m.theme.clone());
                }
            }
            // Nothing matched: still say what the card is for, so no
            // nonland card is left untagged.
            if tags.is_empty() && !land && entry.tags.is_empty() {
                let ty = card.type_line.to_ascii_lowercase();
                tags.push(if ty.contains("creature") || ty.contains("planeswalker") { "Threat" } else { "Utility" }.to_string());
            }
            let before = entry.tags.len();
            for tag in tags {
                if !entry.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
                    entry.tags.push(tag);
                }
            }
            tagged += usize::from(entry.tags.len() != before);
        }
        drop(db);
        if tagged > 0 {
            self.save(name, &deck, &format!("Auto-tagged {tagged} card(s)"))?;
        }
        self.deck(name)
    }

    /// One-click swap from Analysis/Suggestions: the cut card goes to the
    /// sideboard (not deleted), the added card comes from the sideboard if it's
    /// there. Saved as one version ("Cut X to the sideboard, added Y").
    /// Note: uses `take`/`put`, so a cut card's printing and tags are dropped.
    fn apply_suggestion(&self, name: &str, cut: Option<String>, add: Option<String>) -> Result<Value> {
        let mut deck = self.load(name)?;
        let mut parts = Vec::new();
        if let Some(cut) = cut {
            let cut = self.canonical(&cut);
            let moved = Self::take(&mut deck.main, &cut, None);
            Self::put(&mut deck.sideboard, &cut, moved.max(1));
            parts.push(format!("cut {cut} to the sideboard"));
        }
        if let Some(add) = add {
            let add = self.canonical(&add);
            Self::take(&mut deck.sideboard, &add, None);
            Self::put(&mut deck.main, &add, 1);
            parts.push(format!("added {add}"));
        }
        let mut message = parts.join(", ");
        if let Some(first) = message.get(0..1) {
            message = first.to_uppercase() + &message[1..];
        }
        self.save(name, &deck, &message)?;
        self.deck(name)
    }

    // -----------------------------------------------------------------------
    // Analysis
    // -----------------------------------------------------------------------

    /// The Analysis tab (analysis.rs): curve, colors, roles, bracket, add/cut
    /// suggestions.
    fn analyze(&self, name: &str) -> Result<Value> {
        let deck = self.load(name)?;
        let db = self.db.lock().unwrap();
        if !db.has_cards() {
            bail!("Download the card database first (Update card data).");
        }
        to_value(analyze_deck(&deck, &db)?)
    }

    /// Forge as set up in Settings (folder and optional Java).
    fn forge_setup(&self) -> std::result::Result<crate::forge::ForgeSetup, crate::forge::ForgeStatus> {
        let settings = read_settings();
        crate::forge::detect(
            settings.get("forge_path").and_then(Value::as_str),
            settings.get("forge_java").and_then(Value::as_str),
        )
    }

    /// Download and unpack whatever Forge needs that's missing (Java, Forge), then save where they are.
    fn start_forge_install(self: &Arc<Self>, update: bool) -> Result<u64> {
        if self.is_mobile() {
            bail!("Forge games run in the desktop app.");
        }
        let engine = self.clone();
        Ok(self.jobs.spawn("forge_install", "Forge", move |job| {
            let settings = read_settings();
            let installed = crate::forge::install(
                settings.get("forge_path").and_then(Value::as_str),
                settings.get("forge_java").and_then(Value::as_str),
                update,
                |p, step, detail| job.progress(p, step, detail),
            )?;
            let mut changes = serde_json::Map::new();
            if let Some(dir) = &installed.forge_dir {
                changes.insert("forge_path".into(), json!(dir.display().to_string()));
            }
            if let Some(java) = &installed.java {
                changes.insert("forge_java".into(), json!(java));
            }
            if !changes.is_empty() {
                engine.settings_set(&json!({ "settings": Value::Object(changes) }))?;
            }
            to_value(engine.forge_status())
        }))
    }

    fn forge_status(&self) -> crate::forge::ForgeStatus {
        let settings = read_settings();
        crate::forge::status(settings.get("forge_path").and_then(Value::as_str), settings.get("forge_java").and_then(Value::as_str))
    }

    fn forge_ready(&self) -> Result<crate::forge::ForgeSetup> {
        if self.is_mobile() {
            bail!("Forge games run in the desktop app (Forge needs Java, which phones don't have).");
        }
        self.forge_setup().map_err(|s| anyhow!(s.message))
    }

    /// Test a deck in Forge: AI-vs-AI Commander games against the chosen
    /// decks and/or `generate` freshly generated opponents (saved as decks,
    /// so their generation can be checked too). Results are kept per deck.
    fn start_forge_test(
        self: &Arc<Self>,
        name: String,
        opponents: Vec<String>,
        generate: usize,
        bracket: u8,
        games: u32,
        clock: u32,
    ) -> Result<u64> {
        let setup = self.forge_ready()?;
        if opponents.len() + generate == 0 {
            bail!("Pick at least one opponent deck, or let Commander Lab generate opponents.");
        }
        if opponents.len() + generate > 3 {
            bail!("A Commander pod has at most 4 players: pick up to 3 opponents.");
        }
        let engine = self.clone();
        Ok(self.jobs.spawn("forge_test", &name.clone(), move |job| {
            let db = CardDb::open(DB_PATH)?;
            let mut decks: Vec<(String, String)> = Vec::new();
            let mine = engine.load(&name)?;
            decks.push((name.clone(), crate::forge::to_dck(&mine, &name, &db)));
            for opponent in &opponents {
                let deck = engine.load(opponent)?;
                decks.push((opponent.clone(), crate::forge::to_dck(&deck, opponent, &db)));
            }
            // Generated opponents: popular commanders other than this deck's.
            let mut generated_names = Vec::new();
            if generate > 0 {
                use rand::seq::SliceRandom;
                let mine_cmd: Vec<String> = mine.commanders.iter().map(|c| c.name.to_ascii_lowercase()).collect();
                let mut pool: Vec<Card> = db
                    .search_commanders("", 150)?
                    .into_iter()
                    .filter(|c| c.commander_eligible && !mine_cmd.contains(&c.name.to_ascii_lowercase()))
                    .collect();
                pool.shuffle(&mut rand::rng());
                for (i, commander) in pool.into_iter().take(generate).enumerate() {
                    let base = (i * 40 / generate.max(1)) as u16;
                    let span = (40 / generate.max(1)) as u16;
                    job.progress(base, "Generating opponents", format!("Building {} at bracket {bracket}", commander.name));
                    let generated = generate_deck_with_options(
                        &commander.name,
                        "",
                        GenerationBracket::new(bracket),
                        GenerationOptions { format: Format::Commander, ..Default::default() },
                        &db,
                        |p| job.progress(base + (p.percent as u32 * span as u32 / 100) as u16, "Generating opponents", format!("{}: {}", commander.name, p.step)),
                    )?;
                    let saved = engine.save_generated(generated, &format!("Generated at Bracket {bracket} as a Forge test opponent"))?;
                    let deck = engine.load(&saved)?;
                    decks.push((saved.clone(), crate::forge::to_dck(&deck, &saved, &db)));
                    generated_names.push(saved);
                }
            }
            drop(db);
            job.progress(40, "Playing games in Forge", format!("{} games of {}-player Commander (AI pilots every deck)", games, decks.len()));
            let report = crate::forge::run_sim(&setup, &decks, games, clock, |done, total, line| {
                job.progress((40 + done * 60 / total.max(1)).min(99) as u16, "Playing games in Forge", line.clone());
            })?;
            let run = json!({
                "when": chrono_now(),
                "games": games,
                "bracket": bracket,
                "generated": generated_names,
                "report": report,
            });
            // Keep the last 10 runs for this deck.
            let path = forge_tests_path(&name);
            let mut runs: Vec<Value> = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            runs.insert(0, run.clone());
            runs.truncate(10);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&path, serde_json::to_string_pretty(&runs)?)?;
            Ok(run)
        }))
    }

    fn forge_tests(&self, name: &str) -> Result<Value> {
        let runs: Value = std::fs::read_to_string(forge_tests_path(name))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| json!([]));
        Ok(runs)
    }

    /// Live play against the AI: put this deck and the opponents' decks in
    /// Forge's deck folder and open Forge.
    fn forge_play(&self, name: &str, opponents: Vec<String>) -> Result<Value> {
        let setup = self.forge_ready()?;
        let db = self.db.lock().unwrap();
        let mut decks = Vec::new();
        let title = format!("CL - {name}");
        decks.push((title.clone(), crate::forge::to_dck(&self.load(name)?, &title, &db)));
        let mut opponent_titles = Vec::new();
        for o in &opponents {
            let t = format!("CL AI - {o}");
            decks.push((t.clone(), crate::forge::to_dck(&self.load(o)?, &t, &db)));
            opponent_titles.push(t);
        }
        drop(db);
        let files = crate::forge::install_decks(&decks)?;
        crate::forge::launch(&setup)?;
        Ok(json!({
            "your_deck": title,
            "opponents": opponent_titles,
            "folder": files.first().and_then(|f| f.parent()).map(|p| p.display().to_string()),
        }))
    }

    /// Network games through Forge's lobby. Hosting: put the deck in Forge,
    /// open Forge, and return the addresses friends join (IP:36743) plus a
    /// link/QR. Joining: put the deck in Forge and open it.
    fn forge_lobby(&self, name: Option<String>, host: bool) -> Result<Value> {
        let setup = self.forge_ready()?;
        let mut title = None;
        if let Some(name) = name.filter(|n| !n.is_empty()) {
            let db = self.db.lock().unwrap();
            let t = format!("CL - {name}");
            let dck = crate::forge::to_dck(&self.load(&name)?, &t, &db);
            drop(db);
            crate::forge::install_decks(&[(t.clone(), dck)])?;
            title = Some(t);
        }
        crate::forge::launch(&setup)?;
        let addresses: Vec<String> = if host {
            crate::lan::local_addresses().into_iter().map(|ip| format!("{ip}:{}", crate::forge::NETWORK_PORT)).collect()
        } else {
            Vec::new()
        };
        let link = addresses.first().map(|a| {
            let (h, p) = a.split_once(':').unwrap_or((a.as_str(), ""));
            format!("commanderlab://forge?h={h}&p={p}")
        });
        let qr = link.as_deref().and_then(|l| crate::share::qr_svg(l).ok());
        Ok(json!({ "deck": title, "addresses": addresses, "link": link, "qr": qr, "port": crate::forge::NETWORK_PORT }))
    }

    fn current_table(&self) -> Result<Arc<crate::table::Table>> {
        self.table.lock().unwrap().clone().ok_or_else(|| anyhow!("No table is open."))
    }

    /// A seat for a saved deck (AI or the host's) or an open seat for a friend.
    fn table_seat(&self, kind: String, deck: Option<String>) -> Result<crate::table::Seat> {
        if kind == "open" {
            return Ok(crate::table::Seat { name: "Open seat".into(), kind, deck: None, commander: None, dck: None, guest: None });
        }
        let name = deck.ok_or_else(|| anyhow!("Pick a deck for this seat."))?;
        let parsed = self.load(&name)?;
        let commander = parsed.commanders.first().map(|c| c.name.clone());
        let db = self.db.lock().unwrap();
        let dck = crate::forge::to_dck(&parsed, &name, &db);
        let player = if kind == "host" {
            read_settings().get("player_name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()).unwrap_or("You").to_string()
        } else {
            format!("AI · {}", commander.clone().unwrap_or_else(|| name.clone()))
        };
        Ok(crate::table::Seat { name: player, kind, deck: Some(name), commander, dck: Some(dck), guest: None })
    }

    /// Open a new table with your deck; opponents are {"kind":"ai","deck":…} or {"kind":"open"}.
    fn table_new(&self, deck: String, opponents: Vec<Value>) -> Result<Value> {
        let mut seats = vec![self.table_seat("host".into(), Some(deck))?];
        for o in opponents.iter().take(crate::table::MAX_SEATS - 1) {
            let kind = o["kind"].as_str().unwrap_or("ai").to_string();
            seats.push(self.table_seat(kind, o["deck"].as_str().map(str::to_string))?);
        }
        let table = Arc::new(crate::table::Table::new(seats)?);
        if let Some(old) = self.table.lock().unwrap().replace(table.clone()) {
            old.stop();
        }
        Ok(table.view(0, 0, Duration::ZERO))
    }

    /// Generate a deck at a bracket for an AI seat (a new seat, or `index`). Saved, so you can open it.
    fn start_table_generate(self: &Arc<Self>, bracket: u8, index: Option<usize>) -> Result<u64> {
        let table = self.current_table()?;
        let engine = self.clone();
        Ok(self.jobs.spawn("table_generate", "AI opponent", move |job| {
            use rand::seq::SliceRandom;
            let db = CardDb::open(DB_PATH)?;
            let mut pool: Vec<Card> = db.search_commanders("", 150)?.into_iter().filter(|c| c.commander_eligible).collect();
            pool.shuffle(&mut rand::rng());
            let commander = pool.into_iter().next().ok_or_else(|| anyhow!("No commanders in the card data."))?;
            let generated = generate_deck_with_options(
                &commander.name,
                "",
                GenerationBracket::new(bracket),
                GenerationOptions { format: Format::Commander, ..Default::default() },
                &db,
                |p| job.progress(p.percent as u16, "Building an AI opponent", format!("{}: {}", commander.name, p.step)),
            )?;
            drop(db);
            let saved = engine.save_generated(generated, &format!("Generated at Bracket {bracket} as an AI opponent"))?;
            let seat = engine.table_seat("ai".into(), Some(saved.clone()))?;
            match index {
                Some(i) => table.set_seat(i, seat)?,
                None => table.add_seat(seat)?,
            }
            Ok(json!({ "deck": saved }))
        }))
    }

    /// Opening-hand simulation (1,000–200,000 shuffles).
    fn simulate(&self, name: &str, runs: u32) -> Result<Value> {
        let deck = self.load(name)?;
        let db = self.db.lock().unwrap();
        to_value(run_draw_simulation(&deck, &db, runs.clamp(1_000, 200_000))?)
    }

    /// The Combos tab, in a job:
    /// 1. Spellbook's find-my-combos, keeping only combos whose missing pieces
    ///    are legal in the deck's format and inside its colors (`ComboFit`);
    /// 2. "Could add": Spellbook searches for combos with the commander, then
    ///    the most played in these colors and format, minus ones already
    ///    listed, sorted commander-first then fewest cards to add (top 40);
    /// 3. saved as `<deck>.combos.json` (suggestions, chat and auto-tag read
    ///    it), plus the bracket refined by the combos and card images.
    fn start_combos(self: &Arc<Self>, name: String) -> u64 {
        if let Some(id) = self.jobs.running("combos", &name) {
            return id;
        }
        let engine = self.clone();
        self.jobs.spawn("combos", &name.clone(), move |job| {
            job.progress(20, "Asking Commander Spellbook", name.clone());
            let deck = engine.load(&name)?;
            let db = CardDb::open(DB_PATH)?;
            let format = deck.format;
            let fit = ComboFit::new(&deck, &db);
            let commanders = fit.commanders.clone();
            let identity = fit.identity.clone();
            let missing = |combo: &ComboLine| fit.missing(combo, &db);
            let mut report = find_my_combos_where(&deck, |combo| missing(combo).is_some())?;

            // Combos the deck could add: ones built around the commander
            // first, then the most played in its colors and format.
            job.progress(60, "Looking for combos you could add", "");
            let legal = spellbook_legal(format);
            let ci = if identity.is_empty() { "c".to_string() } else { identity.to_lowercase() };
            let mut queries: Vec<String> =
                commanders.iter().map(|c| format!("card:\"{}\" ci<={ci} legal:{legal}", c.name)).collect();
            queries.push(format!("ci<={ci} legal:{legal}"));
            let known: std::collections::HashSet<String> = report.variants.iter().map(|v| v.id.clone()).collect();
            let mut possible: Vec<(bool, ComboLine)> = Vec::new();
            for (i, query) in queries.iter().enumerate() {
                let from_commander = i < commanders.len();
                for mut combo in search_combos_lenient(query, if from_commander { 40 } else { 150 }) {
                    if known.contains(&combo.id) || possible.iter().any(|(_, p)| p.id == combo.id) {
                        continue;
                    }
                    let Some(need) = missing(&combo) else { continue };
                    if need.is_empty() {
                        continue;
                    }
                    combo.missing = need;
                    possible.push((from_commander, combo));
                }
            }
            // Commander combos first, then the fewest cards to add; search
            // order (popularity) breaks ties.
            possible.sort_by_key(|(from_commander, combo)| (!*from_commander, combo.missing.len()));
            report.possible = possible.into_iter().map(|(_, c)| c).take(40).collect();

            if let Ok(path) = engine.deck_path(&name) {
                let _ = fs::write(path.with_extension("combos.json"), serde_json::to_string(&report)?);
            }
            let mut analysis = analyze_deck(&deck, &db)?;
            refine_with_combo_report(&mut analysis.bracket, &report);
            let cards = combo_card_images(&report, &deck, &db);
            Ok(json!({ "report": report, "bracket": analysis.bracket, "cards": cards }))
        })
    }

    // -----------------------------------------------------------------------
    // Sources
    // -----------------------------------------------------------------------

    /// A deck's sources: the saved sidecar, or a default list built from the
    /// deck (EDHREC page, Spellbook…) for decks that never had one.
    fn current_sources(&self, name: &str) -> Result<(PathBuf, Vec<DeckSource>)> {
        let path = self.deck_path(name)?;
        if let Some(saved) = load_sources_for_deck(&path)? {
            return Ok((path, saved));
        }
        let deck = self.load(name)?;
        let db = self.db.lock().unwrap();
        let commanders: Vec<Card> = deck
            .commanders
            .iter()
            .filter_map(|e| db.get_card(&e.name).ok().flatten())
            .collect();
        let bracket = analyze_deck(&deck, &db).map(|a| a.bracket.bracket).unwrap_or(3);
        Ok((path, sources_for_existing_deck(&deck, &commanders, bracket)))
    }

    /// Sources for the Sources tab, without the heavy reference decklists.
    fn sources(&self, name: &str) -> Result<Value> {
        let (_, sources) = self.current_sources(name)?;
        let slim: Vec<Value> = sources
            .iter()
            .map(|s| {
                json!({
                    "source": s.source, "title": s.title, "url": s.url, "detail": s.detail,
                    "user_provided": s.user_provided, "is_deck": s.reference_deck.is_some(),
                })
            })
            .collect();
        Ok(Value::Array(slim))
    }

    /// Sources tab → Add reference: import the link (user_reference.rs) and put
    /// it first in the deck's sources (replacing the same URL if present).
    fn start_add_reference(self: &Arc<Self>, name: String, url: String) -> u64 {
        let engine = self.clone();
        self.jobs.spawn("add_reference", &name.clone(), move |job| {
            job.progress(30, "Fetching reference", url.clone());
            let source = import_user_reference(&url)?;
            let (path, mut sources) = engine.current_sources(&name)?;
            sources.retain(|s| s.url != source.url);
            sources.insert(0, source);
            save_sources_for_deck(&path, &sources)?;
            engine.sources(&name)
        })
    }

    /// Remove a reference the player added (automatic sources stay).
    fn remove_reference(&self, name: &str, url: &str) -> Result<Value> {
        let (path, mut sources) = self.current_sources(name)?;
        sources.retain(|s| !(s.user_provided && s.url == url));
        save_sources_for_deck(&path, &sources)?;
        self.sources(name)
    }

    // -----------------------------------------------------------------------
    // Generation
    // -----------------------------------------------------------------------

    /// Play styles to offer on the Build screen: Highlander's fixed list, or
    /// the commander's suggestions (generator::suggest_generation_themes).
    fn generation_themes(&self, commander: &str, format: &str, use_ai: bool) -> Result<Value> {
        // Its own connection: asking the AI can take seconds, and the shared
        // one would hold up card searches meanwhile.
        let db = CardDb::open(DB_PATH)?;
        let format = Format::parse(format);
        if format == Format::Canlander {
            let themes: Vec<Value> = HIGHLANDER_THEMES
                .iter()
                .enumerate()
                .map(|(i, t)| json!({ "name": t, "score": 100 - i as i32, "reason": "Canadian Highlander play style" }))
                .collect();
            return Ok(json!({ "commanders": [], "themes": themes }));
        }
        let commanders = if format == Format::Pdh {
            resolve_pdh_commanders(commander, &db)?
        } else if format == Format::Brawl {
            crate::generator::resolve_brawl_commanders(commander, &db)?
        } else {
            resolve_generation_commanders(commander, &db)?
        };
        let mut themes = suggest_generation_themes(&commanders, &db, use_ai)?;
        if format == Format::Pdh && themes.len() < 8 {
            // EDHREC has little Pauper Commander data; offer common PDH plans.
            for name in ["Tokens", "+1/+1 Counters", "-1/-1 Counters", "Sacrifice", "Lifegain", "Graveyard", "Spellslinger", "Artifacts", "Flying", "Blink", "Ninjutsu", "Landfall"] {
                if themes.len() >= 12 {
                    break;
                }
                if !themes.iter().any(|t| t.name.eq_ignore_ascii_case(name)) {
                    themes.push(crate::generator::GenerationTheme {
                        name: name.to_string(),
                        score: 10,
                        reason: "Common Pauper Commander strategy".to_string(),
                    });
                }
            }
        }
        Ok(json!({
            "commanders": commanders.into_iter().map(|c| self.card_view(&db, c)).collect::<Vec<_>>(),
            "themes": themes,
        }))
    }

    /// Build screen → Build the deck, in a job: Highlander through
    /// highlander.rs, Commander/PDH through the generator (engine from
    /// Settings unless the request names one), then save it with a version
    /// message describing how it was built ("Generated at Bracket 3 (Tokens)").
    fn start_generate(
        self: &Arc<Self>,
        commander: String,
        theme: String,
        bracket: u8,
        options: GenerationOptions,
        colors: String,
        wizard: WizardBuild,
    ) -> Result<u64> {
        if !self.db.lock().unwrap().has_cards() {
            bail!("Download the card database first (Update card data).");
        }
        if options.format != Format::Canlander && commander.trim().is_empty() {
            bail!("Choose a commander first.");
        }
        let engine = self.clone();
        let label = if options.format == Format::Canlander { format!("Highlander {colors}") } else { commander.clone() };
        Ok(self.jobs.spawn("generate", &label, move |job| {
            let _research = crate::storage::ResearchScope::new();
            let db = CardDb::open(DB_PATH)?;
            let generated = if options.format == Format::Canlander {
                generate_highlander(&colors, &theme, bracket, options.deep_search, options.budget, &options.requests, &db, |p| {
                    job.progress(p.percent, p.step, p.detail)
                })?
            } else {
                generate_deck_with_options(
                    &commander,
                    &theme,
                    GenerationBracket { no_game_changers: wizard.no_game_changers, ..GenerationBracket::new(bracket) },
                    options.clone(),
                    &db,
                    |p| job.progress(p.percent, p.step, p.detail),
                )?
            };
            let power = if options.format.is_commander() { format!("Bracket {bracket}") } else { format!("{} power {bracket}", options.format.label()) };
            let deep = format!(
                "{}{}",
                if options.deep_search { ", deep search" } else { "" },
                if options.budget.is_set() { format!(", budget {}", options.budget.describe()) } else { String::new() }
            );
            let message = if theme.trim().is_empty() {
                format!("Generated at {power}{deep}")
            } else {
                format!("Generated at {power} ({theme}{deep})")
            };
            let mut generated = generated;
            if let Some(n) = &wizard.name {
                generated.deck.name = n.clone();
            }
            let name = engine.save_generated(generated, &message)?;
            // Deck Wizard: tune the new deck to the sliders (one version, so
            // History shows the build and the tuning separately).
            if let Some(weights) = wizard.tune {
                job.progress(97, "Tuning to your sliders", "");
                let budget_total = options.budget.total;
                match engine.wizard_result(&name, weights, budget_total, Some(bracket), 8, &|_, _, _| {}) {
                    Ok(result) => {
                        let swaps: Vec<(String, String)> = result["swaps"]
                            .as_array()
                            .map(|a| a.iter().filter_map(|s| Some((s["cut"].as_str()?.to_string(), s["add"].as_str()?.to_string()))).collect())
                            .unwrap_or_default();
                        if !swaps.is_empty() {
                            engine.apply_swaps(&name, &swaps)?;
                        }
                    }
                    Err(e) => {
                        crate::logging::record("wizard", format!("tuning skipped: {e:#}"));
                    }
                }
            }
            Ok(json!({ "name": name }))
        }))
    }

    /// The agent's answer to a change request in a Canadian Highlander deck:
    /// rebuild it with the Highlander builder in the deck's colors and play
    /// styles, keeping any card the request names, as a new deck.
    fn start_highlander_rebuild(self: &Arc<Self>, name: String, power: u8, message: String) -> u64 {
        let engine = self.clone();
        self.jobs.spawn("highlander_rebuild", &name.clone(), move |job| {
            let _research = crate::storage::ResearchScope::new();
            job.progress(5, "Reading the deck", name.clone());
            let deck = engine.load(&name)?;
            let db = CardDb::open(DB_PATH)?;
            let cards: Vec<Card> = deck.commanders.iter().chain(deck.main.iter()).filter_map(|e| db.get_card(&e.name).ok().flatten()).collect();

            // Cards the request names: ones in the deck, or whatever follows
            // "around" ("build it around Golos, Tireless Pilgrim").
            let lower = crate::data::fold_name(&message);
            let mut keep: Vec<Card> = cards
                .iter()
                .filter(|c| !c.is_basic && c.name.len() >= 4 && lower.contains(&crate::data::fold_name(&c.name)))
                .cloned()
                .collect();
            if let Some((_, rest)) = message.split_once(" around ") {
                let named = rest.trim().trim_end_matches(['.', '!', '?']);
                if let Ok(Some(card)) = db.get_card(named) {
                    if !keep.iter().any(|k| k.name == card.name) {
                        keep.push(card);
                    }
                }
            }

            // Colors: everything the current deck and the named cards use.
            let mut colors: Vec<String> = Vec::new();
            for c in cards.iter().chain(keep.iter()) {
                for ch in c.color_identity.chars() {
                    if !colors.contains(&ch.to_string()) {
                        colors.push(ch.to_string());
                    }
                }
            }
            let colors = crate::data::canonical_colors(&colors);
            // Play styles: the two strongest the current deck shows (archetype.rs).
            // Weak spot: combo/storm decks read as other themes.
            let themes: Vec<String> = crate::archetype::detect_deck_tags(&deck, &db)
                .unwrap_or_default()
                .into_iter()
                .take(2)
                .map(|t| t.name)
                .collect();
            job.progress(
                10,
                "Planning the rebuild",
                format!(
                    "colors {} · play styles {} · keeping {}",
                    if colors.is_empty() { "colorless".to_string() } else { colors.clone() },
                    if themes.is_empty() { "none found".to_string() } else { themes.join(", ") },
                    if keep.is_empty() { "nothing named".to_string() } else { keep.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ") },
                ),
            );

            let theme = themes.join(crate::archetype::THEME_SEPARATOR);
            let mut generated = generate_highlander(&colors, &theme, power, true, crate::budget::Budget::default(), &Default::default(), &db, |p| {
                job.progress(p.percent.max(12), p.step, p.detail)
            })?;

            // Named cards go in, each replacing the last spell the builder
            // added that isn't itself a named card.
            for card in &keep {
                if generated.deck.main.iter().any(|e| e.name.eq_ignore_ascii_case(&card.name)) {
                    continue;
                }
                let slot = generated.deck.main.iter().rposition(|e| {
                    !keep.iter().any(|k| k.name.eq_ignore_ascii_case(&e.name))
                        && db.get_card(&e.name).ok().flatten().map(|c| !c.type_line.to_ascii_lowercase().contains("land")).unwrap_or(false)
                });
                if let Some(slot) = slot {
                    generated.deck.main[slot] = DeckEntry::new(1, card.name.clone());
                }
            }

            generated.deck.name = format!("{name} - Rebuilt");
            let saved = engine.save_generated(generated, &format!("Rebuilt by the agent at power {power}: {}", message.trim()))?;
            Ok(json!({ "name": saved, "kept": keep.iter().map(|c| c.name.clone()).collect::<Vec<_>>() }))
        })
    }

    /// Save a generated deck under a free name with its plan (`.plan.json`,
    /// `.plan.md`) and sources; returns the name it was saved under.
    fn save_generated(&self, mut generated: GeneratedDeck, message: &str) -> Result<String> {
        let name = self.unique_name(&generated.deck.name)?;
        generated.deck.name = name.clone();
        let path = PathBuf::from(DECKS_DIR).join(format!("{name}.txt"));
        self.commit(&name, &path, &generated.deck, message)?;
        fs::write(path.with_extension("plan.md"), game_plan_markdown(&generated.plan))?;
        fs::write(path.with_extension("plan.json"), serde_json::to_string_pretty(&generated.plan)?)?;
        save_sources_for_deck(&path, &generated.plan.sources)?;
        Ok(name)
    }

    // -----------------------------------------------------------------------
    // Moxfield export
    // -----------------------------------------------------------------------

    /// Export for Moxfield's importer: each line with a printing (the deck's
    /// chosen one, else Scryfall's default) and tags, written to `exports/`.
    fn export_moxfield(&self, name: &str) -> Result<Value> {
        let deck = self.load(name)?;
        let db = self.db.lock().unwrap();
        let text = deck_to_moxfield_text(&deck, |entry| match db.printing(&entry.name) {
            Ok(Some(p)) => ExportPrinting {
                name: p.name,
                set_code: Some(p.set_code),
                collector_number: Some(p.collector_number),
            },
            _ => ExportPrinting {
                name: db.get_card(&entry.name).ok().flatten().map(|c| c.name).unwrap_or_else(|| entry.name.clone()),
                set_code: None,
                collector_number: None,
            },
        });
        let path = PathBuf::from(EXPORTS_DIR).join(format!("{}.moxfield.txt", safe_deck_filename(name)));
        fs::write(&path, &text)?;
        Ok(json!({
            "text": text,
            "path": self.root.join(&path).display().to_string(),
            "with_printings": text.lines().filter(|l| l.ends_with(|c: char| c.is_ascii_alphanumeric()) && l.contains(") ")).count(),
        }))
    }

    /// Tabletop Simulator saved object; also written straight into TTS'
    /// Saved Objects folder when TTS is installed on this computer.
    fn export_tts(&self, name: &str) -> Result<Value> {
        let deck = self.load(name)?;
        let value = crate::tts::deck_to_tts(&deck, &self.db.lock().unwrap());
        let text = serde_json::to_string_pretty(&value)?;
        let file = format!("{}.json", safe_deck_filename(name));
        let path = PathBuf::from(EXPORTS_DIR).join(format!("{}.tts.json", safe_deck_filename(name)));
        fs::write(&path, &text)?;
        let installed = if self.is_mobile() {
            None
        } else {
            crate::tts::saved_objects_dir().and_then(|dir| {
                let target = dir.join(&file);
                fs::write(&target, &text).ok().map(|_| target.display().to_string())
            })
        };
        let cards = deck.commanders.iter().chain(deck.main.iter()).map(|e| e.quantity).sum::<u32>();
        Ok(json!({
            "json": text,
            "file_name": file,
            "path": self.root.join(&path).display().to_string(),
            "installed_path": installed,
            "cards": cards,
        }))
    }

    // -----------------------------------------------------------------------
    // MPC Autofill
    // -----------------------------------------------------------------------

    /// Save Proxies → Order options (and the autofill site/browser), and apply
    /// stock, foil and cardback to orders already open.
    fn mpc_config_set(&self, args: &Value) -> Result<Value> {
        let mut current = to_value(MpcConfig::load_or_create())?;
        if let (Some(target), Some(patch)) = (current.as_object_mut(), args.get("config").and_then(Value::as_object)) {
            for (k, v) in patch {
                target.insert(k.clone(), v.clone());
            }
        }
        let config: MpcConfig = serde_json::from_value(current)?;
        config.save()?;
        // Keep open orders in sync with stock/foil.
        for order in self.mpc_orders.lock().unwrap().values_mut() {
            order.stock = config.stock.clone();
            order.foil = config.foil;
            if !config.cardback_id.is_empty() {
                order.cardback_id = config.cardback_id.clone();
            }
        }
        to_value(config)
    }

    /// Turn a deck into an MPC order (mpc.rs): one line per card (commanders,
    /// deck, optionally sideboard), with front/back names for double-faced
    /// cards so each face gets its own art slot.
    fn build_mpc_order(&self, name: &str) -> Result<MpcOrder> {
        let deck = self.load(name)?;
        let config = MpcConfig::load_or_create();
        let db = self.db.lock().unwrap();

        let mut entries = deck.commanders.clone();
        entries.extend(deck.main.iter().cloned());
        if config.include_sideboard {
            entries.extend(deck.sideboard.iter().cloned());
        }

        let lines: Vec<OrderLine> = entries
            .into_iter()
            .map(|entry| {
                let printing = db.printing(&entry.name).ok().flatten();
                let canonical = printing
                    .as_ref()
                    .map(|p| p.name.clone())
                    .or_else(|| db.get_card(&entry.name).ok().flatten().map(|c| c.name))
                    .unwrap_or_else(|| entry.name.clone());
                let faces = printing.filter(|p| p.double_faced).and_then(|_| {
                    let mut split = canonical.split(" // ");
                    match (split.next(), split.next()) {
                        (Some(f), Some(b)) => Some((f.trim().to_string(), b.trim().to_string())),
                        _ => None,
                    }
                });
                // Split, adventure and flip cards print on one face: search the
                // full name; the search also tries "fire ice" and the first half.
                let name = canonical;
                OrderLine { name, quantity: entry.quantity, faces }
            })
            .collect();

        Ok(MpcOrder::from_lines(name, &lines, &config))
    }

    /// An order plus the numbers the Proxies tab shows (slots, MPC bracket
    /// size, how many faces have art).
    fn mpc_order_view(order: &MpcOrder) -> Result<Value> {
        let (resolved, total) = order.resolved_faces();
        let mut value = to_value(order)?;
        value["total_slots"] = json!(order.total_slots());
        value["bracket"] = json!(order.bracket());
        value["resolved"] = json!(resolved);
        value["faces"] = json!(total);
        Ok(value)
    }

    /// The deck's open proxy order. With `rebuild` the order is rebuilt from
    /// the current list but keeps art already chosen for cards still in it.
    fn mpc_order(&self, name: &str, rebuild: bool) -> Result<Value> {
        let mut orders = self.mpc_orders.lock().unwrap();
        if rebuild || !orders.contains_key(name) {
            drop(orders);
            let mut fresh = self.build_mpc_order(name)?;
            orders = self.mpc_orders.lock().unwrap();
            // Keep art already chosen for cards still in the list.
            if let Some(previous) = orders.get(name) {
                for card in &mut fresh.cards {
                    if let Some(old) = previous.cards.iter().find(|c| c.name == card.name) {
                        card.front = old.front.clone();
                        if card.back.is_some() {
                            card.back = old.back.clone();
                        }
                    }
                }
                if fresh.cardback_id.is_empty() {
                    fresh.cardback_id = previous.cardback_id.clone();
                }
            }
            orders.insert(name.to_string(), fresh);
        }
        Self::mpc_order_view(orders.get(name).unwrap())
    }

    /// Proxies → Find proxy art, in a job: search MPC Autofill's community
    /// scans for every face (5–60%), then Scryfall's official art (60–98%),
    /// and attach both to the open order. If MPC Autofill can't be reached the
    /// order still gets official art, with a warning.
    fn start_mpc_search(self: &Arc<Self>, name: String) -> Result<u64> {
        self.mpc_order(&name, true)?;
        let queries = self.mpc_orders.lock().unwrap().get(&name).map(|o| o.queries()).unwrap_or_default();
        let config = MpcConfig::load_or_create();
        let engine = self.clone();
        // Card and face names for the official-art lookup.
        let faces: Vec<(String, String)> = {
            let orders = self.mpc_orders.lock().unwrap();
            let db = self.db.lock().unwrap();
            orders
                .get(&name)
                .map(|o| {
                    o.cards
                        .iter()
                        .flat_map(|c| {
                            let full = db.get_card(&c.name).ok().flatten().map(|card| card.name).unwrap_or_else(|| c.name.clone());
                            let mut v = vec![(full.clone(), c.front.query.clone())];
                            if let Some(b) = &c.back {
                                v.push((full, b.query.clone()));
                            }
                            v
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        Ok(self.jobs.spawn("mpc_search", &name.clone(), move |job| {
            job.progress(2, "Searching MPC Autofill", format!("{} faces at {}", queries.len(), config.backend_url));
            // Community scans. If the server can't be reached, carry on with
            // official art and say so.
            let mut warning = None;
            let outcome = match MpcClient::new(&config).and_then(|client| {
                client.search(&queries, &config, |done, total| {
                    let pct = 5 + (done * 55 / total.max(1)) as u16;
                    job.progress(pct, "Searching MPC Autofill", format!("{done}/{total}"));
                })
            }) {
                Ok(outcome) => outcome,
                Err(err) => {
                    warning = Some(format!("MPC Autofill search failed ({err:#}); showing official art only."));
                    crate::mpc::SearchOutcome::default()
                }
            };

            // Official scans: every distinct artwork from Scryfall.
            let mut official: HashMap<String, Vec<crate::mpc::MpcImage>> = HashMap::new();
            if config.include_official {
                let total = faces.len();
                for (i, (card, face)) in faces.iter().enumerate() {
                    let key = crate::mpc::search_query(face);
                    if !official.contains_key(&key) {
                        official.insert(key, crate::mpc::official_images(card, face));
                    }
                    job.progress(60 + (i * 38 / total.max(1)) as u16, "Finding official art on Scryfall", format!("{}/{total}", i + 1));
                }
            }

            let mut orders = engine.mpc_orders.lock().unwrap();
            let order = orders.get_mut(&name).ok_or_else(|| anyhow!("Order was closed"))?;
            order.apply_results(&outcome.results, &outcome.pending, &official, config.prefer_official);
            if order.cardback_id.is_empty() {
                if let Some(cb) = outcome.default_cardback {
                    order.cardback_id = cb;
                }
            }
            let not_found: Vec<String> = order
                .cards
                .iter()
                .flat_map(|c| std::iter::once(&c.front).chain(c.back.iter()))
                .filter(|f| f.candidates.is_empty() && f.pending_ids.is_empty())
                .map(|f| f.query.clone())
                .collect();
            let mut view = Self::mpc_order_view(order)?;
            view["not_found"] = json!(not_found);
            view["warning"] = json!(warning);
            Ok(view)
        }))
    }

    /// Load the rest of a face's MPC Autofill results.
    fn mpc_more(&self, name: &str, index: usize, back: bool) -> Result<Value> {
        let pending = {
            let orders = self.mpc_orders.lock().unwrap();
            let order = orders.get(name).ok_or_else(|| anyhow!("Open the MPC order first."))?;
            let card = order.cards.get(index).ok_or_else(|| anyhow!("No card at {index}"))?;
            let face = if back { card.back.as_ref().unwrap_or(&card.front) } else { &card.front };
            face.pending_ids.clone()
        };
        let config = MpcConfig::load_or_create();
        let metadata = if pending.is_empty() { HashMap::new() } else { MpcClient::new(&config)?.images(&pending)? };
        let mut orders = self.mpc_orders.lock().unwrap();
        let order = orders.get_mut(name).ok_or_else(|| anyhow!("Open the MPC order first."))?;
        let card = order.cards.get_mut(index).ok_or_else(|| anyhow!("No card at {index}"))?;
        let face = match (back, card.back.as_mut()) {
            (true, Some(b)) => b,
            _ => &mut card.front,
        };
        let mut more: Vec<crate::mpc::MpcImage> = pending.iter().filter_map(|id| metadata.get(id).cloned()).collect();
        crate::mpc::rank_images(&mut more, &config.preferred_sources);
        // Keep official scans where they were; add community images after
        // the community images already shown.
        let insert_at = face.candidates.iter().rposition(|c| !c.official).map(|i| i + 1).unwrap_or(if config.prefer_official { face.candidates.len() } else { 0 });
        let added = more.len();
        let had_any = !face.candidates.is_empty();
        for (k, img) in more.into_iter().enumerate() {
            face.candidates.insert(insert_at + k, img);
        }
        // Keep the same image selected when images were inserted before it.
        if had_any && insert_at <= face.selected {
            face.selected += added;
        }
        face.pending_ids.clear();
        Self::mpc_order_view(order)
    }

    /// Pick which image a card face uses.
    fn mpc_select(&self, name: &str, index: usize, back: bool, selected: usize) -> Result<Value> {
        let mut orders = self.mpc_orders.lock().unwrap();
        let order = orders.get_mut(name).ok_or_else(|| anyhow!("Open the MPC order first."))?;
        let card = order.cards.get_mut(index).ok_or_else(|| anyhow!("No card at {index}"))?;
        let face = match (back, card.back.as_mut()) {
            (true, Some(b)) => b,
            _ => &mut card.front,
        };
        if selected < face.candidates.len() {
            face.selected = selected;
        }
        Self::mpc_order_view(order)
    }

    /// Proxies → Export order, in a job (official scans are downloaded first).
    fn start_mpc_export(self: &Arc<Self>, name: String) -> u64 {
        let engine = self.clone();
        self.jobs.spawn("mpc_export", &name.clone(), move |job| {
            job.progress(5, "Preparing the order", "");
            engine.mpc_export(&name, |done, total| {
                job.progress(5 + (done * 90 / total.max(1)) as u16, "Downloading official scans", format!("{done}/{total}"));
            })
        })
    }

    /// Export the order and hand it to the MPC Autofill desktop tool, which
    /// fills the project into the printing site in a browser.
    fn start_mpc_autofill(self: &Arc<Self>, name: String) -> u64 {
        let engine = self.clone();
        self.jobs.spawn("mpc_autofill", &name.clone(), move |job| {
            if engine.is_mobile() || !crate::mpc_autofill::supported() {
                bail!("MPC Autofill runs on Windows, Linux and macOS. Export the order here and run it on a computer.");
            }
            job.progress(5, "Preparing the order", "");
            let exported = engine.mpc_export(&name, |done, total| {
                job.progress(5 + (done * 40 / total.max(1)) as u16, "Downloading official scans", format!("{done}/{total}"));
            })?;
            let Some(xml_path) = exported["xml_path"].as_str() else {
                bail!("{}", exported["error"].as_str().unwrap_or("The order couldn't be written for MPC Autofill."));
            };
            let exe = match crate::mpc_autofill::installed_executable() {
                Some(exe) => exe,
                None => {
                    job.progress(45, "Downloading MPC Autofill", format!("{} from GitHub (first time only)", crate::mpc_autofill::TOOL_VERSION));
                    crate::mpc_autofill::install(|done, total| {
                        job.progress(45 + (done * 45 / total.max(1)) as u16, "Downloading MPC Autofill", format!("{done} of {total} MB"));
                    })?
                }
            };
            job.progress(95, "Starting MPC Autofill", "");
            let config = MpcConfig::load_or_create();
            let stem = safe_deck_filename(&name);
            let terminal = crate::mpc_autofill::launch(&exe, Path::new(xml_path), &stem, &config.autofill_site, &config.autofill_browser)?;
            Ok(json!({
                "terminal": terminal,
                "site": config.autofill_site,
                "browser": config.autofill_browser,
                "run_dir": engine.root.join(crate::mpc_autofill::run_dir(&stem)).display().to_string(),
                "cards": exported["text"].as_str().map(|t| t.lines().count()).unwrap_or(0),
            }))
        })
    }

    /// Write the order files to `exports/`: the XML MPC Autofill reads (with
    /// official scans saved locally and referenced by path) and a plain card
    /// list for mpcfill.com. Also used by "Fill on MakePlayingCards".
    fn mpc_export(&self, name: &str, progress: impl FnMut(usize, usize)) -> Result<Value> {
        let order = {
            let orders = self.mpc_orders.lock().unwrap();
            orders.get(name).cloned()
        };
        let mut order = match order {
            Some(o) => o,
            None => self.build_mpc_order(name)?,
        };
        // Official scans aren't on Google Drive: save them next to the order
        // and reference the files (MPC Autofill desktop tool v4+).
        let images_dir = PathBuf::from(EXPORTS_DIR).join(format!("{} images", safe_deck_filename(name)));
        let (official, failed) = crate::mpc::localize_official(&mut order, &images_dir, progress)?;
        let base = PathBuf::from(EXPORTS_DIR).join(safe_deck_filename(name));
        let text_path = base.with_extension("mpc.txt");
        let text = order.to_text();
        fs::write(&text_path, &text)?;
        let (xml, xml_path, error) = match order.to_xml() {
            Ok(xml) => {
                let path = base.with_extension("mpc.xml");
                fs::write(&path, &xml)?;
                (Some(xml), Some(self.root.join(path).display().to_string()), None)
            }
            Err(err) => (None, None, Some(err.to_string())),
        };
        Ok(json!({
            "text": text,
            "text_path": self.root.join(text_path).display().to_string(),
            "xml": xml,
            "xml_path": xml_path,
            "error": error,
            "file_stem": safe_deck_filename(name),
            "official_images": official,
            "download_failed": failed,
            "images_dir": if official > 0 { Some(self.root.join(&images_dir).display().to_string()) } else { None },
        }))
    }

    // -----------------------------------------------------------------------
    // AI
    // -----------------------------------------------------------------------

    /// Settings → AI model and the Agent tab: provider, model, built-in engine
    /// availability, downloadable models (and which are installed/loaded),
    /// disk use, whether a runtime is running.
    fn ai_status(&self) -> Result<Value> {
        let config = AiConfig::load_or_create();
        let presets = |p| {
            model_presets(p)
                .iter()
                .map(|m| json!({ "name": m.name, "model": m.model, "description": m.description }))
                .collect::<Vec<_>>()
        };
        let runtime = self.ai_runtime.lock().unwrap();
        let built_in = crate::local_llm::available();
        let models: Vec<Value> = crate::local_llm::PRESETS
            .iter()
            .map(|p| json!({
                "model": p.id,
                "name": p.name,
                "description": p.description,
                "size_mb": p.size_mb,
                "installed": crate::local_llm::is_installed(p),
            }))
            .collect();
        let disk_mb: u64 = crate::local_llm::PRESETS.iter().map(crate::local_llm::disk_mb).sum();
        Ok(json!({
            "disk_mb": disk_mb,
            "loaded": crate::local_llm::loaded_model(),
            // Android has no llama.cpp or Ollama server; it needs the engine
            // compiled into the app (or an online API).
            "available": built_in || !self.is_mobile(),
            "built_in": built_in,
            "uses_built_in": config.uses_built_in(),
            "models": models,
            "running": runtime.is_some(),
            "status": runtime.as_ref().map(|r| r.status_line()),
            "config": {
                "provider": config.provider,
                "model": config.model,
                "base_url": config.base_url,
                "api_base_url": config.api_base_url,
                "api_model": config.api_model,
                "has_api_key": !config.api_key.is_empty(),
                "web_research": config.web_research,
            },
            "presets": {
                "llama_cpp": presets(AiProvider::LlamaCpp),
                "ollama": presets(AiProvider::Ollama),
            },
        }))
    }

    /// Save AI settings. Choosing a provider also points the app at that
    /// provider's default address and model; for online APIs the API address
    /// and model become the active ones.
    fn ai_config_set(&self, args: &Value) -> Result<Value> {
        let mut config = AiConfig::load_or_create();
        if let Some(provider) = opt::<AiProvider>(args, "provider") {
            // Also points the app at that provider's address and model.
            config.set_provider(provider);
        }
        if let Some(model) = opt::<String>(args, "model") {
            config.model = model;
        }
        if let Some(url) = opt::<String>(args, "api_base_url") {
            config.api_base_url = url;
        }
        if let Some(model) = opt::<String>(args, "api_model") {
            config.api_model = model;
        }
        if let Some(key) = opt::<String>(args, "api_key") {
            config.api_key = key;
        }
        if let Some(web) = opt::<bool>(args, "web_research") {
            config.web_research = web;
        }
        if config.provider == AiProvider::Api {
            // The online API's address and model are what get called.
            config.base_url = config.api_base_url.clone();
            config.model = config.api_model.clone();
        }
        config.save()?;
        self.ai_status()
    }

    /// Settings → AI model → Start, in a job: start (or load) the configured
    /// local AI; on Android only if the built-in engine exists.
    fn start_ai_runtime(self: &Arc<Self>) -> u64 {
        if let Some(id) = self.jobs.running("ai_start", "") {
            return id;
        }
        let engine = self.clone();
        self.jobs.spawn("ai_start", "", move |job| {
            if engine.is_mobile() && !crate::local_llm::available() {
                bail!("The local AI model isn't available on Android.");
            }
            job.progress(10, "Starting AI backend", "Loading the model into memory.");
            let runtime = LocalAiRuntime::ensure_running()?;
            let line = runtime.status_line();
            *engine.ai_runtime.lock().unwrap() = Some(runtime);
            Ok(json!({ "status": line }))
        })
    }

    /// Download a built-in AI model, reporting progress in megabytes.
    fn start_model_download(self: &Arc<Self>, id: String) -> Result<u64> {
        let preset = crate::local_llm::preset(&id).ok_or_else(|| anyhow!("Unknown model {id}"))?;
        if let Some(job) = self.jobs.running("ai_model_download", preset.id) {
            return Ok(job);
        }
        let engine = self.clone();
        Ok(self.jobs.spawn("ai_model_download", preset.id, move |job| {
            job.progress(1, format!("Downloading the {} model", preset.name), format!("{} MB", preset.size_mb));
            crate::local_llm::download(preset, |done, total| {
                let pct = if total == 0 { 0 } else { (done * 99 / total) as u16 };
                job.progress(pct.max(1), format!("Downloading the {} model", preset.name), format!("{done} of {total} MB"));
            })?;
            // Use the model just downloaded, unless an online AI is set up
            // (switching is one tap on the model's Use button).
            let mut config = AiConfig::load_or_create();
            if !(config.provider == AiProvider::Api && !config.api_key.is_empty()) {
                config.set_provider(AiProvider::LlamaCpp);
                config.model = preset.id.to_string();
                config.save()?;
            }
            engine.ai_status()
        }))
    }

    /// What the Agent tab shows when opened: chat, last brief, last results.
    fn agent_state(&self, name: &str) -> Result<Value> {
        let path = self.deck_path(name)?;
        let history = load_history(&path);
        Ok(json!({
            "chat": history.agent_chat,
            "brief": history.agent_last_brief,
            "agent": history.latest_agent,
        }))
    }

    /// Agent tab → a change request, in a job: run the optimizer
    /// (deep_agent.rs) for the requested bracket and testing depth. The brief
    /// includes the player's last 4 chat messages, and the goal (fast win or
    /// stax lock) is read from the request. Results are saved to the deck's
    /// agent history for the Agent tab.
    fn start_agent(self: &Arc<Self>, args: &Value) -> Result<u64> {
        let name: String = arg(args, "name")?;
        let bracket: u8 = opt(args, "bracket").unwrap_or(3);
        // The goal comes from what the user asks for; an explicit one (older
        // clients) still wins.
        let explicit_goal = match opt::<String>(args, "goal").as_deref() {
            Some("stax") | Some("stax_lock") => Some(OptimizationGoal::StaxLock),
            Some("fast") | Some("fast_win") => Some(OptimizationGoal::FastWin),
            _ => None,
        };
        let intensity = match opt::<String>(args, "intensity").as_deref() {
            Some("quick") => TestingIntensity::Quick,
            Some("thorough") => TestingIntensity::Thorough,
            Some("exhaustive") => TestingIntensity::Exhaustive,
            _ => TestingIntensity::Standard,
        };
        let rounds: u16 = match intensity {
            TestingIntensity::Quick => 1,
            TestingIntensity::Standard => 3,
            TestingIntensity::Thorough => 5,
            TestingIntensity::Exhaustive => 8,
        };
        let brief: String = opt(args, "brief").unwrap_or_default();
        let archetype: Option<String> = opt(args, "archetype");

        if let Some(id) = self.jobs.running("agent", &name) {
            return Ok(id);
        }
        let engine = self.clone();
        Ok(self.jobs.spawn("agent", &name.clone(), move |job| {
            let _research = crate::storage::ResearchScope::new();
            let deck = engine.load(&name)?;
            let path = engine.deck_path(&name)?;
            let db = CardDb::open(DB_PATH)?;
            let (_, sources) = engine.current_sources(&name)?;
            let user_refs: Vec<DeckSource> = sources.into_iter().filter(|s| s.user_provided).collect();

            // Fold recent chat direction into the brief, like the old Chat screen.
            let history = load_history(&path);
            let chat_direction: Vec<String> = history
                .agent_chat
                .iter()
                .rev()
                .filter(|m| m.role == "user")
                .take(4)
                .map(|m| m.content.clone())
                .collect();
            let mut full_brief = brief.clone();
            if !chat_direction.is_empty() {
                full_brief.push_str("\n\nRecent direction from chat:\n");
                for line in chat_direction.iter().rev() {
                    full_brief.push_str(&format!("- {line}\n"));
                }
            }

            let goal = explicit_goal.unwrap_or_else(|| goal_from_request(&full_brief));
            job.log(format!(
                "Goal from your request: {}",
                if goal == OptimizationGoal::StaxLock { "lock the table (stax)" } else { "win efficiently" }
            ));

            let result = run_optimization_agent(
                &deck,
                &db,
                bracket,
                goal,
                archetype,
                Some(full_brief.clone()).filter(|b| !b.trim().is_empty()),
                user_refs,
                intensity,
                None,
                rounds,
                |p| {
                    job.progress(p.percent as u16, p.task.clone(), p.detail.clone());
                    if let Some(done) = &p.completed {
                        job.log(format!("✓ {done}"));
                    }
                },
            )?;

            let _ = save_agent_session(
                &path,
                &history.agent_chat,
                &brief,
                Some(&result.research),
                Some(&result),
                history.latest_meta_matchup.as_ref(),
            );
            to_value(&result)
        }))
    }

    /// "Ask about this deck", in a job: gather the deck's facts, answer with
    /// the AI model (steps and streamed text show in the chat via `partial`),
    /// or, without one, from Commander Lab's own analysis, then save the turn.
    fn start_chat(self: &Arc<Self>, name: String, message: String) -> Result<u64> {
        if message.trim().is_empty() {
            bail!("Type a message first.");
        }
        let engine = self.clone();
        Ok(self.jobs.spawn("agent_chat", &name.clone(), move |job| {
            let _research = crate::storage::ResearchScope::new();
            job.progress(10, "Reading the deck", name.clone());
            let deck = engine.load(&name)?;
            let path = engine.deck_path(&name)?;
            let db = CardDb::open(DB_PATH)?;
            if !db.has_cards() {
                bail!("Download the card database first (Update card data).");
            }
            let history = load_history(&path);
            let plan = engine.cached_plan(&name);
            let mut facts = crate::deck_chat::gather(&deck, &db, engine.cached_combos(&name), plan.as_ref())?;
            facts.build = crate::deck_chat::build_story(plan.as_ref(), &versions::list(&name));
            let turns: Vec<(String, String)> = history
                .agent_chat
                .iter()
                .filter(|m| m.role == "user" || m.role == "assistant")
                .map(|m| (m.role.clone(), m.content.clone()))
                .collect();
            struct Progress<'a>(&'a crate::jobs::JobHandle, std::sync::Mutex<Vec<String>>);
            impl crate::deck_chat::AnswerProgress for Progress<'_> {
                /// Each step the answer takes becomes a progress line in the
                /// job, and is kept to save with the answer.
                fn step(&self, step: &str, detail: String) {
                    self.1.lock().unwrap().push(if detail.is_empty() { step.to_string() } else { format!("{step} — {detail}") });
                    self.0.progress(50, step, detail);
                }
                /// The answer so far goes into the job's `partial` text.
                fn text(&self, text: &str) {
                    self.0.partial(text);
                }
            }
            let progress = Progress(&job, Default::default());
            let reply = match crate::deck_chat::ai_answer(&facts, &db, &turns, &message, &history.agent_last_brief, &progress) {
                Ok(reply) if !reply.is_empty() => reply,
                result => {
                    // Someone who set up an online AI should hear why it didn't answer.
                    let failure = match (&result, AiConfig::load_or_create().provider) {
                        (Err(err), AiProvider::Api) => format!(" (The online AI didn't answer: {err:#}.)"),
                        _ => String::new(),
                    };
                    let how = if crate::local_llm::available() {
                        "download and start an AI model in Settings → AI model"
                    } else if engine.is_mobile() {
                        "add an online AI key in Settings → AI model"
                    } else {
                        "start an AI model in Settings → AI model"
                    };
                    format!(
                        "{}\n\n_Answered from Commander Lab's own analysis. For open-ended questions, {how}.{failure}_",
                        crate::deck_chat::offline_answer(&facts, &message)
                    )
                }
            };
            let mut chat = history.agent_chat.clone();
            chat.push(AgentChatMessage { role: "user".into(), content: message.clone(), steps: Vec::new() });
            // Only playbook answers have steps worth keeping.
            let steps = std::mem::take(&mut *progress.1.lock().unwrap());
            let steps = if steps.iter().any(|s| s.starts_with("Playbook:")) { steps } else { Vec::new() };
            chat.push(AgentChatMessage { role: "assistant".into(), content: reply, steps });
            save_agent_session(
                &path,
                &chat,
                &history.agent_last_brief,
                history.latest_research.as_ref(),
                history.latest_agent.as_ref(),
                history.latest_meta_matchup.as_ref(),
            )?;
            Ok(json!({ "chat": chat }))
        }))
    }

    /// Clear the deck's chat history.
    fn chat_clear(&self, name: &str) -> Result<Value> {
        let path = self.deck_path(name)?;
        let history = load_history(&path);
        save_agent_session(
            &path,
            &[],
            &history.agent_last_brief,
            history.latest_research.as_ref(),
            history.latest_agent.as_ref(),
            history.latest_meta_matchup.as_ref(),
        )?;
        Ok(json!({ "chat": [] }))
    }

    /// Agent results → Save as new deck: the best version, or a chosen round.
    fn agent_save(&self, name: &str, iteration: Option<usize>) -> Result<Value> {
        let path = self.deck_path(name)?;
        let agent = load_history(&path)
            .latest_agent
            .ok_or_else(|| anyhow!("Run the agent first."))?;
        let generated = match iteration {
            Some(i) => agent
                .top_iterations
                .get(i)
                .map(|it| it.deck.clone())
                .ok_or_else(|| anyhow!("No iteration {i}"))?,
            None => agent.best.clone(),
        };
        let mut generated = generated;
        generated.deck.name = format!("{name} - Agent B{}", agent.target_bracket);
        let saved = self.save_generated(generated, "Saved from the AI Agent")?;
        Ok(json!({ "name": saved }))
    }
}

impl Engine {
    // -----------------------------------------------------------------------
    // Printings
    // -----------------------------------------------------------------------

    /// Card sheet → choose a printing or toggle foil for a card in the deck.
    fn set_printing(&self, name: &str, args: &Value) -> Result<Value> {
        let mut deck = self.load(name)?;
        let zone: String = opt(args, "zone").unwrap_or_else(|| "main".into());
        let card: String = arg(args, "card")?;
        let set_code: Option<String> = opt::<String>(args, "set_code").filter(|s| !s.is_empty());
        let number: Option<String> = opt::<String>(args, "collector_number").filter(|s| !s.is_empty());
        let foil: Option<bool> = opt(args, "foil");
        let list = Self::zone_mut(&mut deck, &zone)?;
        let entry = list
            .iter_mut()
            .find(|e| e.name.eq_ignore_ascii_case(&card))
            .ok_or_else(|| anyhow!("{card} is not in that part of the deck."))?;
        if args.get("set_code").is_some() {
            entry.set_code = set_code.map(|s| s.to_ascii_uppercase());
            entry.collector_number = number;
        }
        if let Some(f) = foil {
            entry.foil = f;
        }
        let message = match (&entry.set_code, &entry.collector_number) {
            (Some(set), Some(num)) => format!(
                "Changed {} to {set} #{num}{}",
                entry.name,
                if entry.foil { " (foil)" } else { "" }
            ),
            _ => format!("Reset {} to the default printing", entry.name),
        };
        self.save(name, &deck, &message)?;
        self.deck(name)
    }

    // -----------------------------------------------------------------------
    // Version history
    // -----------------------------------------------------------------------

    /// History tab: every saved version with its message and changes.
    fn versions(&self, name: &str) -> Result<Value> {
        let path = self.deck_path(name)?;
        let mut list = versions::list(name);
        if list.is_empty() {
            if let Ok(deck) = parse_deck_file(&path) {
                versions::record(name, &deck, "Starting version")?;
                list = versions::list(name);
            }
        }
        list.reverse();
        to_value(list)
    }

    /// Restore an earlier version (saved as a new version, so it can be undone).
    fn restore_version(&self, name: &str, id: u64) -> Result<Value> {
        let mut deck = versions::load(name, id)?;
        deck.name = name.to_string();
        let when = chrono::DateTime::from_timestamp_millis(id as i64)
            .map(|t| t.with_timezone(&chrono::Local).format("%b %-d, %H:%M").to_string())
            .unwrap_or_else(|| id.to_string());
        self.save(name, &deck, &format!("Restored the version from {when}"))?;
        self.deck(name)
    }

    // -----------------------------------------------------------------------
    // Sharing
    // -----------------------------------------------------------------------

    /// Share dialog: text code and QR image. "Extras" adds printings, foils,
    /// sideboard, Considering and tags; `has_extras` says whether there are any.
    fn share(&self, name: &str, extras: bool) -> Result<Value> {
        let deck = self.load(name)?;
        let codes = share::encode_deck(name, &deck, extras)?;
        let (svg, error) = match share::qr_svg(&codes.qr) {
            Ok(svg) => (Some(svg), None),
            Err(err) => (None, Some(err.to_string())),
        };
        let has_extras = !deck.sideboard.is_empty()
            || deck.commanders.iter().chain(deck.main.iter()).any(|e| e.set_code.is_some() || e.foil);
        Ok(json!({
            "code": codes.text,
            "svg": svg,
            "error": error,
            "extras": extras,
            "has_extras": has_extras,
            "qr_version": share::qr_version(&codes.qr),
        }))
    }

    /// Add a deck from a share code (any version), under a free name.
    fn import_share(&self, code: &str, name: Option<String>) -> Result<Value> {
        let (shared_name, text) = share::decode(code)?;
        let wanted = name.filter(|n| !n.trim().is_empty()).unwrap_or(shared_name);
        let final_name = self.unique_name(&wanted)?;
        let mut deck = parse_deck_text(&final_name, &text)?;
        deck.name = final_name.clone();
        let path = PathBuf::from(DECKS_DIR).join(format!("{final_name}.txt"));
        self.commit(&final_name, &path, &deck, "Imported from a share code")?;
        Ok(json!({ "name": final_name }))
    }

    // -----------------------------------------------------------------------
    // Play guide and improvements
    // -----------------------------------------------------------------------

    /// The last combo check, re-filtered for the deck as it is now: results
    /// saved by older versions (or before a format change) can hold combos
    /// with cards the format doesn't allow.
    fn cached_combos(&self, name: &str) -> Option<ComboReport> {
        let path = self.deck_path(name).ok()?;
        let mut report: ComboReport = fs::read_to_string(path.with_extension("combos.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())?;
        let deck = self.load(name).ok()?;
        let db = CardDb::open(DB_PATH).ok()?;
        let fit = ComboFit::new(&deck, &db);
        report.variants.retain(|c| fit.missing(c, &db).is_some());
        report.possible.retain(|c| fit.missing(c, &db).is_some());
        report.included = report.variants.iter().filter(|v| !v.almost).count();
        report.almost_included = report.variants.iter().filter(|v| v.almost).count();
        Some(report)
    }

    /// Combos legal for this deck's commander, colors and format, up to a
    /// bracket, whether or not the deck runs them yet.
    fn start_legal_combos(self: &Arc<Self>, name: String, bracket: Option<u8>) -> u64 {
        let engine = self.clone();
        self.jobs.spawn("legal_combos", &name.clone(), move |job| {
            let deck = engine.load(&name)?;
            let db = CardDb::open(DB_PATH)?;
            let fit = ComboFit::new(&deck, &db);
            let legal = spellbook_legal(deck.format);
            let ci = if fit.identity.is_empty() { "c".to_string() } else { fit.identity.to_lowercase() };
            let mut queries: Vec<(bool, String)> =
                fit.commanders.iter().map(|c| (true, format!("card:\"{}\" ci<={ci} legal:{legal}", c.name))).collect();
            queries.push((false, format!("ci<={ci} legal:{legal}")));
            let mut found: Vec<(bool, ComboLine)> = Vec::new();
            for (i, (from_commander, query)) in queries.iter().enumerate() {
                job.progress(
                    (15 + i * 60 / queries.len()) as u16,
                    if *from_commander { "Combos with your commander" } else { "Combos in your colors" },
                    query.clone(),
                );
                for mut combo in search_combos_lenient(query, if *from_commander { 100 } else { 250 }) {
                    if found.iter().any(|(_, f)| f.id == combo.id) {
                        continue;
                    }
                    // Brackets are Commander's; other formats list everything.
                    if deck.format.is_commander() {
                        if let (Some(max), Some(b)) = (bracket, combo.bracket) {
                            if b > max {
                                continue;
                            }
                        }
                    }
                    let Some(need) = fit.missing(&combo, &db) else { continue };
                    combo.almost = need.len() == 1;
                    combo.missing = need;
                    found.push((*from_commander, combo));
                }
            }
            found.sort_by_key(|(from_commander, c)| (!*from_commander, c.missing.len()));
            let combos: Vec<ComboLine> = found.into_iter().map(|(_, c)| c).take(80).collect();
            let report = ComboReport { possible: combos.clone(), ..Default::default() };
            let cards = combo_card_images(&report, &deck, &db);
            Ok(json!({ "combos": combos, "cards": cards, "format": deck.format.label(), "identity": fit.identity }))
        })
    }

    /// The deck's saved game plan, if it was generated (or the agent saved it).
    fn cached_plan(&self, name: &str) -> Option<GamePlan> {
        let path = self.deck_path(name).ok()?;
        fs::read_to_string(path.with_extension("plan.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
    }

    /// How to play tab (guide.rs), using the saved combos and plan if any.
    fn guide(&self, name: &str) -> Result<Value> {
        let deck = self.load(name)?;
        let combos = self.cached_combos(name);
        let plan = self.cached_plan(name);
        let db = self.db.lock().unwrap();
        if !db.has_cards() {
            bail!("Download the card database first (Update card data).");
        }
        let analysis = analyze_deck(&deck, &db)?;
        let guide = build_guide(&deck, &db, &analysis, combos.as_ref(), plan.as_ref())?;
        let mut value = to_value(guide)?;
        value["has_combos"] = json!(combos.is_some());
        Ok(value)
    }

    /// Suggestions tab, in a job: cards to add from several sources, each
    /// filtered to the format, colors and cards not already in the deck:
    /// combo completions (from the last combo check), EDHREC or PDHREC synergy
    /// and popularity, rules-text matches for the deck's play styles, and role
    /// gaps from the analysis.
    fn start_recommendations(self: &Arc<Self>, name: String) -> u64 {
        if let Some(id) = self.jobs.running("recommendations", &name) {
            return id;
        }
        let engine = self.clone();
        self.jobs.spawn("recommendations", &name.clone(), move |job| {
            let _research = crate::storage::ResearchScope::new();
            let deck = engine.load(&name)?;
            let db = CardDb::open(DB_PATH)?;
            let commanders: Vec<Card> = deck.commanders.iter().filter_map(|e| db.get_card(&e.name).ok().flatten()).collect();
            let mut identity = String::new();
            let main_cards: Vec<Card> = deck.main.iter().filter_map(|e| db.get_card(&e.name).ok().flatten()).collect();
            for c in ['W', 'U', 'B', 'R', 'G'] {
                let has = if commanders.is_empty() {
                    main_cards.iter().any(|card| card.color_identity.contains(c))
                } else {
                    commanders.iter().any(|card| card.color_identity.contains(c))
                };
                if has {
                    identity.push(c);
                }
            }
            let format = deck.format;
            let in_deck: std::collections::HashSet<String> = deck
                .commanders
                .iter()
                .chain(deck.main.iter())
                .filter_map(|e| db.get_card(&e.name).ok().flatten().map(|c| c.name.to_lowercase()))
                .collect();
            let fits = |card: &Card| {
                format.card_allowed(card).is_ok()
                    && !card.is_basic
                    && !in_deck.contains(&card.name.to_lowercase())
                    && (identity.is_empty() && commanders.is_empty() || identity_subset(&card.color_identity, &identity))
            };

            let mut sections = Vec::new();

            // Cards that complete a combo you're one card away from.
            if let Some(report) = engine.cached_combos(&name) {
                let mut items = Vec::new();
                for line in report.variants.iter().filter(|v| v.almost) {
                    for piece in &line.cards {
                        if let Ok(Some(card)) = db.get_card(piece) {
                            if fits(&card) && !items.iter().any(|i: &Value| i["card"]["name"] == card.name) {
                                items.push(json!({
                                    "card": engine.card_view(&db, card),
                                    "reason": format!("Completes {}: {}", line.cards.join(" + "), line.result.lines().next().unwrap_or("")),
                                }));
                            }
                        }
                    }
                }
                if !items.is_empty() {
                    items.truncate(24);
                    sections.push(json!({ "id": "combos", "title": "Completes a combo", "items": items }));
                }
            }

            job.progress(20, if format == Format::Pdh { "Reading PDHREC for your commander" } else { "Reading EDHREC for your commander" }, "");
            let theme = engine.cached_plan(&name).and_then(|p| p.primary_tags.first().cloned()).unwrap_or_default();
            let signals = if commanders.is_empty() {
                Vec::new()
            } else if format == Format::Pdh {
                // Pauper Commander: PDHREC instead of EDHREC.
                let names: Vec<String> = commanders.iter().map(|c| c.name.clone()).collect();
                crate::format_sources::pdhrec_commander(&names).map(|p| p.signals()).unwrap_or_default()
            } else {
                commander_build_cards(&commanders, &theme, 300)
            };
            job.progress(70, "Ranking suggestions", format!("{} candidates", signals.len()));

            let mut synergy = Vec::new();
            let mut popular = Vec::new();
            for signal in &signals {
                let Ok(Some(card)) = db.get_card(&signal.name) else { continue };
                if !fits(&card) {
                    continue;
                }
                let pct = (signal.inclusion_pct() * 100.0).round();
                let item = json!({
                    "card": engine.card_view(&db, card),
                    "reason": if signal.synergy > 0.0 {
                        format!("In {pct}% of decks · +{:.0}% synergy", signal.synergy * 100.0)
                    } else {
                        format!("In {pct}% of this commander's decks")
                    },
                    "inclusion": pct,
                    "synergy": signal.synergy,
                });
                if signal.synergy >= 0.15 {
                    synergy.push(item);
                } else {
                    popular.push(item);
                }
            }
            synergy.truncate(36);
            popular.truncate(48);
            if !synergy.is_empty() {
                sections.push(json!({ "id": "synergy", "title": "High synergy with your commander", "items": synergy }));
            }
            if !popular.is_empty() {
                sections.push(json!({ "id": "popular", "title": "Popular in decks like yours", "items": popular }));
            }

            // Deep card search: cards whose rules text fits the deck's play
            // styles, including ones no decklist runs.
            job.progress(85, "Reading rules text for your play styles", "");
            let mut themes: Vec<String> = engine.cached_plan(&name).map(|p| p.primary_tags).unwrap_or_default();
            if themes.is_empty() {
                themes = crate::archetype::detect_deck_tags(&deck, &db)
                    .unwrap_or_default()
                    .into_iter()
                    .take(2)
                    .map(|t| t.name)
                    .collect();
            }
            themes.truncate(3);
            if !themes.is_empty() {
                let finds = deep_search_excluding(&db, &themes, Some(&identity), format, 80, &in_deck).unwrap_or_default();
                let items: Vec<Value> = finds
                    .into_iter()
                    .filter_map(|f| db.get_card(&f.name).ok().flatten().map(|c| (f, c)))
                    .filter(|(_, c)| fits(c))
                    .take(30)
                    .map(|(f, c)| json!({ "card": engine.card_view(&db, c), "reason": f.reason }))
                    .collect();
                if !items.is_empty() {
                    sections.push(json!({ "id": "deep", "title": "Found by rules text", "items": items }));
                }
            }

            // Role gaps from the deck analysis.
            if let Ok(analysis) = analyze_deck(&deck, &db) {
                let items: Vec<Value> = analysis
                    .add_suggestions
                    .iter()
                    .filter_map(|s| db.get_card(&s.card).ok().flatten().map(|c| (s, c)))
                    .filter(|(_, c)| fits(c))
                    .take(30)
                    .map(|(s, c)| json!({ "card": engine.card_view(&db, c), "reason": format!("Fills a gap: {}", s.role) }))
                    .collect();
                if !items.is_empty() {
                    sections.push(json!({ "id": "gaps", "title": "Fills a gap in your deck", "items": items }));
                }
            }

            Ok(json!({ "sections": sections, "theme": theme }))
        })
    }

    /// Most played commanders for the Build screen, from the source that
    /// knows the format: EDHREC for Commander ("year" most played, "week"
    /// trending), EDHREC filtered to Arena for Brawl, PDHREC for Pauper.
    ///
    /// With `words` ("voltron", "elves"), the commanders EDHREC lists for the
    /// matching tag instead (Commander and Brawl). `colors` ("WUB") keeps
    /// commanders with those colours: exactly those with `exact` (a guild or
    /// shard name was typed), at least those otherwise.
    fn popular_commanders(&self, format: String, period: String, words: String, colors: String, exact: bool) -> Result<Value> {
        let format = Format::parse(&format);
        let db = CardDb::open(DB_PATH)?;
        let colors: String = colors.to_ascii_uppercase().chars().filter(|c| "WUBRGC".contains(*c)).collect();
        let fits_colors = |cards: &[Card]| -> bool {
            if colors.is_empty() {
                return true;
            }
            let mut id = String::new();
            for c in cards {
                for ch in c.color_identity.chars() {
                    if !id.contains(ch) {
                        id.push(ch);
                    }
                }
            }
            if colors == "C" {
                return id.is_empty();
            }
            let has_all = colors.chars().all(|c| id.contains(c));
            if exact { has_all && id.chars().all(|c| colors.contains(c)) } else { has_all }
        };
        let words = words.trim().to_string();
        let mut matched_tag: Option<String> = None;
        let (list, keep): (crate::format_sources::PopularList, Box<dyn Fn(&Card) -> bool>) = if !words.is_empty() && format == Format::Pdh {
            // PDHREC has no theme pages: Scryfall (Tagger tags and card
            // text) finds the creatures that can lead the theme, and
            // PDHREC's deck counts put the most played first.
            // "control voltron" is two themes; "+1/+1 counters" is one.
            let themes: Vec<String> = match crate::format_sources::match_edhrec_tag(&words) {
                Some(t) if words.split_whitespace().count() == 1 || t.name.split_whitespace().count() > 1 => vec![t.name],
                _ => words
                    .split_whitespace()
                    .filter(|w| w.len() > 2)
                    .map(|w| crate::format_sources::match_edhrec_tag(w).map(|t| t.name).unwrap_or_else(|| w.to_string()))
                    .collect(),
            };
            let label = themes.join(" + ");
            matched_tag = Some(label.clone());
            // Scryfall finds the creatures that can lead these themes (its
            // tags and their card text); PDHREC's deck counts rank them.
            let mut l = crate::format_sources::pdh_theme_commanders(&db, &themes, &colors, exact)?;
            if l.commanders.is_empty() && themes.len() > 1 {
                let mut seen = std::collections::HashSet::new();
                let mut any = Vec::new();
                for t in &themes {
                    if let Ok(one) = crate::format_sources::pdh_theme_commanders(&db, std::slice::from_ref(t), &colors, exact) {
                        any.extend(one.commanders.into_iter().filter(|c| seen.insert(c.names.join("+"))));
                    }
                }
                any.sort_by(|a, b| b.decks.cmp(&a.decks));
                l.commanders = any;
                l.source = format!("None lead {label} together; commanders for any of them (Scryfall, ranked by PDHREC)");
            }
            (l, Box::new(|_: &Card| true))
        } else if !words.is_empty() {
            let whole = crate::format_sources::match_edhrec_tag(&words).filter(|t| words.split_whitespace().count() == 1 || t.name.split_whitespace().count() > 1);
            let mut l = match whole {
                Some(tag) => {
                    matched_tag = Some(tag.name.clone());
                    crate::format_sources::edhrec_tag_commanders(&tag)?
                }
                None => {
                    // Several themes ("control voltron"): the commanders EDHREC
                    // lists under every one, else under any, most played first.
                    let tags: Vec<_> = words.split_whitespace().filter(|w| w.len() > 2).filter_map(crate::format_sources::match_edhrec_tag).collect();
                    if tags.is_empty() {
                        bail!("EDHREC has no theme called \"{words}\"");
                    }
                    let label = tags.iter().map(|t| t.name.clone()).collect::<Vec<_>>().join(" + ");
                    matched_tag = Some(label.clone());
                    let lists: Vec<_> = tags.iter().filter_map(|t| crate::format_sources::edhrec_tag_commanders(t).ok()).collect();
                    if lists.is_empty() {
                        bail!("Couldn't read EDHREC's {label} pages");
                    }
                    let key = |pc: &crate::format_sources::PopularCommander| pc.names.join(" + ");
                    let mut both: Vec<crate::format_sources::PopularCommander> = lists[0]
                        .commanders
                        .iter()
                        .filter(|pc| lists[1..].iter().all(|l| l.commanders.iter().any(|o| key(o) == key(pc))))
                        .map(|pc| crate::format_sources::PopularCommander {
                            names: pc.names.clone(),
                            decks: lists.iter().filter_map(|l| l.commanders.iter().find(|o| key(o) == key(pc)).map(|o| o.decks)).min().unwrap_or(pc.decks),
                        })
                        .collect();
                    let mut source = format!("EDHREC · {label} commanders");
                    if both.is_empty() {
                        let mut seen = std::collections::HashSet::new();
                        both = lists.iter().flat_map(|l| l.commanders.iter().cloned()).filter(|pc| seen.insert(key(pc))).collect();
                        source = format!("EDHREC · none listed under {label} together; commanders for any of them");
                    }
                    both.sort_by(|a, b| b.decks.cmp(&a.decks));
                    crate::format_sources::PopularList { source, url: format!("https://edhrec.com/tags/{}", tags[0].slug), commanders: both }
                }
            };
            if format == Format::Brawl {
                l.source = format!("{} · on MTG Arena", l.source);
            }
            (l, Box::new(move |c: &Card| format.card_allowed(c).is_ok()))
        } else { match format {
            Format::Pdh => (
                crate::format_sources::pdhrec_top_commanders(&db, 12)?,
                Box::new(|_: &Card| true),
            ),
            Format::Brawl => {
                let mut l = crate::format_sources::edhrec_top_commanders(if period == "week" { "week" } else { "year" })?;
                l.source = format!("{} · on MTG Arena", l.source);
                (l, Box::new(|c: &Card| Format::Brawl.card_allowed(c).is_ok()))
            }
            _ => (
                crate::format_sources::edhrec_top_commanders(if period == "week" { "week" } else { "year" })?,
                Box::new(|c: &Card| Format::Commander.card_allowed(c).is_ok()),
            ),
        } };
        let mut out = Vec::new();
        for pc in list.commanders.iter() {
            // "A // B" is either a double-faced card or a partner pair.
            let names: Vec<String> = if pc.names.len() == 1 && pc.names[0].contains(" // ") && db.get_card(&pc.names[0]).ok().flatten().is_none() {
                pc.names[0].split(" // ").map(str::to_string).collect()
            } else {
                pc.names.clone()
            };
            let cards: Vec<Card> = names.iter().filter_map(|n| db.get_card(n).ok().flatten()).collect();
            if cards.len() != names.len() || !cards.iter().all(|c| keep(c)) || !fits_colors(&cards) {
                continue;
            }
            let views: Vec<Value> = cards.into_iter().map(|c| to_value(self.card_view(&db, c)).unwrap_or(Value::Null)).collect();
            out.push(json!({ "names": names, "decks": pc.decks, "cards": views }));
            if out.len() >= 60 {
                break;
            }
        }
        Ok(json!({ "source": list.source, "url": list.url, "commanders": out, "tag": matched_tag }))
    }

    /// Deck Wizard (wizard.rs): Manafold-style goal sliders. Scores every
    /// card for the sliders and proposes swaps that keep the deck's play
    /// styles, combos, bracket and budget.
    fn start_wizard(
        self: &Arc<Self>,
        name: String,
        weights: crate::wizard::Weights,
        budget_limit: Option<f64>,
        bracket: Option<u8>,
        max_swaps: usize,
    ) -> u64 {
        let engine = self.clone();
        self.jobs.spawn("wizard", &name.clone(), move |job| {
            engine.wizard_result(&name, weights, budget_limit, bracket, max_swaps, &|p, step, detail| job.progress(p, step, detail))
        })
    }

    /// The Deck Wizard's scores and swaps for a saved deck (see start_wizard).
    fn wizard_result(
        &self,
        name: &str,
        weights: crate::wizard::Weights,
        budget_limit: Option<f64>,
        bracket: Option<u8>,
        max_swaps: usize,
        progress: &dyn Fn(u16, &str, String),
    ) -> Result<Value> {
        let engine = self;
        let name = name.to_string();
        {
            let deck = engine.load(&name)?;
            let db = CardDb::open(DB_PATH)?;
            let commanders: Vec<Card> = deck.commanders.iter().filter_map(|e| db.get_card(&e.name).ok().flatten()).collect();
            let mut main: Vec<Card> = Vec::new();
            for e in &deck.main {
                if let Ok(Some(c)) = db.get_card(&e.name) {
                    for _ in 0..e.quantity.max(1) {
                        main.push(c.clone());
                    }
                }
            }
            let mut identity = String::new();
            for c in ['W', 'U', 'B', 'R', 'G'] {
                let has = if commanders.is_empty() {
                    main.iter().any(|card| card.color_identity.contains(c))
                } else {
                    commanders.iter().any(|card| card.color_identity.contains(c))
                };
                if has {
                    identity.push(c);
                }
            }
            let format = deck.format;
            let in_deck: std::collections::HashSet<String> =
                commanders.iter().chain(main.iter()).map(|c| c.name.to_lowercase()).collect();
            let styles: Vec<String> = engine
                .cached_plan(&name)
                .map(|p| p.primary_tags)
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| {
                    crate::archetype::detect_deck_tags(&deck, &db).unwrap_or_default().into_iter().take(2).map(|t| t.name).collect()
                });
            let bracket = match bracket {
                Some(b) => b.clamp(1, 5),
                None => crate::bracket::estimate_bracket(&deck, &db).map(|b| b.bracket).unwrap_or(3),
            };

            progress(15, if format == Format::Pdh { "Reading PDHREC for your commander" } else { "Reading EDHREC for your commander" }, String::new());
            let raw = if commanders.is_empty() {
                Vec::new()
            } else if format == Format::Pdh {
                let names: Vec<String> = commanders.iter().map(|c| c.name.clone()).collect();
                crate::format_sources::pdhrec_commander(&names).map(|p| p.signals()).unwrap_or_default()
            } else {
                commander_build_cards(&commanders, styles.first().map(String::as_str).unwrap_or(""), 400)
            };
            let mut signals = std::collections::HashMap::new();
            for s in &raw {
                signals.insert(s.name.to_lowercase(), crate::wizard::Signal { synergy: s.synergy, inclusion: s.inclusion_pct() });
            }

            progress(45, "Finding cards for your play styles", styles.join(" + "));
            let fits = |card: &Card| {
                format.card_allowed(card).is_ok()
                    && !card.is_basic
                    && !in_deck.contains(&card.name.to_lowercase())
                    && (identity.is_empty() && commanders.is_empty() || identity_subset(&card.color_identity, &identity))
            };
            let mut candidates: Vec<Card> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for s in &raw {
                if let Ok(Some(c)) = db.get_card(&s.name) {
                    if fits(&c) && seen.insert(c.name.clone()) {
                        candidates.push(c);
                    }
                }
            }
            if !styles.is_empty() {
                let themes: Vec<String> = styles.iter().take(3).cloned().collect();
                for f in deep_search_excluding(&db, &themes, Some(&identity), format, 120, &in_deck).unwrap_or_default() {
                    if let Ok(Some(c)) = db.get_card(&f.name) {
                        if fits(&c) && seen.insert(c.name.clone()) {
                            candidates.push(c);
                        }
                    }
                }
            }
            if let Ok(analysis) = analyze_deck(&deck, &db) {
                for s in &analysis.add_suggestions {
                    if let Ok(Some(c)) = db.get_card(&s.card) {
                        if fits(&c) && seen.insert(c.name.clone()) {
                            candidates.push(c);
                        }
                    }
                }
            }

            // Never cut combo pieces the deck runs.
            let mut protected = std::collections::HashSet::new();
            if let Some(report) = engine.cached_combos(&name) {
                for line in report.variants.iter().filter(|v| !v.almost) {
                    for piece in &line.cards {
                        protected.insert(piece.to_lowercase());
                    }
                }
            }

            progress(75, "Scoring cards and picking swaps", format!("{} candidates", candidates.len()));
            let input = crate::wizard::WizardInput {
                commanders: &commanders,
                deck: &main,
                styles: &styles,
                signals: &signals,
                candidates: &candidates,
                protected: &protected,
                bracket,
                budget: budget_limit,
                max_swaps: max_swaps.clamp(1, 30),
            };
            let result = crate::wizard::run(&input, weights);
            let views: Map<String, Value> = result
                .swaps
                .iter()
                .map(|s| s.add.as_str())
                .chain(result.suggestions.iter().map(|s| s.name.as_str()))
                .filter_map(|n| db.get_card(n).ok().flatten())
                .map(|c| (c.name.clone(), to_value(engine.card_view(&db, c)).unwrap_or(Value::Null)))
                .collect();
            let mut out = to_value(&result)?;
            out["cards"] = Value::Object(views);
            out["styles"] = json!(styles);
            out["bracket"] = json!(bracket);
            Ok(out)
        }
    }

    /// Apply several cut/add swaps as one version (Deck Wizard). Cut cards
    /// go to the sideboard like single suggestions do.
    fn apply_swaps(&self, name: &str, swaps: &[(String, String)]) -> Result<Value> {
        if swaps.is_empty() {
            bail!("No swaps to apply.");
        }
        let mut deck = self.load(name)?;
        for (cut, add) in swaps {
            let cut = self.canonical(cut);
            let add = self.canonical(add);
            let moved = Self::take(&mut deck.main, &cut, Some(1));
            if moved == 0 {
                bail!("{cut} isn't in the deck any more.");
            }
            Self::put(&mut deck.sideboard, &cut, 1);
            Self::take(&mut deck.sideboard, &add, Some(1));
            Self::put(&mut deck.main, &add, 1);
        }
        let message = if swaps.len() == 1 {
            format!("Deck Wizard: cut {} for {}", swaps[0].0, swaps[0].1)
        } else {
            format!("Deck Wizard: {} swaps ({})", swaps.len(), swaps.iter().map(|(c, a)| format!("{c} → {a}")).collect::<Vec<_>>().join(", "))
        };
        self.save(name, &deck, &message)?;
        self.deck(name)
    }

    /// Rebuild a deck at `bracket`, heading in `direction` (play styles joined
    /// with " + ", or the user's own words); without one it keeps the deck's
    /// current main style.
    fn start_upgrade(self: &Arc<Self>, name: String, bracket: u8, direction: Option<String>) -> Result<u64> {
        let engine = self.clone();
        Ok(self.jobs.spawn("upgrade", &name.clone(), move |job| {
            let _research = crate::storage::ResearchScope::new();
            let deck = engine.load(&name)?;
            let db = CardDb::open(DB_PATH)?;
            let theme = direction
                .clone()
                .or_else(|| engine.cached_plan(&name).and_then(|p| p.primary_tags.first().cloned()));
            let mut generated = generate_ai_upgrade(
                &deck,
                GenerationBracket::new(bracket),
                theme.as_deref(),
                &[],
                &db,
                |p| job.progress(p.percent, p.step, p.detail),
            )?;
            generated.deck.name = match &direction {
                Some(d) => format!("{name} - Bracket {bracket} {d}"),
                None => format!("{name} - Bracket {bracket}"),
            };
            let message = match &direction {
                Some(d) => format!("Upgraded from {name} to Bracket {bracket}, toward {d}"),
                None => format!("Upgraded from {name} to Bracket {bracket}"),
            };
            let saved = engine.save_generated(generated, &message)?;
            Ok(json!({ "name": saved }))
        }))
    }

    /// Analysis → win speed: goldfish the deck (deep_learn.rs) in a job.
    fn start_win_speed(self: &Arc<Self>, name: String) -> u64 {
        let engine = self.clone();
        self.jobs.spawn("win_speed", &name.clone(), move |job| {
            let deck = engine.load(&name)?;
            let db = CardDb::open(DB_PATH)?;
            let summary = simulate_deep_learn_games(&deck, &db, TestingIntensity::Standard, |line| {
                job.progress(50, "Goldfishing games", line)
            })?;
            to_value(summary)
        })
    }
}

/// Deck Wizard choices for a new build (Build screen).
#[derive(Default)]
struct WizardBuild {
    /// The deck's name ("Lonis Clues"); None = the usual commander name.
    name: Option<String>,
    /// No Game Changers at all, whatever the bracket allows.
    no_game_changers: bool,
    /// Tune the finished deck to these sliders.
    tune: Option<crate::wizard::Weights>,
}

/// Image and deck status for every card named in a combo report, keyed by
/// the name Commander Spellbook used. Cards in the deck show the printing
/// chosen for them.
fn combo_card_images(report: &ComboReport, deck: &ParsedDeck, db: &CardDb) -> Value {
    let mut out = Map::new();
    for line in report.variants.iter().chain(report.possible.iter()) {
        for name in &line.cards {
            if out.contains_key(name) {
                continue;
            }
            let card = db.get_card(name).ok().flatten();
            let canonical = card.as_ref().map(|c| c.name.to_ascii_lowercase()).unwrap_or_else(|| name.to_ascii_lowercase());
            let entry = deck
                .commanders
                .iter()
                .chain(deck.main.iter())
                .find(|e| e.name.eq_ignore_ascii_case(&canonical) || e.name.eq_ignore_ascii_case(name));
            let image = match entry.and_then(|e| e.set_code.as_ref().zip(e.collector_number.as_ref())) {
                Some((set, num)) => format!(
                    "https://api.scryfall.com/cards/{}/{}?format=image&version=normal",
                    set.to_ascii_lowercase(),
                    urlencoding::encode(num)
                ),
                None => card.as_ref().map(|c| c.image_uri.clone()).unwrap_or_default(),
            };
            out.insert(
                name.clone(),
                json!({
                    "name": card.as_ref().map(|c| c.name.clone()).unwrap_or_else(|| name.clone()),
                    "image": image,
                    "in_deck": entry.is_some(),
                    "type_line": card.as_ref().map(|c| c.type_line.clone()).unwrap_or_default(),
                }),
            );
        }
    }
    Value::Object(out)
}

/// Formats the app builds, with their rules, for the Build screen.
fn formats_json() -> Value {
    let points: Vec<Value> = CANLANDER_POINTS.iter().map(|(n, p)| json!({ "name": n, "points": p })).collect();
    json!([
        { "id": "commander", "label": "Commander", "life": 40, "commander_damage": 21, "has_commander": true,
          "summary": "100 cards with a legendary commander, singleton, Commander banned list, brackets 1–5." },
        { "id": "pdh", "label": "Pauper Commander", "life": 30, "commander_damage": 16, "has_commander": true,
          "summary": "An uncommon creature commander and 99 commons (paper or MTGO printings). 30 life, 16 commander damage. Mystic Remora and Rhystic Study banned." },
        { "id": "canlander", "label": "Canadian Highlander", "life": 20, "commander_damage": null, "has_commander": false,
          "max_points": CANLANDER_MAX_POINTS, "points_date": CANLANDER_POINTS_DATE, "points": points,
          "summary": "100+ cards, singleton, no commander or sideboard, one-on-one at 20 life. Vintage banned list and at most 10 points from the points list." },
    ])
}

/// Finished games from the Game tab, newest first.
fn read_games() -> Value {
    fs::read_to_string(GAMES_PATH)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(Value::is_array)
        .unwrap_or_else(|| Value::Array(Vec::new()))
}

/// `data/ui_settings.json`, or empty settings on first run.
fn read_settings() -> Value {
    fs::read_to_string(SETTINGS_PATH)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Map::new()))
}

/// Default data directory for desktop builds.
pub fn default_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("COMMANDER_LAB_HOME") {
        return PathBuf::from(dir);
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("CommanderLab");
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("commander-lab");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".local/share/commander-lab");
    }
    PathBuf::from(".")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_group_like_moxfield() {
        assert_eq!(card_kind("Artifact Creature — Golem"), "Creature");
        assert_eq!(card_kind("Legendary Land"), "Land");
        assert_eq!(card_kind("Artifact"), "Artifact");
        assert_eq!(card_kind("Kindred Instant — Elf"), "Instant");
        assert_eq!(card_kind("Creature — Human // Land"), "Creature");
    }

    #[test]
    fn take_and_put_merge_quantities() {
        let mut list = vec![DeckEntry { quantity: 3, name: "Island".into(), ..Default::default() }];
        assert_eq!(Engine::take(&mut list, "island", Some(2)), 2);
        assert_eq!(list[0].quantity, 1);
        Engine::put(&mut list, "Island", 4);
        assert_eq!(list[0].quantity, 5);
        assert_eq!(Engine::take(&mut list, "Island", None), 5);
        assert!(list.is_empty());
    }
}


/// What the agent optimizes for, read from the user's request: asking to lock
/// the table (stax, prison, taxes, resource denial) builds a lock; anything
/// else optimizes for winning efficiently.
fn goal_from_request(request: &str) -> OptimizationGoal {
    let text = request.to_lowercase();
    let stax = [
        "stax", "prison", "lock the table", "lock down", "lockdown", "lock the game", "lock out", "lock pieces", "taxes",
        "tax effects", "hatebear", "hate bear", "resource denial", "deny resources", "shut down", "shut off", "armageddon",
        "winter orb", "static orb",
    ];
    if stax.iter().any(|w| text.contains(w)) {
        OptimizationGoal::StaxLock
    } else {
        OptimizationGoal::FastWin
    }
}

#[cfg(test)]
mod goal_tests {
    use super::*;

    #[test]
    fn goal_follows_the_request() {
        assert!(goal_from_request("Turn this into a prison deck that locks the table") == OptimizationGoal::StaxLock);
        assert!(goal_from_request("More stax pieces please") == OptimizationGoal::StaxLock);
        assert!(goal_from_request("Win faster and keep the graveyard package") == OptimizationGoal::FastWin);
        assert!(goal_from_request("") == OptimizationGoal::FastWin);
    }
}


/// MTG Arena's import format: "Commander" then "Deck", one "1 Name" line per
/// card. Arena names double-faced, adventure and other two-part cards by
/// their front face, except split cards ("Fire // Ice"), whose halves are
/// both instants or sorceries. Also returns the cards that aren't on Arena
/// (Arena refuses the whole import if one line doesn't resolve).
fn deck_to_arena_text(deck: &ParsedDeck, db: &CardDb) -> (String, Vec<String>) {
    let mut not_on_arena = Vec::new();
    let mut line = |entry: &crate::deck::DeckEntry| -> String {
        let card = db.get_card(&entry.name).ok().flatten();
        let mut name = card.as_ref().map(|c| c.name.clone()).unwrap_or_else(|| entry.name.clone());
        if let Some(c) = &card {
            if !c.is_basic && !c.brawl_legal.is_empty() && c.brawl_legal != "legal" {
                not_on_arena.push(c.name.clone());
            }
            if let Some((front, _)) = name.split_once(" // ") {
                let split = c
                    .type_line
                    .split(" // ")
                    .all(|t| { let t = t.to_ascii_lowercase(); t.contains("instant") || t.contains("sorcery") })
                    && !c.type_line.to_ascii_lowercase().contains("adventure");
                if !split {
                    name = front.to_string();
                }
            }
        }
        format!("{} {}", entry.quantity, name)
    };
    let mut out = String::new();
    if !deck.commanders.is_empty() {
        out.push_str("Commander\n");
        for e in &deck.commanders {
            out.push_str(&line(e));
            out.push('\n');
        }
        out.push('\n');
    }
    out.push_str("Deck\n");
    for e in &deck.main {
        out.push_str(&line(e));
        out.push('\n');
    }
    (out, not_on_arena)
}

/// Commander Spellbook's name for a format, for `legal:` searches.
fn spellbook_legal(format: Format) -> &'static str {
    match format {
        Format::Commander => "commander",
        Format::Pdh => "pauper_commander",
        Format::Canlander => "vintage",
        Format::Brawl => "brawl",
    }
}

/// A Spellbook search; if Spellbook rejects the `legal:` term, search without
/// it (every piece is checked against the format locally anyway).
fn search_combos_lenient(query: &str, limit: usize) -> Vec<ComboLine> {
    match search_combos(query, limit) {
        Ok(found) => found,
        Err(_) => {
            let relaxed: Vec<&str> = query.split(' ').filter(|t| !t.starts_with("legal:")).collect();
            search_combos(&relaxed.join(" "), limit).unwrap_or_default()
        }
    }
}

/// Which combos a deck can use: every piece must be legal in its format and
/// inside its colors (the commander itself always counts, even though a
/// Pauper Commander commander is an uncommon).
struct ComboFit {
    format: Format,
    commanders: Vec<Card>,
    identity: String,
    in_deck: std::collections::HashSet<String>,
}

impl ComboFit {
    /// Work out the deck's commanders, colors (commanders', or the cards' for
    /// Highlander) and which cards it already runs.
    fn new(deck: &ParsedDeck, db: &CardDb) -> Self {
        let commanders: Vec<Card> = deck.commanders.iter().filter_map(|e| db.get_card(&e.name).ok().flatten()).collect();
        let in_deck = deck
            .commanders
            .iter()
            .chain(deck.main.iter())
            .map(|e| db.get_card(&e.name).ok().flatten().map(|c| c.name).unwrap_or_else(|| e.name.clone()).to_lowercase())
            .collect();
        let identity = if deck.format.has_commander() && !commanders.is_empty() {
            crate::commander::combined_identity(&commanders)
        } else {
            let mut colors = String::new();
            for e in &deck.main {
                if let Ok(Some(c)) = db.get_card(&e.name) {
                    for ch in c.color_identity.chars() {
                        if !colors.contains(ch) {
                            colors.push(ch);
                        }
                    }
                }
            }
            colors
        };
        Self { format: deck.format, commanders, identity, in_deck }
    }

    /// The pieces the deck doesn't run yet, or None if any piece can't be
    /// played in it (not legal in the format, outside its colors, or unknown).
    fn missing(&self, combo: &ComboLine, db: &CardDb) -> Option<Vec<String>> {
        let mut out = Vec::new();
        for piece in &combo.cards {
            let card = db.get_card(piece).ok().flatten()?;
            if self.commanders.iter().any(|c| c.name == card.name) {
                continue;
            }
            if self.format.card_allowed(&card).is_err() || !identity_subset(&card.color_identity, &self.identity) {
                return None;
            }
            if !self.in_deck.contains(&card.name.to_lowercase()) {
                out.push(card.name);
            }
        }
        Some(out)
    }
}

/// Tags as the player typed them: trimmed, no "#", no duplicates.
fn clean_tags(tags: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim().trim_start_matches('#').trim().to_string();
        if !tag.is_empty() && !out.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
            out.push(tag);
        }
    }
    out
}

/// Where Forge test results for a deck are kept.
fn forge_tests_path(name: &str) -> PathBuf {
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
    PathBuf::from("./data/forge_tests").join(format!("{safe}.json"))
}

/// Now as an ISO-like UTC timestamp, for results.
fn chrono_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{secs}")
}
