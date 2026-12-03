#!/usr/bin/env python3
"""Writes core/data/playstyles.json: the play style rulesets for EDHREC's
theme tags. Edit the rulesets here and run `python3 scripts/playstyles.py`.

Each style: name, aliases, plan (how it wins), notes (how to build it; the
AI reads these), optional curve_max (average mana value of nonland cards),
parts (what the deck needs; core parts are the engine) and avoid (cards
that work against the style). A part matches a card when any of its `any`
alternatives matches; an alternative matches when all its fields do:
  text: regexes on type line + rules text (any one), types: type-line words
  (any one), keywords: Scryfall keywords (any one), cost: regexes on the
  mana cost, exclude: regexes that must NOT match the type line + rules
  text, min_mv / max_mv, parity ("odd"/"even"), multicolor, theme (a
  rules-text matcher by name), finisher (big creatures and win effects).
A part with max is a restriction: the deck should have at most that many.
"""
import json, os, re

def alt(**kw): return {k: v for k, v in kw.items() if v is not None}
def T(*rx, **kw): return alt(text=list(rx), **kw)
def TY(*types, **kw): return alt(types=list(types), **kw)
def KW(*kws, **kw): return alt(keywords=list(kws), **kw)
def part(key, label, mn, core, *alts, mx=None):
    p = {"key": key, "label": label, "min": mn, "core": core, "any": list(alts)}
    if mx is not None: p["max"] = mx
    return p
def fin(mn=3): return part("wincons", "ways to win", mn, False, alt(finisher=True))
def style(name, plan, notes, parts, aliases=(), avoid=(), curve_max=None):
    s = {"name": name, "aliases": list(aliases), "plan": plan, "notes": notes, "parts": parts, "avoid": list(avoid)}
    if curve_max: s["curve_max"] = curve_max
    return s
def avoid(why, *rx, types=None): return alt(text=list(rx) if rx else None, types=types, why=why)

RAMP = T(r"add \{", r"add (one|two|three) mana", r"search your library for [^.]{0,40}lands? cards?[^.]{0,40}(onto the battlefield|put (it|them) onto)", r"create (a|two) treasure")
DRAW = T(r"draw (two|three|four|x|\w+) cards", r"whenever [^.]{0,60}draw a card", r"draw a card for each")
REMOVAL = T(r"destroy target", r"exile target (creature|artifact|enchantment|permanent|nonland)", r"deals? \d+ damage to target creature", r"target creature gets -\d")
COUNTER = T(r"counter target")
WIPE = T(r"destroy all (creatures|nonland|permanents)", r"exile all (creatures|nonland)", r"all creatures get -\d", r"each creature gets -\d")
PROTECT = T(r"\bhexproof\b", r"\bshroud\b", r"\bindestructible\b", r"protection from")
TOKENS = T(r"create [^.]{0,50}tokens?")
FODDER = T(r"create [^.]{0,50}creature tokens?", r"return [^.]{0,30}from your graveyard to the battlefield", r"\bembalm\b|\beternalize\b|\bpersist\b|\bundying\b")
SELFMILL = T(r"\bmills?\b", r"\bsurveil\b", r"put the top [^.]{0,30}into your graveyard", r"\bdredge\b", r"put [^.]{0,40}into your graveyard")
GY_PAYOFF = T(r"from your graveyard", r"cards? in your graveyard", r"\bdelirium\b|\bthreshold\b|\bescape\b|\bflashback\b")
CHEAP_CREATURE = lambda mx: TY("creature", max_mv=mx)
SPELLS = TY("instant", "sorcery")
EVASION = T(r"\bflying\b", r"\btrample\b", r"can't be blocked", r"\bmenace\b", r"\bshadow\b|\bhorsemanship\b|walk\b")

S = []
add = S.append

# ---------------------------------------------------------------- archetypes
add(style("Aggro", "pressure the table early with cheap creatures and finish with pump or haste",
    "Low curve (most spells 1-3 mana), 25+ creatures, haste and anthems; keep removal cheap. Avoid slow card-advantage engines and expensive bombs.",
    [part("creatures", "cheap creatures (mana value 3 or less)", 22, True, CHEAP_CREATURE(3)),
     part("push", "haste and pump", 6, False, T(r"\bhaste\b", r"creatures you control get \+", r"double strike")),
     part("reach", "ways to push through", 4, False, EVASION),
     fin(3)], curve_max=3.0))
add(style("Midrange", "trade efficiently, then win with stronger threats and card advantage",
    "Balanced curve, efficient creatures with value, 10+ removal, 8+ card draw. Every threat should replace itself or dominate the board.",
    [part("threats", "creatures and threats", 22, True, TY("creature", "planeswalker")),
     part("removal", "removal", 8, True, REMOVAL),
     part("draw", "card advantage", 8, False, DRAW), fin(3)], curve_max=3.6))
add(style("Control", "answer everything, then win late with a few big threats",
    "15+ answers (counterspells and removal), 4+ board wipes, 10+ card draw and only a handful of resilient win conditions.",
    [part("answers", "counters and removal", 15, True, COUNTER, REMOVAL),
     part("wipes", "board wipes", 4, True, WIPE),
     part("draw", "card advantage", 10, False, DRAW), fin(2)]))
add(style("Combo", "assemble a compact game-winning combo and protect it",
    "Run two or more compact combos with overlapping pieces, 6+ tutors, card draw to dig and protection (counters, hexproof) for the turn you go off. Everything else should buy time.",
    [part("tutors", "tutors", 6, True, T(r"search your library for (a|an|up to one) (card|creature|artifact|enchantment|instant|sorcery)")),
     part("draw", "card draw and digging", 8, False, DRAW, T(r"look at the top")),
     part("protect", "protection for the combo", 4, False, COUNTER, PROTECT), fin(2)]))
add(style("Tempo", "cheap threats plus cheap interaction keep opponents a step behind",
    "Evasive 1-3 mana threats, 12+ cheap counters or bounce, flash where possible; keep the curve low.",
    [part("interaction", "cheap counters and bounce", 12, True, alt(text=[r"counter target", r"return target [^.]{0,40}to (its|their) owner's hand"], max_mv=3)),
     part("threats", "cheap evasive threats", 8, True, alt(types=["creature"], text=[r"\bflying\b|can't be blocked|\bflash\b"], max_mv=3)),
     fin(2)], curve_max=2.9))
add(style("Ramp", "accelerate mana early and land big threats ahead of the table",
    "14+ ramp pieces (land ramp in green), card draw to refuel, and 8+ big payoffs (6+ mana) that win when they land.",
    [part("ramp", "ramp", 14, True, RAMP),
     part("payoffs", "big payoffs (6+ mana)", 8, True, alt(min_mv=6)),
     part("draw", "card draw", 6, False, DRAW)]))
add(style("Big Mana", "make far more mana than anyone and spend it on X spells and huge threats",
    "15+ ramp, mana doublers or untappers, and mana sinks (X spells, activated abilities, 7+ drops).",
    [part("ramp", "ramp", 15, True, RAMP),
     part("doublers", "mana doublers and untappers", 3, False, T(r"add (twice|an additional|that much)", r"untap all lands", r"tap a land for mana, (add|it produces)")),
     part("sinks", "mana sinks", 6, True, alt(cost=[r"\{X\}"]), alt(min_mv=7))]))
add(style("Good Stuff", "play the strongest cards in the colours and out-value the table",
    "No narrow engine: efficient ramp, draw, removal and powerful threats. Judge every card on raw power at the bracket.",
    [part("ramp", "ramp", 10, False, RAMP), part("draw", "card draw", 8, False, DRAW),
     part("removal", "removal", 8, False, REMOVAL), fin(4)]))
