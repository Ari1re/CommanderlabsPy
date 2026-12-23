//! The local card database: Scryfall's Oracle cards in SQLite.
//!
//! How it fits: everything that needs card text, colors, prices or legality
//! asks [`CardDb`]. It's built from Scryfall's "Oracle Cards" bulk file
//! (Settings → Update card data) and lives at `data/cards.sqlite`.
//!
//! Main entry points:
//! - [`CardDb::get_card`]: name → card. Exact name first, then face names,
//!   then a "folded" name ([`fold_name`]: no accents, apostrophes or
//!   punctuation), so "Lorien Revealed", "Urza’s Saga" and "Fire/Ice" all
//!   resolve. Most "card not found" bugs start here.
//! - [`CardDb::search_cards`] / `search_commanders` / `search_pdh_commanders`:
//!   the search boxes (substring, folded, most-played first).
//! - [`CardDb::update_from_scryfall`] / `import_file`: rebuild from the bulk
//!   file. `scan_cards` walks every card (deep search uses it).
//! - `open` also migrates older databases (adds columns, backfills folded
//!   names once).
//!
//! Things to work on:
//! - Migrations are a list of `ALTER TABLE` calls whose errors are ignored. A
//!   `PRAGMA user_version` with numbered migrations would be safer.
//! - Tokens, emblems and art cards are filtered at import; Alchemy and
//!   digital-only cards aren't marked, so some can show up in searches.
//! - `search_cards` does `LIKE '%…%'` on two columns, a full scan each
//!   keystroke. SQLite FTS5 would make search instant on phones.
//! - Prices come only from the bulk file (once a day at best). A per-card
//!   price refresh for the open deck would keep totals current.

use crate::deck::normalize_multiface_separator;
use anyhow::{anyhow, Context, Result};
use flate2::read::GzDecoder;
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, USER_AGENT};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
};

/// Scryfall currently returns metadata here containing a `jsonl_download_uri`.
const ORACLE_BULK_METADATA_URL: &str =
    "https://api.scryfall.com/bulk-data/oracle-cards";

const USER_AGENT_VALUE: &str =
    concat!("CommanderLab/", env!("CARGO_PKG_VERSION"), " (local Commander deck analyzer)");

const DATA_DIR: &str = "./data";
const DEBUG_DIR: &str = "./data/debug";
const BULK_GZIP_PATH: &str = "./data/oracle-cards.jsonl.gz";

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Card {
    pub oracle_id: String,
    pub name: String,
    pub mana_cost: String,
    pub cmc: f64,
    pub type_line: String,
    pub oracle_text: String,
    pub color_identity: String,
    pub produced_mana: String,
    pub commander_legal: bool,
    pub edhrec_rank: Option<u32>,
    pub keywords: String,
    pub is_basic: bool,
    pub commander_eligible: bool,
    pub image_uri: String,
    pub price_usd: Option<f64>,
    pub price_usd_foil: Option<f64>,
    pub price_eur: Option<f64>,
    pub price_eur_foil: Option<f64>,
    pub price_tix: Option<f64>,
    pub tcgplayer_uri: String,
    pub cardmarket_uri: String,
    pub cardhoarder_uri: String,
    pub game_changer: bool,
    /// The Game Changer's category ("Permanent Fast Mana", "Tutors"…), empty
    /// when it isn't one (game_changers.rs).
    #[serde(default)]
    pub game_changer_category: String,
    /// Rarity of Scryfall's default printing (common, uncommon, …).
    pub rarity: String,
    /// Scryfall's Pauper Commander legality for the 99: legal / banned / not_legal.
    pub pdh_legal: String,
    /// Scryfall's Vintage legality (legal / restricted / banned / not_legal),
    /// the card pool Canadian Highlander uses.
    pub vintage_legal: String,
    /// Printed at uncommon in paper or MTGO as a creature, Vehicle,
    /// Spacecraft or Background: may lead a Pauper Commander deck.
    pub pdh_commander: bool,
    /// Scryfall's Brawl legality (MTG Arena's 100-card Brawl, formerly
    /// Historic Brawl): legal / banned / not_legal. "legal" means the card is
    /// on Arena and not banned there. Empty in card data older than 0.39.
    pub brawl_legal: String,
}

/// Columns every card query selects, in `row_to_card` order.
const CARD_COLUMNS: &str = "oracle_id, name, mana_cost, cmc, type_line, oracle_text, \
    color_identity, produced_mana, commander_legal, edhrec_rank, keywords, is_basic, \
    commander_eligible, image_uri, price_usd, price_usd_foil, price_eur, price_eur_foil, \
    price_tix, tcgplayer_uri, cardmarket_uri, cardhoarder_uri, game_changer, rarity, \
    pdh_legal, vintage_legal, pdh_commander, brawl_legal";

pub struct CardDb {
    conn: Connection,
}

impl CardDb {
    /// Fold the write-ahead log back in and rebuild the file without free
    /// space (Settings → Storage → Compact).
    pub fn compact(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
    }
}

/// Secret Lair cards this recent (in days) count as legal while Scryfall
/// still lists them as not legal (see `CardDb::apply_legality`).
pub const NEW_SL_DAYS: i64 = 150;

/// What `CardDb::apply_legality` changed, for Settings.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct LegalitySummary {
    /// New Secret Lair cards counted as legal.
    pub new_secret_lair: usize,
    /// New Secret Lair cards left out as reskins of banned cards.
    pub banned_reskins: usize,
    /// Banned or not-legal cards allowed by Rule 0.
    pub rule0: usize,
    /// The card data predates these rules: update it to use them.
    pub needs_update: bool,
}

/// A card's default printing as recorded from Scryfall Oracle bulk data.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PrintingInfo {
    pub name: String,
    pub set_code: String,
    pub collector_number: String,
    pub double_faced: bool,
}

#[derive(Debug, Deserialize, Default)]
struct ImageUris {
    small: Option<String>,
    normal: Option<String>,
    large: Option<String>,
    png: Option<String>,
}

impl ImageUris {
    /// The image to show for a card: "normal" size, falling back to larger or
    /// smaller ones.
    fn best(&self) -> Option<String> {
        // `normal` is ideal for a terminal preview: good quality without
        // downloading the much larger PNG for every selected card.
        self.normal
            .clone()
            .or_else(|| self.large.clone())
            .or_else(|| self.small.clone())
            .or_else(|| self.png.clone())
    }
}

