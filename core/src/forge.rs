//! Forge: the open-source Magic rules engine (github.com/Card-Forge/forge),
//! used for real games: AI deck testing, live play against the AI, and
//! network games with friends.
//!
//! How it fits: Forge is a separate program the player installs (it's
//! GPL-3.0; Commander Lab doesn't bundle it, it runs it). This module:
//! - finds Forge and Java 17+ ([`detect`]),
//! - writes decks as Forge `.dck` files ([`to_dck`]),
//! - runs Forge's headless simulation (`forge sim …`, see Forge's
//!   docs/AI.md) for Commander pods and parses the results ([`run_sim`]),
//! - copies decks into Forge's own deck folder and opens Forge's window
//!   for live games and network lobbies ([`install_decks`], [`launch`]).
//!
//! Forge's output this relies on (forge-gui-desktop SimulateMatch.java):
//! players are named `Ai(N)-<deck name>`; each game ends with
//! `Game Result: Game N ended in X ms. <player> has won!` or
//! `Game Result: Game N ended in a Draw! Took X ms.`. Without `-q` the
//! whole game log prints before that line (newest first); its outcome
//! lines (`Turn 12`, `Ai(2)-… has lost because life total reached 0`) are
//! the only ones kept.
//!
//! Things to work on:
//! - Desktop only: phones have no Java. Forge's Android app could take
//!   decks through a shared folder.
//! - Live games use Forge's own window; drawing Forge games inside
//!   Commander Lab needs a bridge to Forge's game state.

use crate::data::{Card, CardDb};
use crate::deck::ParsedDeck;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where to get Forge.
pub const DOWNLOAD_URL: &str = "https://github.com/Card-Forge/forge/releases/latest";
/// Where to get Java 17+.
pub const JAVA_URL: &str = "https://adoptium.net/temurin/releases/?version=21";
/// Forge's network play port.
pub const NETWORK_PORT: u16 = 36743;

/// A usable Forge install.
#[derive(Debug, Clone, Serialize)]
pub struct ForgeSetup {
    pub java: String,
    pub java_version: u32,
    pub jar: PathBuf,
    /// The folder Forge runs from (its `res` folder is here).
    pub dir: PathBuf,
}

/// What [`detect`] found, for Settings and the Test tab.
#[derive(Debug, Clone, Serialize)]
pub struct ForgeStatus {
    pub ready: bool,
    pub jar: Option<String>,
    pub java: Option<String>,
    pub java_version: Option<u32>,
    pub user_dir: String,
    pub message: String,
    pub download_url: &'static str,
    pub java_url: &'static str,
}

/// Find Java 17+ and the Forge desktop jar. `forge_path` is the folder (or
/// jar) the player chose in Settings; `java_path` an optional java binary.
pub fn detect(forge_path: Option<&str>, java_path: Option<&str>) -> Result<ForgeSetup, ForgeStatus> {
    let status = |message: String, jar: Option<String>, java: Option<(String, u32)>| ForgeStatus {
        ready: false,
        jar,
        java: java.as_ref().map(|j| j.0.clone()),
        java_version: java.map(|j| j.1),
        user_dir: user_dir().display().to_string(),
        message,
        download_url: DOWNLOAD_URL,
        java_url: JAVA_URL,
    };
    let jar = find_jar(forge_path);
    let dir = jar.as_ref().and_then(|j| j.parent().map(Path::to_path_buf));
    let java = find_java(java_path, dir.as_deref());
    match (jar, java) {
        (None, java) => Err(status(
            "Forge isn't installed (or Commander Lab can't find it). Download Forge, unpack it, then choose its folder.".into(),
            None,
            java,
        )),
        (Some(jar), None) => Err(status(
            "Forge needs Java 17 or newer, and none was found. Install Java (Temurin), then check again.".into(),
            Some(jar.display().to_string()),
            None,
        )),
        (Some(jar), Some((java, version))) if version < 17 => Err(status(
            format!("Forge needs Java 17 or newer; this computer has Java {version}. Install a newer Java (Temurin), then check again."),
            Some(jar.display().to_string()),
            Some((java, version)),
        )),
        (Some(jar), Some((java, java_version))) => Ok(ForgeSetup {
            java,
            java_version,
            dir: jar.parent().map(Path::to_path_buf).unwrap_or_default(),
            jar,
        }),
    }
}

/// [`detect`] as a status for the UI.
pub fn status(forge_path: Option<&str>, java_path: Option<&str>) -> ForgeStatus {
    match detect(forge_path, java_path) {
        Ok(setup) => ForgeStatus {
            ready: true,
            jar: Some(setup.jar.display().to_string()),
            java: Some(setup.java.clone()),
            java_version: Some(setup.java_version),
            user_dir: user_dir().display().to_string(),
            message: format!("Forge is ready (Java {}).", setup.java_version),
            download_url: DOWNLOAD_URL,
            java_url: JAVA_URL,
        },
        Err(status) => status,
    }
}

