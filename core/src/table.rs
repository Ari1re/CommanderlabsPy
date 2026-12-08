//! The game table: a Commander game played in Commander Lab, with Forge as
//! the rules engine. Forge runs with no window through Commander Lab's bridge
//! (forge-bridge/, a small Java program built against Forge), which sends
//! each human seat its own view of the game as JSON and takes clicks and
//! answers back.
//!
//! The host's computer runs the game. Seats are: the host, Forge AI players,
//! and open seats that friends fill by joining over the network (lan.rs; each
//! joined device gets only its own seat's view, so hands stay hidden).
//!
//! Lobby → start (decks written as .dck, bridge started) → playing → over.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::forge::ForgeSetup;

/// Android: starts Forge's engine inside the app (assets folder, local port).
type InAppEngine = Box<dyn Fn(&str, u16) -> std::result::Result<(), String> + Send + Sync>;
static IN_APP_ENGINE: std::sync::OnceLock<InAppEngine> = std::sync::OnceLock::new();

/// Set by the Android app at start-up: games run on Forge's engine inside the app.
pub fn set_in_app_engine(start: impl Fn(&str, u16) -> std::result::Result<(), String> + Send + Sync + 'static) {
    let _ = IN_APP_ENGINE.set(Box::new(start));
}

/// Whether this app runs Forge in-process (Android) instead of a Java process.
pub fn has_in_app_engine() -> bool {
    IN_APP_ENGINE.get().is_some()
}

/// Turns a pasted decklist into (commander, Forge .dck) for a friend joining
/// from a browser (they have no saved decks here). Set by the engine.
type DeckFromText = Box<dyn Fn(&str, &str) -> Result<(Option<String>, String)> + Send + Sync>;
static DECK_FROM_TEXT: std::sync::OnceLock<DeckFromText> = std::sync::OnceLock::new();

pub fn set_deck_from_text(convert: impl Fn(&str, &str) -> Result<(Option<String>, String)> + Send + Sync + 'static) {
    let _ = DECK_FROM_TEXT.set(Box::new(convert));
}

/// How the table runs Forge: a Java process with the bridge (desktop), or
/// the engine inside the app with its Forge data folder (Android).
pub enum EngineHost {
    Process { setup: ForgeSetup, bridge: PathBuf },
    InApp { assets: PathBuf },
}

/// The bridge jar each release publishes (built by .github/workflows/forge-bridge.yml).
pub const BRIDGE_URL: &str = "https://github.com/Ari1re/CommanderlabsPy/releases/latest/download/commanderlab-forge-bridge.jar";
/// The Forge release the bridge is built against.
pub const BRIDGE_FORGE_VERSION: &str = "2.0.16";
const BRIDGE_FILE: &str = "commanderlab-forge-bridge.jar";
/// Most players at one table.
pub const MAX_SEATS: usize = 6;

#[derive(Clone, Debug)]
pub struct Seat {
    pub name: String,
    /// "host", "ai", "guest" (joined over the network) or "open" (waiting for a friend).
    pub kind: String,
    pub deck: Option<String>,
    pub commander: Option<String>,
    pub dck: Option<String>,
    /// The joined device's id (lan.rs guest id).
    pub guest: Option<String>,
}

#[derive(Default)]
struct State {
    version: u64,
    /// "lobby", "starting", "playing", "over" or "error".
    phase: String,
    seats: Vec<Seat>,
    /// Latest view per human seat (from the bridge's "state").
    views: HashMap<usize, Value>,
    /// Open questions per human seat (the bridge's "ask"), oldest first.
    asks: HashMap<usize, Vec<Value>>,
    /// Short notes per seat ("You can't do that right now.").
    notes: HashMap<usize, Vec<String>>,
    result: Option<Value>,
    error: Option<String>,
    /// The bridge's stderr (Forge's own logging), last lines.
    log: Vec<String>,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    stdin: Mutex<Option<Box<dyn Write + Send>>>,
    child: Mutex<Option<Child>>,
    host: Mutex<Option<crate::lan::Host>>,
}