#[derive(Debug, Deserialize, Default)]
struct Prices {
    usd: Option<String>,
    usd_foil: Option<String>,
    eur: Option<String>,
    eur_foil: Option<String>,
    tix: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ScryfallCard {
    oracle_id: Option<String>,
    name: String,

    #[serde(default)]
    layout: String,

    #[serde(default)]
    set_type: String,

    #[serde(default)]
    set_name: String,

    #[serde(default)]
    released_at: String,

    #[serde(default)]
    games: Vec<String>,

    #[serde(default)]
    mana_cost: Option<String>,

    #[serde(default)]
    cmc: f64,

    #[serde(default)]
    type_line: Option<String>,

    #[serde(default)]
    oracle_text: Option<String>,

    #[serde(default)]
    color_identity: Vec<String>,

    #[serde(default)]
    produced_mana: Option<Vec<String>>,

    #[serde(default)]
    legalities: HashMap<String, String>,

    #[serde(default)]
    edhrec_rank: Option<u32>,

    #[serde(default)]
    keywords: Vec<String>,

    #[serde(default)]
    image_uris: Option<ImageUris>,

    #[serde(default)]
    prices: Option<Prices>,

    #[serde(default)]
    purchase_uris: Option<HashMap<String, String>>,

    #[serde(default)]
    game_changer: Option<bool>,

    #[serde(default)]
    card_faces: Option<Vec<ScryfallFace>>,

    #[serde(default)]
    set: String,

    #[serde(default)]
    collector_number: String,

    #[serde(default)]
    rarity: String,

    #[serde(default)]
    power: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ScryfallFace {
    name: String,

    #[serde(default)]
    power: Option<String>,

    #[serde(default)]
    mana_cost: Option<String>,

    #[serde(default)]
    oracle_text: Option<String>,

    #[serde(default)]
    produced_mana: Option<Vec<String>>,

    #[serde(default)]
    image_uris: Option<ImageUris>,
}

impl CardDb {
    /// Open (or create) the card database, migrating older ones in place:
    /// create tables, add any missing columns, drop tokens/art cards older
    /// imports kept, repair commander eligibility, and backfill folded names.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();

        let conn = Connection::open(path)
            .with_context(|| format!("Could not open {}", path.display()))?;

        conn.execute_batch(
            r#"
            PRAGMA journal_mode=WAL;
            PRAGMA synchronous=NORMAL;

            CREATE TABLE IF NOT EXISTS cards (
                oracle_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                name_lower TEXT NOT NULL,
                mana_cost TEXT NOT NULL,
                cmc REAL NOT NULL,
                type_line TEXT NOT NULL,
                oracle_text TEXT NOT NULL,
                color_identity TEXT NOT NULL,
                produced_mana TEXT NOT NULL,
                commander_legal INTEGER NOT NULL,
                edhrec_rank INTEGER,
                keywords TEXT NOT NULL,
                is_basic INTEGER NOT NULL,
                commander_eligible INTEGER NOT NULL,
                image_uri TEXT NOT NULL DEFAULT '',
                price_usd REAL,
                price_usd_foil REAL,
                price_eur REAL,
                price_eur_foil REAL,
                price_tix REAL,
                tcgplayer_uri TEXT NOT NULL DEFAULT '',
                cardmarket_uri TEXT NOT NULL DEFAULT '',
                cardhoarder_uri TEXT NOT NULL DEFAULT '',
                game_changer INTEGER NOT NULL DEFAULT 0,
                rarity TEXT NOT NULL DEFAULT '',
                pdh_legal TEXT NOT NULL DEFAULT '',
                vintage_legal TEXT NOT NULL DEFAULT '',
                pdh_commander INTEGER NOT NULL DEFAULT 0,
                brawl_legal TEXT NOT NULL DEFAULT ''
            );

            CREATE INDEX IF NOT EXISTS idx_cards_name_lower
                ON cards(name_lower);

            CREATE INDEX IF NOT EXISTS idx_cards_edhrec_rank
                ON cards(edhrec_rank);

            CREATE TABLE IF NOT EXISTS aliases (
                alias_lower TEXT NOT NULL,
                oracle_id TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_alias_lower
                ON aliases(alias_lower);

            -- Default printing per Oracle card, used for Moxfield export
            -- and MPC Autofill ordering.
            CREATE TABLE IF NOT EXISTS printings (
                oracle_id TEXT PRIMARY KEY,
                set_code TEXT NOT NULL,
                collector_number TEXT NOT NULL,
                double_faced INTEGER NOT NULL DEFAULT 0
            );
            "#,
        )?;

        // Migrations, repairs and the built-in Game Changers list only need
        // to run once per app version and card download: they scan every
        // card, which took seconds on a phone each time a job opened this.
        conn.execute_batch("CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)")?;
        let stamp = format!("{} {}", crate::VERSION, crate::game_changers::RULES_UPDATE);
        if meta(&conn, "prepared").as_deref() == Some(&stamp) {
            return Ok(Self { conn });
        }

        // Safe migration from older Commander Lab databases.
        // Ignore the expected "duplicate column" error if image_uri is
        // already present.
        let _ = conn.execute(
            "ALTER TABLE cards ADD COLUMN image_uri TEXT NOT NULL DEFAULT ''",
            [],
        );

        for sql in [
            "ALTER TABLE cards ADD COLUMN price_usd REAL",
            "ALTER TABLE cards ADD COLUMN price_usd_foil REAL",
            "ALTER TABLE cards ADD COLUMN price_eur REAL",
            "ALTER TABLE cards ADD COLUMN price_eur_foil REAL",
            "ALTER TABLE cards ADD COLUMN price_tix REAL",
            "ALTER TABLE cards ADD COLUMN tcgplayer_uri TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE cards ADD COLUMN cardmarket_uri TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE cards ADD COLUMN cardhoarder_uri TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE cards ADD COLUMN game_changer INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE printings ADD COLUMN double_faced INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE cards ADD COLUMN rarity TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE cards ADD COLUMN pdh_legal TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE cards ADD COLUMN vintage_legal TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE cards ADD COLUMN pdh_commander INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE cards ADD COLUMN brawl_legal TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE cards ADD COLUMN name_fold TEXT NOT NULL DEFAULT ''",
            // Printed power ("3", "*"), for combat in the goldfish test.
            "ALTER TABLE cards ADD COLUMN power TEXT NOT NULL DEFAULT ''",
            // Scryfall's own Commander status (legal / not_legal / banned…),
            // its printing's set and date and whether it's on paper: the
            // inputs `apply_legality` turns into `commander_legal`.
            "ALTER TABLE cards ADD COLUMN commander_status TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE cards ADD COLUMN set_name TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE cards ADD COLUMN released_at TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE cards ADD COLUMN paper INTEGER NOT NULL DEFAULT 1",
            "ALTER TABLE aliases ADD COLUMN alias_fold TEXT NOT NULL DEFAULT ''",
        ] {
            let _ = conn.execute(sql, []);
        }
        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_cards_name_fold ON cards(name_fold);
             CREATE INDEX IF NOT EXISTS idx_alias_fold ON aliases(alias_fold);",
        )?;
        backfill_folds(&conn)?;

        // Remove non-playable Art Series rows that older imports could
        // accidentally persist under a playable card's Oracle identity.
        let _ = conn.execute(
            "DELETE FROM aliases WHERE oracle_id IN (
                SELECT oracle_id FROM cards
                WHERE lower(trim(type_line)) = 'card'
            )",
            [],
        );
        let _ = conn.execute(
            "DELETE FROM cards WHERE lower(trim(type_line)) = 'card'",
            [],
        );
        // Tokens and emblems from older downloads.
        let _ = conn.execute(
            "DELETE FROM aliases WHERE oracle_id IN (SELECT oracle_id FROM cards \
             WHERE lower(type_line) LIKE 'token%' OR lower(type_line) LIKE '% token%' OR lower(type_line) LIKE 'emblem%')",
            [],
        );
        let _ = conn.execute(
            "DELETE FROM cards WHERE lower(type_line) LIKE 'token%' OR lower(type_line) LIKE '% token%' OR lower(type_line) LIKE 'emblem%'",
            [],
        );

        // Repair eligibility in-place for databases produced by older
        // Commander Lab releases. Runtime checks still remain authoritative.
        let _ = conn.execute(
            r#"
            UPDATE cards
            SET commander_eligible = 1
            WHERE commander_eligible = 0
              AND (
                    (lower(type_line) LIKE '%legendary%'
                     AND lower(type_line) LIKE '%creature%')
                 OR lower(oracle_text) LIKE '%can be your commander%'
                 OR lower(oracle_text) LIKE '%can be a commander%'
                 OR lower(oracle_text) LIKE '%may be your commander%'
                 OR lower(name) = 'shorikai, genesis engine'
                 OR lower(name) = 'grist, the hunger tide'
              )
            "#,
            [],
        );

        sync_official_lists(&conn);
        set_meta(&conn, "prepared", &stamp)?;

        Ok(Self { conn })
    }

    /// How many cards are in the database.
    pub fn card_count(&self) -> Result<u64> {
        // rusqlite reads SQLite INTEGER values as i64.
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM cards", [], |row| row.get(0))?;

        u64::try_from(count)
            .map_err(|_| anyhow!("SQLite returned an invalid negative card count"))
    }

    /// True once real card data is loaded (over 1,000 cards).
    pub fn has_cards(&self) -> bool {
        self.card_count().unwrap_or(0) > 1000
    }

    /// Find a card by name however it's written. Tries, in order: the exact
    /// name, a face name, the folded name (no accents/punctuation: "Lorien
    /// Revealed", "Fire/Ice"), then each face of "A // B" on its own.
    /// Almost everything that turns a typed or imported name into a card goes
    /// through here, so "card not found" problems usually start here.
    pub fn get_card(&self, name: &str) -> Result<Option<Card>> {
        let normalized = normalize_multiface_separator(name);
        let key = normalized.trim().to_ascii_lowercase();

        if let Some(card) = self.query_card_name(&key)? {
            return Ok(Some(card));
        }

        if let Some(card) = self.query_alias(&key)? {
            return Ok(Some(card));
        }

        // Spelled without accents or exact punctuation ("Lorien Revealed",
        // "Urza’s Saga", "Fire/Ice", "Jace Vryn's Prodigy"), as typed or as
        // an AI model writes it.
        let fold = fold_name(&normalized);
        if !fold.is_empty() {
            if let Some(card) = self.query_fold(&fold)? {
                return Ok(Some(card));
            }
        }

        // Compatibility fallback for multiface exports. If the combined
        // representation did not match, try each face independently.
        //
        // This handles:
        //   Front / Back
        //   Front // Back
        //
        // and older databases where only face aliases were imported.
        if normalized.contains(" // ") {
            for face in normalized.split(" // ") {
                let face_key = face.trim().to_ascii_lowercase();

                if let Some(card) = self.query_card_name(&face_key)? {
                    return Ok(Some(card));
                }

                if let Some(card) = self.query_alias(&face_key)? {
                    return Ok(Some(card));
                }

                if let Some(card) = self.query_fold(&fold_name(face))? {
                    return Ok(Some(card));
                }
            }
        }

        Ok(None)
    }

    /// Look a card up by its folded name (see [`fold_name`]): full name
    /// first, then any face name.
    fn query_fold(&self, fold: &str) -> Result<Option<Card>> {
        if fold.is_empty() {
            return Ok(None);
        }
        let sql = format!(
            "SELECT {CARD_COLUMNS} FROM cards WHERE name_fold = ?1 \
             ORDER BY lower(type_line) LIKE '%token%', commander_legal DESC, vintage_legal = 'not_legal' LIMIT 1"
        );
        if let Some(card) = self.conn.prepare_cached(&sql)?.query_row([fold], row_to_card).optional()? {
            return Ok(Some(card));
        }
        let sql = format!(
            "SELECT {CARD_COLUMNS} FROM cards WHERE oracle_id = \
             (SELECT oracle_id FROM aliases WHERE alias_fold = ?1 LIMIT 1)"
        );
        self.conn.prepare_cached(&sql)?.query_row([fold], row_to_card).optional().map_err(Into::into)
    }

