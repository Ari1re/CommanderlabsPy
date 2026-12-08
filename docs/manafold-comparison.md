# Commander Lab vs Manafold

Manafold (playmanafold.com) is a free, in-browser Commander table with its own
deck builder. Commander Lab now borrows its look in two places — the **Play**
table and the deck page's **Cards** tab — while keeping its own engine. This
note records where the two still differ, so the gap is a choice, not a surprise.

## Deck page (Cards tab)

Borrowed from Manafold (looks only; nothing about how decks are built or edited changed):

- Deck-at-a-glance column on wide screens: the commander's card, the play
  styles as Primary / Secondary chips, the bracket with a coloured dot, price,
  `100 / 100 · Complete`, cards per type and the mana curve with average MV.
- **Cards** (image grid) is the default view, with each card's name and price
  under it; **List** is one click away. The choice is remembered.
- **Glow**: a coloured border from each card's colour identity (toggle, remembered).
- Type sections fold shut and show their count and total price ("Creatures 37 · $15").
- Small-caps deck title and a bracket pill in the header.

Still different:

| | Manafold | Commander Lab |
|---|---|---|
| How the list is made | "Deck Wizard": you move goal sliders (Synergy, theme, Ramp, Card draw, Removal, Board wipes) and it re-ranks and suggests | Generator from commander + tags + bracket + budget, AI agent, optimizer; tags enforced as play-style rulesets. **Since 0.52: the same six Deck Wizard sliders on the finished deck**, proposing swaps that keep the play styles, combos, bracket and budget |
| Per-card score | "+73 syn" badge on every card, Sort: Wizard | Same since 0.52 ("+73 syn" from EDHREC, Sort: Wizard by slider score) |
| Views | Cards, List (columns: In decks, Synergy, MV, Price), Combos | List, Cards (images); combos are their own tab |
| Group by | Type | Type, Tag, Mana value, Colour; Moxfield-style tags, bulk edit, drag and drop, keyboard shortcuts |
| Search box | Natural language ("sac outlets under $5") | Same since 0.52 (plain English turned into Scryfall syntax), plus Scryfall syntax |
| Budget | "Over the budget by $34" against a set budget | Build option, and since 0.52 a Deck Wizard budget with "Over the budget by $34" |
| Brackets | Label on decks and tables (2–5) | Bracket 1–5 with reasons, Game Changers, combos; PDH/Highlander power levels |
| Extra tools | — | Analysis, How to play, History, Proxies, Sources, AI Agent, Play & test (Forge win-rate tests), card scanner, collection |
| Where it runs | Browser, account-based | Desktop, Android, browser edition; offline, no account |
| Precons | 185 precons browsable with lists | Precon import |
| Start a deck | Wizard: describe it ("Esper control B3 $150"), strategies with EDHREC counts, coverage, win plan, pace, table presence, bracket, budget tiers, mana base, Game Changers, Universes Beyond filter | Same since 0.55 on the Build screen (no Universes Beyond filter yet; no per-bracket share of the commander's decks), plus requests, AI help and a tuning pass by the Deck Wizard |

## Play (the table)

| | Manafold | Commander Lab |
|---|---|---|
| Table | 3D, in the browser | 3D since 0.53 (three.js), with a 2D option |
| Rules engine | Manafold's own | Forge 2.0.16 running hidden (installed automatically on first game) |
| Opponents | Bots fill seats | Forge AI, playing saved decks or freshly generated ones you can open afterwards |
| Multiplayer | Lobby links over Manafold's servers, friends list, voice chat | Link / QR to the host's computer, no server: same Wi-Fi works, and since 0.53 the internet works too when the host's router allows UPnP (port opened automatically); otherwise forward the port. No friends list or voice |
| Undo | Yes | Yes (Forge's undo) |
| Who can host | Anyone in a browser | The desktop app (Forge needs Java); phones join |
| Draft | Commander Draft (beta) | — |
| Deck testing | — | AI-vs-AI test games with win rates (deck → Play & test) |