/// A table on this device (the host side).
pub struct Table {
    shared: Arc<Shared>,
    /// Set to stop announcing the table nearby.
    announcing: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Table {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Table {
    pub fn new(seats: Vec<Seat>) -> Result<Table> {
        if seats.is_empty() || seats.len() > MAX_SEATS {
            bail!("A table has 2 to {MAX_SEATS} players.");
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(State { phase: "lobby".into(), seats: unique_names(seats), version: 1, ..Default::default() }),
            changed: Condvar::new(),
            stdin: Mutex::new(None),
            child: Mutex::new(None),
            host: Mutex::new(None),
        });
        Ok(Table { shared, announcing: Arc::default() })
    }

    fn bump(&self, state: &mut State) {
        bump(&self.shared, state);
    }

    /// Let friends join over the network: the link and QR code for open seats.
    pub fn open_online(&self) -> Result<Value> {
        // Lock order everywhere: state, then host.
        let started = {
            let mut host = self.shared.host.lock().unwrap();
            if host.is_none() {
                *host = Some(crate::lan::Host::start()?);
                true
            } else {
                false
            }
        };
        if started {
            let shared = self.shared.clone();
            std::thread::Builder::new().name("table-guests".into()).spawn(move || guest_loop(shared))?;
            // Friends on the same Wi-Fi see this table under "Nearby".
            let shared = self.shared.clone();
            let stop = self.announcing.clone();
            crate::lan::announce(
                move || {
                    let st = shared.state.lock().ok()?;
                    if st.phase != "lobby" {
                        return None;
                    }
                    let host = shared.host.lock().ok()?;
                    let info = with_web_link(host.as_ref()?.info_for("table/join"));
                    Some(json!({
                        "host": st.seats.first().map(|s| s.name.clone()),
                        "commander": st.seats.first().and_then(|s| s.commander.clone()),
                        "open": st.seats.iter().filter(|s| s.kind == "open").count(),
                        "players": st.seats.len(),
                        "link": info["link"],
                        "web": info["web"],
                    }))
                },
                stop,
            );
            let mut st = self.shared.state.lock().unwrap();
            bump(&self.shared, &mut st);
        }
        let host = self.shared.host.lock().unwrap();
        Ok(host.as_ref().map(|h| with_web_link(h.info_for("table/join"))).unwrap_or(Value::Null))
    }

    /// The table as `seat` sees it; waits up to `wait` for something newer than `since`.
    pub fn view(&self, seat: usize, since: u64, wait: Duration) -> Value {
        let deadline = Instant::now() + wait;
        let mut st = self.shared.state.lock().unwrap();
        while st.version <= since {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            st = self.shared.changed.wait_timeout(st, left).unwrap().0;
        }
        let mut v = seat_view(&st, seat);
        if let Some(host) = self.shared.host.lock().unwrap().as_ref() {
            let info = with_web_link(host.info_for("table/join"));
            v["online"] = json!({
                "link": info["link"],
                "web": info["web"],
                "web_qr": crate::share::qr_svg(info["web"].as_str().unwrap_or_default()).ok(),
                "addresses": info["addrs"],
                "port": info["port"],
                "qr": crate::share::qr_svg(info["link"].as_str().unwrap_or_default()).ok(),
            });
        }
        v
    }

    pub fn set_seat(&self, index: usize, seat: Seat) -> Result<()> {
        let mut st = self.shared.state.lock().unwrap();
        if st.phase != "lobby" {
            bail!("The game has started.");
        }
        let slot = st.seats.get_mut(index).ok_or_else(|| anyhow!("No seat {index}"))?;
        if slot.kind == "host" {
            bail!("That's your seat.");
        }
        *slot = seat;
        let seats = std::mem::take(&mut st.seats);
        st.seats = unique_names(seats);
        self.bump(&mut st);
        Ok(())
    }

    pub fn add_seat(&self, seat: Seat) -> Result<()> {
        let mut st = self.shared.state.lock().unwrap();
        if st.phase != "lobby" {
            bail!("The game has started.");
        }
        if st.seats.len() >= MAX_SEATS {
            bail!("A table has at most {MAX_SEATS} players.");
        }
        st.seats.push(seat);
        let seats = std::mem::take(&mut st.seats);
        st.seats = unique_names(seats);
        self.bump(&mut st);
        Ok(())
    }

    pub fn remove_seat(&self, index: usize) -> Result<()> {
        let mut st = self.shared.state.lock().unwrap();
        if st.phase != "lobby" {
            bail!("The game has started.");
        }
        if st.seats.get(index).map(|s| s.kind == "host").unwrap_or(true) {
            bail!("That seat can't be removed.");
        }
        st.seats.remove(index);
        self.bump(&mut st);
        Ok(())
    }

    /// Start the game: write the decks, run the bridge, deal.
    pub fn start(&self, host: EngineHost, stops: Option<Value>) -> Result<()> {
        let seats = {
            let mut st = self.shared.state.lock().unwrap();
            if st.phase != "lobby" {
                bail!("The game has already started.");
            }
            if let Some(open) = st.seats.iter().find(|s| s.kind == "open") {
                bail!("{} is still waiting for a player. Remove the seat or give it to the AI.", open.name);
            }
            if let Some(missing) = st.seats.iter().find(|s| s.dck.is_none()) {
                bail!("{} has no deck yet.", missing.name);
            }
            if st.seats.len() < 2 {
                bail!("Add at least one opponent.");
            }
            st.phase = "starting".into();
            st.error = None;
            self.bump(&mut st);
            st.seats.clone()
        };
        // The engine's working folder is the app's data folder (also on Android).
        let dir = std::env::current_dir()?.join("data").join("forge-table");
        std::fs::create_dir_all(&dir)?;
        let mut seat_json = Vec::new();
        for (i, seat) in seats.iter().enumerate() {
            let path = dir.join(format!("seat{i}.dck"));
            std::fs::write(&path, seat.dck.as_deref().unwrap_or_default())?;
            seat_json.push(json!({ "name": seat.name, "deck": path.display().to_string(), "human": seat.kind != "ai" }));
        }
        let (reader, stderr): (Box<dyn std::io::Read + Send>, Option<std::process::ChildStderr>) = match host {
            EngineHost::Process { setup, bridge } => {
                let sep = if cfg!(windows) { ";" } else { ":" };
                let mut command = Command::new(&setup.java);
                command
                    .arg("-Xmx4096m")
                    .arg("-Djava.awt.headless=true")
                    .arg("-cp")
                    .arg(format!("{}{sep}{}", setup.jar.display(), bridge.display()))
                    .arg("commanderlab.bridge.Bridge")
                    .arg("--assets")
                    .arg(&setup.dir)
                    .current_dir(&setup.dir)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    command.creation_flags(0x0800_0000); // no console window
                }
                let mut child = command.spawn().with_context(|| format!("Couldn't start Java ({})", setup.java))?;
                let stdout = child.stdout.take().unwrap();
                let stderr = child.stderr.take();
                *self.shared.stdin.lock().unwrap() = child.stdin.take().map(|s| Box::new(s) as Box<dyn Write + Send>);
                *self.shared.child.lock().unwrap() = Some(child);
                (Box::new(stdout), stderr)
            }
            EngineHost::InApp { assets } => {
                let start = IN_APP_ENGINE.get().ok_or_else(|| anyhow!("This app can't run the game engine."))?;
                let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
                start(&assets.display().to_string(), port).map_err(|e| anyhow!(e))?;
                // The engine opens its port once it's up.
                let deadline = Instant::now() + Duration::from_secs(20);
                let stream = loop {
                    match std::net::TcpStream::connect(("127.0.0.1", port)) {
                        Ok(s) => break s,
                        Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(150)),
                        Err(e) => bail!("The game engine didn't start: {e}"),
                    }
                };
                *self.shared.stdin.lock().unwrap() = Some(Box::new(stream.try_clone()?));
                (Box::new(stream), None)
            }
        };