    /// Exact lowercase name lookup; real cards win over tokens, then
    /// Commander-legal and tournament-legal versions.
    fn query_card_name(&self, key: &str) -> Result<Option<Card>> {
        self.conn
            .prepare_cached(
                r#"
                SELECT oracle_id, name, mana_cost, cmc, type_line, oracle_text,
                       color_identity, produced_mana, commander_legal,
                       edhrec_rank, keywords, is_basic, commander_eligible,
                       image_uri, price_usd, price_usd_foil, price_eur,
                       price_eur_foil, price_tix, tcgplayer_uri,
                       cardmarket_uri, cardhoarder_uri, game_changer, rarity,
                   pdh_legal, vintage_legal, pdh_commander, brawl_legal
                FROM cards
                WHERE name_lower = ?1
                ORDER BY lower(type_line) LIKE '%token%', commander_legal DESC, vintage_legal = 'not_legal'
                LIMIT 1
                "#,
            )?
            .query_row([key], row_to_card)
            .optional()
            .map_err(Into::into)
    }

    /// Lookup by any face name ("Delver of Secrets" for the double-faced card).
    fn query_alias(&self, key: &str) -> Result<Option<Card>> {
        self.conn
            .prepare_cached(
                r#"
                SELECT c.oracle_id, c.name, c.mana_cost, c.cmc, c.type_line,
                       c.oracle_text, c.color_identity, c.produced_mana,
                       c.commander_legal, c.edhrec_rank, c.keywords,
                       c.is_basic, c.commander_eligible, c.image_uri,
                       c.price_usd, c.price_usd_foil, c.price_eur,
                       c.price_eur_foil, c.price_tix, c.tcgplayer_uri,
                       c.cardmarket_uri, c.cardhoarder_uri, c.game_changer, c.rarity,
                       c.pdh_legal, c.vintage_legal, c.pdh_commander, c.brawl_legal
                FROM aliases a
                JOIN cards c ON c.oracle_id = a.oracle_id
                WHERE a.alias_lower = ?1
                LIMIT 1
                "#,
            )?
            .query_row([key], row_to_card)
            .optional()
            .map_err(Into::into)
    }

