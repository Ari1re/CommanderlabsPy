//! Table link: other phones join a game over the local network, with no
//! server in between. The phone running the table ("host") opens a small
//! HTTP listener on the Wi-Fi (or its own hotspot); the QR code it shows
//! carries its addresses, port and a random token. Joining phones talk to it
//! directly:
//!
//! - `GET  /cl/hello?t=…` reachability check (tried on each address in turn)
//! - `GET  /cl/state?t=…&since=N&g=…` long poll: answers as soon as the
//!   table's state is newer than version N (or after ~12 s with no change)
//! - `POST /cl/msg?t=…` a join request or an action ("+1 life"), queued for
//!   the host's UI, which applies it and publishes the new state
//!
//! The host is the only one that changes the game; joined phones send what
//! their player tapped and draw the state they get back.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Ports tried for the listener, first free one wins.
const PORTS: std::ops::Range<u16> = 47610..47630;
/// How long a state request waits for a change before answering anyway.
const LONG_POLL: Duration = Duration::from_secs(12);
/// Largest request body accepted (a game state is a few KB).
/// (A whole card collection can be a few MB.)
const MAX_BODY: usize = 24 * 1024 * 1024;
/// A phone that hasn't asked for the state in this long counts as gone.
const GUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Messages kept for the host UI if it stops collecting them.
const MAX_INBOX: usize = 500;

#[derive(Default)]
struct Inner {
    version: u64,
    state: Value,
    inbox: Vec<Value>,
    /// Joined phones: guest id → (player name, last seen).
    guests: HashMap<String, (String, Instant)>,
    /// Per-guest states (a card game's hidden hands): a guest listed here
    /// gets its own state instead of `state`.
    private: HashMap<String, Value>,
}

struct Shared {
    token: String,
    inner: Mutex<Inner>,
    changed: Condvar,
    stop: AtomicBool,
}

/// A running table link (dropped = stopped).
pub struct Host {
    shared: Arc<Shared>,
    port: u16,
    addrs: Vec<String>,
}

impl Host {
    /// Open the listener on the first free port and start answering.
    pub fn start() -> Result<Host> {
        Self::start_on(local_addresses())
    }

    /// Start with the given addresses in the join link (tests use loopback).
    fn start_on(addrs: Vec<String>) -> Result<Host> {
        if addrs.is_empty() {
            bail!("This device isn't on a network. Connect to Wi-Fi (or turn on its hotspot and have the others join it), then try again.");
        }
        let listener = PORTS
            .clone()
            .find_map(|port| TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port)).ok())
            .ok_or_else(|| anyhow!("No free network port for the table link (tried {}–{}).", PORTS.start, PORTS.end - 1))?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(Shared {
            token: format!("{:016x}", rand::random::<u64>()),
            inner: Mutex::new(Inner::default()),
            changed: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let accept_shared = shared.clone();
        std::thread::Builder::new()
            .name("table-link".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if accept_shared.stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let conn_shared = accept_shared.clone();
                    let _ = std::thread::Builder::new().name("table-link-conn".into()).spawn(move || {
                        let _ = handle(stream, &conn_shared);
                    });
                }
            })
            .context("Could not start the table link")?;
        Ok(Host { shared, port, addrs })
    }

    /// What the host UI shows: the join link (for the QR code) and addresses.
    pub fn info(&self) -> Value {
        self.info_for("game/join")
    }

    /// The same, for another use of the link (`collection/sync`).
    pub fn info_for(&self, path: &str) -> Value {
        json!({
            "port": self.port,
            "addrs": self.addrs,
            "token": self.shared.token,
            "link": link_for(path, &self.addrs, self.port, &self.shared.token),
        })
    }

    /// Publish the table's state for joined phones (wakes their long polls).
    pub fn publish(&self, version: u64, state: Value) {
        let mut inner = self.shared.inner.lock().unwrap();
        if version <= inner.version {
            return;
        }
        inner.version = version;
        inner.state = state;
        drop(inner);
        self.shared.changed.notify_all();
    }

    /// Publish a shared state plus a private one per guest (each guest sees
    /// only its own; others get `state`).
    pub fn publish_private(&self, version: u64, state: Value, private: HashMap<String, Value>) {
        let mut inner = self.shared.inner.lock().unwrap();
        if version <= inner.version {
            return;
        }
        inner.version = version;
        inner.state = state;
        inner.private = private;
        drop(inner);
        self.shared.changed.notify_all();
    }

    /// The shared token (also in the link), for tests.
    #[allow(dead_code)]
    pub(crate) fn token(&self) -> &str {
        &self.shared.token
    }

    /// Take the join requests and actions waiting for the host UI.
    pub fn take(&self) -> Vec<Value> {
        std::mem::take(&mut self.shared.inner.lock().unwrap().inbox)
    }

    /// Phones that asked for the state recently.
    pub fn guests(&self) -> Vec<Value> {
        let inner = self.shared.inner.lock().unwrap();
        let mut list: Vec<Value> = inner
            .guests
            .iter()
            .filter(|(_, (_, seen))| seen.elapsed() < GUEST_TIMEOUT)
            .map(|(id, (name, _))| json!({ "id": id, "name": name }))
            .collect();
        list.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        list
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.changed.notify_all();
        // Wake the accept loop so it sees `stop`.
        let _ = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], self.port)), Duration::from_millis(300));
    }
}