        let start = json!({ "cmd": "start", "format": "Commander", "seats": seat_json, "stops": stops });
        let shared = self.shared.clone();
        std::thread::Builder::new().name("table-bridge".into()).spawn(move || {
            for line in BufReader::new(reader).lines() {
                let Ok(line) = line else { break };
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                on_bridge(&shared, msg, &start);
            }
            let mut st = shared.state.lock().unwrap();
            if st.phase == "starting" || st.phase == "playing" {
                let tail = st.log.iter().rev().take(6).rev().cloned().collect::<Vec<_>>().join("\n");
                st.error = Some(format!("Forge stopped unexpectedly.{}", if tail.is_empty() { String::new() } else { format!("\n{tail}") }));
                st.phase = "error".into();
            }
            bump(&shared, &mut st);
        })?;
        let Some(stderr) = stderr else { return Ok(()) };
        let shared = self.shared.clone();
        std::thread::Builder::new().name("table-bridge-log".into()).spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                let mut st = shared.state.lock().unwrap();
                st.log.push(line);
                if st.log.len() > 300 {
                    st.log.drain(..100);
                }
            }
        })?;
        Ok(())
    }

    /// A click or button from a seat ("ok", "cancel", "card", "player", "stack", "undo", "concede", "alpha", "mana").
    pub fn act(&self, seat: usize, kind: &str, id: Option<i64>) -> Result<()> {
        send(&self.shared, &json!({ "cmd": "act", "seat": seat, "kind": kind, "id": id }))
    }

    /// Answer a question the game asked a seat.
    pub fn reply(&self, seat: usize, id: i64, value: Value) -> Result<()> {
        {
            let mut st = self.shared.state.lock().unwrap();
            if let Some(list) = st.asks.get_mut(&seat) {
                list.retain(|a| a["id"].as_i64() != Some(id));
            }
            bump(&self.shared, &mut st);
        }
        send(&self.shared, &json!({ "cmd": "reply", "seat": seat, "id": id, "value": value }))
    }

    /// Where a seat stops to get priority (phases on its own turn / others' turns).
    pub fn stops(&self, seat: usize, own: Vec<String>, others: Vec<String>) -> Result<()> {
        send(&self.shared, &json!({ "cmd": "stops", "seat": seat, "phases": own, "opponents": others }))
    }

    pub fn stop(&self) {
        let _ = send(&self.shared, &json!({ "cmd": "quit" }));
        self.shared.stdin.lock().unwrap().take();
        if let Some(mut child) = self.shared.child.lock().unwrap().take() {
            std::thread::sleep(Duration::from_millis(200));
            let _ = child.kill();
            let _ = child.wait();
        }
        self.announcing.store(true, std::sync::atomic::Ordering::Relaxed);
        self.shared.host.lock().unwrap().take();
    }

    /// Forge's own log, for "something went wrong" reports.
    pub fn log(&self) -> Vec<String> {
        self.shared.state.lock().unwrap().log.clone()
    }
}