    /// Default printing for a card name, if the card database has been
    /// refreshed since printings were recorded.
    pub fn printing(&self, name: &str) -> Result<Option<PrintingInfo>> {
        let Some(card) = self.get_card(name)? else {
            return Ok(None);
        };

        self.conn
            .query_row(
                "SELECT set_code, collector_number, double_faced \
                 FROM printings WHERE oracle_id = ?1",
                [&card.oracle_id],
                |row| {
                    Ok(PrintingInfo {
                        name: card.name.clone(),
                        set_code: row.get(0)?,
                        collector_number: row.get(1)?,
                        double_faced: row.get::<_, i64>(2)? != 0,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    /// The most played Commander-legal cards (EDHREC rank), most played first.
    pub fn top_ranked_cards(&self, limit: usize) -> Result<Vec<Card>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT oracle_id, name, mana_cost, cmc, type_line, oracle_text,
                   color_identity, produced_mana, commander_legal,
                   edhrec_rank, keywords, is_basic, commander_eligible,
                   image_uri, price_usd, price_usd_foil, price_eur,
                   price_eur_foil, price_tix, tcgplayer_uri,
                   cardmarket_uri, cardhoarder_uri, game_changer, rarity,
                   pdh_legal, vintage_legal, pdh_commander, brawl_legal
            FROM cards
            WHERE commander_legal = 1
              AND edhrec_rank IS NOT NULL
            ORDER BY edhrec_rank ASC
            LIMIT ?1
            "#,
        )?;

        let rows = stmt.query_map([limit as i64], row_to_card)?;
        let mut cards = Vec::new();

        for row in rows {
            cards.push(row?);
        }

        Ok(cards)
    }

    /// Commander search by name (substring, accent-insensitive): legal
    /// commanders only, exact match first, then most played. Eligibility is
    /// re-checked live because older databases stored it too narrowly.
    /// (This comment used to describe the Scryfall update; that's
    /// `update_from_scryfall` below.)
    pub fn search_commanders(&self, query: &str, limit: usize) -> Result<Vec<Card>> {
        let pattern = format!("%{}%", query.trim().to_ascii_lowercase());

        let mut stmt = self.conn.prepare(
            r#"
            SELECT oracle_id, name, mana_cost, cmc, type_line, oracle_text,
                   color_identity, produced_mana, commander_legal,
                   edhrec_rank, keywords, is_basic, commander_eligible,
                   image_uri, price_usd, price_usd_foil, price_eur,
                   price_eur_foil, price_tix, tcgplayer_uri,
                   cardmarket_uri, cardhoarder_uri, game_changer, rarity,
                   pdh_legal, vintage_legal, pdh_commander, brawl_legal
            FROM cards
            WHERE commander_legal = 1
              AND (name_lower LIKE ?1 OR name_fold LIKE ?4)
            ORDER BY
                CASE WHEN name_lower = ?2 OR name_fold = ?5 THEN 0 ELSE 1 END,
                edhrec_rank IS NULL,
                edhrec_rank ASC,
                name ASC
            LIMIT ?3
            "#,
        )?;

        let exact = query.trim().to_ascii_lowercase();
        let fold = fold_query(query);
        let rows = stmt.query_map(
            params![pattern, exact, limit as i64, format!("%{fold}%"), fold],
            row_to_card,
        )?;

        let mut cards = Vec::new();

        for row in rows {
            let mut card = row?;

            // Do not trust only the persisted commander_eligible bit. Older
            // Commander Lab databases classified "Legendary Artifact Creature"
            // and similar type lines too narrowly.
            card.commander_eligible =
                effective_commander_eligible(&card);

            if card.commander_eligible {
                cards.push(card);
            }
        }

        Ok(cards)
    }

    /// Card-name search for the deck editor: prefix matches first, then
    /// substring matches, most-played (EDHREC rank) first.
    /// Decide which cards count as Commander-legal, from Scryfall's own
    /// status plus two house rules:
    ///
    /// - **New Secret Lair cards.** A brand-new Secret Lair card is often
    ///   "not legal" on Scryfall until the drop ships and the rules catch up.
    ///   Paper Secret Lair cards released in the last `NEW_SL_DAYS` days (or
    ///   still upcoming) count as legal, unless they're a reskin of a banned
    ///   card: same mana cost and the same rules text with the name swapped.
    ///   Older Secret Lair cards that are still not legal (the My Little Pony
    ///   cards, for example) stay out.
    /// - **Rule 0** (`allow_rule0`, the "Allow rule 0 cards" setting): banned
    ///   cards and other paper cards that aren't legal (Un-cards, Acorns, old
    ///   Secret Lair oddities) count as legal too. Cards that aren't Magic
    ///   cards you put in a deck (schemes, planes, conspiracies, vanguards,
    ///   dungeons, stickers, attractions) never do.
    ///
    /// Databases imported before 0.44 have no status yet; they're left as
    /// they were until the card data is updated.
    pub fn apply_legality(&self, allow_rule0: bool) -> Result<LegalitySummary> {
        let summary = self.run_legality(allow_rule0)?;
        set_meta(&self.conn, "legality", &legality_stamp(allow_rule0))?;
        Ok(summary)
    }

    /// Whether `apply_legality` already ran today with this setting, app
    /// version and card data (it depends on the date: new Secret Lair cards).
    pub fn legality_current(&self, allow_rule0: bool) -> bool {
        meta(&self.conn, "legality") == Some(legality_stamp(allow_rule0))
    }

    fn run_legality(&self, allow_rule0: bool) -> Result<LegalitySummary> {
        const NOT_DECK_CARDS: &str = "lower(type_line) NOT LIKE '%conspiracy%' AND lower(type_line) NOT LIKE '%scheme%'
             AND lower(type_line) NOT LIKE 'plane %' AND lower(type_line) NOT LIKE 'phenomenon%'
             AND lower(type_line) NOT LIKE '%vanguard%' AND lower(type_line) NOT LIKE '%dungeon%'
             AND lower(type_line) NOT LIKE 'stickers%' AND lower(type_line) NOT LIKE '%attraction%'";
        let since = (chrono::Utc::now() - chrono::Duration::days(NEW_SL_DAYS)).format("%Y-%m-%d").to_string();
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE cards SET commander_legal = CASE WHEN commander_status = 'legal' THEN 1 ELSE 0 END WHERE commander_status != ''",
            [],
        )?;
        for name in crate::game_changers::COMMANDER_UNBANNED {
            tx.execute("UPDATE cards SET commander_status = 'legal', commander_legal = 1 WHERE name_lower = lower(?1)", params![name])?;
        }
        // Reskins of banned cards: compare rules text with each card's own
        // name replaced, so "When Foo enters" matches "When Bar enters".
        let banned_twin = "EXISTS (SELECT 1 FROM cards b WHERE b.commander_status = 'banned' AND b.oracle_id != cards.oracle_id
                 AND b.mana_cost = cards.mana_cost
                 AND replace(b.oracle_text, b.name, '~') = replace(cards.oracle_text, cards.name, '~'))";
        let new_sl = tx.execute(
            &format!(
                "UPDATE cards SET commander_legal = 1
                 WHERE commander_status = 'not_legal' AND paper = 1 AND set_name LIKE '%Secret Lair%'
                   AND released_at >= ?1 AND {NOT_DECK_CARDS} AND NOT {banned_twin}"
            ),
            params![since],
        )?;
        let banned_reskins: usize = tx.query_row(
            &format!(
                "SELECT COUNT(*) FROM cards
                 WHERE commander_status = 'not_legal' AND paper = 1 AND set_name LIKE '%Secret Lair%'
                   AND released_at >= ?1 AND {banned_twin}"
            ),
            params![since],
            |r| r.get::<_, i64>(0),
        )? as usize;
        let rule0 = if allow_rule0 {
            tx.execute(
                &format!(
                    "UPDATE cards SET commander_legal = 1
                     WHERE commander_legal = 0 AND commander_status IN ('banned', 'not_legal') AND paper = 1 AND {NOT_DECK_CARDS}"
                ),
                [],
            )?
        } else {
            0
        };
        tx.commit()?;
        sync_official_lists(&self.conn);
        let has_status: i64 = self.conn.query_row("SELECT COUNT(*) FROM cards WHERE commander_status != ''", [], |r| r.get(0))?;
        Ok(LegalitySummary { new_secret_lair: new_sl, banned_reskins, rule0, needs_update: has_status == 0 })
    }

    /// Every playable paper card's name, for matching scanned cards.
    pub fn scan_names(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT name FROM cards WHERE paper = 1 AND lower(type_line) NOT LIKE '%token%'
               AND lower(type_line) NOT LIKE 'emblem%' AND lower(type_line) NOT LIKE '%scheme%'
               AND lower(type_line) NOT LIKE 'plane %' AND lower(type_line) NOT LIKE 'phenomenon%'",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Cards for the Game tab's variant decks: planes and phenomena
    /// (Planechase) or schemes (Archenemy), by type line.
    pub fn variant_cards(&self, kind: &str) -> Result<Vec<Card>> {
        let filter = match kind {
            "planechase" => "lower(type_line) LIKE 'plane %' OR lower(type_line) = 'plane' OR lower(type_line) LIKE 'phenomenon%'",
            "archenemy" => "lower(type_line) LIKE '%scheme%'",
            other => anyhow::bail!("Unknown variant deck '{other}'"),
        };
        let sql = format!(
            r#"
            SELECT oracle_id, name, mana_cost, cmc, type_line, oracle_text,
                   color_identity, produced_mana, commander_legal,
                   edhrec_rank, keywords, is_basic, commander_eligible,
                   image_uri, price_usd, price_usd_foil, price_eur,
                   price_eur_foil, price_tix, tcgplayer_uri,
                   cardmarket_uri, cardhoarder_uri, game_changer, rarity,
                   pdh_legal, vintage_legal, pdh_commander, brawl_legal
            FROM cards WHERE {filter} ORDER BY name
            "#
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_card)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn search_cards(&self, query: &str, limit: usize) -> Result<Vec<Card>> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }

        let mut stmt = self.conn.prepare(
            r#"
            SELECT oracle_id, name, mana_cost, cmc, type_line, oracle_text,
                   color_identity, produced_mana, commander_legal,
                   edhrec_rank, keywords, is_basic, commander_eligible,
                   image_uri, price_usd, price_usd_foil, price_eur,
                   price_eur_foil, price_tix, tcgplayer_uri,
                   cardmarket_uri, cardhoarder_uri, game_changer, rarity,
                   pdh_legal, vintage_legal, pdh_commander, brawl_legal
            FROM cards
            WHERE name_lower LIKE ?1 OR name_fold LIKE ?5
            ORDER BY
                CASE WHEN name_lower = ?2 OR name_fold = ?6 THEN 0
                     WHEN name_lower LIKE ?3 OR name_fold LIKE ?7 THEN 1
                     ELSE 2 END,
                edhrec_rank IS NULL,
                edhrec_rank ASC,
                name ASC
            LIMIT ?4
            "#,
        )?;

        let fold = fold_query(query);
        let rows = stmt.query_map(
            params![
                format!("%{needle}%"),
                needle,
                format!("{needle}%"),
                limit as i64,
                format!("%{fold}%"),
                fold,
                format!("{fold}%"),
            ],
            row_to_card,
        )?;

        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    /// Download Scryfall's Oracle Cards bulk file and rebuild the database,
    /// then ask Scryfall which cards can lead Pauper Commander (needs every
    /// printing, not just the default one); returns how many cards loaded.
    pub fn update_from_scryfall(&mut self) -> Result<usize> {
        std::fs::create_dir_all(DATA_DIR)?;
        std::fs::create_dir_all(DEBUG_DIR)?;

        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .context("Could not create HTTP client")?;

        let metadata_body = download_metadata(&client)?;

        let download_uri = extract_jsonl_download_uri(&metadata_body)
            .context("Scryfall metadata did not contain a usable bulk download URL")?;

        download_gzip(&client, &download_uri, Path::new(BULK_GZIP_PATH))?;

        let inserted = self.rebuild_from_jsonl_gzip(Path::new(BULK_GZIP_PATH))?;

        // Pauper Commander eligibility depends on every printing, not just the
        // default one in the Oracle file. Ask Scryfall; keep the first guess if
        // it can't be reached.
        if let Err(err) = self.refresh_pdh_commanders(&client) {
            crate::logging::record("cards", format!("PDH commander refresh skipped: {err:#}"));
        }

        Ok(inserted)
    }

    /// Rebuild the database from a Scryfall card file saved on this device
    /// (Oracle Cards bulk data, `.jsonl.gz`). For networks that block
    /// Scryfall's bulk download host.
    pub fn import_file(&mut self, path: &Path) -> Result<usize> {
        let inserted = self.rebuild_from_jsonl_gzip(path)?;
        let client = Client::builder().build()?;
        if let Err(err) = self.refresh_pdh_commanders(&client) {
            crate::logging::record("cards", format!("PDH commander refresh skipped: {err:#}"));
        }
        Ok(inserted)
    }

    /// Mark every card printed at uncommon in paper or on MTGO as a creature,
    /// Vehicle, Spacecraft or Background (the PDH commander rule), using
    /// Scryfall's search across all printings.
    pub fn refresh_pdh_commanders(&mut self, client: &Client) -> Result<usize> {
        let query = "r:u (t:creature or t:vehicle or t:spacecraft or t:background) \
                     -t:land -t:conspiracy not:funny (game:paper or game:mtgo)";
        let mut url = reqwest::Url::parse_with_params(
            "https://api.scryfall.com/cards/search",
            &[("q", query), ("unique", "cards"), ("order", "name")],
        )?
        .to_string();
        let mut names = Vec::<String>::new();

        let mut failure = None;
        for _page in 0..80 {
            let body: Value = match scryfall_get(client, &url) {
                Ok(body) => body,
                Err(err) => {
                    failure = Some(err);
                    break;
                }
            };
            if let Some(cards) = body.get("data").and_then(Value::as_array) {
                for card in cards {
                    if let Some(name) = card.get("name").and_then(Value::as_str) {
                        names.push(name.to_ascii_lowercase());
                    }
                }
            }
            match body.get("next_page").and_then(Value::as_str) {
                Some(next) if body.get("has_more").and_then(Value::as_bool) == Some(true) => {
                    url = next.to_string();
                    // Scryfall allows about two searches a second.
                    std::thread::sleep(std::time::Duration::from_millis(600));
                }
                _ => break,
            }
        }

        let complete = failure.is_none() && names.len() >= 1000;
        if names.is_empty() {
            return Err(failure.unwrap_or_else(|| anyhow!("Scryfall returned no PDH commanders")));
        }

        let tx = self.conn.transaction()?;
        // A partial answer still adds commanders; only a complete one may
        // clear the first guesses.
        if complete {
            tx.execute("UPDATE cards SET pdh_commander = 0", [])?;
        }
        {
            let mut stmt = tx.prepare(
                "UPDATE cards SET pdh_commander = 1 WHERE name_lower = ?1 \
                 OR oracle_id IN (SELECT oracle_id FROM aliases WHERE alias_lower = ?1)",
            )?;
            for name in &names {
                stmt.execute([name])?;
            }
        }
        tx.commit()?;
        if let Some(err) = failure {
            return Err(err.context(format!("stopped after {} commanders", names.len())));
        }
        Ok(names.len())
    }

    /// Ask Scryfall whether one card was printed at uncommon in paper or on
    /// MTGO (the PDH commander rule), for when the bulk refresh didn't run.
    /// Remembers a yes in the database.
    pub fn confirm_pdh_commander(&mut self, name: &str) -> bool {
        let query = format!(
            "!\"{}\" r:u (t:creature or t:vehicle or t:spacecraft or t:background) -t:land (game:paper or game:mtgo)",
            name.split(" // ").next().unwrap_or(name)
        );
        let Ok(url) = reqwest::Url::parse_with_params("https://api.scryfall.com/cards/search", &[("q", query.as_str())]) else {
            return false;
        };
        let found = Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .build()
            .ok()
            .and_then(|c| scryfall_get(&c, url.as_str()).ok())
            .and_then(|v| v.get("total_cards").and_then(Value::as_u64))
            .unwrap_or(0)
            > 0;
        if found {
            let _ = self.conn.execute("UPDATE cards SET pdh_commander = 1 WHERE name_lower = ?1", [name.to_ascii_lowercase()]);
        }
        found
    }

    /// How many cards are marked as PDH commanders (thousands once the
    /// Scryfall refresh has run).
    pub fn pdh_commander_count(&self) -> u64 {
        self.conn
            .query_row("SELECT COUNT(*) FROM cards WHERE pdh_commander = 1", [], |r| r.get::<_, i64>(0))
            .map(|n| n.max(0) as u64)
            .unwrap_or(0)
    }

    /// Visit every playable card (optionally only those inside a color
    /// identity). Used by deep card search, which reads Oracle text across the
    /// whole database rather than only popular cards.
    pub fn scan_cards(&self, mut visit: impl FnMut(Card)) -> Result<()> {
        let sql = format!("SELECT {CARD_COLUMNS} FROM cards");
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map([], row_to_card)?;
        for row in rows {
            visit(row?);
        }
        Ok(())
    }

    /// Cards that may lead a Pauper Commander deck, most played first.
    pub fn search_pdh_commanders(&self, query: &str, limit: usize) -> Result<Vec<Card>> {
        // If the Scryfall refresh never ran, the flag only reflects each
        // card's default printing; offer every creature-type card that's
        // legal in PDH and let picking it confirm the rule online.
        let filter = if self.pdh_commander_count() >= 1000 {
            "pdh_commander = 1"
        } else {
            "(pdh_commander = 1 OR (pdh_legal IN ('legal', 'not_legal') AND vintage_legal <> 'not_legal' \
             AND (lower(type_line) LIKE '%creature%' OR lower(type_line) LIKE '%vehicle%' OR lower(type_line) LIKE '%background%') \
             AND lower(type_line) NOT LIKE '%land%' AND rarity IN ('common', 'uncommon')))"
        };
        let sql = format!(
            "SELECT {CARD_COLUMNS} FROM cards WHERE {filter} AND (name_lower LIKE ?1 OR name_fold LIKE ?4) \
             ORDER BY CASE WHEN name_lower = ?2 OR name_fold = ?5 THEN 0 ELSE 1 END, edhrec_rank IS NULL, edhrec_rank, name LIMIT ?3"
        );
        let needle = query.trim().to_ascii_lowercase();
        let fold = fold_query(query);
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![format!("%{needle}%"), needle, limit as i64, format!("%{fold}%"), fold],
            row_to_card,
        )?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    /// Add a card directly, for tests in other modules.
    #[cfg(test)]
    pub(crate) fn insert_for_test(&self, c: &Card, power: &str) {
        self.conn
            .execute(
                "INSERT INTO cards(oracle_id,name,name_lower,name_fold,mana_cost,cmc,type_line,oracle_text,color_identity,produced_mana,
                 commander_legal,keywords,is_basic,commander_eligible,power) VALUES (?1,?2,lower(?2),lower(?2),?3,?4,?5,?6,?7,'',1,'',0,0,?8)",
                params![c.oracle_id, c.name, c.mana_cost, c.cmc, c.type_line, c.oracle_text, c.color_identity, power],
            )
            .unwrap();
    }

    /// A creature's printed power. None when it isn't a creature or the card
    /// data is from before 0.66 (which didn't store power); "*" is 0.
    pub fn power(&self, oracle_id: &str) -> Option<f64> {
        let text: String = self
            .conn
            .query_row("SELECT power FROM cards WHERE oracle_id = ?1", [oracle_id], |r| r.get(0))
            .ok()?;
        if text.is_empty() {
            return None;
        }
        Some(text.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0.0))
    }