add(style("Toolbox", "tutor up the right answer or threat for each situation",
    "8+ tutors (creature tutors for a creature toolbox) and a spread of narrow silver bullets they can find.",
    [part("tutors", "tutors", 8, True, T(r"search your library for (a|an|up to one) [^.]{0,30}card", r"put [^.]{0,40}creature card[^.]{0,40}onto the battlefield")),
     part("bullets", "utility answers", 10, False, REMOVAL, COUNTER, PROTECT)]))
add(style("Stompy", "drop big creatures fast and trample over blockers",
    "12+ ramp, 18+ big creatures (5+ mana or trample) and ways to give trample or haste.",
    [part("fatties", "big creatures", 18, True, alt(types=["creature"], min_mv=5), alt(types=["creature"], keywords=["Trample"])),
     part("ramp", "ramp", 12, True, RAMP), fin(3)]))
add(style("Zoo", "flood the board with efficient creatures and overwhelm",
    "25+ efficient creatures at 1-3 mana with good stats, a few pump effects and cheap removal.",
    [part("creatures", "efficient creatures (mana value 3 or less)", 25, True, CHEAP_CREATURE(3)), fin(2)], curve_max=2.9))
add(style("Weenies", "go wide with small creatures and pump them",
    "25+ creatures at 1-2 mana, anthems and ways to refill; keep the curve very low.",
    [part("creatures", "small creatures (mana value 2 or less)", 25, True, CHEAP_CREATURE(2)),
     part("anthems", "anthems", 6, True, T(r"creatures you control get \+", r"other creatures you control get \+")), fin(2)], curve_max=2.5))
add(style("Rock", "durable green-black midrange: ramp, removal and value creatures",
    "Ramp, recursion and removal in roughly equal measure; resilient value creatures.",
    [part("ramp", "ramp", 10, True, RAMP), part("removal", "removal", 8, True, REMOVAL),
     part("value", "recursion and value", 6, False, GY_PAYOFF), fin(3)]))
add(style("Creatureless", "win without creatures: planeswalkers, enchantments, spells and artifacts",
    "No (or almost no) creatures: protect with wipes, win with walkers, enchantments or combos.",
    [part("creatures", "creatures (keep to almost none)", 0, False, TY("creature"), mx=3),
     part("engines", "noncreature threats and engines", 12, True, TY("planeswalker", "enchantment", "artifact")),
     part("wipes", "board wipes", 4, True, WIPE)]))

# ---------------------------------------------------------------- engines
add(style("Tokens", "flood the board with tokens, then pump or drain with them",
    "15+ token makers (repeatable ones first), 6+ payoffs or anthems, token doublers, and a mass pump or drain to finish.",
    [part("makers", "token makers", 15, True, TOKENS),
     part("payoffs", "token payoffs and anthems", 6, True, T(r"creatures you control get \+", r"whenever (a|one or more) (creature )?tokens? (you control )?enters?", r"for each creature you control", r"tokens you control")),
     part("doublers", "token doublers", 2, False, T(r"twice that many|that many plus one|double the number of tokens")), fin(3)],
    aliases=["Go Wide Tokens"]))
add(style("Go Wide", "many creatures at once, then one big anthem turn",
    "30+ creatures or token makers, 6+ anthems or mass pump, and protection from board wipes.",
    [part("bodies", "creatures and token makers", 30, True, TY("creature"), TOKENS),
     part("anthems", "anthems and mass pump", 6, True, T(r"creatures you control get \+", r"other creatures you control get \+")), fin(2)]))
add(style("Aristocrats", "sacrifice creatures for value and drain the table",
    "4+ free sacrifice outlets, 10+ fodder (tokens, recursive creatures), 6+ death payoffs (drain on death), recursion to loop it.",
    [part("outlets", "sacrifice outlets", 4, True, T(r"sacrifice (a|another|an?) (creature|artifact|permanent)[^.]{0,20}:", r"sacrifice (any number of|x) creatures")),
     part("fodder", "fodder (tokens and recursive creatures)", 10, True, FODDER),
     part("payoffs", "death payoffs", 6, True, T(r"whenever (a|another|one or more) (nontoken )?creatures? (you control )?dies", r"whenever you sacrifice", r"whenever a creature (an opponent controls|you control) dies")), fin(3)],
    avoid=[avoid("exiles creatures instead of letting them die", r"if a (creature|card or token|nontoken creature) would (die|be put into a graveyard)[^.]{0,40}exile")]))
add(style("Sacrifice", "sacrifice permanents for value", "Sacrifice outlets, fodder and payoffs for sacrificing, as in Aristocrats but also artifacts and lands.",
    [part("outlets", "sacrifice outlets", 4, True, T(r"sacrifice (a|another|an?) (creature|artifact|permanent|land)[^.]{0,20}:")),
     part("fodder", "fodder", 10, True, FODDER, T(r"create [^.]{0,30}(treasure|food|clue)")),
     part("payoffs", "sacrifice payoffs", 6, True, T(r"whenever you sacrifice", r"whenever [^.]{0,40}dies")), fin(3)]))
add(style("+1/+1 Counters", "grow the board with +1/+1 counters, then swing",
    "12+ cards that put counters, 5+ payoffs and doublers (Hardened Scales effects, proliferate), and evasion or trample to finish.",
    [part("makers", "+1/+1 counter makers", 12, True, T(r"\+1/\+1 counters?")),
     part("payoffs", "counter payoffs and doublers", 5, True, T(r"\bproliferate\b", r"with (a|one or more) \+1/\+1 counters? on", r"for each \+1/\+1 counter", r"(twice that many|additional|one more) \+1/\+1")), fin(3)],
    aliases=["Counters"]))
add(style("Counters Matter", "any kind of counters, multiplied", "Counter makers of every kind, proliferate and doublers.",
    [part("makers", "counter makers", 12, True, T(r"put (a|an|two|three|x|\w+) [^.]{0,20}counters? on", r"enters with [^.]{0,20}counters?")),
     part("payoffs", "proliferate and doublers", 5, True, T(r"\bproliferate\b", r"twice that many [^.]{0,20}counters|additional [^.]{0,20}counter")), fin(2)]))
add(style("-1/-1 Counters", "shrink and kill opposing creatures with -1/-1 counters", "12+ sources of -1/-1 counters (wither, infect), proliferate, and payoffs for creatures dying.",
    [part("makers", "-1/-1 counter sources", 12, True, T(r"-1/-1 counters?", r"\bwither\b", r"\binfect\b")),
     part("payoffs", "proliferate and payoffs", 4, False, T(r"\bproliferate\b", r"whenever [^.]{0,40}-1/-1 counter")), fin(2)]))
add(style("Proliferate", "multiply every counter on the board", "8+ proliferate effects and 10+ cards that use counters (+1/+1, loyalty, poison, charge).",
    [part("proliferate", "proliferate", 8, True, T(r"\bproliferate\b")),
     part("counters", "counter users", 10, True, T(r"counters? on", r"\bloyalty\b", r"\btoxic\b|\binfect\b")), fin(2)]))
add(style("Reanimator", "fill the graveyard, then bring back huge threats early",
    "6+ enablers (entomb, discard, self-mill), 6+ reanimation spells, 5+ big targets worth cheating in; graveyard protection is a plus.",
    [part("enablers", "ways to fill the graveyard", 6, True, SELFMILL, T(r"discard (a|two|that) cards?")),
     part("reanimate", "reanimation", 6, True, T(r"(return|put) [^.]{0,40}creature cards? from (a|your|an opponent's) graveyard (on)?to the battlefield", r"\bunearth\b")),
     part("targets", "big reanimation targets", 5, False, alt(types=["creature"], min_mv=6))],
    avoid=[avoid("exiles graveyards, including yours", r"if a card (or token )?would be put into a graveyard from anywhere", r"exile all (cards from all )?graveyards")]))
add(style("Graveyard", "use the graveyard as a second hand", "Self-mill, recursion and payoffs for cards in the graveyard.",
    [part("enablers", "self-mill and discard", 8, True, SELFMILL),
     part("payoffs", "graveyard payoffs and recursion", 10, True, GY_PAYOFF)],
    avoid=[avoid("exiles graveyards, including yours", r"if a card (or token )?would be put into a graveyard from anywhere")]))
