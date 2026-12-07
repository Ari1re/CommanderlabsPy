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

import queue
lines = queue.Queue()
threading.Thread(target=lambda: [lines.put(l) for l in proc.stdout] and lines.put(None), daemon=True).start()

stats = {"states": 0, "asks": 0, "max_turn": 0, "max_battlefield": 0, "over": None, "errors": [], "kinds": {}, "retries": 0}
last = None          # latest state
acted_seq = None     # prompt seq we last answered
last_change = time.time()
deadline = time.time() + 540

def act_on(m):
    global acted_seq
    pr = m.get("prompt") or {}
    picks = [c for c in pr.get("selectable", []) if c not in pr.get("chosen", [])]
    if picks and len(pr.get("chosen", [])) < max(pr.get("min", 0), 1):
        # "Select a card to discard" and the like: click one.
        acted_seq = pr.get("seq")
        send({"cmd": "act", "seat": 0, "kind": "card", "id": picks[0]})
        return
    if not (pr.get("ok") or pr.get("cancel")) and pr.get("targets"):
        # "Who goes first? (click a portrait)" and other player choices.
        acted_seq = pr.get("seq")
        send({"cmd": "act", "seat": 0, "kind": "player", "id": pr["targets"][0]})
        return
    if not (pr.get("ok") or pr.get("cancel")):
        return
    acted_seq = pr.get("seq")
    send({"cmd": "act", "seat": 0, "kind": "ok" if pr.get("ok") else "cancel"})

while time.time() < deadline:
    try:
        line = lines.get(timeout=3)
    except queue.Empty:
        # Nothing new for 3 s: if we're being asked something, click again.
        pr = (last or {}).get("prompt") or {}
        if last and (pr.get("ok") or pr.get("cancel") or pr.get("selectable") or pr.get("targets")):
            stats["retries"] += 1
            pr = last["prompt"]
            print(f"  (retry) turn {last.get('turn')} {last.get('phase')} | {pr.get('message','')[:90]!r} ok={pr.get('ok')} cancel={pr.get('cancel')}")
            act_on(last)
        elif last:
            print(f"  (idle) turn {last.get('turn')} {last.get('phase')} prompt={json.dumps(last.get('prompt'))[:200]} stack={len(last.get('stack', []))}")
            send({"cmd": "resync", "seat": 0})
        continue
    if line is None:
        print("bridge exited"); break
    try:
        m = json.loads(line)
    except ValueError:
        print("not json:", line.strip()[:200]); continue
    t = m.get("type")
    if t == "ready":
        print("bridge ready"); send({"cmd": "start", "format": "Commander", "seats": seats})
    elif t == "state":
        stats["states"] += 1
        last = m
        stats["max_turn"] = max(stats["max_turn"], m.get("turn") or 0)
        for p in m.get("players", []):
            stats["max_battlefield"] = max(stats["max_battlefield"], len(p["battlefield"]))
        pr = m.get("prompt") or {}
        if m.get("over"):
            stats["over"] = m["over"]; print("over:", m["over"]); break
        if pr.get("seq") != acted_seq and (pr.get("ok") or pr.get("cancel") or pr.get("selectable") or pr.get("targets")):
            print(f"turn {m.get('turn')} {m.get('phase')} | {pr.get('message','')[:90]!r} ok={pr.get('ok')} cancel={pr.get('cancel')}")
            act_on(m)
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
        print(f"ask {k}: {m.get('message','')[:90]!r} ({n} options) -> {v}")
        send({"cmd": "reply", "seat": 0, "id": m["id"], "value": v})
    elif t == "over":
        stats["over"] = m["result"]; print("over:", m["result"]); break
    elif t == "error":
        stats["errors"].append(m["message"]); print("ERROR:", m["message"])
    elif t == "message":
        print("message:", m.get("text", "")[:120])
try:
    send({"cmd": "quit"})
except Exception:
    pass
time.sleep(1); proc.kill()
print(json.dumps(stats, indent=1))
ok = stats["max_turn"] >= 6 and stats["max_battlefield"] >= 4 and stats["states"] > 20
sys.exit(0 if ok else 1)