    /// True once the database knows which cards are on MTG Arena (card data
    /// downloaded by Commander Lab 0.39 or later).
    pub fn has_arena_data(&self) -> bool {
        self.conn
            .query_row("SELECT COUNT(*) FROM cards WHERE brawl_legal = 'legal'", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 1000)
            .unwrap_or(false)
    }

    /// Commanders for MTG Arena Brawl: legendary creatures and planeswalkers
    /// that are legal on Arena, most played first.
    pub fn search_brawl_commanders(&self, query: &str, limit: usize) -> Result<Vec<Card>> {
        let sql = format!(
            "SELECT {CARD_COLUMNS} FROM cards WHERE brawl_legal = 'legal' \
             AND (commander_eligible = 1 OR (lower(type_line) LIKE '%legendary%' \
                  AND (lower(type_line) LIKE '%creature%' OR lower(type_line) LIKE '%planeswalker%'))) \
             AND (name_lower LIKE ?1 OR name_fold LIKE ?4) \
             ORDER BY CASE WHEN name_lower = ?2 OR name_fold = ?5 THEN 0 ELSE 1 END, edhrec_rank IS NULL, edhrec_rank, name LIMIT ?3"
        );
        let needle = query.trim().to_ascii_lowercase();
        let fold = fold_query(query);
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![format!("%{needle}%"), needle, limit as i64, format!("%{fold}%"), fold],
            row_to_card,
        )?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    /// True once the database has the format columns filled (card data
    /// downloaded by Commander Lab 0.27 or later).
    pub fn has_format_data(&self) -> bool {
        self.conn
            .query_row("SELECT COUNT(*) FROM cards WHERE vintage_legal <> ''", [], |r| r.get::<_, i64>(0))
            .map(|n| n > 1000)
            .unwrap_or(false)
    }


    /// Replace all cards from a `.jsonl.gz` bulk file in one transaction, so a
    /// failed import leaves the old data intact. Refuses suspiciously small
    /// files (under 1,000 cards).
    fn rebuild_from_jsonl_gzip(&mut self, path: &Path) -> Result<usize> {
        let file = File::open(path)
            .with_context(|| format!("Could not open {}", path.display()))?;

        let decoder = GzDecoder::new(file);
        let reader = BufReader::with_capacity(1024 * 1024, decoder);

        let tx = self.conn.transaction()?;

        tx.execute("DELETE FROM aliases", [])?;
        tx.execute("DELETE FROM cards", [])?;
        tx.execute("DELETE FROM printings", [])?;

        let inserted = import_jsonl(reader, &tx)?;

        tx.commit()?;

        if inserted < 1000 {
            return Err(anyhow!(
                "Only {inserted} cards were imported. The Scryfall bulk file \
                 does not appear to contain a complete Oracle Cards dataset."
            ));
        }

        Ok(inserted)
    }
}

/// GET a Scryfall API URL, waiting and retrying when it asks us to slow
/// down (429). A search with no results (404) returns an empty answer.
fn scryfall_get(client: &Client, url: &str) -> Result<Value> {
    for attempt in 0..4 {
        let response = client
            .get(url)
            .header(USER_AGENT, USER_AGENT_VALUE)
            .header(ACCEPT, "application/json")
            .send()?;
        let status = response.status();
        if status.as_u16() == 429 {
            let wait = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(2 + attempt * 3);
            std::thread::sleep(std::time::Duration::from_secs(wait.min(30)));
            continue;
        }
        if status.as_u16() == 404 {
            return Ok(serde_json::json!({ "total_cards": 0, "data": [] }));
        }
        return Ok(response.error_for_status()?.json()?);
    }
    Err(anyhow!("Scryfall kept asking to slow down (429) for {url}"))
}

/// Scryfall's bulk-data description (which has the download link). The
/// latest response is saved under `data/debug` to diagnose changes.
fn download_metadata(client: &Client) -> Result<Vec<u8>> {
    let response = client
        .get(ORACLE_BULK_METADATA_URL)
        .header(USER_AGENT, USER_AGENT_VALUE)
        .header(ACCEPT, "application/json")
        .send()
        .context("Could not contact Scryfall Oracle Cards metadata endpoint")?;

    let status = response.status();
    let final_url = response.url().to_string();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("<missing>")
        .to_string();

    let body = response
        .bytes()
        .context("Could not read Scryfall metadata response")?
        .to_vec();

    // Always keep the most recent metadata response. If Scryfall changes its
    // schema again, this makes the next diagnosis straightforward.
    std::fs::write(
        PathBuf::from(DEBUG_DIR).join("scryfall-oracle-cards.body"),
        &body,
    )?;

    std::fs::write(
        PathBuf::from(DEBUG_DIR).join("scryfall-oracle-cards.meta.txt"),
        format!(
            "requested_url={ORACLE_BULK_METADATA_URL}\n\
             final_url={final_url}\n\
             status={status}\n\
             content_type={content_type}\n\
             bytes={}\n",
            body.len()
        ),
    )?;

    if !status.is_success() {
        return Err(anyhow!(
            "Scryfall metadata returned HTTP {status}. \
             Raw response saved under {DEBUG_DIR}."
        ));
    }

    Ok(body)
}

/// Scryfall's current Oracle Cards metadata uses `jsonl_download_uri`.
///
/// For forward/backward compatibility, we also accept several historical or
/// plausible URL field names and recursively search the JSON object.
fn extract_jsonl_download_uri(body: &[u8]) -> Result<String> {
    let value: Value = serde_json::from_slice(body)
        .context("Could not parse Scryfall Oracle Cards metadata JSON")?;

    // Current format observed in 2026.
    for key in [
        "jsonl_download_uri",
        "download_uri",
        "download_url",
        "downloadUrl",
    ] {
        if let Some(uri) = value.get(key).and_then(Value::as_str) {
            if is_http_url(uri) {
                return Ok(uri.to_string());
            }
        }
    }

    // Future-proof recursive fallback.
    if let Some(uri) = recursive_download_url(&value) {
        return Ok(uri);
    }

    Err(anyhow!(
        "No JSONL/bulk download URL was found in Scryfall metadata"
    ))
}