add(style("Self-Mill", "mill yourself and profit from the graveyard", "10+ self-mill effects and 8+ payoffs that use cards in the graveyard.",
    [part("mill", "self-mill", 10, True, SELFMILL),
     part("payoffs", "graveyard payoffs", 8, True, GY_PAYOFF)],
    avoid=[avoid("exiles graveyards, including yours", r"if a card (or token )?would be put into a graveyard from anywhere")]))
add(style("Dredge", "replace draws with dredge and loop the graveyard", "Dredge cards, discard outlets and graveyard payoffs.",
    [part("dredge", "dredge and self-mill", 10, True, KW("Dredge"), SELFMILL),
     part("payoffs", "graveyard payoffs", 8, True, GY_PAYOFF)]))
add(style("Spellslinger", "chain instants and sorceries into payoff triggers",
    "25+ instants and sorceries (many cheap, many cantrips), 6+ payoffs for casting them, cost reducers and copy effects.",
    [part("spells", "instants and sorceries", 25, True, SPELLS),
     part("payoffs", "spell payoffs", 6, True, T(r"whenever you cast (an instant|a sorcery|an instant or sorcery|a noncreature)", r"\bmagecraft\b", r"\bprowess\b")),
     part("engines", "cost reducers and copiers", 3, False, T(r"instant and sorcery spells you cast cost", r"copy (target|that) (instant|sorcery|spell)")), fin(3)],
    aliases=["Spells"], avoid=[avoid("limits everyone to one spell a turn", r"can't cast more than one spell")]))
add(style("Storm", "cast many cheap spells in one turn and finish with a storm payoff",
    "Rituals, cost reducers and 20+ cheap spells, card draw to chain, and a storm or cast-count finisher.",
    [part("cheap", "cheap spells (2 mana or less)", 20, True, alt(types=["instant", "sorcery"], max_mv=2), alt(types=["artifact"], max_mv=1)),
     part("rituals", "rituals and cost reducers", 6, True, alt(types=["instant", "sorcery"], text=[r"add \{"]), T(r"spells you cast cost \{\d\} less")),
     part("payoffs", "storm payoffs", 3, True, KW("Storm"), T(r"for each (other )?spell (you've )?cast", r"whenever you cast [^.]{0,40}(second|third)"))],
    avoid=[avoid("limits everyone to one spell a turn", r"can't cast more than one spell")]))
add(style("Spell Copy", "copy your best spells", "10+ copy effects and 20+ instants and sorceries worth copying.",
    [part("copy", "copy effects", 10, True, T(r"copy (target|that|it|those)", r"\bcasualty\b|\breplicate\b")),
     part("spells", "instants and sorceries", 20, True, SPELLS)]))
add(style("Prowess", "noncreature spells pump your creatures", "8+ prowess or cast triggers and 22+ cheap instants and sorceries.",
    [part("payoffs", "prowess and cast triggers", 8, True, KW("Prowess"), T(r"whenever you cast a noncreature spell", r"\bmagecraft\b")),
     part("spells", "instants and sorceries", 22, True, SPELLS)], curve_max=2.9))
add(style("Cantrips", "cheap spells that replace themselves", "15+ cantrips at 1-2 mana and payoffs for casting spells or drawing.",
    [part("cantrips", "cheap cantrips", 15, True, alt(types=["instant", "sorcery"], text=[r"draw a card"], max_mv=2)),
     part("payoffs", "spell or draw payoffs", 4, True, T(r"whenever you cast (an instant|a noncreature)", r"whenever you draw"))]))
add(style("Counterspells", "hold up counters and control the stack", "14+ counterspells, card draw, flash threats.",
    [part("counters", "counterspells", 14, True, COUNTER),
     part("draw", "card draw", 8, False, DRAW), fin(2)]))
add(style("Voltron", "suit up one creature and win with commander damage",
    "10+ equipment or auras that grow a creature, 6+ protection (hexproof, indestructible), evasion, and ways to cheat out equip costs.",
    [part("gear", "equipment and auras that grow a creature", 10, True, T(r"equipped creature gets", r"enchanted creature gets", r"\bequip\b")),
     part("protect", "protection", 6, True, PROTECT),
     part("evasion", "evasion", 3, False, EVASION)]))
add(style("Equipment", "equip your creatures for value and damage", "14+ equipment, payoffs for equipping (cheap equip, equip triggers), creatures to carry them.",
    [part("equipment", "equipment", 14, True, TY("equipment")),
     part("payoffs", "equip payoffs", 4, True, T(r"whenever [^.]{0,40}becomes equipped", r"equip abilities you activate cost", r"attach (target|an?) equipment", r"for each equipment"))]))
add(style("Cheerios", "cheap equipment and cast triggers", "12+ equipment that cost 0-1 and payoffs for casting them.",
    [part("equipment", "0-1 mana equipment", 12, True, alt(types=["equipment"], max_mv=1)),
     part("payoffs", "equipment-cast payoffs", 3, True, T(r"whenever you cast an (artifact|equipment)", r"equipment spells"))]))
add(style("Auras", "enchant your creatures and grow them", "14+ auras, payoffs for auras (Sram, Light-Paws effects) and protection.",
    [part("auras", "auras", 14, True, TY("aura")),
     part("payoffs", "aura payoffs", 4, True, T(r"whenever you cast an aura", r"aura spells", r"enchanted (creature|permanent)s? you control", r"for each aura")),
     part("protect", "protection", 4, False, PROTECT)]))
add(style("Enchantress", "draw off every enchantment and lock or overrun the table",
    "22+ enchantments, 4+ enchantress draw engines, enchantment-based removal and protection.",
    [part("enchantments", "enchantments", 22, True, TY("enchantment")),
     part("payoffs", "enchantress payoffs", 4, True, T(r"whenever you cast an enchantment", r"\bconstellation\b", r"enchantment spells? you cast")), fin(3)],
    aliases=["Enchantments"]))
add(style("Artifacts", "build an artifact board that feeds its payoffs",
    "25+ artifacts, 6+ payoffs (cost reducers, artifact triggers), recursion for artifacts.",
    [part("artifacts", "artifacts", 25, True, TY("artifact")),
     part("payoffs", "artifact payoffs", 6, True, T(r"whenever (an|another|one or more) artifacts?", r"for each artifact you control", r"artifacts you control")), fin(3)],
    avoid=[avoid("shuts off your own artifacts", r"activated abilities of artifacts[^.]{0,30}can't be activated")]))
add(style("Affinity", "artifacts that make your spells cheaper", "25+ artifacts and cards with affinity, improvise or artifact cost reduction.",
    [part("artifacts", "artifacts", 25, True, TY("artifact")),
     part("reducers", "affinity and improvise", 6, True, KW("Affinity", "Improvise"), T(r"costs \{1\} less[^.]{0,40}for each artifact"))]))
add(style("Mana Rocks", "accelerate with artifacts that make mana", "14+ mana rocks and payoffs for artifacts.",
    [part("rocks", "mana rocks", 14, True, alt(types=["artifact"], text=[r"\{t\}: add"]))]))
add(style("Vehicles", "crew powerful vehicles", "10+ vehicles, creatures with good power to crew, and crew payoffs.",
    [part("vehicles", "vehicles", 10, True, TY("vehicle")),
     part("crew", "crew enablers and payoffs", 4, True, T(r"\bcrew\b", r"becomes crewed|crews? a vehicle|vehicles you control"))]))
add(style("Treasure", "make Treasure and spend or sacrifice it", "12+ Treasure makers, 4+ payoffs for sacrificing artifacts or Treasure.",
    [part("makers", "Treasure makers", 12, True, T(r"treasure")),
     part("payoffs", "Treasure payoffs", 4, True, T(r"whenever (you sacrifice|[^.]{0,30}treasure)", r"sacrifice an artifact", r"artifacts? you control"))]))