/// The Forge desktop jar: in the chosen folder, or a usual install place.
/// "~/forge" → the home folder's forge.
fn expand_home(p: &str) -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match (p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")), home) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ if p == "~" => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(p)),
        _ => PathBuf::from(p),
    }
}

fn find_jar(forge_path: Option<&str>) -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = Vec::new();
    if let Some(p) = forge_path.map(str::trim).filter(|p| !p.is_empty()) {
        let p = expand_home(p);
        if p.is_file() {
            return Some(p);
        }
        places.push(p);
    }
    let home = dirs_home();
    places.extend(
        [
            crate::api::default_data_dir().join("forge"),
            home.join("forge"),
            home.join("Forge"),
            home.join(".local/share/forge"),
            home.join("Applications/Forge.app/Contents/Resources/Java"),
            PathBuf::from("/Applications/Forge.app/Contents/Resources/Java"),
            PathBuf::from("/opt/forge"),
            PathBuf::from("/usr/share/forge"),
            PathBuf::from(r"C:\Program Files\Forge"),
            PathBuf::from(r"C:\Program Files (x86)\Forge"),
            PathBuf::from(r"C:\Forge"),
        ]
        .into_iter(),
    );
    places.iter().find_map(|dir| jar_in(dir))
}

/// The desktop jar in a Forge folder (or one folder down, for a release
/// unpacked into its own subfolder).
fn jar_in(dir: &Path) -> Option<PathBuf> {
    let pick = |d: &Path| -> Option<PathBuf> {
        let mut jars: Vec<PathBuf> = std::fs::read_dir(d)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
                n.ends_with(".jar") && (n.starts_with("forge-gui-desktop") || n == "forge.jar")
            })
            .collect();
        // Prefer the all-in-one jar.
        jars.sort_by_key(|p| !p.to_string_lossy().contains("jar-with-dependencies"));
        jars.into_iter().next()
    };
    pick(dir).or_else(|| {
        std::fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .find_map(|sub| pick(&sub))
    })
}

/// A Java 17+ binary and its major version: the chosen one, Forge's own
/// bundled runtime, JAVA_HOME, or `java` on the PATH.
fn find_java(java_path: Option<&str>, forge_dir: Option<&Path>) -> Option<(String, u32)> {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    let mut candidates: Vec<String> = Vec::new();
    if let Some(p) = java_path.map(str::trim).filter(|p| !p.is_empty()) {
        candidates.push(expand_home(p).display().to_string());
    }
    if let Some(dir) = forge_dir {
        for sub in ["jre/bin", "jdk/bin", "runtime/bin"] {
            candidates.push(dir.join(sub).join(exe).display().to_string());
        }
    }
    if let Ok(home) = std::env::var("JAVA_HOME") {
        candidates.push(Path::new(&home).join("bin").join(exe).display().to_string());
    }
    candidates.push("java".to_string());
    candidates.into_iter().find_map(|java| java_version(&java).map(|v| (java, v)))
}

/// `java -version` → major version (8, 17, 21…).
fn java_version(java: &str) -> Option<u32> {
    let out = Command::new(java).arg("-version").stdin(Stdio::null()).output().ok()?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
    parse_java_version(&text)
}

fn parse_java_version(text: &str) -> Option<u32> {
    // `openjdk version "21.0.2"` / `java version "1.8.0_391"`
    let quoted = text.lines().find(|l| l.contains(" version \""))?;
    let v = quoted.split('"').nth(1)?;
    let mut parts = v.split(['.', '_', '-', '+']);
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}

fn dirs_home() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Forge's own data folder (where its decks live), as Forge decides it:
/// %APPDATA%\Forge on Windows, ~/Library/Application Support/Forge on a
/// Mac, ~/.forge elsewhere.
pub fn user_dir() -> PathBuf {
    if cfg!(windows) {
        if let Some(app) = std::env::var_os("APPDATA") {
            return PathBuf::from(app).join("Forge");
        }
    } else if cfg!(target_os = "macos") {
        return dirs_home().join("Library/Application Support/Forge");
    }
    dirs_home().join(".forge")
}