/// `commanderlab://game/join?h=192.168.1.20,10.0.0.5&p=47610&t=…`
pub fn join_link(addrs: &[String], port: u16, token: &str) -> String {
    link_for("game/join", addrs, port, token)
}

/// `commanderlab://<path>?h=…&p=…&t=…`
pub fn link_for(path: &str, addrs: &[String], port: u16, token: &str) -> String {
    format!("commanderlab://{path}?h={}&p={port}&t={token}", addrs.join(","))
}

/// Read a join link back: (addresses, port, token).
pub fn parse_link(link: &str) -> Result<(Vec<String>, u16, String)> {
    let link = link.trim();
    let query = link
        .split_once('?')
        .map(|(_, q)| q)
        .filter(|q| q.contains("h=") && q.contains("t="))
        .ok_or_else(|| anyhow!("That isn't a Commander Lab code."))?;
    let mut hosts = Vec::new();
    let mut port = None;
    let mut token = None;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = urlencoding::decode(v).map(|s| s.into_owned()).unwrap_or_else(|_| v.to_string());
        match k {
            "h" => hosts = v.split(',').map(str::trim).filter(|h| h.parse::<IpAddr>().is_ok()).map(String::from).collect(),
            "p" => port = v.parse::<u16>().ok(),
            "t" => token = Some(v).filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric())),
            _ => {}
        }
    }
    match (hosts.is_empty(), port, token) {
        (false, Some(port), Some(token)) => Ok((hosts, port, token)),
        _ => bail!("That game code is incomplete. Scan the QR code on the table's phone again."),
    }
}

/// Private IPv4 addresses of this device (Wi-Fi, Ethernet, hotspot), best first.
pub fn local_addresses() -> Vec<String> {
    let all: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback())
        .filter_map(|i| match i.ip() {
            IpAddr::V4(v4) => Some(v4),
            _ => None,
        })
        .collect();
    let private: Vec<Ipv4Addr> = all.iter().copied().filter(|v4| v4.is_private() || v4.is_link_local()).collect();
    // Some hotspots and carrier networks hand out other ranges (100.64.x…):
    // use whatever there is rather than nothing.
    let mut found = if private.is_empty() { all } else { private };
    // Home networks (192.168.x) first, then 10.x, then the rest.
    found.sort_by_key(|ip| match ip.octets() {
        [192, 168, ..] => 0,
        [10, ..] => 1,
        [172, ..] => 2,
        _ => 3,
    });
    found.dedup();
    found.into_iter().take(4).map(|ip| ip.to_string()).collect()
}

// ---------------------------------------------------------------------------
// Host side: the tiny HTTP server
// ---------------------------------------------------------------------------

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_request(stream: &TcpStream) -> Result<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    if length > MAX_BODY {
        bail!("Request too large");
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let (path, qs) = target.split_once('?').unwrap_or((&target, ""));
    let query = qs
        .split('&')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.to_string(), urlencoding::decode(v).map(|s| s.into_owned()).unwrap_or_default()))
        .collect();
    Ok(Request { method, path: path.to_string(), query, body })
}

fn respond(mut stream: &TcpStream, status: &str, body: &Value) -> Result<()> {
    let text = body.to_string();
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n{text}",
        text.len()
    )?;
    stream.flush()?;
    Ok(())
}

/// The app's web files (the built frontend), so browsers can open the
/// guest page (`/play`, `guest.html`) straight from the host: path → bytes.
type AssetProvider = Box<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;
static ASSETS: std::sync::OnceLock<AssetProvider> = std::sync::OnceLock::new();