add(style("Food", "make Food and profit from it", "10+ Food makers and payoffs for Food or gaining life.",
    [part("makers", "Food makers", 10, True, T(r"\bfood\b")),
     part("payoffs", "Food payoffs", 3, True, T(r"sacrifice a food", r"whenever [^.]{0,30}food", r"whenever you gain life"))]))
add(style("Clues", "investigate and draw from Clues", "10+ Clue makers and payoffs for sacrificing artifacts or drawing.",
    [part("makers", "Clue makers", 10, True, T(r"\binvestigate\b", r"\bclue\b")),
     part("payoffs", "Clue payoffs", 3, True, T(r"sacrifice an artifact|whenever you sacrifice a clue|whenever you draw"))]))
add(style("Blood", "make Blood tokens and loot", "8+ Blood makers and discard payoffs.",
    [part("makers", "Blood makers", 8, True, T(r"\bblood token")), part("payoffs", "discard payoffs", 3, False, T(r"whenever you discard"))]))
add(style("Eggs", "cheap artifacts that sacrifice themselves, looped with recursion", "10+ cheap self-sacrificing artifacts and 4+ ways to recur them.",
    [part("eggs", "self-sacrificing artifacts", 10, True, alt(types=["artifact"], text=[r"sacrifice (~|this artifact|it)[^.]{0,30}: ", r"\{\d*\}?,? ?\{t\}, sacrifice"], max_mv=3)),
     part("recursion", "artifact recursion", 4, True, T(r"return [^.]{0,30}artifact cards? from your graveyard"))]))
add(style("Landfall", "make extra land drops to trigger landfall every turn",
    "8+ landfall payoffs, 8+ extra land drops or land ramp, fetch lands and land recursion.",
    [part("triggers", "landfall payoffs", 8, True, T(r"\blandfall\b", r"whenever a land (you control )?enters")),
     part("ramp", "extra land drops and land ramp", 8, True, T(r"put [^.]{0,30}land cards? [^.]{0,30}onto the battlefield", r"play an additional land|play two additional lands", r"you may play lands from")), fin(3)]))
add(style("Lands Matter", "lands as a resource: extra drops, recursion and land payoffs",
    "10+ land payoffs (landfall, lands in graveyard), extra land drops, utility lands and land recursion.",
    [part("payoffs", "land payoffs", 10, True, T(r"\blandfall\b", r"whenever a land", r"lands? you control", r"for each land you control", r"land cards? (in|from) your graveyard")),
     part("drops", "extra land drops and land ramp", 6, True, T(r"play an additional land", r"you may play lands from", r"put [^.]{0,30}land cards? [^.]{0,30}onto the battlefield")), fin(2)],
    aliases=["Lands"]))
add(style("Land Destruction", "destroy lands and win from a better position",
    "8+ land destruction, 12+ ramp so you recover first, and threats to close.",
    [part("ld", "land destruction", 8, True, T(r"destroy (target|all|each) [^.]{0,20}lands?", r"sacrifices? (a|two|all) lands?")),
     part("ramp", "ramp to recover first", 12, True, RAMP), fin(3)]))
add(style("Land Animation", "turn lands into creatures", "6+ land animators and land-count payoffs.",
    [part("animate", "land animators", 6, True, T(r"lands? (you control )?(becomes?|are) [^.]{0,30}creatures?")),
     part("lands", "land payoffs", 6, False, T(r"\blandfall\b", r"lands you control"))]))
add(style("Lifegain", "gain life repeatedly and turn each gain into a threat",
    "12+ repeatable life gain sources, 6+ payoffs (whenever you gain life), and a way to close.",
    [part("gain", "life gain", 12, True, T(r"gain (\d+|x|that much) life", r"\blifelink\b")),
     part("payoffs", "life gain payoffs", 6, True, T(r"whenever you gain life")), fin(3)],
    avoid=[avoid("stops your own life gain", r"players can't gain life")]))
add(style("Lifedrain", "drain each opponent a little at a time", "12+ drain effects and payoffs for opponents losing life.",
    [part("drain", "drain effects", 12, True, T(r"each opponent loses \d+ life", r"loses? \d+ life and you gain")),
     part("payoffs", "life loss and gain payoffs", 4, False, T(r"whenever (an opponent loses life|you gain life)"))]))
add(style("Group Slug", "damage every opponent at once until they're all dead",
    "15+ effects that hurt every opponent (or every player while you stay ahead), and life gain or protection to survive.",
    [part("slug", "symmetric or each-opponent damage", 15, True, T(r"each opponent loses", r"damage to each (opponent|player)", r"each player loses", r"whenever an opponent (draws|casts|gains)")), fin(2)]))
add(style("Burn", "burn the table out", "15+ direct damage effects, damage doublers, and repeatable damage engines.",
    [part("burn", "direct damage", 15, True, T(r"deals? (\d+|x) damage to (any target|each opponent|target player|target opponent|each player)")),
     part("doublers", "damage boosters", 2, False, T(r"would deal damage[^.]{0,40}(double|plus|instead)", r"deals double"))]))
add(style("Pingers", "repeatable small damage", "8+ repeatable damage sources and damage payoffs.",
    [part("pingers", "repeatable damage", 8, True, T(r"\{t\}: [^.]{0,30}deals \d+ damage", r"deals 1 damage to (any target|each opponent)"))]))
add(style("Self-Damage", "hurt yourself for power", "10+ cards that cost life or damage you, and payoffs for losing life.",
    [part("costs", "life payments and self-damage", 10, True, T(r"deals \d+ damage to you", r"you lose \d+ life", r"pay \d+ life")),
     part("payoffs", "life-loss payoffs", 3, False, T(r"whenever you lose life", r"deals damage to you"))]))
add(style("Mill", "empty every library", "12+ mill effects aimed at opponents and mill payoffs.",
    [part("mill", "mill effects", 12, True, T(r"(target|each) (player|opponent) mills", r"put the top [^.]{0,30}into (their|his or her) graveyard")),
     part("payoffs", "mill payoffs", 3, False, T(r"whenever (an opponent|a player) mills", r"cards? (are )?put into an opponent's graveyard"))]))
add(style("Wheels", "make everyone draw and punish every card",
    "6+ wheels, 4+ draw punishers (whenever an opponent draws), and no-maximum-hand-size effects.",
    [part("wheels", "wheels", 6, True, T(r"each player (discards|shuffles) (their|his or her) hand", r"draws? seven cards")),
     part("payoffs", "draw punishers", 4, True, T(r"whenever an opponent draws", r"whenever a player draws")), fin(2)],
    avoid=[avoid("limits draws, including yours", r"can't draw more than one card")]))
add(style("Card Draw", "out-draw the table", "15+ card draw effects and payoffs for drawing.",
    [part("draw", "card draw", 15, True, DRAW),
     part("payoffs", "draw payoffs", 4, False, T(r"whenever you draw")),
     part("hand", "hand size support", 1, False, T(r"no maximum hand size"))]))
add(style("Discard", "strip opponents' hands", "10+ effects that make opponents discard and payoffs for it.",
    [part("discard", "discard effects", 10, True, T(r"(each opponent|target opponent|target player|each player) discards")),
     part("payoffs", "discard payoffs", 3, False, T(r"whenever an opponent discards", r"for each card (in|missing from) [^.]{0,30}hand"))]))
add(style("Self-Discard", "discard on purpose for value", "10+ discard outlets and 6+ payoffs (madness, graveyard value).",
    [part("outlets", "discard outlets", 10, True, T(r"discard (a|two) cards?")),
     part("payoffs", "discard payoffs", 6, True, KW("Madness"), T(r"whenever you discard", r"from your graveyard"))]))
add(style("Madness", "discard madness cards to cast them cheap", "10+ madness cards and 8+ discard outlets.",
    [part("madness", "madness cards", 10, True, KW("Madness")), part("outlets", "discard outlets", 8, True, T(r"discard (a|two) cards?"))]))