/// A card's name as Forge's card database knows it: split cards and Rooms
/// keep both halves ("Fire // Ice"); double-faced, modal and adventure
/// cards use the front face.
pub fn forge_name(name: &str, card: Option<&Card>) -> String {
    let Some((front, _)) = name.split_once(" // ") else { return name.to_string() };
    let Some(card) = card else { return front.to_string() };
    let faces: Vec<String> = card.type_line.split(" // ").map(|t| t.to_ascii_lowercase()).collect();
    let spell = |t: &str| t.contains("instant") || t.contains("sorcery");
    let split = faces.len() == 2
        && ((spell(&faces[0]) && spell(&faces[1])) || (faces[0].contains("room") && faces[1].contains("room")));
    if split { name.to_string() } else { front.to_string() }
}

/// A deck as a Forge `.dck` file (Commander section, then the main deck).
/// `title` becomes the deck's name in Forge.
pub fn to_dck(deck: &ParsedDeck, title: &str, db: &CardDb) -> String {
    let line = |qty: u32, name: &str| {
        let card = db.get_card(name).ok().flatten();
        format!("{qty} {}", forge_name(name, card.as_ref()))
    };
    let mut out = format!("[metadata]\nName={}\n[Commander]\n", title.replace(['\n', '\r'], " "));
    for e in &deck.commanders {
        out.push_str(&line(e.quantity, &e.name));
        out.push('\n');
    }
    out.push_str("[Main]\n");
    for e in &deck.main {
        out.push_str(&line(e.quantity, &e.name));
        out.push('\n');
    }
    out
}

/// A file-safe deck file name.
fn file_name(title: &str) -> String {
    let mut s: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .collect();
    s.truncate(80);
    format!("{}.dck", s.trim())
}

/// Copy decks into Forge's Commander deck folder, so they show up in
/// Forge's deck lists (Constructed → Commander, and network lobbies).
/// Returns the files written.
pub fn install_decks(decks: &[(String, String)]) -> Result<Vec<PathBuf>> {
    let dir = user_dir().join("decks").join("commander");
    std::fs::create_dir_all(&dir).with_context(|| format!("Couldn't create Forge's deck folder {}", dir.display()))?;
    decks
        .iter()
        .map(|(title, dck)| {
            let path = dir.join(file_name(title));
            std::fs::write(&path, dck).with_context(|| format!("Couldn't write {}", path.display()))?;
            Ok(path)
        })
        .collect()
}

/// Open Forge's window (for live games and network lobbies).
pub fn launch(setup: &ForgeSetup) -> Result<()> {
    Command::new(&setup.java)
        .args(["-Xmx4096m", "-jar"])
        .arg(&setup.jar)
        .current_dir(&setup.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| anyhow!("Couldn't start Forge: {e}"))
}

/// One simulated game.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SimGame {
    pub number: u32,
    /// Index into the decks (0 = the tested deck), or None for a draw.
    pub winner: Option<usize>,
    pub millis: u64,
    /// The turn the game ended on (counted from the first player).
    pub turns: Option<u32>,
    /// Forge's outcome lines: who lost, and why.
    pub notes: Vec<String>,
}

/// One deck's results.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SimDeck {
    pub name: String,
    pub wins: u32,
    pub win_rate: f64,
    /// Games this deck lost by running out of life, being decked, poison,
    /// commander damage, conceding… (from Forge's lines).
    pub losses: Vec<String>,
}

/// A whole run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SimReport {
    pub decks: Vec<SimDeck>,
    pub games: Vec<SimGame>,
    pub draws: u32,
    pub average_minutes: f64,
    pub average_turns: Option<f64>,
    /// Problems Forge reported (decks it couldn't load, crashes).
    pub problems: Vec<String>,
}

