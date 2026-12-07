"""Play one Commander game through the bridge: seat 0 is "human" (answered
here: pass when it can, first legal option for every question), seats 1-3
are Forge's AI. Passes if turns advance and cards reach the battlefield."""
import json, os, subprocess, sys, tempfile, threading, time

RED = """Lightning Bolt|Shock|Goblin Guide|Monastery Swiftspear|Raging Goblin|Goblin Piker|Hill Giant|Lava Spike|
Fireball|Goblin Bushwhacker|Mogg Fanatic|Goblin Matron|Goblin Lackey|Gray Ogre|Shivan Dragon|Anger|Act of Treason|
Mogg War Marshal|Goblin Instigator|Beetleback Chief|Krenko's Command|Dragon Fodder|Sol Ring|Mind Stone|Arcane Signet|
Fire Ants|Hammer of Purphoros|Goblin Chieftain|Goblin King|Goblin Warchief""".replace("\n", "").split("|")
GREEN = """Llanowar Elves|Elvish Mystic|Grizzly Bears|Giant Growth|Rampant Growth|Cultivate|Kodama's Reach|Craw Wurm|
Centaur Courser|Garruk's Companion|Wild Growth|Elvish Visionary|Eternal Witness|Wood Elves|Yavimaya Elder|Sol Ring|
Mind Stone|Arcane Signet|Llanowar Sentinel|Thorn Elemental|Avenger of Zendikar|Harmonize|Beast Within|Krosan Grip|
Overrun|Craterhoof Behemoth|Nature's Lore|Three Visits|Farhaven Elf|Silvanus's Invoker""".replace("\n", "").split("|")

def deck(path, name, commander, cards, land):
    with open(path, "w") as f:
        f.write(f"[metadata]\nName={name}\n[Commander]\n1 {commander}\n[Main]\n")
        for c in cards:
            f.write(f"1 {c}\n")
        f.write(f"{99 - len(cards)} {land}\n")

tmp = tempfile.mkdtemp()
seats = []
for i, (cmd, cards, land) in enumerate([("Krenko, Mob Boss", RED, "Mountain"), ("Ezuri, Renegade Leader", GREEN, "Forest"),
                                        ("Krenko, Mob Boss", RED, "Mountain"), ("Ezuri, Renegade Leader", GREEN, "Forest")]):
    p = os.path.join(tmp, f"p{i}.dck")
    deck(p, f"Seat {i}", cmd, cards, land)
    seats.append({"name": f"Seat {i}", "deck": p, "human": i == 0})

proc = subprocess.Popen(sys.argv[1:], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
def send(o):
    proc.stdin.write(json.dumps(o) + "\n"); proc.stdin.flush()

stats = {"states": 0, "asks": 0, "max_turn": 0, "max_battlefield": 0, "over": None, "errors": [], "kinds": {}}
last_prompt = None
deadline = time.time() + 600
threading.Timer(610, proc.kill).start()
for line in proc.stdout:
    try:
        m = json.loads(line)
    except ValueError:
        print("not json:", line.strip()[:200]); continue
    t = m.get("type")
    if t == "ready":
        print("bridge ready"); send({"cmd": "start", "format": "Commander", "seats": seats})
    elif t == "state":
        stats["states"] += 1
        stats["max_turn"] = max(stats["max_turn"], m.get("turn") or 0)
        for p in m.get("players", []):
            stats["max_battlefield"] = max(stats["max_battlefield"], len(p["battlefield"]))
        pr = m.get("prompt") or {}
        key = pr.get("seq")
        if stats["states"] % 50 == 1:
            print(f"turn {m.get('turn')} {m.get('phase')} | {pr.get('message','')[:70]!r} ok={pr.get('ok')} cancel={pr.get('cancel')}")
        if m.get("over"):
            stats["over"] = m["over"]; break
        if key != last_prompt and (pr.get("ok") or pr.get("cancel")):
            last_prompt = key
            # Mulligan/keep and pass priority are OK; when only Cancel works (e.g. "choose attackers"), cancel.
            send({"cmd": "act", "seat": 0, "kind": "ok" if pr.get("ok") else "cancel"})
    elif t == "ask":
        stats["asks"] += 1
        stats["kinds"][m["kind"]] = stats["kinds"].get(m["kind"], 0) + 1
        k = m["kind"]; n = len(m.get("options", []))
        if k == "choose":
            mn, mx = m.get("min", 1), m.get("max", 1)
            v = list(range(min(max(mn, 1), mx if mx > 0 else n, n)))
        elif k == "order":
            v = list(range(n))
        elif k == "assign":
            v = [m["amount"]] + [0] * (n - 1)
        elif k == "input":
            v = m.get("initial") or "0"
        else:
            v = m.get("default", 0)
        send({"cmd": "reply", "seat": 0, "id": m["id"], "value": v})
    elif t == "over":
        stats["over"] = m["result"]; print("over:", m["result"]); break
    elif t == "error":
        stats["errors"].append(m["message"]); print("ERROR:", m["message"])
    if time.time() > deadline:
        break
send({"cmd": "quit"}) if proc.poll() is None else None
time.sleep(1); proc.kill()
print(json.dumps(stats, indent=1))
ok = stats["max_turn"] >= 4 and stats["max_battlefield"] >= 3 and stats["states"] > 20
sys.exit(0 if ok else 1)