fn bump(shared: &Shared, st: &mut State) {
    st.version += 1;
    // Joined devices: each gets its own seat's view.
    if let Some(host) = shared.host.lock().unwrap().as_ref() {
        let mut private = HashMap::new();
        for (i, seat) in st.seats.iter().enumerate() {
            if let Some(g) = &seat.guest {
                private.insert(g.clone(), seat_view(st, i));
            }
        }
        host.publish_private(st.version, seat_view(st, usize::MAX), private);
    }
    shared.changed.notify_all();
}

fn send(shared: &Shared, msg: &Value) -> Result<()> {
    let mut stdin = shared.stdin.lock().unwrap();
    let stdin = stdin.as_mut().ok_or_else(|| anyhow!("The game isn't running."))?;
    writeln!(stdin, "{msg}")?;
    stdin.flush()?;
    Ok(())
}

fn on_bridge(shared: &Arc<Shared>, msg: Value, start: &Value) {
    let kind = msg["type"].as_str().unwrap_or_default().to_string();
    if kind == "ready" {
        if let Err(e) = send(shared, start) {
            let mut st = shared.state.lock().unwrap();
            st.error = Some(e.to_string());
            st.phase = "error".into();
            bump(shared, &mut st);
        }
        // The seats' priority stops, if the host set them.
        if let Some(stops) = start.get("stops").and_then(Value::as_object) {
            for (seat, s) in stops {
                let _ = send(shared, &json!({ "cmd": "stops", "seat": seat.parse::<usize>().unwrap_or(0), "phases": s["own"], "opponents": s["others"] }));
            }
        }
        return;
    }
    let seat = msg["seat"].as_u64().map(|s| s as usize);
    let mut st = shared.state.lock().unwrap();
    match (kind.as_str(), seat) {
        ("state", Some(seat)) => {
            if st.phase == "starting" {
                st.phase = "playing".into();
            }
            st.views.insert(seat, msg);
        }
        ("ask", Some(seat)) => st.asks.entry(seat).or_default().push(msg),
        ("message", Some(seat)) => {
            let notes = st.notes.entry(seat).or_default();
            notes.push(msg["text"].as_str().unwrap_or_default().to_string());
            if notes.len() > 8 {
                notes.remove(0);
            }
        }
        ("over", _) => {
            st.phase = "over".into();
            st.result = Some(msg["result"].clone());
        }
        ("error", _) => {
            let text = msg["message"].as_str().unwrap_or("Forge reported an error").to_string();
            if st.phase == "starting" {
                st.phase = "error".into();
                st.error = Some(text);
            } else {
                st.log.push(format!("bridge: {text}"));
            }
        }
        _ => return,
    }
    bump(shared, &mut st);
}