/// Run `games` AI-vs-AI Commander games between `decks` ((name, .dck text);
/// the first is the deck being tested) in Forge, reporting each game as it
/// ends through `on_game(done, total, line)`. `clock` limits each game
/// (seconds) before Forge calls it a draw.
pub fn run_sim(
    setup: &ForgeSetup,
    decks: &[(String, String)],
    games: u32,
    clock: u32,
    mut on_game: impl FnMut(u32, u32, String),
) -> Result<SimReport> {
    if decks.len() < 2 {
        bail!("A test needs at least two decks.");
    }
    let run_dir = crate::api::default_data_dir().join("forge-sim").join(format!(
        "{}",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
    ));
    std::fs::create_dir_all(&run_dir)?;
    let mut files = Vec::new();
    for (i, (_, dck)) in decks.iter().enumerate() {
        let f = format!("p{}.dck", i + 1);
        std::fs::write(run_dir.join(&f), dck)?;
        files.push(f);
    }
    let mut cmd = Command::new(&setup.java);
    cmd.args(["-Xmx4096m", "-jar"])
        .arg(&setup.jar)
        .arg("sim")
        .arg("-D")
        .arg(&run_dir)
        .arg("-d")
        .args(&files)
        // No -q: the per-player outcome lines and turn count are only in
        // the full game log (the parser keeps just those lines).
        .args(["-f", "Commander", "-n", &games.max(1).to_string(), "-c", &clock.max(60).to_string()])
        .current_dir(&setup.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| anyhow!("Couldn't start Forge: {e}"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("Forge gave no output"))?;
    let names: Vec<String> = decks.iter().map(|d| d.0.clone()).collect();
    let mut parser = SimParser::new(names);
    for line in BufReader::new(stdout).lines().map_while(|l| l.ok()) {
        if let Some(game) = parser.feed(&line) {
            let who = game.winner.map(|w| parser.names[w].clone()).unwrap_or_else(|| "nobody (draw)".into());
            on_game(game.number, games, format!("Game {} of {games}: {who} won ({:.0} min)", game.number, game.millis as f64 / 60_000.0));
        }
    }
    let status = child.wait()?;
    let _ = std::fs::remove_dir_all(&run_dir);
    let report = parser.finish();
    if report.games.is_empty() {
        let why = report.problems.first().cloned().unwrap_or_else(|| format!("Forge stopped ({status})."));
        bail!("Forge didn't finish any games: {why}");
    }
    Ok(report)
}

/// Reads Forge's simulation output line by line.
pub struct SimParser {
    names: Vec<String>,
    pending: Vec<String>,
    turns: Option<u32>,
    report: SimReport,
}

impl SimParser {
    pub fn new(names: Vec<String>) -> Self {
        let decks = names.iter().map(|n| SimDeck { name: n.clone(), ..Default::default() }).collect();
        Self { names, pending: Vec::new(), turns: None, report: SimReport { decks, ..Default::default() } }
    }

    /// `Ai(3)-Some Deck` → 2.
    fn player_index(&self, text: &str) -> Option<usize> {
        let start = text.find("Ai(")? + 3;
        let end = start + text[start..].find(')')?;
        let n: usize = text[start..end].parse().ok()?;
        (n >= 1 && n <= self.names.len()).then_some(n - 1)
    }

    /// Feed one line; returns the game when one just ended.
    pub fn feed(&mut self, line: &str) -> Option<SimGame> {
        let line = line.trim();
        if line.starts_with("Could not load deck") || line.starts_with("Exceeded number of exceptions") || line.starts_with("Game threw exception") {
            self.report.problems.push(line.to_string());
            return None;
        }
        let Some(rest) = line.strip_prefix("Game Result: Game ") else {
            // Only the outcome lines of the game log: the turn it ended on
            // and each player's result.
            if let Some(turn) = line.strip_prefix("Turn ").and_then(|t| t.trim().parse().ok()) {
                self.turns.get_or_insert(turn);
            } else if line.starts_with("Ai(") && (line.contains(" has lost") || line.contains(" has won") || line.contains(" has conceded")) {
                self.pending.push(line.to_string());
            }
            return None;
        };
        let number: u32 = rest.split_whitespace().next()?.parse().ok()?;
        let (winner, millis) = if rest.contains("ended in a Draw!") {
            let ms = rest.split("Took ").nth(1).and_then(|s| s.split_whitespace().next()).and_then(|s| s.parse().ok()).unwrap_or(0);
            (None, ms)
        } else {
            let ms = rest.split("ended in ").nth(1).and_then(|s| s.split_whitespace().next()).and_then(|s| s.parse().ok()).unwrap_or(0);
            (self.player_index(rest), ms)
        };
        let notes = std::mem::take(&mut self.pending);
        for note in &notes {
            if let Some(i) = self.player_index(note) {
                if Some(i) != winner && (note.contains(" has lost") || note.contains(" has conceded")) {
                    // "has lost because life total reached 0" → "life total
                    // reached 0"; "has lost trying to draw…" → "trying to draw…".
                    let why = if let Some(after) = note.split(" has lost ").nth(1) {
                        after.trim_start_matches("because ").trim_end_matches('.').to_string()
                    } else {
                        "conceded".to_string()
                    };
                    self.report.decks[i].losses.push(why);
                }
            }
        }
        match winner {
            Some(w) => self.report.decks[w].wins += 1,
            None => self.report.draws += 1,
        }
        let game = SimGame { number, winner, millis, turns: self.turns.take(), notes };
        self.report.games.push(game.clone());
        Some(game)
    }

    pub fn finish(mut self) -> SimReport {
        let n = self.report.games.len().max(1) as f64;
        for d in &mut self.report.decks {
            d.win_rate = d.wins as f64 * 100.0 / n;
        }
        self.report.average_minutes = self.report.games.iter().map(|g| g.millis as f64).sum::<f64>() / n / 60_000.0;
        let turns: Vec<f64> = self.report.games.iter().filter_map(|g| g.turns.map(f64::from)).collect();
        if !turns.is_empty() {
            self.report.average_turns = Some(turns.iter().sum::<f64>() / turns.len() as f64);
        }
        self.report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_versions() {
        assert_eq!(parse_java_version("openjdk version \"21.0.2\" 2024-01-16\nOpenJDK Runtime"), Some(21));
        assert_eq!(parse_java_version("java version \"1.8.0_391\""), Some(8));
        assert_eq!(parse_java_version("openjdk version \"17\" 2021-09-14"), Some(17));
        assert_eq!(parse_java_version("nothing"), None);
    }

    #[test]
    fn parses_forge_sim_output() {
        let names = vec!["Mine".to_string(), "Opp A".to_string(), "Opp B".to_string(), "Opp C".to_string()];
        let mut p = SimParser::new(names);
        let out = "Simulation mode\n\
Ai(1)-Mine vs Ai(2)-Opp A vs Ai(3)-Opp B vs Ai(4)-Opp C - 3 games of Commander\n\
Match Duration 10m : 12s\n\
Turn 9\n\
Ai(2)-Opp A has lost because life total reached 0.\n\
Ai(3)-Opp B has lost because of commander damage.\n\
Ai(4)-Opp C has conceded.\n\
\n\
Game Result: Game 1 ended in 612345 ms. Ai(1)-Mine has won!\n\
\n\
Turn 14\n\
Ai(1)-Mine has lost trying to draw cards from empty library\n\
Ai(3)-Opp B cast Sol Ring\n\
Game Result: Game 2 ended in 400000 ms. Ai(3)-Opp B has won!\n\
Stopping slow match as draw\n\
Game Result: Game 3 ended in a Draw! Took 300000 ms.\n";
        let mut ended = 0;
        for l in out.lines() {
            if p.feed(l).is_some() {
                ended += 1;
            }
        }
        assert_eq!(ended, 3);
        let r = p.finish();
        assert_eq!(r.decks[0].wins, 1);
        assert_eq!(r.decks[2].wins, 1);
        assert_eq!(r.draws, 1);
        assert!((r.decks[0].win_rate - 33.333).abs() < 0.1);
        assert_eq!(r.decks[1].losses, vec!["life total reached 0"]);
        assert_eq!(r.decks[0].losses, vec!["trying to draw cards from empty library"]);
        assert_eq!(r.decks[3].losses, vec!["conceded"]);
        assert_eq!(r.games[0].turns, Some(9));
        assert_eq!(r.games[1].turns, Some(14));
        assert_eq!(r.games[1].notes.len(), 1, "ordinary log lines are dropped");
        assert_eq!(r.average_turns, Some(11.5));
        assert_eq!(r.games[0].winner, Some(0));
        assert!(r.games[2].winner.is_none());
    }

    #[test]
    fn dck_names() {
        let card = |t: &str| Card { type_line: t.into(), ..Default::default() };
        assert_eq!(forge_name("Fire // Ice", Some(&card("Instant // Instant"))), "Fire // Ice");
        assert_eq!(forge_name("Witch Enchanter // Witch-Blessed Meadow", Some(&card("Creature — Human Warlock // Land"))), "Witch Enchanter");
        assert_eq!(forge_name("Sol Ring", None), "Sol Ring");
        assert_eq!(file_name("Yawgmoth: Prison / v2"), "Yawgmoth_ Prison _ v2.dck");
    }
}

// ---------------------------------------------------------------------------
// Automatic install: Forge and a Java runtime, downloaded into Commander
// Lab's data folder when they're missing.
// ---------------------------------------------------------------------------

/// The Forge release this build of Commander Lab was made for. A newer
/// bridge (published with each Commander Lab release) can move this on
/// without an app update: see [`supported_version`].
pub const INSTALL_VERSION: &str = "2.0.16";

fn forge_archive_url(version: &str) -> String {
    format!("https://github.com/Card-Forge/forge/releases/download/forge-{version}/forge-installer-{version}.tar.bz2")
}

// ---------------------------------------------------------------------------
// Versions and updates
// ---------------------------------------------------------------------------

/// Published with every Commander Lab release next to the bridge jar:
/// `{"forge": "2.0.17"}`, the Forge release that bridge is built and tested for.
pub const BRIDGE_INFO_URL: &str = "https://github.com/Ari1re/CommanderlabsPy/releases/latest/download/forge-bridge.json";
/// Forge's newest release (for "Forge X is out").
const FORGE_LATEST_API: &str = "https://api.github.com/repos/Card-Forge/forge/releases/latest";

fn forge_root() -> PathBuf {
    crate::api::default_data_dir().join("forge")
}

/// "forge-gui-desktop-2.0.16-jar-with-dependencies.jar" or a "forge-2.0.16"
/// folder → "2.0.16".
pub fn installed_version(jar: &Path) -> Option<String> {
    let re = regex::Regex::new(r"(\d+\.\d+\.\d+(?:[.-][0-9A-Za-z]+)?)").ok()?;
    let name = jar.file_name()?.to_string_lossy().to_string();
    if let Some(m) = re.find(&name) {
        return Some(m.as_str().trim_end_matches("-jar").to_string());
    }
    let dir = jar.parent()?.file_name()?.to_string_lossy().to_string();
    re.find(&dir).map(|m| m.as_str().to_string())
}

/// Compare dotted versions numerically ("2.0.10" > "2.0.9"); text after a
/// dash (snapshots) sorts below the release.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |v: &str| -> (Vec<u64>, bool) {
        let (main, pre) = v.split_once('-').map(|(m, _)| (m, true)).unwrap_or((v, false));
        (main.split('.').map(|p| p.parse().unwrap_or(0)).collect(), pre)
    };
    let (av, ap) = parse(a);
    let (bv, bp) = parse(b);
    av.cmp(&bv).then(bp.cmp(&ap))
}