add(style("Looting", "draw then discard every turn", "12+ looting and rummaging effects and discard payoffs.",
    [part("loot", "looting", 12, True, T(r"draw (a|two) cards?, then discard", r"discard (a|two) cards?, then draw"))]))
add(style("Blink", "reuse enter-the-battlefield effects over and over",
    "8+ blink effects, 15+ creatures with strong enter effects, and enter-trigger doublers.",
    [part("blink", "blink effects", 8, True, T(r"exile [^.]{0,60}(then )?return (it|them|that card|those cards) to the battlefield")),
     part("etb", "creatures with enter effects", 15, True, T(r"when(ever)? [^.]{0,40} enters")),
     part("doublers", "enter-trigger doublers", 1, False, T(r"triggers an additional time")), fin(2)],
    aliases=["Flicker"], avoid=[avoid("stops enter triggers, including yours", r"(don't|doesn't) cause abilities to trigger")]))
add(style("ETB", "creatures whose enter effects carry the game", "20+ creatures with enter effects, ways to re-trigger them (blink, bounce), and doublers.",
    [part("etb", "creatures with enter effects", 20, True, T(r"when(ever)? [^.]{0,40} enters")),
     part("reuse", "blink, bounce and doublers", 4, False, T(r"exile [^.]{0,60}return (it|them)", r"triggers an additional time", r"return target [^.]{0,30}you control to its owner's hand"))],
    avoid=[avoid("stops enter triggers, including yours", r"(don't|doesn't) cause abilities to trigger")]))
add(style("LTB Effects", "value when permanents leave", "10+ leaves-the-battlefield effects and ways to make things leave.",
    [part("ltb", "leave-the-battlefield effects", 10, True, T(r"leaves the battlefield"))]))
add(style("Clones", "copy the best creatures on the table", "10+ clone effects and strong enter effects to copy.",
    [part("clones", "clones", 10, True, T(r"copy of", r"becomes? a copy"))]))
add(style("Theft", "steal and cast your opponents' cards", "12+ steal effects (gain control, cast from their library or exile) and sacrifice outlets for borrowed creatures.",
    [part("steal", "steal effects", 12, True, T(r"gain control of", r"you may cast (spells|cards|it) [^.]{0,40}(opponent|exiled)", r"cast [^.]{0,30}spells? your opponents own", r"from among cards exiled with")),
     part("outlets", "ways to use stolen cards", 3, False, T(r"sacrifice (a|another) (creature|permanent)[^.]{0,20}:"))]))
add(style("Donate", "give opponents your worst permanents", "5+ donate or exchange effects and 5+ permanents that hurt their controller.",
    [part("donate", "donate effects", 5, True, T(r"target (opponent|player) gains control", r"exchange control")),
     part("gifts", "permanents that hurt their controller", 5, True, T(r"at the beginning of your upkeep, (you lose|sacrifice)", r"you can't win the game|you lose the game"))]))
add(style("Group Hug", "give everyone resources and win with the advantage",
    "8+ symmetric gifts (each player draws or ramps), ways to profit more than anyone, and a finisher.",
    [part("hugs", "symmetric gifts", 8, True, T(r"each player (draws|may draw|may put|gains|adds|creates)")),
     part("payoffs", "ways to profit more", 3, False, T(r"whenever (a|an) (player|opponent) (draws|casts)")), fin(2)]))
add(style("Politics", "make deals and steer the table", "8+ voting, monarch, goad and choice effects; protection so you're never the target.",
    [part("politics", "political effects", 8, True, T(r"\bvote\b|council's dilemma|will of the council", r"\bmonarch\b|\bgoad\b", r"each opponent may", r"tempting offer"))]))
add(style("Voting", "council votes", "6+ vote cards and vote payoffs.", [part("vote", "vote cards", 6, True, T(r"\bvote"))]))
add(style("Monarch", "become and stay the monarch", "4+ monarch or initiative cards and defences to keep it (pillow fort, blockers).",
    [part("monarch", "monarch and initiative", 4, True, T(r"\bmonarch\b", r"\binitiative\b")),
     part("defence", "defences", 5, True, T(r"can't attack you", r"\bdefender\b", r"prevent all combat damage", r"\bvigilance\b"))]))
add(style("Forced Combat", "make opponents attack each other", "10+ goad and must-attack effects, and protection so attacks go elsewhere.",
    [part("goad", "goad and forced attacks", 10, True, T(r"\bgoad", r"attacks? each combat if able", r"must attack")),
     part("fort", "deterrents", 3, False, T(r"can't attack you"))], aliases=["Goad"]))
add(style("Pillow Fort", "make attacking you a bad idea, then win slowly", "8+ attack deterrents (taxes, fogs, blockers) and a slow inevitable win.",
    [part("fort", "attack deterrents", 8, True, T(r"can't attack you", r"pays? \{\d\} for each creature[^.]{0,30}attacking you", r"prevent all combat damage", r"attacks you")), fin(2)]))
add(style("Turbo Fog", "fog every combat and win another way", "10+ fogs and attack deterrents, card draw, and an alternate win.",
    [part("fogs", "fogs", 10, True, T(r"prevent all combat damage", r"can't attack (you|this turn)")),
     part("draw", "card draw", 10, False, DRAW), fin(2)]))
add(style("Prison", "lock the table down, then win while they can't answer",
    "10+ lock pieces (taxes, untap limits, land hate, 'opponents can't'), one-sided locks or ways to break symmetry (recursive fodder for sacrifice locks), protection for the lock, and 3+ ways to win once it's in place. Prefer asymmetric locks; avoid locks that shut off your own commander.",
    [part("locks", "lock pieces", 10, True, alt(theme="Prison")),
     part("breakers", "symmetry breakers and one-sided locks", 4, False, T(r"(your )?opponents (can't|control)|each opponent (can't|sacrifices)", r"return [^.]{0,30}from your graveyard to the battlefield", r"you may cast [^.]{0,40}from your graveyard", r"create [^.]{0,30}tokens?", r"untap (all|target|each|up to)", r"spells you cast cost|abilities you activate cost")),
     part("protect", "protection for the lock", 3, False, PROTECT, COUNTER, T(r"can't be countered")), fin(3)],
    aliases=["Stax"]))
add(style("Hatebears", "cheap creatures that tax and lock opponents", "12+ 1-3 mana creatures with stax effects, plus anthems or equipment to attack with them.",
    [part("bears", "stax creatures (mana value 3 or less)", 12, True, alt(types=["creature"], max_mv=3, theme="Prison")), fin(2)], curve_max=3.0))
add(style("Extra Combats", "take extra combat phases", "5+ extra combat effects, 6+ attack triggers, and haste.",
    [part("combats", "extra combats", 5, True, T(r"additional combat", r"extra combat")),
     part("triggers", "attack triggers", 6, True, T(r"whenever [^.]{0,40}attacks")),
     part("haste", "haste", 4, False, KW("Haste"), T(r"\bhaste\b"))]))
add(style("Attack Triggers", "value every time you attack", "14+ attack triggers and haste or extra combats.",
    [part("triggers", "attack triggers", 14, True, T(r"whenever [^.]{0,40}attacks")), part("haste", "haste and extra combats", 4, False, T(r"\bhaste\b", r"additional combat"))]))
add(style("Extra Turns", "take extra turns until you win", "6+ extra turn spells, ways to recur or copy them, and a finisher.",
    [part("turns", "extra turns", 6, True, T(r"extra turn")),
     part("recur", "recursion and copies", 3, False, T(r"return [^.]{0,30}(instant|sorcery) cards? from your graveyard", r"copy target (instant|sorcery)")), fin(2)]))
add(style("Infect", "win with poison counters", "15+ infect or toxic creatures and spells, proliferate, evasion and pump.",
    [part("infect", "infect and toxic", 15, True, KW("Infect", "Toxic"), T(r"\binfect\b|\btoxic\b|poison counters?")),
     part("proliferate", "proliferate", 5, False, T(r"\bproliferate\b")),
     part("pump", "pump and evasion", 6, False, EVASION, T(r"target creature gets \+"))]))