/// Find any download URL anywhere in the metadata JSON (fallback if the
/// field name changes).
fn recursive_download_url(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if let Some(uri) = child.as_str() {
                    let key_lower = key.to_ascii_lowercase();

                    if (key_lower.contains("download")
                        || key_lower.contains("jsonl"))
                        && is_http_url(uri)
                    {
                        return Some(uri.to_string());
                    }
                }

                if let Some(uri) = recursive_download_url(child) {
                    return Some(uri);
                }
            }
        }

        Value::Array(items) => {
            for item in items {
                if let Some(uri) = recursive_download_url(item) {
                    return Some(uri);
                }
            }
        }

        _ => {}
    }

    None
}

/// http:// or https://.
fn is_http_url(value: &str) -> bool {
    value.starts_with("https://") || value.starts_with("http://")
}

/// Download the bulk file to disk and check it really is gzip and not
/// suspiciously small (an error page saved as the file breaks the import).
fn download_gzip(client: &Client, url: &str, path: &Path) -> Result<()> {
    let mut response = client
        .get(url)
        .header(USER_AGENT, USER_AGENT_VALUE)
        .header(
            ACCEPT,
            "application/gzip, application/octet-stream, application/json;q=0.9, */*;q=0.5",
        )
        .send()
        .with_context(|| format!("Could not download Scryfall Oracle Cards from {url}"))?;

    let status = response.status();
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("<missing>")
        .to_string();

    if !status.is_success() {
        return Err(anyhow!(
            "Scryfall Oracle Cards download returned HTTP {status}"
        ));
    }

    let temp_path = path.with_extension("jsonl.gz.part");
    let mut output = File::create(&temp_path)
        .with_context(|| format!("Could not create {}", temp_path.display()))?;

    let bytes = std::io::copy(&mut response, &mut output)
        .context("Could not save Scryfall Oracle Cards gzip file")?;

    output.flush()?;
    drop(output);

    std::fs::write(
        PathBuf::from(DEBUG_DIR).join("scryfall-oracle-download.meta.txt"),
        format!(
            "url={url}\n\
             status={status}\n\
             content_type={content_type}\n\
             bytes={bytes}\n"
        ),
    )?;

    if bytes < 1_000_000 {
        return Err(anyhow!(
            "Scryfall bulk download was unexpectedly small ({bytes} bytes). \
             The partial file was kept at {}.",
            temp_path.display()
        ));
    }

    // Validate the gzip header before replacing the previous cache.
    let mut probe = File::open(&temp_path)?;
    let mut magic = [0u8; 2];
    probe.read_exact(&mut magic)?;

    if magic != [0x1f, 0x8b] {
        return Err(anyhow!(
            "Scryfall bulk response was not a gzip file. \
             The response was kept at {} for inspection.",
            temp_path.display()
        ));
    }

    if path.exists() {
        std::fs::remove_file(path)?;
    }

    std::fs::rename(&temp_path, path)?;

    Ok(())
}

/// Stream the bulk file one card per line into the database: skip tokens,
/// emblems, art cards and memorabilia; merge double-faced cards' text,
/// costs and produced mana; record colors, legalities (Commander, Pauper
/// Commander, Vintage), prices, links, default printing and every face name
/// as an alias. Nothing close to the whole file is held in memory.
fn import_jsonl<R: BufRead>(reader: R, tx: &Transaction<'_>) -> Result<usize> {
    let mut card_stmt = tx.prepare(
        r#"
        INSERT OR REPLACE INTO cards (
            oracle_id, name, name_lower, mana_cost, cmc, type_line,
            oracle_text, color_identity, produced_mana,
            commander_legal, edhrec_rank, keywords, is_basic,
            commander_eligible, image_uri, price_usd, price_usd_foil,
            price_eur, price_eur_foil, price_tix, tcgplayer_uri,
            cardmarket_uri, cardhoarder_uri, game_changer, rarity,
            pdh_legal, vintage_legal, pdh_commander, name_fold, brawl_legal,
            commander_status, set_name, released_at, paper, power
        )
        VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9,
            ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17,
            ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30,
            ?31, ?32, ?33, ?34, ?35
        )
        "#,
    )?;

    let mut alias_stmt = tx.prepare(
        "INSERT INTO aliases(alias_lower, oracle_id, alias_fold) VALUES (?1, ?2, ?3)",
    )?;

    let mut printing_stmt = tx.prepare(
        "INSERT OR REPLACE INTO printings(oracle_id, set_code, collector_number, double_faced) \
         VALUES (?1, ?2, ?3, ?4)",
    )?;

    let mut inserted = 0usize;

    for (line_number, line_result) in reader.lines().enumerate() {
        let line = line_result.with_context(|| {
            format!("Could not read JSONL line {}", line_number + 1)
        })?;

        if line.trim().is_empty() {
            continue;
        }

        let raw: ScryfallCard = serde_json::from_str(&line).with_context(|| {
            let snippet: String = line.chars().take(160).collect();

            format!(
                "Could not parse Scryfall JSONL line {}. Starts with: {}",
                line_number + 1,
                snippet
            )
        })?;

        // Tokens and emblems share names with real cards ("Ornithopter",
        // "Treasure"); keep them out so name lookups find the card.
        let nonplayable_object =
            matches!(
                raw.layout.to_ascii_lowercase().as_str(),
                "art_series" | "token" | "double_faced_token" | "emblem"
            )
                || raw.set_type.eq_ignore_ascii_case("memorabilia")
                || raw
                    .type_line
                    .as_deref()
                    .map(|value| value.trim().eq_ignore_ascii_case("card"))
                    .unwrap_or(false);

        if nonplayable_object {
            continue;
        }

        let Some(oracle_id) = raw.oracle_id.clone() else {
            continue;
        };

        let type_line = raw.type_line.unwrap_or_default();
        let power = raw
            .power
            .clone()
            .or_else(|| raw.card_faces.as_ref()?.iter().find_map(|f| f.power.clone()))
            .unwrap_or_default();
        let mut oracle_text = raw.oracle_text.unwrap_or_default();
        let mut mana_cost = raw.mana_cost.unwrap_or_default();
        let mut produced = raw.produced_mana.unwrap_or_default();

        let mut face_names = Vec::new();

        let mut image_uri = raw
            .image_uris
            .as_ref()
            .and_then(ImageUris::best)
            .unwrap_or_default();

        if let Some(faces) = raw.card_faces.as_ref() {
            face_names.extend(faces.iter().map(|face| face.name.clone()));

            if oracle_text.is_empty() {
                oracle_text = faces
                    .iter()
                    .filter_map(|face| face.oracle_text.as_deref())
                    .collect::<Vec<_>>()
                    .join("\n//\n");
            }

            if mana_cost.is_empty() {
                mana_cost = faces
                    .iter()
                    .filter_map(|face| face.mana_cost.as_deref())
                    .collect::<Vec<_>>()
                    .join(" // ");
            }

            for face in faces {
                if let Some(face_mana) = &face.produced_mana {
                    for color in face_mana {
                        if !produced.contains(color) {
                            produced.push(color.clone());
                        }
                    }
                }

                if image_uri.is_empty() {
                    if let Some(uri) =
                        face.image_uris.as_ref().and_then(ImageUris::best)
                    {
                        image_uri = uri;
                    }
                }
            }
        }

        let identity = canonical_colors(&raw.color_identity);
        let produced_mana = canonical_colors(&produced);

        let commander_legal = raw
            .legalities
            .get("commander")
            .map(|value| value == "legal")
            .unwrap_or(false);

        let lower_oracle = oracle_text.to_ascii_lowercase();
        let lower_type = type_line.to_ascii_lowercase();

        let is_basic = is_basic_land_type(&lower_type);

        let commander_eligible =
            commander_eligible_from_text(&lower_type, &lower_oracle)
                || known_commander_exception(&raw.name);

        let prices = raw.prices.unwrap_or_default();
        let price_usd = parse_price(prices.usd.as_deref());
        let price_usd_foil = parse_price(prices.usd_foil.as_deref());
        let price_eur = parse_price(prices.eur.as_deref());
        let price_eur_foil = parse_price(prices.eur_foil.as_deref());
        let price_tix = parse_price(prices.tix.as_deref());

        let purchase_uris = raw.purchase_uris.unwrap_or_default();

        let tcgplayer_uri = purchase_uris
            .get("tcgplayer")
            .cloned()
            .unwrap_or_default();
        let cardmarket_uri = purchase_uris
            .get("cardmarket")
            .cloned()
            .unwrap_or_default();
        let cardhoarder_uri = purchase_uris
            .get("cardhoarder")
            .cloned()
            .unwrap_or_default();

        card_stmt.execute(params![
            oracle_id,
            raw.name,
            raw.name.to_ascii_lowercase(),
            mana_cost,
            raw.cmc,
            type_line,
            oracle_text,
            identity,
            produced_mana,
            commander_legal as i32,
            raw.edhrec_rank,
            raw.keywords.join(","),
            is_basic as i32,
            commander_eligible as i32,
            image_uri,
            price_usd,
            price_usd_foil,
            price_eur,
            price_eur_foil,
            price_tix,
            tcgplayer_uri,
            cardmarket_uri,
            cardhoarder_uri,
            raw.game_changer.unwrap_or(false) as i32,
            raw.rarity,
            raw.legalities.get("paupercommander").cloned().unwrap_or_default(),
            raw.legalities.get("vintage").cloned().unwrap_or_default(),
            pdh_commander_from_print(&raw.rarity, &lower_type) as i32,
            fold_name(&raw.name),
            raw.legalities.get("brawl").cloned().unwrap_or_default(),
            raw.legalities.get("commander").cloned().unwrap_or_default(),
            raw.set_name,
            raw.released_at,
            (raw.games.is_empty() || raw.games.iter().any(|g| g == "paper")) as i32,
            power,
        ])?;

        if !raw.set.is_empty() && !raw.collector_number.is_empty() {
            let double_faced = matches!(
                raw.layout.to_ascii_lowercase().as_str(),
                "transform" | "modal_dfc" | "double_faced_token" | "reversible_card"
            );
            printing_stmt.execute(params![
                oracle_id,
                raw.set.to_ascii_uppercase(),
                raw.collector_number,
                double_faced as i32,
            ])?;
        }

        alias_stmt.execute(params![
            raw.name.to_ascii_lowercase(),
            oracle_id,
            fold_name(&raw.name)
        ])?;

        for face_name in face_names {
            alias_stmt.execute(params![
                face_name.to_ascii_lowercase(),
                oracle_id,
                fold_name(&face_name)
            ])?;
        }

        inserted += 1;
    }

    // New rows: prepare the database and legality again on the next open.
    tx.execute("DELETE FROM meta", [])?;

    Ok(inserted)
}