/// Set by the app at start-up (desktop/Android: its bundled files; browser edition: the dist folder).
pub fn set_asset_provider(provider: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) {
    let _ = ASSETS.set(Box::new(provider));
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "json" => "application/json",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn respond_bytes(mut stream: &TcpStream, status: &str, content_type: &str, body: &[u8]) -> Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn handle(stream: TcpStream, shared: &Shared) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let req = read_request(&stream)?;
    // Browsers joining a table: the guest page and its files need no token
    // (the page reads it from its own address and sends it with every call).
    if req.method == "GET" && !req.path.starts_with("/cl/") {
        let path = match req.path.as_str() {
            "/" | "/play" | "/play/" => "guest.html",
            p => p.trim_start_matches('/'),
        };
        if path.contains("..") {
            return respond(&stream, "404 Not Found", &json!({ "error": "Not found" }));
        }
        return match ASSETS.get().and_then(|a| a(path)) {
            Some(bytes) => respond_bytes(&stream, "200 OK", mime(path), &bytes),
            None => respond(&stream, "404 Not Found", &json!({ "error": "Not found" })),
        };
    }
    if req.query.get("t").map(String::as_str) != Some(shared.token.as_str()) {
        return respond(&stream, "403 Forbidden", &json!({ "error": "This game code has expired. Scan the table's QR code again." }));
    }
    let guest = req.query.get("g").cloned().unwrap_or_default();
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/cl/hello") => respond(&stream, "200 OK", &json!({ "app": "commander-lab", "ok": true })),
        ("GET", "/cl/state") => {
            let since: u64 = req.query.get("since").and_then(|s| s.parse().ok()).unwrap_or(0);
            let deadline = Instant::now() + LONG_POLL;
            let mut inner = shared.inner.lock().unwrap();
            if !guest.is_empty() {
                let name = inner.guests.get(&guest).map(|g| g.0.clone()).unwrap_or_default();
                inner.guests.insert(guest.clone(), (name, Instant::now()));
            }
            while inner.version <= since && !shared.stop.load(Ordering::Relaxed) {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                inner = shared.changed.wait_timeout(inner, left).unwrap().0;
            }
            let body = if shared.stop.load(Ordering::Relaxed) {
                json!({ "version": inner.version, "state": Value::Null, "closed": true })
            } else {
                json!({ "version": inner.version, "state": inner.private.get(&guest).unwrap_or(&inner.state) })
            };
            drop(inner);
            respond(&stream, "200 OK", &body)
        }
        ("POST", "/cl/msg") => {
            let mut msg: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            if !msg.is_object() {
                return respond(&stream, "400 Bad Request", &json!({ "error": "Bad message" }));
            }
            msg["guest"] = json!(guest);
            let mut inner = shared.inner.lock().unwrap();
            if let Some(name) = msg.get("name").and_then(Value::as_str) {
                inner.guests.insert(guest.clone(), (name.to_string(), Instant::now()));
            }
            if inner.inbox.len() < MAX_INBOX {
                inner.inbox.push(msg);
            }
            drop(inner);
            respond(&stream, "200 OK", &json!({ "ok": true }))
        }
        _ => respond(&stream, "404 Not Found", &json!({ "error": "Not found" })),
    }
}

// ---------------------------------------------------------------------------
// Joining side
// ---------------------------------------------------------------------------

fn client(timeout: Duration) -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(3))
        .timeout(timeout)
        .build()?)
}

fn url(addr: &str, path: &str, token: &str, guest: &str) -> String {
    format!("http://{addr}{path}?t={token}&g={}", urlencoding::encode(guest))
}

fn read_reply(resp: reqwest::blocking::Response) -> Result<Value> {
    let status = resp.status();
    let body: Value = resp.json().unwrap_or(Value::Null);
    if !status.is_success() {
        bail!("{}", body.get("error").and_then(Value::as_str).unwrap_or("The table's phone refused the request."));
    }
    Ok(body)
}

/// Find which of the link's addresses answers; returns "ip:port".
pub fn connect(link: &str) -> Result<(String, String)> {
    let (hosts, port, token) = parse_link(link)?;
    let http = client(Duration::from_secs(4))?;
    for host in &hosts {
        let addr = format!("{host}:{port}");
        if let Ok(resp) = http.get(url(&addr, "/cl/hello", &token, "")).send() {
            if read_reply(resp).is_ok() {
                return Ok((addr, token));
            }
        }
    }
    bail!(
        "Couldn't reach the table's phone ({}). Both devices need to be on the same Wi-Fi (or this one on the table phone's hotspot), and the table must still be sharing.",
        hosts.join(", ")
    )
}

/// Long-poll the table's state newer than `since`.
pub fn fetch(addr: &str, token: &str, guest: &str, since: u64) -> Result<Value> {
    let http = client(LONG_POLL + Duration::from_secs(6))?;
    let resp = http
        .get(format!("{}&since={since}", url(addr, "/cl/state", token, guest)))
        .send()
        .map_err(|_| anyhow!("Lost the connection to the table's phone."))?;
    read_reply(resp)
}