add(style("Commander Matters", "the commander is the engine", "8+ cards that care about or protect your commander.",
    [part("commander", "commander payoffs", 8, True, T(r"your commander", r"commanders? you control", r"command zone")),
     part("protect", "protection", 4, False, PROTECT)]))
add(style("Legends", "legendary permanents matter", "25+ legendary cards and payoffs for legends or historic spells.",
    [part("legends", "legendary cards", 25, True, TY("legendary")),
     part("payoffs", "legendary payoffs", 4, True, T(r"legendary (creature |permanent |)spells?", r"\bhistoric\b", r"legendary creatures? you control"))]))
add(style("Historic", "artifacts, legends and sagas trigger historic payoffs", "Historic cards (artifacts, legendaries, sagas) and historic payoffs.",
    [part("historic", "historic cards", 25, True, TY("artifact", "legendary", "saga")),
     part("payoffs", "historic payoffs", 4, True, T(r"\bhistoric\b"))]))
add(style("Chaos", "random effects that make every game different", "10+ random or chaotic effects and ways to benefit more than anyone.",
    [part("chaos", "chaos effects", 10, True, T(r"\brandom", r"flip a coin", r"exchange control", r"shuffles? [^.]{0,30}into [^.]{0,20}library", r"roll a d"))]))
add(style("Coin Flip", "flip coins and win them", "10+ coin flip cards and flip payoffs.",
    [part("flips", "coin flips", 10, True, T(r"flip a coin")), part("payoffs", "flip payoffs", 3, False, T(r"win (a|the) (coin )?flip"))]))
add(style("Die Roll", "roll dice for effects", "10+ die roll cards and roll payoffs.", [part("dice", "die rolls", 10, True, T(r"roll a d|roll (one|two|a) (d\d+|di(c)?e)"))]))
add(style("X Spells", "big X spells fuelled by lots of mana", "12+ X spells, ramp, and X payoffs.",
    [part("x", "X spells", 12, True, alt(cost=[r"\{X\}"])), part("ramp", "ramp", 12, True, RAMP)]))
add(style("Planeswalkers", "protect the walkers and ride their ultimates", "12+ planeswalkers, proliferate and loyalty support, board protection.",
    [part("walkers", "planeswalkers", 12, True, TY("planeswalker")),
     part("support", "proliferate and loyalty support", 4, False, T(r"\bproliferate\b", r"loyalty")),
     part("protect", "board protection", 4, False, T(r"can't attack you", r"prevent all combat damage", r"destroy all creatures"))],
    aliases=["Superfriends"]))
add(style("Cascade", "cast spells for free off cascade and discover", "10+ cascade or discover cards and a curve full of good things to hit.",
    [part("cascade", "cascade and discover", 10, True, KW("Cascade", "Discover"), T(r"\bcascade\b|\bdiscover\b", r"cast [^.]{0,40}without paying"))], aliases=["Discover"]))
add(style("Populate", "copy your best tokens", "12+ token makers and 5+ populate effects.",
    [part("makers", "token makers", 12, True, TOKENS), part("populate", "populate", 5, True, T(r"\bpopulate\b"))]))
add(style("Birthing Pod", "chain creatures up the curve with pod effects", "4+ pod effects and 20+ creatures with enter effects at every mana value.",
    [part("pods", "pod effects", 4, True, T(r"sacrifice [^.]{0,30}creature[^.]{0,60}search your library for a creature card with mana value", r"\bbirthing\b|\bprototype\b")),
     part("etb", "creatures with enter effects", 20, True, alt(types=["creature"], text=[r"when(ever)? [^.]{0,40} enters"]))]))
add(style("Energy", "make energy and spend it", "12+ energy makers and spenders.", [part("energy", "energy cards", 12, True, T(r"\{e\}|energy counter"))]))
add(style("Toughness Matters", "fight with toughness instead of power", "6+ toughness-matters payoffs and 15+ high-toughness creatures or defenders.",
    [part("payoffs", "toughness payoffs", 6, True, T(r"toughness rather than", r"equal to its toughness", r"assigns combat damage equal to its toughness")),
     part("walls", "defenders and high-toughness creatures", 12, True, KW("Defender"), T(r"\bdefender\b"))]))
add(style("Defenders", "defenders that attack or ping", "12+ defenders and 4+ payoffs that let them matter.",
    [part("defenders", "defenders", 12, True, KW("Defender")),
     part("payoffs", "defender payoffs", 4, True, T(r"defender can attack", r"toughness rather than", r"creatures? with defender"))]))
add(style("Topdeck", "know and control the top of your library", "10+ top-of-library manipulation and payoffs.",
    [part("top", "top-of-library effects", 10, True, T(r"top of your library", r"look at the top", r"\bscry\b", r"\bmiracle\b"))]))
add(style("Modified Creatures", "equipped, enchanted and countered creatures", "15+ ways to modify creatures and payoffs.",
    [part("mods", "modifiers", 15, True, T(r"equipped creature", r"enchanted creature", r"\+1/\+1 counter")),
     part("payoffs", "modified payoffs", 3, True, T(r"\bmodified\b"))]))
add(style("Sagas", "chapter by chapter value", "10+ sagas and lore payoffs.", [part("sagas", "sagas", 10, True, TY("saga")), part("payoffs", "saga payoffs", 3, False, T(r"lore counter"))]))
add(style("Cycling", "cycle cards for value", "15+ cycling cards and 4+ cycling payoffs.",
    [part("cycling", "cycling cards", 15, True, KW("Cycling"), T(r"\bcycling\b")), part("payoffs", "cycling payoffs", 4, True, T(r"whenever you cycle", r"whenever you discard"))]))
add(style("Activated Abilities", "abilities you activate again and again", "Cards with strong activated abilities and ways to copy, cheapen or untap them.",
    [part("abilities", "activated abilities", 15, True, T(r"(?m)^[^\n]*\{[^}]*\}[^\n]*: ")),
     part("payoffs", "ability payoffs", 4, True, T(r"activated abilities [^.]{0,30}cost", r"copy target activated", r"untap target"))]))
add(style("Anthems", "pump the whole team", "8+ anthems and 28+ creatures.",
    [part("anthems", "anthems", 8, True, T(r"creatures you control get \+", r"other creatures you control get \+")), part("creatures", "creatures", 28, True, TY("creature"))]))
add(style("Tap / Untap", "tap and untap permanents for value", "12+ tap or untap effects and payoffs.",
    [part("tap", "tap and untap effects", 12, True, T(r"(untap|tap) target", r"untap all")),
     part("payoffs", "tap payoffs", 3, False, T(r"whenever [^.]{0,30}becomes (tapped|untapped)"))]))
add(style("Morph", "face-down creatures that flip for surprise value", "15+ morph, disguise, manifest or cloak cards and face-down payoffs.",
    [part("morph", "face-down cards", 15, True, KW("Morph", "Megamorph", "Disguise", "Manifest", "Cloak"), T(r"face down|face-down")),
     part("payoffs", "face-down payoffs", 4, True, T(r"turned face up", r"face-down creatures? you control"))]))
add(style("Devotion", "count coloured pips for big payoffs", "Many permanents heavy in your colour's pips and 4+ devotion payoffs.",
    [part("payoffs", "devotion payoffs", 4, True, T(r"\bdevotion\b")), part("permanents", "nonland permanents", 40, False, TY("creature", "artifact", "enchantment", "planeswalker"))]))
add(style("Unblockable", "creatures that can't be blocked hit for value", "10+ unblockable or evasive creatures and 8+ combat-damage triggers.",
    [part("evasion", "unblockable creatures", 10, True, T(r"can't be blocked")),
     part("payoffs", "combat-damage triggers", 8, True, T(r"whenever [^.]{0,40}deals combat damage to a player"))]))