/// The Forge release the table bridge is built for: from the latest
/// release's forge-bridge.json (cached), else this build's own.
pub fn supported_version() -> String {
    std::fs::read_to_string(forge_root().join("forge-bridge.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["forge"].as_str().map(str::to_string))
        .filter(|v| version_cmp(v, INSTALL_VERSION) != std::cmp::Ordering::Less)
        .unwrap_or_else(|| INSTALL_VERSION.to_string())
}

fn http(timeout: u64) -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(8))
        .timeout(std::time::Duration::from_secs(timeout))
        .user_agent("CommanderLab")
        .build()?)
}

/// Read the latest release's forge-bridge.json. When the supported Forge
/// version moved, the cached bridge jar is dropped so the matching one is
/// downloaded before the next game.
pub fn refresh_supported() -> Option<String> {
    let v: serde_json::Value = http(15).ok()?.get(BRIDGE_INFO_URL).send().ok()?.error_for_status().ok()?.json().ok()?;
    let forge = v["forge"].as_str()?.to_string();
    let root = forge_root();
    let _ = std::fs::create_dir_all(&root);
    if supported_version() != forge {
        let _ = std::fs::remove_file(root.join("commanderlab-forge-bridge.jar"));
    }
    let _ = std::fs::write(root.join("forge-bridge.json"), serde_json::to_string(&v).ok()?);
    Some(forge)
}