/// A card name reduced for loose matching: lowercase, accents removed
/// ("Lórien" → "lorien", "Æther" → "aether"), apostrophes dropped, and any
/// other punctuation (commas, dashes, slashes) treated as a space. Names that
/// differ only in those ways fold to the same string.
pub fn fold_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars().flat_map(char::to_lowercase) {
        match ch {
            '\'' | '\u{2019}' | '\u{2018}' | '`' | '\u{b4}' => {}
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => out.push('a'),
            'æ' => out.push_str("ae"),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' | 'ī' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => out.push('o'),
            'œ' => out.push_str("oe"),
            'ù' | 'ú' | 'û' | 'ü' | 'ū' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'ß' => out.push_str("ss"),
            c if c.is_alphanumeric() => out.push(c),
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// [`fold_name`] for a search box. A query that folds to nothing (only
/// punctuation) gets a value no name folds to, so `LIKE '%…%'` can't match
/// every card.
fn fold_query(query: &str) -> String {
    let fold = fold_name(query);
    if fold.is_empty() {
        "\u{1}".to_string()
    } else {
        fold
    }
}

/// Fill the folded-name columns for databases built before they existed.
fn backfill_folds(conn: &Connection) -> Result<()> {
    let missing: i64 = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM cards WHERE name_fold = '') + (SELECT COUNT(*) FROM aliases WHERE alias_fold = '')",
        [],
        |r| r.get(0),
    )?;
    if missing == 0 {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    for (select, update) in [
        ("SELECT rowid, name FROM cards WHERE name_fold = ''", "UPDATE cards SET name_fold = ?1 WHERE rowid = ?2"),
        ("SELECT rowid, alias_lower FROM aliases WHERE alias_fold = ''", "UPDATE aliases SET alias_fold = ?1 WHERE rowid = ?2"),
    ] {
        let rows: Vec<(i64, String)> = tx
            .prepare(select)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut stmt = tx.prepare(update)?;
        for (rowid, name) in rows {
            // A name that folds to nothing still gets a value, so it isn't
            // picked up again on every start.
            let fold = fold_name(&name);
            stmt.execute(params![if fold.is_empty() { "-".to_string() } else { fold }, rowid])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Can this lead a Commander deck by its own text? Legendary creature,
/// "can be your commander", or a Background.
pub fn commander_eligible_from_text(
    lower_type: &str,
    lower_oracle: &str,
) -> bool {
    let legendary_creature =
        lower_type.contains("legendary")
            && lower_type.contains("creature");

    // Keep this deliberately phrase-tolerant. Older/local Oracle dumps and
    // alternate exports have used slightly different wording/punctuation.
    let explicit_commander =
        lower_oracle.contains("can be your commander")
            || lower_oracle.contains("can be a commander")
            || lower_oracle.contains("may be your commander");

    let background =
        lower_type.contains("legendary")
            && lower_type.contains("enchantment")
            && lower_type.contains("background");

    legendary_creature || explicit_commander || background
}

/// Cards older data got wrong (Shorikai, Grist), allowed by name.
pub fn known_commander_exception(name: &str) -> bool {
    // Compatibility safety net for cards whose local Oracle text may be empty,
    // stale, or imported from a dataset that omitted the commander-permission
    // sentence. Runtime text rules remain the primary mechanism.
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "shorikai, genesis engine"
            | "shorikai genesis engine"
            | "grist, the hunger tide"
            | "grist the hunger tide"
    )
}

/// Eligibility checked live, not just the stored flag (older databases
/// stored it too narrowly).
pub fn effective_commander_eligible(card: &Card) -> bool {
    if card.commander_eligible {
        return true;
    }

    if commander_eligible_from_text(
        &card.type_line.to_ascii_lowercase(),
        &card.oracle_text.to_ascii_lowercase(),
    ) {
        return true;
    }

    known_commander_exception(&card.name)
}

/// Why a card may lead a deck, in words (for the commander picker).
pub fn commander_eligibility_reason(card: &Card) -> &'static str {
    let lower_type = card.type_line.to_ascii_lowercase();
    let lower_oracle = card.oracle_text.to_ascii_lowercase();

    if lower_type.contains("legendary")
        && lower_type.contains("creature")
    {
        return "legendary creature type line";
    }

    if lower_oracle.contains("can be your commander")
        || lower_oracle.contains("can be a commander")
        || lower_oracle.contains("may be your commander")
    {
        return "explicit Oracle commander permission";
    }

    if lower_type.contains("legendary")
        && lower_type.contains("enchantment")
        && lower_type.contains("background")
    {
        return "legendary Background";
    }

    if known_commander_exception(&card.name) {
        return "known commander compatibility exception";
    }

    if card.commander_eligible {
        return "stored eligibility flag";
    }

    "no supported commander eligibility rule matched"
}

/// One database row → Card, in the column order of CARD_COLUMNS.
fn row_to_card(row: &rusqlite::Row<'_>) -> rusqlite::Result<Card> {
    let type_line: String = row.get(4)?;
    let oracle_text: String = row.get(5)?;
    let stored_commander_eligible = row.get::<_, i64>(12)? != 0;

    let name: String = row.get(1)?;

    let commander_eligible =
        stored_commander_eligible
            || commander_eligible_from_text(
                &type_line.to_ascii_lowercase(),
                &oracle_text.to_ascii_lowercase(),
            )
            || known_commander_exception(&name);

    // Also checked from the type line, for card data imported before snow
    // basics ("Basic Snow Land — Swamp") counted as basic.
    let basic_by_type = is_basic_land_type(&type_line.to_ascii_lowercase());
    let game_changer = crate::game_changers::is_game_changer(&name);
    let unbanned = crate::game_changers::commander_unbanned(&name);
    let game_changer_category = crate::game_changers::category(&name).map(|c| c.label().to_string()).unwrap_or_default();
    Ok(Card {
        oracle_id: row.get(0)?,
        name,
        mana_cost: row.get(2)?,
        cmc: row.get(3)?,
        type_line,
        oracle_text,
        color_identity: row.get(6)?,
        produced_mana: row.get(7)?,
        commander_legal: row.get::<_, i64>(8)? != 0 || unbanned,
        edhrec_rank: row.get(9)?,
        keywords: row.get(10)?,
        is_basic: row.get::<_, i64>(11)? != 0 || basic_by_type,
        commander_eligible,
        image_uri: row.get(13)?,
        price_usd: row.get(14)?,
        price_usd_foil: row.get(15)?,
        price_eur: row.get(16)?,
        price_eur_foil: row.get(17)?,
        price_tix: row.get(18)?,
        tcgplayer_uri: row.get(19)?,
        cardmarket_uri: row.get(20)?,
        cardhoarder_uri: row.get(21)?,
        // The built-in list (game_changers.rs) decides, not Scryfall's flag,
        // so a Commander Format Panel update reaches the app with the app.
        game_changer,
        game_changer_category,
        rarity: row.get(23)?,
        pdh_legal: row.get(24)?,
        vintage_legal: row.get(25)?,
        pdh_commander: row.get::<_, i64>(26)? != 0,
        brawl_legal: row.get(27)?,
    })
}

/// Bring the stored Game Changer flags and the Commander unbans in line with
/// the built-in list (game_changers.rs), so SQL filters agree with it even
/// before Scryfall updates. Runs when the database opens and after imports.
pub(crate) fn sync_official_lists(conn: &Connection) {
    let Ok(tx) = conn.unchecked_transaction() else { return };
    let _ = tx.execute("UPDATE cards SET game_changer = 0 WHERE game_changer != 0", []);
    for (name, _) in crate::game_changers::GAME_CHANGERS {
        let n = name.to_ascii_lowercase();
        // The front face too ("Tergrid, God of Fright // Tergrid's
        // Lantern"), as a range so the name index is used.
        let _ = tx.execute(
            "UPDATE cards SET game_changer = 1 WHERE name_lower = ?1 OR (name_lower >= ?1 || ' // ' AND name_lower < ?1 || ' //!')",
            params![n],
        );
    }
    for n in crate::game_changers::COMMANDER_UNBANNED {
        let _ = tx.execute(
            "UPDATE cards SET commander_status = 'legal', commander_legal = 1 WHERE name_lower = lower(?1)",
            params![n],
        );
    }
    let _ = tx.commit();
}

/// A note kept in the database about work already done.
fn meta(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).ok()
}

fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute("INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)", params![key, value])?;
    Ok(())
}