add(style("Saboteurs", "connect and trigger", "12+ combat-damage triggers and 10+ evasion.",
    [part("triggers", "combat-damage triggers", 12, True, T(r"deals combat damage to a player")), part("evasion", "evasion", 10, True, EVASION)]))
add(style("Flying", "an air force", "20+ fliers and flying payoffs.",
    [part("fliers", "fliers", 20, True, alt(types=["creature"], keywords=["Flying"])), part("payoffs", "flying payoffs", 3, False, T(r"creatures? (you control )?with flying", r"flying creatures you control"))]))
add(style("Flash", "play at instant speed", "15+ flash cards and payoffs or flash enablers.",
    [part("flash", "flash cards", 15, True, KW("Flash"), TY("instant")), part("enablers", "flash enablers", 2, False, T(r"as though (it|they) had flash"))]))
add(style("Flashback", "cast spells again from the graveyard", "10+ flashback, jump-start, escape or retrace cards and self-mill.",
    [part("flashback", "graveyard-cast cards", 10, True, KW("Flashback", "Jump-start", "Escape", "Retrace", "Harmonize"), T(r"cast [^.]{0,40}from your graveyard")),
     part("mill", "self-mill", 6, False, SELFMILL)]))
add(style("Ninjutsu", "sneak ninjas in with evasive creatures", "8+ ninjutsu cards and 10+ cheap evasive creatures.",
    [part("ninjas", "ninjutsu", 8, True, KW("Ninjutsu"), T(r"\bninjutsu\b")), part("evasion", "cheap evasive creatures", 10, True, alt(types=["creature"], text=[r"\bflying\b|can't be blocked"], max_mv=2))]))
add(style("Mutate", "stack mutate creatures", "12+ mutate cards and non-Human targets.", [part("mutate", "mutate cards", 12, True, KW("Mutate"))]))
add(style("Snow", "snow permanents and payoffs", "20+ snow permanents (including snow lands) and snow payoffs.",
    [part("snow", "snow permanents", 15, True, TY("snow")), part("payoffs", "snow payoffs", 5, True, T(r"\bsnow\b"))]))
add(style("Aikido", "turn opponents' attacks and spells against them", "10+ redirect, reflect and fog effects.",
    [part("aikido", "redirect and reflect effects", 10, True, T(r"redirect", r"change the target", r"that much damage to", r"prevent all combat damage"))]))
add(style("Fight", "fight with big creatures", "10+ fight effects and 12+ big creatures.",
    [part("fight", "fight effects", 10, True, T(r"\bfights?\b")), part("big", "big creatures", 12, True, alt(types=["creature"], min_mv=5))]))
add(style("Haste", "everything attacks right away", "15+ haste sources.", [part("haste", "haste", 15, True, KW("Haste"), T(r"\bhaste\b"))]))
add(style("Bounce", "return permanents to hand", "12+ bounce effects and enter-the-battlefield value to rebuy.",
    [part("bounce", "bounce", 12, True, T(r"return target [^.]{0,40}to (its|their) owner's hand"))]))
add(style("Multicolor Matters", "multicolored spells and payoffs", "Many multicolored cards and payoffs for them.",
    [part("multi", "multicolored cards", 25, True, alt(multicolor=True)), part("payoffs", "multicolor payoffs", 4, True, T(r"multicolored", r"for each colou?r"))]))
add(style("Impulse Draw", "exile the top and play it", "12+ impulse draw effects.", [part("impulse", "impulse draw", 12, True, T(r"exile the top [^.]{0,40}(you may|until)[^.]{0,30}(play|cast)"))]))
add(style("Scry", "scry and profit", "12+ scry effects and scry payoffs.", [part("scry", "scry", 12, True, T(r"\bscry\b")), part("payoffs", "scry payoffs", 3, False, T(r"whenever you scry"))]))
add(style("Surveil", "surveil and use the graveyard", "10+ surveil effects and graveyard payoffs.", [part("surveil", "surveil", 10, True, T(r"\bsurveil\b")), part("payoffs", "graveyard payoffs", 6, False, GY_PAYOFF)]))
add(style("Power Matters", "big power wins", "8+ power payoffs and 15+ high-power creatures.",
    [part("payoffs", "power payoffs", 8, True, T(r"power \d+ or greater", r"greatest power", r"equal to (its|that creature's) power", r"total power")),
     part("big", "big creatures", 15, True, alt(types=["creature"], min_mv=5))], aliases=["Power"]))
add(style("Party", "a full party of Cleric, Rogue, Warrior and Wizard", "20+ party creatures and 4+ party payoffs.",
    [part("party", "party creatures", 20, True, alt(text=[r"\b(cleric|rogue|warrior|wizard)\b"], types=["creature"])), part("payoffs", "party payoffs", 4, True, T(r"\bparty\b"))]))
add(style("The Ring", "the Ring tempts you", "6+ Ring cards.", [part("ring", "the Ring tempts you", 6, True, T(r"the ring tempts you"))]))
add(style("Fling", "throw big creatures at faces", "4+ fling effects and 12+ big creatures.",
    [part("fling", "fling effects", 4, True, T(r"sacrifice (a|another) creature[^.]{0,40}damage equal to (its|the sacrificed creature's) power")), part("big", "big creatures", 12, True, alt(types=["creature"], min_mv=5))]))
add(style("Polymorph", "turn tokens into your one huge creature", "4+ polymorph effects, very few creatures, and token makers.",
    [part("poly", "polymorph effects", 4, True, T(r"reveal cards from the top of your library until you reveal a (noncreature )?creature card", r"\bpolymorph\b")),
     part("tokens", "token makers", 8, True, TOKENS)]))
add(style("Sneak Attack", "put huge creatures into play from hand", "6+ cheat-into-play effects and 10+ huge creatures.",
    [part("cheat", "cheat-into-play effects", 6, True, T(r"put [^.]{0,40}creature card from your hand onto the battlefield")), part("big", "huge creatures", 10, True, alt(types=["creature"], min_mv=7))]))
add(style("Explore", "explore every turn", "10+ explore cards.", [part("explore", "explore", 10, True, T(r"\bexplores?\b"))]))
add(style("Convoke", "tap creatures to cast spells", "10+ convoke cards and 20+ creatures or tokens.", [part("convoke", "convoke", 10, True, KW("Convoke")), part("bodies", "creatures and tokens", 20, True, TY("creature"), TOKENS)]))
add(style("Adventures", "creatures with adventures", "12+ adventure cards and adventure payoffs.", [part("adventures", "adventure cards", 12, True, TY("adventure"), T(r"\badventure\b"))]))
add(style("Time Counters", "suspend and time counters", "8+ suspend or time-counter cards.", [part("time", "time-counter cards", 8, True, KW("Suspend"), T(r"time counters?"))]))
add(style("Hand Size", "big hand, big payoffs", "8+ hand-size payoffs and 12+ card draw.", [part("payoffs", "hand-size payoffs", 8, True, T(r"no maximum hand size", r"for each card in your hand", r"cards in your hand")), part("draw", "card draw", 12, True, DRAW)]))
add(style("Indestructible", "indestructible board, then wipe", "12+ indestructible sources and 4+ board wipes.", [part("indestructible", "indestructible", 12, True, T(r"\bindestructible\b")), part("wipes", "board wipes", 4, True, WIPE)]))
add(style("Enrage", "damage your own creatures for value", "8+ enrage creatures and 5+ ways to damage them.", [part("enrage", "enrage and damage triggers", 8, True, T(r"\benrage\b", r"whenever [^.]{0,30}is dealt damage")), part("pingers", "ways to damage your creatures", 5, True, T(r"damage to each creature", r"deals \d+ damage to (any target|target creature)"))]))
add(style("Mana Dorks", "creatures that make mana", "15+ mana creatures.", [part("dorks", "mana creatures", 15, True, alt(types=["creature"], text=[r"add \{|add one mana"]))]))
add(style("Exalted", "attack alone with exalted bonuses", "10+ exalted cards.", [part("exalted", "exalted", 10, True, KW("Exalted"))]))
add(style("Transform", "double-faced cards that flip", "12+ transform or daybound cards.", [part("transform", "transforming cards", 12, True, T(r"\btransforms?\b|\bdaybound\b|\bdisturb\b"))], aliases=["Day / Night"]))
add(style("Heroic", "target your own creatures for triggers", "8+ heroic creatures and 12+ cheap spells that target them.",
    [part("heroic", "heroic and target triggers", 8, True, KW("Heroic"), T(r"whenever you cast a spell that targets")), part("spells", "cheap targeting spells", 12, True, alt(types=["instant", "aura"], text=[r"target creature"], max_mv=2))]))