/// Forge's newest release on GitHub, checked at most every 12 hours.
pub fn latest_forge() -> Option<String> {
    let cache = forge_root().join("forge-latest.json");
    let fresh = std::fs::metadata(&cache)
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().map(|e| e.as_secs() < 12 * 3600).unwrap_or(false))
        .unwrap_or(false);
    let read = || {
        std::fs::read_to_string(&cache)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v["version"].as_str().map(str::to_string))
    };
    if fresh {
        if let Some(v) = read() {
            return Some(v);
        }
    }
    let got = http(15)
        .ok()
        .and_then(|c| c.get(FORGE_LATEST_API).header("Accept", "application/vnd.github+json").send().ok())
        .and_then(|r| r.error_for_status().ok())
        .and_then(|r| r.json::<serde_json::Value>().ok())
        .and_then(|v| v["tag_name"].as_str().map(|t| t.trim_start_matches("forge-").to_string()));
    match got {
        Some(v) => {
            let _ = std::fs::create_dir_all(forge_root());
            let _ = std::fs::write(&cache, serde_json::json!({ "version": v }).to_string());
            Some(v)
        }
        None => read(),
    }
}

/// What the Play page shows about Forge updates.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    /// Installed Forge version, if Forge is installed.
    pub installed: Option<String>,
    /// The version Commander Lab's table is built for (what an update installs).
    pub supported: String,
    /// Forge's newest release, if GitHub could be reached.
    pub latest: Option<String>,
    /// The installed Forge is older than the supported one: offer "Update Forge".
    pub update_available: bool,
    /// Forge has a release newer than the table supports yet.
    pub newer_upstream: bool,
    /// Installed Forge is newer than the table is built for (may misbehave).
    pub ahead: bool,
    /// Forge lives in Commander Lab's own folder (installed by the app).
    pub managed: bool,
}