fn legality_stamp(allow_rule0: bool) -> String {
    format!("{} {} {allow_rule0}", crate::VERSION, chrono::Utc::now().format("%Y-%m-%d"))
}

/// First guess at Pauper Commander eligibility from one printing. The card
/// data update replaces it with Scryfall's answer across every paper and MTGO
/// printing (`refresh_pdh_commanders`).
fn pdh_commander_from_print(rarity: &str, lower_type: &str) -> bool {
    rarity.eq_ignore_ascii_case("uncommon") && pdh_commander_type(lower_type)
}

/// PDH commanders are uncommon creatures, Vehicles or Spacecraft (and
/// uncommon Backgrounds as the second commander); never lands.
pub fn pdh_commander_type(lower_type: &str) -> bool {
    !lower_type.contains("land")
        && (lower_type.contains("creature")
            || lower_type.contains("vehicle")
            || lower_type.contains("spacecraft")
            || lower_type.contains("background"))
}

/// Scryfall prices are strings ("1.99"); missing, unreadable or zero = None.
/// No real card sells for $0.00: a zero is a printing without market data
/// (a promo, a Secret Lair drop, a new set), so it must read as "unknown",
/// never as "free", or the budget would wave through a $100 card.
fn parse_price(value: Option<&str>) -> Option<f64> {
    value
        .and_then(|text| text.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
}

/// Colors in WUBRG order as one string ("BG").
pub fn canonical_colors(colors: &[String]) -> String {
    const ORDER: [char; 5] = ['W', 'U', 'B', 'R', 'G'];

    let mut result = String::new();

    for color in ORDER {
        if colors
            .iter()
            .any(|value| value.eq_ignore_ascii_case(&color.to_string()))
        {
            result.push(color);
        }
    }

    result
}

#[cfg(test)]
mod commander_eligibility_tests {
    use super::{commander_eligible_from_text, fold_name, fold_query};

    #[test]
    fn legendary_artifact_creature_is_commander_eligible() {
        assert!(commander_eligible_from_text(
            "legendary artifact creature — myr",
            "",
        ));
    }

    #[test]
    fn legendary_enchantment_creature_is_commander_eligible() {
        assert!(commander_eligible_from_text(
            "legendary enchantment creature — god",
            "",
        ));
    }

    #[test]
    fn explicit_noncreature_commander_is_eligible() {
        assert!(commander_eligible_from_text(
            "legendary artifact — vehicle",
            "shorikai, genesis engine can be your commander.",
        ));
    }

    #[test]
    fn shorikai_has_compatibility_exception() {
        assert!(super::known_commander_exception(
            "Shorikai, Genesis Engine",
        ));
    }

    #[test]
    fn grist_has_compatibility_exception() {
        assert!(super::known_commander_exception(
            "Grist, the Hunger Tide",
        ));
    }

    #[test]
    fn ordinary_legendary_artifact_is_not_eligible() {
        assert!(!commander_eligible_from_text(
            "legendary artifact",
            "",
        ));
    }

    #[test]
    fn folded_names_ignore_accents_and_punctuation() {
        assert_eq!(fold_name("Lórien Revealed"), fold_name("Lorien Revealed"));
        assert_eq!(fold_name("LÓRIEN REVEALED"), "lorien revealed");
        assert_eq!(fold_name("Lim-Dûl's Vault"), fold_name("Lim-Dul’s Vault"));
        assert_eq!(fold_name("Fire // Ice"), fold_name("Fire/Ice"));
        assert_eq!(fold_name("Jace, Vryn's Prodigy"), fold_name("Jace Vryn's Prodigy"));
        assert_eq!(fold_name("Elesh Norn — Mother of Machines"), fold_name("Elesh Norn, Mother of Machines"));
        assert_eq!(fold_name("Æther Vial"), "aether vial");
        assert_eq!(fold_query("//"), "\u{1}");
    }
}

#[cfg(test)]
mod legality_tests {
    use super::*;

    fn insert(db: &CardDb, id: &str, name: &str, text: &str, status: &str, set: &str, released: &str) {
        db.conn
            .execute(
                "INSERT INTO cards(oracle_id,name,name_lower,name_fold,mana_cost,cmc,type_line,oracle_text,color_identity,produced_mana,
                 commander_legal,keywords,is_basic,commander_eligible,commander_status,set_name,released_at,paper)
                 VALUES (?1,?2,lower(?2),lower(?2),'{2}',2,'Artifact',?3,'','',?4,'',0,0,?5,?6,?7,1)",
                params![id, name, text, (status == "legal") as i32, status, set, released],
            )
            .unwrap();
    }
    fn legal(db: &CardDb, id: &str) -> bool {
        db.conn.query_row("SELECT commander_legal FROM cards WHERE oracle_id = ?1", [id], |r| r.get::<_, i64>(0)).unwrap() == 1
    }

    #[test]
    fn secret_lair_and_rule0() {
        let dir = std::env::temp_dir().join(format!("cl-legality-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let db = CardDb::open(dir.join("cards.sqlite")).unwrap();
        let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
        insert(&db, "a", "Mana Vault Thing", "{T}: Add {C}{C}{C}. Mana Vault Thing doesn't untap.", "banned", "Alpha", "1993-08-05");
        insert(&db, "b", "Shiny New Card", "Draw a card.", "not_legal", "Secret Lair Drop", &today);
        insert(&db, "c", "The Door", "{T}: Add {C}{C}{C}. The Door doesn't untap.", "not_legal", "Secret Lair Drop", &today);
        insert(&db, "d", "Pony Card", "Ponies are friends.", "not_legal", "Secret Lair Drop", "2019-12-01");
        insert(&db, "e", "Normal Card", "Gain 2 life.", "legal", "Dominaria", "2018-04-27");

        let s = db.apply_legality(false).unwrap();
        assert!(legal(&db, "b"), "new Secret Lair card counts as legal");
        assert!(!legal(&db, "c"), "reskin of a banned card stays out");
        assert!(!legal(&db, "d"), "old not-legal Secret Lair card stays out");
        assert!(!legal(&db, "a") && legal(&db, "e"));
        assert_eq!((s.new_secret_lair, s.banned_reskins, s.rule0), (1, 1, 0));

        let s = db.apply_legality(true).unwrap();
        assert!(legal(&db, "a") && legal(&db, "c") && legal(&db, "d"), "Rule 0 allows banned and not-legal cards");
        assert_eq!(s.rule0, 3);

        db.apply_legality(false).unwrap();
        assert!(!legal(&db, "a") && !legal(&db, "d"), "turning Rule 0 off takes them back out");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn december_2026_update_applies_over_old_card_data() {
        let dir = std::env::temp_dir().join(format!("cl-gc-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let db = CardDb::open(dir.join("cards.sqlite")).unwrap();
        // Old Scryfall data: Griselbrand banned, Biorhythm flagged, Entomb not.
        insert(&db, "g", "Griselbrand", "Flying, lifelink", "banned", "Avacyn Restored", "2012-05-04");
        insert(&db, "b", "Biorhythm", "Each player's life total becomes the number of creatures they control.", "legal", "Odyssey", "2001-10-01");
        insert(&db, "e", "Entomb", "Search your library for a card, put that card into your graveyard, then shuffle.", "legal", "Odyssey", "2001-10-01");
        db.conn.execute("UPDATE cards SET game_changer = 1 WHERE oracle_id = 'b'", []).unwrap();
        db.apply_legality(false).unwrap();
        assert!(legal(&db, "g"), "Griselbrand was unbanned on December 14, 2026");
        let gc = |id: &str| db.conn.query_row("SELECT game_changer FROM cards WHERE oracle_id = ?1", [id], |r| r.get::<_, i64>(0)).unwrap() == 1;
        assert!(gc("g") && gc("e") && !gc("b"), "stored flags follow the built-in list");
        let entomb = db.get_card("Entomb").unwrap().unwrap();
        assert!(entomb.game_changer && entomb.game_changer_category == "Tutors");
        let gris = db.get_card("Griselbrand").unwrap().unwrap();
        assert!(gris.commander_legal && gris.game_changer);
        assert!(!db.get_card("Biorhythm").unwrap().unwrap().game_changer);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A basic land by its type line: "Basic Land — Swamp", "Basic Snow Land —
/// Swamp" (Snow-Covered Swamp), "Basic Land" (Wastes). Any number of copies
/// is allowed in singleton formats.
pub fn is_basic_land_type(lower_type_line: &str) -> bool {
    let supertypes = lower_type_line.split('—').next().unwrap_or(lower_type_line);
    supertypes.split_whitespace().any(|w| w == "basic") && supertypes.split_whitespace().any(|w| w == "land")
}

#[cfg(test)]
mod basic_land_tests {
    use super::is_basic_land_type;

    #[test]
    fn snow_basics_are_basic() {
        assert!(is_basic_land_type("basic land — swamp"));
        assert!(is_basic_land_type("basic snow land — swamp"));
        assert!(is_basic_land_type("basic land"));
        assert!(!is_basic_land_type("snow land — swamp"));
        assert!(!is_basic_land_type("land — swamp forest"));
        assert!(!is_basic_land_type("legendary land"));
    }
}