/// What one seat sees. `usize::MAX` = a spectator / not seated (lobby only).
fn seat_view(st: &State, seat: usize) -> Value {
    json!({
        "version": st.version,
        "phase": st.phase,
        "seat": if seat == usize::MAX { Value::Null } else { json!(seat) },
        "seats": st.seats.iter().map(|s| json!({
            "name": s.name,
            "kind": s.kind,
            "deck": s.deck,
            "commander": s.commander,
            "ready": s.dck.is_some(),
        })).collect::<Vec<_>>(),
        "game": st.views.get(&seat),
        "asks": st.asks.get(&seat).cloned().unwrap_or_default(),
        "notes": st.notes.get(&seat).cloned().unwrap_or_default(),
        "result": st.result,
        "error": st.error,
    })
}

/// Adds the browser link (http://host:port/play?t=…) to a link info.
fn with_web_link(mut info: Value) -> Value {
    let addr = info["addrs"].as_array().and_then(|a| a.first()).and_then(Value::as_str).unwrap_or("").to_string();
    if !addr.is_empty() {
        info["web"] = json!(format!("http://{addr}:{}/play?t={}", info["port"], info["token"].as_str().unwrap_or("")));
    }
    info
}

/// Seat names must differ (the bridge and the table match players by name).
fn unique_names(seats: Vec<Seat>) -> Vec<Seat> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    seats
        .into_iter()
        .map(|mut s| {
            let n = seen.entry(s.name.to_lowercase()).or_insert(0);
            *n += 1;
            if *n > 1 {
                s.name = format!("{} ({})", s.name, n);
            }
            s
        })
        .collect()
}