/// Check for Forge updates (network; a few seconds at most).
pub fn update_info(forge_path: Option<&str>) -> UpdateInfo {
    use std::cmp::Ordering::*;
    let supported = refresh_supported().unwrap_or_else(supported_version);
    let latest = latest_forge();
    let jar = find_jar(forge_path);
    let installed = jar.as_deref().and_then(installed_version);
    let managed = jar.as_deref().map(|j| j.starts_with(forge_root())).unwrap_or(false);
    UpdateInfo {
        update_available: installed.as_deref().map(|i| version_cmp(i, &supported) == Less).unwrap_or(false),
        ahead: installed.as_deref().map(|i| version_cmp(i, &supported) == Greater).unwrap_or(false),
        newer_upstream: latest.as_deref().map(|l| version_cmp(l, &supported) == Greater).unwrap_or(false),
        installed,
        supported,
        latest,
        managed,
    }
}

/// Adoptium's latest Java 21 runtime for this computer.
fn java_archive_url() -> Option<String> {
    let os = if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        return None;
    };
    let arch = if cfg!(target_arch = "aarch64") { "aarch64" } else if cfg!(target_arch = "x86_64") { "x64" } else { return None };
    Some(format!("https://api.adoptium.net/v3/binary/latest/21/ga/{os}/{arch}/jre/hotspot/normal/eclipse"))
}

/// What `install` set up: the Forge folder and Java to save in Settings
/// (None = the existing one is fine).
pub struct Installed {
    pub forge_dir: Option<PathBuf>,
    pub java: Option<String>,
}

/// Download and unpack whatever is missing: a Java 17+ runtime and Forge.
/// `progress(percent, step, detail)`.
/// With `update`, an installed Forge older than the supported release is
/// replaced by it (the old copy in Commander Lab's folder is removed; a Forge
/// you installed yourself is left alone and Commander Lab switches to its own).
pub fn install(forge_path: Option<&str>, java_path: Option<&str>, update: bool, mut progress: impl FnMut(u16, &str, String)) -> Result<Installed> {
    let root = crate::api::default_data_dir().join("forge");
    let version = refresh_supported().unwrap_or_else(supported_version);
    std::fs::create_dir_all(&root)?;
    let mut installed = Installed { forge_dir: None, java: None };

    let jar = find_jar(forge_path);
    let forge_dir = jar.as_ref().and_then(|j| j.parent().map(Path::to_path_buf));
    let have_java = find_java(java_path, forge_dir.as_deref()).filter(|(_, v)| *v >= 17).is_some();

    if !have_java {
        let url = java_archive_url().ok_or_else(|| anyhow!("Commander Lab can't install Java on this kind of computer. Install Java 17 or newer yourself."))?;
        let archive = root.join(if cfg!(windows) { "java-download.zip" } else { "java-download.tar.gz" });
        download(&url, &archive, |done, total| {
            progress(pct(done, total, 0, 15), "Installing Java", format!("Downloading Java 21: {}", sizes(done, total)))
        })
        .context("Couldn't download Java")?;
        progress(15, "Installing Java", "Unpacking".into());
        let dir = root.join("java");
        let _ = std::fs::remove_dir_all(&dir);
        unpack(&archive, &dir).context("Couldn't unpack Java")?;
        let _ = std::fs::remove_file(&archive);
        let exe = if cfg!(windows) { "java.exe" } else { "java" };
        let java = find_file(&dir, |p| p.file_name().map(|n| n == exe).unwrap_or(false) && p.parent().map(|d| d.ends_with("bin")).unwrap_or(false), 5)
            .ok_or_else(|| anyhow!("The Java download didn't contain java"))?;
        let java = java.display().to_string();
        if java_version(&java).map(|v| v < 17).unwrap_or(true) {
            bail!("The downloaded Java doesn't run on this computer. Install Java 17 or newer yourself.");
        }
        installed.java = Some(java);
    }

    let outdated = update
        && jar
            .as_deref()
            .and_then(installed_version)
            .map(|v| version_cmp(&v, &version) == std::cmp::Ordering::Less)
            .unwrap_or(false);
    if jar.is_none() || outdated {
        let step = if outdated { "Updating Forge" } else { "Installing Forge" };
        let archive = root.join("forge-download.tar.bz2");
        download(&forge_archive_url(&version), &archive, |done, total| {
            progress(pct(done, total, 18, 85), step, format!("Downloading Forge {version}: {}", sizes(done, total)))
        })
        .context("Couldn't download Forge")?;
        progress(86, step, "Unpacking (this takes a minute)".into());
        let dir = root.join(format!("forge-{version}"));
        let _ = std::fs::remove_dir_all(&dir);
        unpack(&archive, &dir).context("Couldn't unpack Forge")?;
        let _ = std::fs::remove_file(&archive);
        let jar = find_file(&dir, |p| is_forge_jar(p), 3).ok_or_else(|| anyhow!("The Forge download didn't contain Forge"))?;
        installed.forge_dir = jar.parent().map(Path::to_path_buf);
        // An older Forge that Commander Lab installed itself is no longer needed.
        if let Ok(entries) = std::fs::read_dir(&root) {
            for e in entries.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if p.is_dir() && p != dir && name.starts_with("forge-") && name.chars().nth(6).is_some_and(|c| c.is_ascii_digit()) {
                    let _ = std::fs::remove_dir_all(&p);
                }
            }
        }
    }
    progress(100, "Ready", "Forge and Java are installed".into());
    Ok(installed)
}