add(style("Kicker", "kick spells for more", "12+ kicker cards and kicker payoffs.", [part("kicker", "kicker cards", 12, True, KW("Kicker", "Multikicker"))]))
add(style("Hellbent", "play from an empty hand", "6+ hellbent payoffs and ways to empty your hand.", [part("payoffs", "empty-hand payoffs", 6, True, T(r"no cards in hand|\bhellbent\b")), part("dump", "ways to empty the hand", 8, False, T(r"discard (your hand|a card)"))]))
add(style("Miracles", "cast miracles off the top", "6+ miracle cards and 8+ top-of-library manipulation.", [part("miracles", "miracles", 6, True, KW("Miracle")), part("top", "top manipulation", 8, True, T(r"top of your library", r"\bscry\b"))]))
add(style("Exploit", "exploit your creatures for value", "8+ exploit cards and 10+ fodder.", [part("exploit", "exploit", 8, True, KW("Exploit")), part("fodder", "fodder", 10, True, FODDER)]))
add(style("Modal Spells", "modal spells for flexibility", "15+ modal spells and payoffs.", [part("modal", "modal spells", 15, True, T(r"choose (one|two|three|one or more)"))]))
add(style("Curses", "curse your opponents", "10+ curses and curse payoffs.", [part("curses", "curses", 10, True, TY("curse")), part("payoffs", "curse payoffs", 3, False, T(r"\bcurse"))]))
add(style("Foretell", "foretell cards for later", "12+ foretell cards.", [part("foretell", "foretell", 12, True, KW("Foretell"))]))
add(style("Shrines", "stack shrines", "8+ shrines.", [part("shrines", "shrines", 8, True, TY("shrine"))]))
add(style("Deserts", "deserts and desert payoffs", "8+ deserts and payoffs.", [part("deserts", "deserts", 8, True, TY("desert")), part("payoffs", "desert payoffs", 3, True, T(r"\bdesert"))]))
add(style("Guildgates", "gates and gate payoffs", "10+ gates and 4+ gate payoffs.", [part("gates", "gates", 10, True, TY("gate")), part("payoffs", "gate payoffs", 4, True, T(r"\bgates?\b"))]))
add(style("Battles", "battles and battle payoffs", "8+ battles.", [part("battles", "battles", 8, True, TY("battle"))]))
add(style("Rooms", "rooms and unlocking doors", "8+ rooms.", [part("rooms", "rooms", 8, True, TY("room"))]))
add(style("Lure", "force blocks", "5+ lure effects.", [part("lure", "lure effects", 5, True, T(r"must be blocked", r"all creatures able to block"))]))
add(style("Stun", "stun counters keep threats tapped", "6+ stun-counter cards.", [part("stun", "stun counters", 6, True, T(r"stun counter"))]))
add(style("Phasing", "phase permanents in and out", "8+ phasing cards.", [part("phasing", "phasing", 8, True, T(r"\bphases? (in|out)\b|\bphasing\b"))]))
add(style("Delirium", "four card types in the graveyard", "6+ delirium payoffs and 8+ self-mill of varied card types.", [part("delirium", "delirium payoffs", 6, True, T(r"\bdelirium\b", r"card types among cards in your graveyard")), part("mill", "self-mill", 8, True, SELFMILL)]))
add(style("Landwalk", "unblockable through landwalk", "8+ landwalk cards.", [part("landwalk", "landwalk", 8, True, T(r"\b\w+walk\b"))]))
add(style("Menace", "menace beats", "10+ menace sources.", [part("menace", "menace", 10, True, KW("Menace"))]))
add(style("Deathtouch", "deathtouch everywhere", "12+ deathtouch sources and pingers.", [part("deathtouch", "deathtouch", 12, True, KW("Deathtouch"), T(r"\bdeathtouch\b"))]))
add(style("Reach", "reach creatures", "10+ reach creatures.", [part("reach", "reach", 10, True, KW("Reach"))]))
add(style("Amass", "amass a big army", "8+ amass cards.", [part("amass", "amass", 8, True, KW("Amass"))]))
add(style("Modular", "modular artifact creatures", "10+ modular cards.", [part("modular", "modular", 10, True, KW("Modular"))]))
add(style("Connive", "connive for value", "8+ connive cards.", [part("connive", "connive", 8, True, KW("Connive"))]))
add(style("Lessons", "learn lessons", "6+ learn cards and lessons.", [part("lessons", "learn and lessons", 6, True, T(r"\blearn\b", r"\blesson\b"))]))
add(style("Dungeon", "venture into the dungeon", "8+ venture or initiative cards.", [part("venture", "venture and initiative", 8, True, T(r"venture into the dungeon", r"\binitiative\b"))]))

# Companion restrictions: build within the companion's rule.
add(style("Lurrus Companion", "every permanent costs 2 or less", "Lurrus's rule: each permanent card has mana value 2 or less.",
    [part("over", "permanents over 2 mana (none allowed)", 0, False, alt(types=["creature", "artifact", "enchantment", "planeswalker", "battle"], min_mv=3), mx=0)]))
add(style("Keruga Companion", "every nonland card costs 3 or more", "Keruga's rule: each nonland card has mana value 3 or greater.",
    [part("under", "nonland cards under 3 mana (none allowed)", 0, False, alt(types=["creature", "artifact", "enchantment", "planeswalker", "instant", "sorcery", "battle"], max_mv=2), mx=0)]))
add(style("Obosh Companion", "only odd mana values", "Obosh's rule: each nonland card has an odd mana value.",
    [part("even", "even mana value nonland cards (none allowed)", 0, False, alt(types=["creature", "artifact", "enchantment", "planeswalker", "instant", "sorcery", "battle"], parity="even"), mx=0)]))
add(style("Gyruda Companion", "only even mana values", "Gyruda's rule: each nonland card has an even mana value.",
    [part("odd", "odd mana value nonland cards (none allowed)", 0, False, alt(types=["creature", "artifact", "enchantment", "planeswalker", "instant", "sorcery", "battle"], parity="odd"), mx=0)]))
add(style("Kaheera Companion", "only Cats, Elementals, Nightmares, Dinosaurs and Beasts", "Kaheera's rule: every creature is a Cat, Elemental, Nightmare, Dinosaur or Beast.",
    [part("other", "other creature types (none allowed)", 0, False, alt(types=["creature"], exclude=[r"\b(cat|elemental|nightmare|dinosaur|beast)s?\b"]), mx=0)]))

out = os.path.join(os.path.dirname(__file__), "..", "core", "data", "playstyles.json")
for s in S:
    for p in s["parts"]:
        for a in p["any"]:
            for r in a.get("text", []) + a.get("cost", []) + a.get("exclude", []):
                if "(?=" in r or "(?!" in r or "(?<" in r:
                    raise SystemExit(f"{s['name']}: Rust regex has no lookaround: {r!r}")
                try: re.compile(r)
                except re.error as e: raise SystemExit(f"{s['name']}: bad regex {r!r}: {e}")
json.dump({"version": 1, "styles": S}, open(out, "w"), indent=1)
print(len(S), "styles written to", os.path.normpath(out))