/// Messages from joined devices: join a seat (with a deck), clicks and answers.
fn guest_loop(shared: Arc<Shared>) {
    loop {
        std::thread::sleep(Duration::from_millis(80));
        let messages = match shared.host.lock().unwrap().as_ref() {
            Some(host) => host.take(),
            None => return,
        };
        for msg in messages {
            let guest = msg["guest"].as_str().unwrap_or_default().to_string();
            if guest.is_empty() {
                continue;
            }
            let seat = {
                let st = shared.state.lock().unwrap();
                st.seats.iter().position(|s| s.guest.as_deref() == Some(guest.as_str()))
            };
            match msg["type"].as_str().unwrap_or_default() {
                "join" => {
                    let mut st = shared.state.lock().unwrap();
                    let index = seat.or_else(|| st.seats.iter().position(|s| s.kind == "open"));
                    let Some(index) = index else { continue };
                    if st.phase != "lobby" && seat.is_none() {
                        continue;
                    }
                    let name = msg["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or("Friend").to_string();
                    // From a browser: a pasted decklist instead of a Forge deck.
                    let mut commander = msg["commander"].as_str().map(str::to_string);
                    let mut dck = msg["dck"].as_str().map(str::to_string);
                    let mut join_error = None;
                    if dck.is_none() {
                        if let (Some(text), Some(convert)) = (msg["decklist"].as_str(), DECK_FROM_TEXT.get()) {
                            match convert(&name, text) {
                                Ok((c, d)) => {
                                    commander = c;
                                    dck = Some(d);
                                }
                                Err(e) => join_error = Some(e.to_string()),
                            }
                        }
                    }
                    if st.phase == "lobby" {
                        st.seats[index] = Seat {
                            name,
                            kind: "guest".into(),
                            deck: msg["deck"].as_str().map(str::to_string).or_else(|| dck.as_ref().map(|_| "Pasted decklist".to_string())),
                            commander,
                            dck,
                            guest: Some(guest.clone()),
                        };
                        if let Some(e) = join_error {
                            st.notes.entry(index).or_default().push(format!("Couldn't read that decklist: {e}"));
                        }
                        let seats = std::mem::take(&mut st.seats);
                        st.seats = unique_names(seats);
                    }
                    bump(&shared, &mut st);
                }
                "leave" => {
                    let mut st = shared.state.lock().unwrap();
                    if let Some(i) = seat {
                        if st.phase == "lobby" {
                            st.seats[i] = Seat { name: format!("Seat {}", i + 1), kind: "open".into(), deck: None, commander: None, dck: None, guest: None };
                        } else {
                            drop(st);
                            let _ = send(&shared, &json!({ "cmd": "act", "seat": i, "kind": "concede" }));
                            continue;
                        }
                    }
                    bump(&shared, &mut st);
                }
                "act" => {
                    if let Some(i) = seat {
                        let _ = send(&shared, &json!({ "cmd": "act", "seat": i, "kind": msg["kind"], "id": msg["id"] }));
                    }
                }
                "reply" => {
                    if let Some(i) = seat {
                        let id = msg["id"].as_i64().unwrap_or(-1);
                        {
                            let mut st = shared.state.lock().unwrap();
                            if let Some(list) = st.asks.get_mut(&i) {
                                list.retain(|a| a["id"].as_i64() != Some(id));
                            }
                            bump(&shared, &mut st);
                        }
                        let _ = send(&shared, &json!({ "cmd": "reply", "seat": i, "id": id, "value": msg["value"] }));
                    }
                }
                "stops" => {
                    if let Some(i) = seat {
                        let _ = send(&shared, &json!({ "cmd": "stops", "seat": i, "phases": msg["own"], "opponents": msg["others"] }));
                    }
                }
                _ => {}
            }
        }
    }
}

/// Where the phone keeps Forge's data (res/), downloaded once.
pub fn mobile_assets() -> PathBuf {
    std::env::current_dir().unwrap_or_default().join("data").join("forge-mobile")
}

pub const MOBILE_RES_URL: &str = "https://github.com/Ari1re/CommanderlabsPy/releases/latest/download/forge-res-mobile.zip";

/// Whether the phone has Forge's data unpacked.
pub fn mobile_assets_ready() -> bool {
    mobile_assets().join("res").join("cardsfolder").is_dir() && mobile_assets().join(".complete").is_file()
}

/// Download and unpack Forge's data for the in-app engine (Android).
pub fn install_mobile_assets(mut progress: impl FnMut(u16, &str, String)) -> Result<()> {
    use std::io::Read;
    let dir = mobile_assets();
    std::fs::create_dir_all(&dir)?;
    let zip_path = dir.join("forge-res-mobile.zip");
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .timeout(None)
        .user_agent("CommanderLab")
        .build()?;
    let mut resp = client.get(MOBILE_RES_URL).send()?.error_for_status().context("Couldn't download Forge's card data")?;
    let total = resp.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(&zip_path)?;
    let mut buf = vec![0u8; 256 * 1024];
    let (mut done, mut last) = (0u64, Instant::now());
    loop {
        let n = resp.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        if last.elapsed() > Duration::from_millis(300) {
            last = Instant::now();
            let pct = if total > 0 { (done * 80 / total) as u16 } else { 0 };
            progress(pct, "Getting the game engine ready", format!("Downloading Forge's card data: {} of {} MB", done / 1_048_576, total / 1_048_576));
        }
    }
    drop(file);
    progress(82, "Getting the game engine ready", "Unpacking".into());
    let _ = std::fs::remove_dir_all(dir.join("res"));
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path)?)?;
    archive.extract(&dir).context("Couldn't unpack Forge's card data")?;
    let _ = std::fs::remove_file(&zip_path);
    std::fs::write(dir.join(".complete"), b"1")?;
    progress(100, "Ready", "The game engine is ready".into());
    Ok(())
}