fn is_forge_jar(p: &Path) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name.ends_with(".jar") && (name.starts_with("forge-gui-desktop") || name == "forge.jar")
}

fn pct(done: u64, total: u64, from: u16, to: u16) -> u16 {
    if total == 0 {
        return from;
    }
    from + ((done.min(total) as f64 / total as f64) * (to - from) as f64) as u16
}

fn sizes(done: u64, total: u64) -> String {
    let mb = |b: u64| b as f64 / 1_048_576.0;
    if total > 0 {
        format!("{:.0} of {:.0} MB", mb(done), mb(total))
    } else {
        format!("{:.0} MB", mb(done))
    }
}

/// Stream a download to `path` (via a .part file).
fn download(url: &str, path: &Path, mut on: impl FnMut(u64, u64)) -> Result<()> {
    use std::io::Read;
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(30))
        .timeout(None)
        .user_agent("CommanderLab")
        .build()?;
    let mut resp = client.get(url).send()?.error_for_status()?;
    let total = resp.content_length().unwrap_or(0);
    let part = path.with_extension("part");
    let mut file = std::fs::File::create(&part)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    let mut last = std::time::Instant::now();
    loop {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut file, &buf[..n])?;
        done += n as u64;
        if last.elapsed().as_millis() > 300 {
            last = std::time::Instant::now();
            on(done, total);
        }
    }
    drop(file);
    if total > 0 && done < total {
        bail!("The download stopped early ({}).", sizes(done, total));
    }
    std::fs::rename(&part, path)?;
    on(done, total);
    Ok(())
}

/// Unpack a .tar.gz/.tar.bz2/.zip with the system's tar (Windows 10+, macOS
/// and Linux all have one that reads these).
fn unpack(archive: &Path, into: &Path) -> Result<()> {
    std::fs::create_dir_all(into)?;
    let mut cmd = Command::new("tar");
    cmd.arg("-xf").arg(archive).arg("-C").arg(into).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().context("Couldn't run tar")?;
    if !out.status.success() {
        bail!("tar: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// The first file under `dir` (up to `depth` folders down) that matches.
fn find_file(dir: &Path, matches: impl Fn(&Path) -> bool + Copy, depth: u32) -> Option<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in &entries {
        if p.is_file() && matches(p) {
            return Some(p.clone());
        }
    }
    if depth == 0 {
        return None;
    }
    entries.iter().filter(|p| p.is_dir()).find_map(|p| find_file(p, matches, depth - 1))
}

#[cfg(test)]
mod install_tests {
    use super::*;

    #[test]
    fn unpacks_and_finds_files() {
        let tmp = std::env::temp_dir().join(format!("cl-forge-{}", std::process::id()));
        let src = tmp.join("src/jdk-21-jre/bin");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("java"), "x").unwrap();
        let archive = tmp.join("a.tar.gz");
        let ok = Command::new("tar").arg("-czf").arg(&archive).arg("-C").arg(tmp.join("src")).arg(".").status().unwrap();
        assert!(ok.success());
        let out = tmp.join("out");
        unpack(&archive, &out).unwrap();
        let found = find_file(&out, |p| p.file_name().map(|n| n == "java").unwrap_or(false) && p.parent().map(|d| d.ends_with("bin")).unwrap_or(false), 5);
        assert!(found.unwrap().ends_with("jdk-21-jre/bin/java"));
        assert!(is_forge_jar(Path::new("/x/forge-gui-desktop-2.0.16-jar-with-dependencies.jar")));
        assert_eq!(installed_version(Path::new("/x/forge-gui-desktop-2.0.16-jar-with-dependencies.jar")).as_deref(), Some("2.0.16"));
        assert_eq!(installed_version(Path::new("/x/forge-2.0.17/forge.jar")).as_deref(), Some("2.0.17"));
        assert_eq!(version_cmp("2.0.10", "2.0.9"), std::cmp::Ordering::Greater);
        assert_eq!(version_cmp("2.0.17-SNAPSHOT", "2.0.17"), std::cmp::Ordering::Less);
        assert_eq!(version_cmp("2.0.16", "2.0.16"), std::cmp::Ordering::Equal);
        assert!(!is_forge_jar(Path::new("/x/commanderlab-forge-bridge.jar")));
        assert_eq!(pct(50, 100, 18, 85), 51);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