/// Send a join request or an action to the table.
pub fn send(addr: &str, token: &str, guest: &str, msg: &Value) -> Result<()> {
    let http = client(Duration::from_secs(6))?;
    let resp = http
        .post(url(addr, "/cl/msg", token, guest))
        .json(msg)
        .send()
        .map_err(|_| anyhow!("Couldn't reach the table's phone."))?;
    read_reply(resp).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_round_trips() {
        let link = join_link(&["192.168.1.20".into(), "10.0.0.5".into()], 47611, "abc123");
        let (hosts, port, token) = parse_link(&link).unwrap();
        assert_eq!(hosts, vec!["192.168.1.20", "10.0.0.5"]);
        assert_eq!(port, 47611);
        assert_eq!(token, "abc123");
        assert!(parse_link("commanderlab://deck/CLD2.xyz").is_err());
    }

    #[test]
    fn host_and_guest_talk() {
        // Only meaningful where the machine has a private address.
        let host = Host::start_on(vec!["127.0.0.1".into()]).unwrap();
        let link = host.info()["link"].as_str().unwrap().to_string();
        let (addr, token) = connect(&link).unwrap();
        host.publish(1, json!({ "life": 40 }));
        let got = fetch(&addr, &token, "g1", 0).unwrap();
        assert_eq!(got["version"], 1);
        assert_eq!(got["state"]["life"], 40);
        send(&addr, &token, "g1", &json!({ "kind": "join", "name": "Mae" })).unwrap();
        let msgs = host.take();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["guest"], "g1");
        assert_eq!(host.guests().len(), 1);
        // A long poll wakes as soon as the host publishes.
        let waiter = {
            let (addr, token) = (addr.clone(), token.clone());
            std::thread::spawn(move || fetch(&addr, &token, "g1", 1).unwrap())
        };
        std::thread::sleep(Duration::from_millis(200));
        let t = Instant::now();
        host.publish(2, json!({ "life": 39 }));
        let got = waiter.join().unwrap();
        assert_eq!(got["state"]["life"], 39);
        assert!(t.elapsed() < Duration::from_secs(2));
        // A wrong token is refused.
        assert!(fetch(&addr, "nope", "g1", 0).is_err());
    }
}

// ---------------------------------------------------------------------------
// Tables nearby: a hosting device announces its open table on the local
// network (UDP broadcast) so friends on the same Wi-Fi see it and join with
// one tap. Best effort: some networks block broadcasts; links still work.
// ---------------------------------------------------------------------------

/// UDP port for table announcements.
pub const ANNOUNCE_PORT: u16 = 47640;

/// Announce `info` (host name, links, open seats) every 2 s until `stop` is set.
pub fn announce(info: impl Fn() -> Option<Value> + Send + 'static, stop: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new().name("table-announce".into()).spawn(move || {
        let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") else { return };
        let _ = socket.set_broadcast(true);
        while !stop.load(Ordering::Relaxed) {
            if let Some(v) = info() {
                let msg = json!({ "app": "commander-lab", "kind": "table", "table": v }).to_string();
                let _ = socket.send_to(msg.as_bytes(), ("255.255.255.255", ANNOUNCE_PORT));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

/// Tables announced nearby in the last 8 s (a listener starts on first use).
pub fn tables_nearby() -> Vec<Value> {
    static SEEN: std::sync::OnceLock<Arc<Mutex<HashMap<String, (Value, Instant)>>>> = std::sync::OnceLock::new();
    let seen = SEEN
        .get_or_init(|| {
            let seen: Arc<Mutex<HashMap<String, (Value, Instant)>>> = Arc::default();
            let store = seen.clone();
            let _ = std::thread::Builder::new().name("table-listen".into()).spawn(move || {
                let Ok(socket) = std::net::UdpSocket::bind(("0.0.0.0", ANNOUNCE_PORT)) else { return };
                let mut buf = [0u8; 8192];
                loop {
                    let Ok((n, _)) = socket.recv_from(&mut buf) else { continue };
                    let Ok(v) = serde_json::from_slice::<Value>(&buf[..n]) else { continue };
                    if v["app"] != "commander-lab" || v["kind"] != "table" {
                        continue;
                    }
                    let key = v["table"]["link"].as_str().unwrap_or_default().to_string();
                    if !key.is_empty() {
                        store.lock().unwrap().insert(key, (v["table"].clone(), Instant::now()));
                    }
                }
            });
            seen
        })
        .clone();
    let mut map = seen.lock().unwrap();
    map.retain(|_, (_, at)| at.elapsed() < Duration::from_secs(8));
    map.values().map(|(v, _)| v.clone()).collect()
}