/// The bridge jar: Settings' path, else downloaded once into the data folder.
pub fn bridge_jar(custom: Option<&str>) -> Result<PathBuf> {
    if let Some(p) = custom.map(str::trim).filter(|p| !p.is_empty()) {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Ok(p);
        }
        bail!("The Forge bridge file {} doesn't exist.", p.display());
    }
    let path = crate::api::default_data_dir().join("forge").join(BRIDGE_FILE);
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .map(|t| t.elapsed().map(|e| e < Duration::from_secs(7 * 24 * 3600)).unwrap_or(true))
        .unwrap_or(false);
    if fresh {
        return Ok(path);
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent("CommanderLab")
        .build()?;
    let download = client.get(BRIDGE_URL).send().and_then(|r| r.error_for_status()).and_then(|r| r.bytes());
    match download {
        Ok(bytes) if bytes.len() > 1000 => {
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(&path, &bytes)?;
            Ok(path)
        }
        // Offline: an older copy still works.
        _ if path.is_file() => Ok(path),
        Ok(_) => bail!("The Forge bridge download was empty. Try again later."),
        Err(e) => bail!("Couldn't download Commander Lab's Forge bridge: {e}"),
    }
}

/// A warning when the installed Forge isn't the release the bridge was built for.
pub fn version_warning(setup: &ForgeSetup) -> Option<String> {
    let name = setup.jar.file_name()?.to_string_lossy().to_string();
    if name.contains(BRIDGE_FORGE_VERSION) || !name.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(format!(
        "Commander Lab's table is built for Forge {BRIDGE_FORGE_VERSION}; you have {name}. If games misbehave, install Forge {BRIDGE_FORGE_VERSION}."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seat(name: &str, kind: &str) -> Seat {
        Seat { name: name.into(), kind: kind.into(), deck: None, commander: None, dck: Some("x".into()), guest: None }
    }

    #[test]
    fn names_are_made_unique() {
        let s = unique_names(vec![seat("AI", "ai"), seat("ai", "ai"), seat("Ari", "host")]);
        assert_eq!(s.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["AI", "ai (2)", "Ari"]);
    }

    #[test]
    fn lobby_view_hides_other_seats_games() {
        let table = Table::new(vec![seat("Ari", "host"), seat("Bot", "ai")]).unwrap();
        {
            let mut st = table.shared.state.lock().unwrap();
            st.views.insert(0, json!({ "secret": "my hand" }));
            st.asks.insert(0, vec![json!({ "id": 1 })]);
        }
        let mine = table.view(0, 0, Duration::ZERO);
        assert_eq!(mine["game"]["secret"], "my hand");
        assert_eq!(mine["asks"].as_array().unwrap().len(), 1);
        let theirs = table.view(1, 0, Duration::ZERO);
        assert!(theirs["game"].is_null());
        assert!(theirs["asks"].as_array().unwrap().is_empty());
    }
}
