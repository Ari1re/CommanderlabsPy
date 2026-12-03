// Game tracker state: life totals, commander damage, counters, turns, the
// chess clock and the variants (Two-Headed Giant, Archenemy, Planechase,
// best-of-three). The game in progress is kept on this device
// (localStorage) so it survives closing the app; finished games are saved
// to the engine for history and stats.
//
// Joined phones (lib/lan.svelte.ts) use the same store: `remote` is set,
// every change is applied locally right away and also sent to the table's
// phone, whose state then replaces ours. Nothing is written to this device's
// own saved game while joined.

export interface CounterDef {
  id: string;
  label: string;
  /** Value at which the player loses (e.g. 10 poison). */
  lethal?: number;
  /** Highest value the counter can have (Speed stops at 4). */
  max?: number;
}

export const COUNTERS: CounterDef[] = [
  { id: 'poison', label: 'Poison', lethal: 10 },
  { id: 'tax', label: 'Commander tax' },
  { id: 'energy', label: 'Energy' },
  { id: 'experience', label: 'Experience' },
  { id: 'speed', label: 'Speed', max: 4 },
  { id: 'rad', label: 'Rad' },
  { id: 'tickets', label: 'Tickets' },
];

export const PLAYER_COLORS = ['#c9a45c', '#4f93d6', '#d0605a', '#4fa36a', '#9a76c9', '#d48a3c', '#4fb3b0', '#c96b9e'];

/** Each theme's version of the 8 player colour slots (same order: gold,
 *  blue, red, green, purple, orange, teal, pink), so a player's colour
 *  fits the theme while staying easy to tell apart. Players keep the
 *  default colour of their slot (that's what syncs between devices); each
 *  device shows its own theme's version. */
const PLAYER_PALETTES: Record<string, string[]> = {
  vaporwave: ['#ffd166', '#2ec8ff', '#ff3f6e', '#3fffa8', '#b967ff', '#ff9e4a', '#01e5d8', '#ff71ce'],
  azorius: ['#d6b45c', '#2a5fb0', '#b84a5a', '#3f8f86', '#6f6cc4', '#c8874a', '#4f9fd0', '#a466a8'],
  dimir: ['#b9a86a', '#4f86c6', '#a6474f', '#3f8a72', '#7a5fb0', '#b0723e', '#3fa0a8', '#9a5a8a'],
  rakdos: ['#e0a83a', '#5a7fc0', '#d6402b', '#5a9a4a', '#8e3fa8', '#e2702c', '#3f9c96', '#c8386e'],
  gruul: ['#d8b04a', '#4f86b0', '#d8402c', '#5fa83c', '#8a5fa0', '#e07a2c', '#4a9a8a', '#b85a6a'],
  selesnya: ['#d4b24a', '#4f88c0', '#c0584a', '#3f8a4a', '#8a6ab8', '#d08a3a', '#3fa89a', '#c06a90'],
  orzhov: ['#d9c27a', '#6a86b8', '#b04a4a', '#5a9070', '#8a72b0', '#c09050', '#5a9a9a', '#b07090'],
  izzet: ['#e8b84a', '#3f7fe0', '#e2603a', '#4aa060', '#9a5fd0', '#f08a2a', '#2ab0c8', '#d85a9a'],
  golgari: ['#c4a64a', '#4a7a9a', '#a84a3a', '#8fae4a', '#7a5a9a', '#b8783a', '#4a9a7a', '#9a5a7a'],
  boros: ['#e8b84a', '#4f7fc0', '#d0442c', '#5a9a4a', '#9a5fb0', '#e8782c', '#3fa0a0', '#c8506a'],
  simic: ['#c9b04a', '#3f86c8', '#c8584a', '#3fb59a', '#7a6ac8', '#d08a3a', '#2ac0c0', '#b86aa0'],
  jesus: ['#f5a524', '#3f6f9e', '#a8452f', '#5f8a4a', '#7a5a8e', '#e07a2c', '#3f8f8a', '#c25a6e'],
};

/** Which slot a stored colour is (the nearest default colour, so colours
 *  from older versions or other devices still map). */
function colorSlot(hex: string) {
  const exact = PLAYER_COLORS.indexOf(hex);
  if (exact >= 0) return exact;
  const rgb = (h: string) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
  if (!/^#[0-9a-f]{6}$/i.test(hex)) return -1;
  const [r, g, b] = rgb(hex);
  let best = -1;
  let dist = Infinity;
  PLAYER_COLORS.forEach((c, i) => {
    const [r2, g2, b2] = rgb(c);
    const d = (r - r2) ** 2 + (g - g2) ** 2 + (b - b2) ** 2;
    if (d < dist) [best, dist] = [i, d];
  });
  return best;
}

/** A player's colour as shown in the current theme. */
export function themedColor(hex: string | undefined | null, theme: string): string {
  if (!hex) return 'var(--brass)';
  const palette = PLAYER_PALETTES[theme];
  const slot = palette ? colorSlot(hex) : -1;
  return slot >= 0 ? palette![slot] : hex;
}
export const MAX_PLAYERS = 8;
export const MANA_COLORS = ['W', 'U', 'B', 'R', 'G', 'C'] as const;
export const CMD_LETHAL = 21;

/** Magic game modes the tracker supports: starting life, commander damage
 *  (null = no commander damage) and the usual player count. */
export interface GameMode {
  id: string;
  label: string;
  life: number;
  cmd: number | null;
  players: number;
  hint: string;
  /** Two-Headed Giant: seats pair up and share life and poison. */
  teams?: boolean;
}

export const GAME_MODES: GameMode[] = [
  { id: 'commander', label: 'Commander', life: 40, cmd: 21, players: 4, hint: '40 life, 21 commander damage.' },
  { id: 'pdh', label: 'Pauper Commander', life: 30, cmd: 16, players: 4, hint: '30 life, 16 commander damage.' },
  { id: 'pdh1v1', label: 'PDH one-on-one', life: 25, cmd: 21, players: 2, hint: 'Pauper Commander duel: 25 life, 21 commander damage.' },
  { id: '2hg', label: 'Two-Headed Giant', life: 30, cmd: null, players: 4, teams: true, hint: 'Two teams of two. Each team shares 30 life and loses at 15 poison. Teammates sit on the same side.' },
  { id: 'canlander', label: 'Canadian Highlander', life: 20, cmd: null, players: 2, hint: '20 life, one-on-one, no commander.' },
  { id: 'brawl', label: 'Brawl', life: 25, cmd: null, players: 2, hint: '25 life, no commander damage.' },
  { id: 'oathbreaker', label: 'Oathbreaker', life: 20, cmd: null, players: 4, hint: '20 life, no commander damage.' },
  { id: 'constructed', label: '60-card', life: 20, cmd: null, players: 2, hint: 'Standard, Modern, Pauper and other 60-card formats: 20 life.' },
];

/**
 * Look up a game mode by id. Unknown ids (old saves) fall back to the first,
 * four-player Commander.
 */
export function gameMode(id: string | undefined): GameMode {
  return GAME_MODES.find((m) => m.id === id) ?? GAME_MODES[0];
}

/** Commander damage that knocks a player out in this game (null = none). */
export function cmdLethalOf(s: Pick<GameState, 'cmdLethal'> | null | undefined): number | null {
  return s?.cmdLethal === undefined ? CMD_LETHAL : s.cmdLethal;
}
/** Poison that knocks a player (or a Two-Headed Giant team) out. */
export function poisonLethalOf(s: Pick<GameState, 'teams'> | null | undefined): number {
  return s?.teams ? 15 : 10;
}
export const LOW_LIFE = 10;

/** A plane, phenomenon or scheme card (Planechase / Archenemy). */
export interface VariantCard {
  name: string;
  type_line: string;
  oracle_text: string;
  image_uri: string;
}

export interface Player {
  id: number;
  name: string;
  color: string;
  life: number;
  partner: boolean;
  image: string;
  deck: string | null;
  counters: Record<string, number>;
  /** Commander damage received, keyed `${fromPlayerId}:${0|1}` (1 = partner). */
  cmd: Record<string, number>;
  custom: { name: string; value: number }[];
  /** Chess clock time left, ms. */
  clockMs?: number;
  /** Player conceded or was knocked out manually. */
  conceded?: boolean;
  /** Panel rotation chosen by this player (degrees); unset = follow the layout. */
  rotation?: Rotation | null;
  /** The Ring tempts you: how many times (0–4; ring-bearer abilities). */
  ring?: number;
  /** When they were knocked out: 1 = first out. */
  outAt?: { order: number; turn: number; reason: string } | null;
  /** Time spent on their own turns, and how many turns they've had. */
  turnMs?: number;
  turnsTaken?: number;
  /** Joined phone controlling this seat (table link), if any. */
  device?: string | null;
}

export type Rotation = 0 | 90 | 180 | 270;
/** How panels face: `table` = top row faces across, `sides` = outer columns face
 *  the long edges, `facing` = everything faces the phone's owner. */
export type Layout = 'table' | 'sides' | 'facing';
export const LAYOUTS: { id: Layout; label: string; hint: string }[] = [
  { id: 'table', label: 'Across', hint: 'Top row faces the players across the table' },
  { id: 'sides', label: 'Sides', hint: 'Left and right columns face the long edges, like Mythic Tools' },
  { id: 'facing', label: 'All me', hint: 'Every panel faces you' },
];

export interface LogEntry {
  at: number;
  player: number;
  text: string;
  life: number;
}

/** Planechase: the planar deck (card names in order), the plane you're on
 *  and the die. */
export interface Planar {
  order: string[];
  index: number;
  current: VariantCard | null;
  rollsThisTurn: number;
  lastRoll: 'planeswalk' | 'chaos' | 'blank' | null;
}

/** Archenemy: who it is, the scheme deck and schemes in play. */
export interface Archenemy {
  player: number;
  order: string[];
  index: number;
  current: VariantCard | null;
  ongoing: VariantCard[];
}

/** Best-of-three: wins so far per player id, and which game this is. */
export interface Match {
  id: number;
  bestOf: number;
  game: number;
  wins: Record<number, number>;
  draws: number;
}

export interface GameState {
  players: Player[];
  startLife: number;
  startedAt: number;
  monarch: number | null;
  initiative: number | null;
  blessing: number[];
  dayNight: 'day' | 'night' | null;
  tableMode: boolean;
  /** Game mode id (see GAME_MODES); older saves are Commander. */
  mode?: string;
  /** Commander damage that loses the game; null when the mode has none. */
  cmdLethal?: number | null;
  /** Panel orientation preset; older saves fall back to tableMode. */
  layout?: Layout;
  cmdLowersLife: boolean;
  lowLifeFx: boolean;
  firstPlayer: number | null;
  /** Turn tracking. */
  turns: boolean;
  active: number | null;
  turn: number;
  /** When the active player's turn began (turn-length stats). */
  turnStartedAt?: number;
  /** Chess clock: minutes per player, 0 = off. */
  clockMinutes: number;
  /** Blitz: seconds added to a player's clock when they pass the turn. */
  clockIncrement?: number;
  clockRunning: boolean;
  log: LogEntry[];
  mana: Record<string, number>;
  /** Spells cast this turn (resets each turn). */
  storm?: number;
  /** Two-Headed Giant: seats 0+1 and 2+3 are teams. */
  teams?: boolean;
  planar?: Planar | null;
  archenemy?: Archenemy | null;
  match?: Match | null;
  /** Victory screen already shown for this finish (so undo doesn't loop it). */
  victoryShown?: boolean;
  /** Table link: last action applied per joined phone (they wait for it). */
  acks?: Record<string, number>;
  /** Table link: the finished game, sent to joined phones as the table ends. */
  ended?: GameRecord | null;
}

export interface GameRecord {
  date: number;
  mode?: string;
  minutes: number;
  turns: number;
  winner: string | null;
  players: {
    name: string;
    deck: string | null;
    life: number;
    won: boolean;
    /** Seat in turn order, 1 = went first. */
    seat?: number;
    /** 1 = first knocked out; unset = still in at the end. */
    outOrder?: number | null;
    cmdDealt?: number;
    turnMs?: number;
    turnsTaken?: number;
  }[];
  /** Best-of-three this game belonged to. */
  match?: { id: number; game: number } | null;
  variants?: string[];
}

const KEY = 'commanderlab.game.v2';
const MAX_UNDO = 200;
const MAX_LOG = 600;

/** Fun, short knock-out lines, picked at random. */
const KO_LINES = [
  'K.O.!',
  'Off to the graveyard.',
  'Exiled from the table.',
  'Better luck next game.',
  'That one hurt.',
  'Returned to the sideboard.',
  'Gone, like a sorcery.',
  'Took one for the team.',
  'Should have kept a mulligan.',
  'Summoning sick of this game.',
];

/**
 * The saved game from localStorage, or null (none, unreadable, or storage
 * blocked).
 */
function load(): GameState | null {
  try {
    const raw = localStorage.getItem(KEY);
    return raw ? (JSON.parse(raw) as GameState) : null;
  } catch {
    return null;
  }
}

/**
 * A fresh seat: default name and colour, starting life, no counters or
 * commander damage.
 */
export function newPlayer(id: number, startLife: number): Player {
  return {
    id,
    name: `Player ${id + 1}`,
    color: PLAYER_COLORS[id % PLAYER_COLORS.length],
    life: startLife,
    partner: false,
    image: '',
    deck: null,
    counters: {},
    cmd: {},
    custom: [],
  };
}

/**
 * Why a player has lost, or null if still in: conceded, 0 life, 10 poison
 * (15 for a Two-Headed Giant team), lethal commander damage from any one
 * commander, or (with the chess clock) out of time.
 */
export function isOut(p: Player, clockOn = false, cmdLethal: number | null = CMD_LETHAL, poisonLethal = 10): string | null {
  if (p.conceded) return 'Conceded';
  if (p.life <= 0) return 'Out of life';
  if ((p.counters.poison ?? 0) >= poisonLethal) return `${poisonLethal} poison`;
  if (cmdLethal != null) for (const v of Object.values(p.cmd)) if (v >= cmdLethal) return `${cmdLethal} commander damage`;
  if (clockOn && (p.clockMs ?? 1) <= 0) return 'Out of time';
  return null;
}

/** `isOut` with the game's own rules filled in. */
export function outReason(s: GameState, p: Player): string | null {
  return isOut(p, s.clockMinutes > 0, cmdLethalOf(s), poisonLethalOf(s));
}

/** Two-Headed Giant team of a seat: [0,1] or [2,3]; just the seat otherwise. */
export function teamOf(s: GameState, id: number): number[] {
  if (!s.teams) return [id];
  const i = s.players.findIndex((p) => p.id === id);
  const base = i < 2 ? 0 : 2;
  return s.players.slice(base, base + 2).map((p) => p.id);
}

/** Seats in clockwise order: top row left→right, then bottom row right→left. */
export function seatOrder(players: Player[]): number[] {
  const top = Math.floor(players.length / 2);
  return [...players.slice(0, top), ...players.slice(top).reverse()].map((p) => p.id);
}

/**
 * The seating layout. Saves from before layouts existed only had
 * `tableMode`.
 */
export function layoutOf(s: Pick<GameState, 'layout' | 'tableMode'>): Layout {
  return s.layout ?? (s.tableMode ? 'table' : 'facing');
}

/** Whether the screen is wider than tall (phone held long ways). */
export const screen = $state({ wide: typeof window !== 'undefined' && window.innerWidth > window.innerHeight });
if (typeof window !== 'undefined') {
  /** Re-measure on resize and rotation. */
  const update = () => (screen.wide = window.innerWidth > window.innerHeight);
  window.addEventListener('resize', update);
  window.addEventListener('orientationchange', update);
}

/** Rotation the layout gives the player at `index` (players fill the top row first).
 *  `sides` faces the screen's long edges: the left and right columns on a tall
 *  screen, the top and bottom rows on a wide one (phone held long ways). */
export function layoutRotation(layout: Layout, index: number, count: number, wide = screen.wide): Rotation {
  if (layout === 'facing' || count < 2) return 0;
  const top = Math.floor(count / 2);
  const inTop = index < top;
  if (layout === 'table' || (layout === 'sides' && wide)) return inTop ? 180 : 0;
  const rowLen = inTop ? top : count - top;
  const col = inTop ? index : index - top;
  if (rowLen >= 2 && col === 0) return 90;
  if (rowLen >= 2 && col === rowLen - 1) return 270;
  return inTop ? 180 : 0;
}

/** The rotation a player's panel is drawn at: their own choice, else the
 *  layout's. A joined phone is held by one player, so everything faces them. */
export function panelRotation(s: GameState, id: number): Rotation {
  if (game.remote) return 0;
  const i = s.players.findIndex((p) => p.id === id);
  const p = s.players[i];
  if (!p) return 0;
  return p.rotation ?? layoutRotation(layoutOf(s), i, s.players.length);
}

/** Chess clock text, "m:ss", rounded up so 0:00 only shows at zero. */
export function fmtClock(ms: number) {
  const s = Math.max(0, Math.ceil(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/** A shuffled copy (Fisher–Yates). */
export function shuffled<T>(list: T[]): T[] {
  const a = [...list];
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
}

/** Planar die faces: one planeswalk, one chaos, four blanks. */
export function rollPlanarDie(): Planar['lastRoll'] {
  const face = Math.floor(Math.random() * 6);
  return face === 0 ? 'planeswalk' : face === 1 ? 'chaos' : 'blank';
}

/** Plane and scheme cards, loaded from the card data once per session. */
export const variantDecks: Record<string, VariantCard[]> = {};

type Setup = Pick<GameState, 'players' | 'startLife' | 'tableMode' | 'layout' | 'mode' | 'cmdLethal' | 'cmdLowersLife' | 'lowLifeFx' | 'turns' | 'clockMinutes'> &
  Partial<Pick<GameState, 'clockIncrement' | 'teams' | 'planar' | 'archenemy' | 'match'>>;

/** Store methods a joined phone may ask the table to run (table link). */
export const REMOTE_METHODS = [
  'changeLife', 'setLife', 'changeCounter', 'setCounter', 'changeCmd', 'addCustom', 'changeCustom', 'setCustom',
  'removeCustom', 'setDesignation', 'toggleBlessing', 'setDayNight', 'setImage', 'concede', 'startTurns', 'nextTurn',
  'toggleClock', 'changeMana', 'clearMana', 'setRing', 'changeStorm', 'setFirst', 'planarRoll', 'planeswalk',
  'schemeNext', 'schemeAbandon',
] as const;
export type RemoteMethod = (typeof REMOTE_METHODS)[number];

class GameStore {
  state = $state<GameState | null>(load());
  private history: string[] = [];
  canUndo = $state(false);
  /** Brief "+3 / −2" shown on a player's panel after changes. */
  deltas = $state<Record<number, { value: number; at: number }>>({});
  playing = $state(false);
  /** Commander-damage mode: whose commander is dealing damage. */
  cmdFrom = $state<{ player: number; partner: 0 | 1 } | null>(null);
  /** Token being dragged onto a player. */
  dragging = $state<{ kind: 'monarch' | 'initiative'; x: number; y: number } | null>(null);
  /** The latest knock-out, for the K.O. animation on that panel. */
  ko = $state<{ id: number; text: string; at: number } | null>(null);
  /** Someone just won: the victory screen shows them (null = draw). */
  victory = $state<{ winner: number | null; at: number } | null>(null);
  /** Joined to another phone's table: sends each change there. */
  remote: ((method: RemoteMethod, args: unknown[]) => void) | null = null;
  /** Table link host: called after every change so joined phones see it. */
  onChange: (() => void) | null = null;
  private applyingLocal = false;
  private victorySeen = false;
  private lastTick = 0;

  /** On a joined phone, send the change to the table (and show it here at
   *  once). Returns true when the caller should stop. */
  private forward(method: RemoteMethod, args: unknown[]): boolean {
    if (!this.remote || this.applyingLocal) return false;
    this.remote(method, args);
    this.applyingLocal = true;
    try {
      (this as any)[method](...args);
    } finally {
      this.applyingLocal = false;
    }
    return true;
  }

  /** Run a method a joined phone asked for (table host only). */
  applyRemote(method: string, args: unknown[]) {
    if (!(REMOTE_METHODS as readonly string[]).includes(method) || !Array.isArray(args)) return;
    (this as any)[method](...args);
  }

  private save() {
    this.trackOuts();
    this.onChange?.();
    if (this.remote) return; // joined: our own saved game stays as it was
    try {
      if (this.state) localStorage.setItem(KEY, JSON.stringify(this.state));
      else localStorage.removeItem(KEY);
    } catch {
      /* storage unavailable: the game still works for this session */
    }
  }

  /** Note who's been knocked out (for K.O. effects, "first out" stats) and
   *  show the victory screen when one player or team is left. */
  private trackOuts() {
    const s = this.state;
    if (!s) return;
    let order = Math.max(0, ...s.players.map((p) => p.outAt?.order ?? 0));
    for (const p of s.players) {
      const why = outReason(s, p);
      if (why && !p.outAt) {
        p.outAt = { order: ++order, turn: s.turn, reason: why };
        this.ko = { id: p.id, text: KO_LINES[Math.floor(Math.random() * KO_LINES.length)], at: Date.now() };
      } else if (!why && p.outAt) {
        p.outAt = null;
      }
    }
    const alive = s.players.filter((p) => !p.outAt);
    const teamsLeft = new Set(alive.map((p) => teamOf(s, p.id)[0]));
    if (s.players.length > 1 && teamsLeft.size <= 1) {
      if (!s.victoryShown) {
        s.victoryShown = true;
        this.victory = { winner: alive[0]?.id ?? null, at: Date.now() };
      }
    } else if (s.victoryShown) {
      s.victoryShown = false;
      this.victory = null;
    }
  }

  private snapshot() {
    if (!this.state || this.remote) return;
    this.history.push(JSON.stringify(this.state));
    if (this.history.length > MAX_UNDO) this.history.shift();
    this.canUndo = true;
  }

  undo() {
    if (this.remote) return;
    const prev = this.history.pop();
    if (prev) this.state = JSON.parse(prev);
    this.canUndo = this.history.length > 0;
    this.save();
  }

  player(id: number) {
    return this.state?.players.find((p) => p.id === id);
  }

  private log(id: number, text: string) {
    const s = this.state;
    const p = this.player(id);
    if (!s || !p) return;
    const last = s.log[0];
    // Merge rapid taps on the same player into one entry ("−1, −1" → "−2").
    const m = /^Life ([+−-]\d+)$/.exec(text);
    const lm = last && /^Life ([+−-]\d+)$/.exec(last.text);
    if (m && lm && last.player === id && Date.now() - last.at < 2500) {
      const total = parseInt(lm[1].replace('−', '-')) + parseInt(m[1].replace('−', '-'));
      last.text = `Life ${total >= 0 ? '+' : '−'}${Math.abs(total)}`;
      last.life = p.life;
      last.at = Date.now();
      return;
    }
    s.log.unshift({ at: Date.now(), player: id, text, life: p.life });
    if (s.log.length > MAX_LOG) s.log.length = MAX_LOG;
  }

  /** Replace the whole state with the table's (joined phones). */
  receive(state: GameState) {
    const wasOut = new Set(this.state?.players.filter((p) => p.outAt).map((p) => p.id) ?? []);
    const hadState = !!this.state;
    // Flash "−5" for changes made at the table (our own taps are already shown).
    const before = new Map(this.state?.players.map((p) => [p.id, p.life]) ?? []);
    this.state = state;
    if (hadState) for (const p of state.players) {
      const was = before.get(p.id);
      if (was != null && was !== p.life) this.showDelta(p.id, p.life - was);
    }
    // Same K.O. and victory effects as on the table's phone.
    const fresh = state.players.find((p) => p.outAt && !wasOut.has(p.id));
    if (fresh && hadState) this.ko = { id: fresh.id, text: KO_LINES[Math.floor(Math.random() * KO_LINES.length)], at: Date.now() };
    if (state.victoryShown && !this.victorySeen) {
      this.victorySeen = true;
      const alive = state.players.filter((p) => !p.outAt);
      this.victory = { winner: alive[0]?.id ?? null, at: Date.now() };
    } else if (!state.victoryShown) {
      this.victorySeen = false;
      this.victory = null;
    }
  }

  start(setup: Setup) {
    const clockMs = setup.clockMinutes > 0 ? setup.clockMinutes * 60000 : undefined;
    this.state = {
      ...setup,
      players: setup.players.map((p) => ({
        ...p,
        life: setup.archenemy?.player === p.id ? Math.max(40, setup.startLife) : setup.startLife,
        counters: {},
        cmd: {},
        conceded: false,
        clockMs,
        ring: 0,
        outAt: null,
        turnMs: 0,
        turnsTaken: 0,
        custom: p.custom.map((c) => ({ ...c, value: 0 })),
      })),
      startedAt: Date.now(),
      monarch: null,
      initiative: null,
      blessing: [],
      dayNight: null,
      firstPlayer: null,
      active: null,
      turn: 0,
      clockRunning: false,
      log: [],
      mana: {},
      storm: 0,
      victoryShown: false,
    };
    this.history = [];
    this.canUndo = false;
    this.deltas = {};
    this.cmdFrom = null;
    this.victory = null;
    this.ko = null;
    this.playing = true;
    this.save();
  }

  restart() {
    if (!this.state || this.remote) return;
    this.snapshot();
    const s = this.state;
    const clockMs = s.clockMinutes > 0 ? s.clockMinutes * 60000 : undefined;
    for (const p of s.players) {
      p.life = s.archenemy?.player === p.id ? Math.max(40, s.startLife) : s.startLife;
      p.counters = {};
      p.cmd = {};
      p.conceded = false;
      p.clockMs = clockMs;
      p.ring = 0;
      p.outAt = null;
      p.turnMs = 0;
      p.turnsTaken = 0;
      p.custom = p.custom.map((c) => ({ ...c, value: 0 }));
    }
    Object.assign(s, { monarch: null, initiative: null, firstPlayer: null, active: null, turn: 0, clockRunning: false, dayNight: null, storm: 0, victoryShown: false });
    s.blessing = [];
    s.log = [];
    s.mana = {};
    s.startedAt = Date.now();
    if (s.planar) this.resetPlanar(s.planar);
    if (s.archenemy) Object.assign(s.archenemy, { order: shuffled(s.archenemy.order), index: 0, current: null, ongoing: [] });
    this.deltas = {};
    this.cmdFrom = null;
    this.victory = null;
    this.save();
  }

  /** Summary of the finished game for history and stats. */
  record(winner: number | null): GameRecord | null {
    const s = this.state;
    if (!s) return null;
    // Teammates win together in Two-Headed Giant.
    const winners = winner == null ? [] : teamOf(s, winner);
    const order = seatOrder(s.players);
    const first = s.firstPlayer != null ? order.indexOf(s.firstPlayer) : 0;
    const variants = [s.teams && 'Two-Headed Giant', s.planar && 'Planechase', s.archenemy && 'Archenemy', s.clockMinutes > 0 && (s.clockIncrement ? 'Blitz' : 'Chess clock')].filter(Boolean) as string[];
    return {
      date: Date.now(),
      mode: gameMode(s.mode).label,
      minutes: Math.round((Date.now() - s.startedAt) / 60000),
      turns: s.turn,
      winner: winners.length ? winners.map((id) => this.player(id)?.name).join(' & ') : null,
      players: s.players.map((p) => ({
        name: p.name,
        deck: p.deck,
        life: p.life,
        won: winners.includes(p.id),
        seat: ((order.indexOf(p.id) - first + order.length) % order.length) + 1,
        outOrder: p.outAt?.order ?? null,
        cmdDealt: s.players.reduce((sum, o) => sum + (o.cmd[`${p.id}:0`] ?? 0) + (o.cmd[`${p.id}:1`] ?? 0), 0),
        turnMs: p.turnMs ?? 0,
        turnsTaken: p.turnsTaken ?? 0,
      })),
      match: s.match ? { id: s.match.id, game: s.match.game } : null,
      variants,
    };
  }

  /**
   * Best-of-three: count this game, then start the next one with the same
   * table (the loser of the last game picks who goes first). Returns the
   * match winner's id once someone has won enough games.
   */
  nextMatchGame(winner: number | null): number | null {
    const s = this.state;
    const m = s?.match;
    if (!s || !m) return null;
    const winners = winner == null ? [] : teamOf(s, winner);
    if (!winners.length) m.draws += 1;
    for (const id of winners) m.wins[id] = (m.wins[id] ?? 0) + 1;
    const need = Math.ceil(m.bestOf / 2);
    const champ = s.players.find((p) => (m.wins[p.id] ?? 0) >= need);
    if (champ) {
      this.save();
      return champ.id;
    }
    m.game += 1;
    this.restart();
    this.history = [];
    this.canUndo = false;
    return null;
  }

  end() {
    this.state = null;
    this.playing = false;
    this.history = [];
    this.canUndo = false;
    this.cmdFrom = null;
    this.victory = null;
    this.save();
  }

  private showDelta(id: number, by: number) {
    const now = Date.now();
    const prev = this.deltas[id];
    const value = prev && now - prev.at < 1800 ? prev.value + by : by;
    this.deltas = { ...this.deltas, [id]: { value, at: now } };
  }

  changeLife(id: number, by: number) {
    if (this.forward('changeLife', [id, by])) return;
    const s = this.state;
    const p = this.player(id);
    if (!s || !p || !by) return;
    this.snapshot();
    // Two-Headed Giant: the team's life is one total.
    for (const tid of teamOf(s, id)) {
      const t = this.player(tid)!;
      t.life += by;
      this.showDelta(tid, by);
    }
    this.log(id, `Life ${by > 0 ? '+' : '−'}${Math.abs(by)}`);
    this.save();
  }

  setLife(id: number, value: number) {
    if (this.forward('setLife', [id, value])) return;
    const s = this.state;
    const p = this.player(id);
    if (!s || !p || !Number.isFinite(value) || value === p.life) return;
    this.snapshot();
    const by = value - p.life;
    for (const tid of teamOf(s, id)) {
      this.player(tid)!.life = value;
      this.showDelta(tid, by);
    }
    this.log(id, `Life set to ${value}`);
    this.save();
  }

  changeCounter(id: number, counter: string, by: number) {
    if (this.forward('changeCounter', [id, counter, by])) return;
    const s = this.state;
    const p = this.player(id);
    if (!s || !p) return;
    const def = COUNTERS.find((c) => c.id === counter);
    const next = Math.min(def?.max ?? Infinity, Math.max(0, (p.counters[counter] ?? 0) + by));
    if (next === (p.counters[counter] ?? 0)) return;
    this.snapshot();
    // A Two-Headed Giant team shares its poison.
    const who = counter === 'poison' ? teamOf(s, id) : [id];
    for (const tid of who) this.player(tid)!.counters[counter] = next;
    this.log(id, `${def?.label ?? counter} ${by > 0 ? '+' : '−'}${Math.abs(by)} (${next})`);
    this.save();
  }

  changeCmd(id: number, from: number, partner: 0 | 1, by: number) {
    if (this.forward('changeCmd', [id, from, partner, by])) return;
    const p = this.player(id);
    const src = this.player(from);
    if (!p || !src || !this.state) return;
    const key = `${from}:${partner}`;
    const current = p.cmd[key] ?? 0;
    const next = Math.max(0, current + by);
    const applied = next - current;
    if (!applied) return;
    this.snapshot();
    p.cmd[key] = next;
    if (this.state.cmdLowersLife) {
      p.life -= applied;
      this.showDelta(id, -applied);
    }
    this.log(id, `Commander damage from ${src.name}${src.partner ? (partner ? ' (partner)' : '') : ''} ${applied > 0 ? '+' : '−'}${Math.abs(applied)} (${next})`);
    this.save();
  }

  addCustom(id: number, name: string) {
    if (this.forward('addCustom', [id, name])) return;
    const p = this.player(id);
    const clean = name.trim();
    if (!p || !clean || p.custom.some((c) => c.name.toLowerCase() === clean.toLowerCase())) return;
    this.snapshot();
    p.custom.push({ name: clean, value: 0 });
    this.save();
  }

  changeCustom(id: number, index: number, by: number) {
    if (this.forward('changeCustom', [id, index, by])) return;
    const p = this.player(id);
    const c = p?.custom[index];
    if (!c) return;
    const next = Math.max(0, c.value + by);
    if (next === c.value) return;
    this.snapshot();
    c.value = next;
    this.log(id, `${c.name} ${by > 0 ? '+' : '−'}${Math.abs(by)} (${next})`);
    this.save();
  }

  removeCustom(id: number, index: number) {
    if (this.forward('removeCustom', [id, index])) return;
    const p = this.player(id);
    if (!p) return;
    this.snapshot();
    p.custom.splice(index, 1);
    this.save();
  }

  setDesignation(kind: 'monarch' | 'initiative', id: number | null, toggle = true) {
    if (this.forward('setDesignation', [kind, id, toggle])) return;
    if (!this.state) return;
    if (!toggle && this.state[kind] === id) return;
    this.snapshot();
    this.state[kind] = toggle && this.state[kind] === id ? null : id;
    if (this.state[kind] != null) this.log(this.state[kind]!, kind === 'monarch' ? 'Became the Monarch' : 'Took the Initiative');
    this.save();
  }

  toggleBlessing(id: number) {
    if (this.forward('toggleBlessing', [id])) return;
    if (!this.state) return;
    this.snapshot();
    const b = this.state.blessing;
    this.state.blessing = b.includes(id) ? b.filter((x) => x !== id) : [...b, id];
    this.save();
  }

  /** The Ring tempts a player: level 0–4 (the ring-bearer's abilities). */
  setRing(id: number, level: number) {
    if (this.forward('setRing', [id, level])) return;
    const p = this.player(id);
    if (!p) return;
    const next = Math.max(0, Math.min(4, level));
    if (next === (p.ring ?? 0)) return;
    this.snapshot();
    p.ring = next;
    this.log(id, next ? `The Ring tempts them (${next})` : 'Ring cleared');
    this.save();
  }

  setDayNight(v: 'day' | 'night' | null) {
    if (this.forward('setDayNight', [v])) return;
    if (!this.state) return;
    this.snapshot();
    this.state.dayNight = v;
    this.save();
  }

  changeStorm(by: number) {
    if (this.forward('changeStorm', [by])) return;
    const s = this.state;
    if (!s) return;
    s.storm = Math.max(0, (s.storm ?? 0) + by);
    this.save();
  }

  setImage(id: number, image: string) {
    if (this.forward('setImage', [id, image])) return;
    const p = this.player(id);
    if (!p) return;
    p.image = image;
    this.save();
  }

  concede(id: number) {
    if (this.forward('concede', [id])) return;
    const p = this.player(id);
    if (!p) return;
    this.snapshot();
    p.conceded = !p.conceded;
    this.log(id, p.conceded ? 'Conceded' : 'Back in the game');
    if (p.conceded && this.state?.active === id) this.nextTurn();
    this.save();
  }

  // --- Table link: seats taken by joined phones -------------------------------

  /** A joined phone takes a seat (or a new one, if there's room) and brings
   *  its deck. Returns the seat's id. */
  claimSeat(device: string, seat: number | null, info: { name?: string; deck?: string | null; image?: string; partner?: boolean }) {
    const s = this.state;
    if (!s) return null;
    for (const p of s.players) if (p.device === device) p.device = null;
    let p = seat != null ? this.player(seat) : undefined;
    if (!p) {
      if (s.players.length >= MAX_PLAYERS) return null;
      const id = Math.max(-1, ...s.players.map((x) => x.id)) + 1;
      p = { ...newPlayer(id, s.startLife), clockMs: s.clockMinutes > 0 ? s.clockMinutes * 60000 : undefined, ring: 0, outAt: null, turnMs: 0, turnsTaken: 0 };
      s.players.push(p);
      p = s.players[s.players.length - 1];
    }
    p.device = device;
    if (info.name?.trim()) p.name = info.name.trim().slice(0, 40);
    if (info.deck !== undefined) p.deck = info.deck;
    if (info.image !== undefined) p.image = info.image ?? '';
    if (info.partner !== undefined) p.partner = !!info.partner;
    this.log(p.id, 'Joined from their phone');
    this.save();
    return p.id;
  }

  /** A joined phone left: its seat stays, back under the table's control. */
  releaseSeat(device: string) {
    const s = this.state;
    if (!s) return;
    for (const p of s.players) if (p.device === device) p.device = null;
    this.save();
  }

  // --- Turns and chess clock -------------------------------------------------

  /** Pick a random player still in to go first (rolled here, so a joined
   *  phone and the table agree). */
  pickFirst() {
    const s = this.state;
    if (!s) return null;
    const ps = s.players.filter((p) => !outReason(s, p));
    const chosen = ps[Math.floor(Math.random() * ps.length)]?.id ?? null;
    if (chosen != null) this.setFirst(chosen);
    return chosen;
  }

  setFirst(chosen: number) {
    if (this.forward('setFirst', [chosen])) return;
    const s = this.state;
    if (!s) return;
    s.firstPlayer = chosen;
    if (s.turns && s.turn === 0) {
      s.active = chosen;
      s.turn = 1;
      s.turnStartedAt = Date.now();
      s.clockRunning = s.clockMinutes > 0;
      this.lastTick = Date.now();
    }
    this.save();
  }

  startTurns(first: number) {
    if (this.forward('startTurns', [first])) return;
    const s = this.state;
    if (!s) return;
    this.snapshot();
    this.endTurnTiming();
    s.active = first;
    s.turn = Math.max(1, s.turn);
    s.turnStartedAt = Date.now();
    s.clockRunning = s.clockMinutes > 0;
    this.lastTick = Date.now();
    this.save();
  }

  /** Add the finished turn's length to the active player's total. */
  private endTurnTiming() {
    const s = this.state;
    const p = s?.active != null ? this.player(s.active) : undefined;
    if (!s || !p || !s.turnStartedAt) return;
    p.turnMs = (p.turnMs ?? 0) + Math.max(0, Date.now() - s.turnStartedAt);
    p.turnsTaken = (p.turnsTaken ?? 0) + 1;
  }

  nextTurn() {
    if (this.forward('nextTurn', [])) return;
    const s = this.state;
    if (!s) return;
    this.tick();
    const order = seatOrder(s.players).filter((id) => !outReason(s, this.player(id)!));
    if (!order.length) return;
    this.snapshot();
    this.endTurnTiming();
    // Blitz: the player passing the turn gets their increment.
    const passing = s.active != null ? this.player(s.active) : undefined;
    if (passing && s.clockMinutes > 0 && s.clockIncrement) passing.clockMs = (passing.clockMs ?? 0) + s.clockIncrement * 1000;
    if (s.active == null) {
      s.active = s.firstPlayer ?? order[0];
      s.turn = 1;
    } else {
      const i = order.indexOf(s.active);
      const next = order[(i + 1) % order.length];
      // A full round has passed when we come back to the first player.
      if (next === (s.firstPlayer ?? order[0]) || i === -1) s.turn += 1;
      s.active = next;
    }
    s.turnStartedAt = Date.now();
    s.storm = 0;
    if (s.planar) s.planar.rollsThisTurn = 0;
    if (s.clockMinutes > 0) s.clockRunning = true;
    this.lastTick = Date.now();
    this.save();
  }

  toggleClock() {
    if (this.forward('toggleClock', [])) return;
    const s = this.state;
    if (!s || s.clockMinutes <= 0) return;
    this.tick();
    s.clockRunning = !s.clockRunning;
    this.lastTick = Date.now();
    this.save();
  }

  /** Called every second by the table while playing (not on joined phones:
   *  the table's clock is the one that counts). */
  tick() {
    const s = this.state;
    const now = Date.now();
    if (this.remote || !s || !s.clockRunning || s.active == null || s.clockMinutes <= 0) {
      this.lastTick = now;
      return;
    }
    const p = this.player(s.active);
    if (!p) return;
    const elapsed = this.lastTick ? now - this.lastTick : 0;
    this.lastTick = now;
    p.clockMs = Math.max(0, (p.clockMs ?? s.clockMinutes * 60000) - elapsed);
    if (p.clockMs <= 0) {
      this.log(p.id, 'Ran out of time');
      s.clockRunning = false;
      this.nextTurn();
    }
  }

  // --- Mana pool --------------------------------------------------------------

  changeMana(color: string, by: number) {
    if (this.forward('changeMana', [color, by])) return;
    const s = this.state;
    if (!s) return;
    s.mana[color] = Math.max(0, (s.mana[color] ?? 0) + by);
    this.save();
  }

  clearMana() {
    if (this.forward('clearMana', [])) return;
    if (!this.state) return;
    this.state.mana = {};
    this.save();
  }

  // --- Planechase ---------------------------------------------------------------

  private resetPlanar(pl: Planar) {
    pl.order = shuffled(pl.order);
    pl.index = 0;
    pl.current = this.variantCard('planechase', pl.order[0]);
    pl.rollsThisTurn = 0;
    pl.lastRoll = null;
  }

  private variantCard(kind: string, name: string | undefined): VariantCard | null {
    if (!name) return null;
    return variantDecks[kind]?.find((c) => c.name === name) ?? { name, type_line: '', oracle_text: '', image_uri: '' };
  }

  /** Roll the planar die (the result is rolled by whoever tapped). */
  planarRoll(result: Planar['lastRoll']) {
    if (this.forward('planarRoll', [result])) return;
    const s = this.state;
    const pl = s?.planar;
    if (!s || !pl) return;
    this.snapshot();
    pl.rollsThisTurn += 1;
    pl.lastRoll = result;
    if (s.active != null) this.log(s.active, result === 'planeswalk' ? 'Rolled planeswalk' : result === 'chaos' ? 'Rolled chaos' : 'Rolled a blank');
    if (result === 'planeswalk') this.planeswalk(true);
    this.save();
  }

  /** Move to the next plane (the deck reshuffles when it runs out). */
  planeswalk(fromRoll = false) {
    if (!fromRoll && this.forward('planeswalk', [])) return;
    const pl = this.state?.planar;
    if (!pl || !pl.order.length) return;
    if (!fromRoll) this.snapshot();
    pl.index += 1;
    if (pl.index >= pl.order.length) {
      pl.order = shuffled(pl.order);
      pl.index = 0;
    }
    pl.current = this.variantCard('planechase', pl.order[pl.index]);
    this.save();
  }

  // --- Archenemy ---------------------------------------------------------------

  /** Set the next scheme in motion. Ongoing schemes stay out until abandoned. */
  schemeNext() {
    if (this.forward('schemeNext', [])) return;
    const ae = this.state?.archenemy;
    if (!ae || !ae.order.length) return;
    this.snapshot();
    if (ae.current && /ongoing/i.test(ae.current.type_line) && !ae.ongoing.some((c) => c.name === ae.current!.name)) {
      ae.ongoing = [...ae.ongoing, ae.current];
    }
    if (ae.index >= ae.order.length) {
      ae.order = shuffled(ae.order.filter((n) => !ae.ongoing.some((c) => c.name === n)));
      ae.index = 0;
    }
    ae.current = this.variantCard('archenemy', ae.order[ae.index]);
    ae.index += 1;
    this.log(ae.player, `Set ${ae.current?.name} in motion`);
    this.save();
  }

  schemeAbandon(name: string) {
    if (this.forward('schemeAbandon', [name])) return;
    const ae = this.state?.archenemy;
    if (!ae) return;
    this.snapshot();
    ae.ongoing = ae.ongoing.filter((c) => c.name !== name);
    if (ae.current?.name === name) ae.current = null;
    this.save();
  }

  // --- View settings (this device only) ---------------------------------------

  setLayout(layout: Layout) {
    if (!this.state || this.remote) return;
    this.state.layout = layout;
    this.state.tableMode = layout !== 'facing';
    // A new layout is a fresh start for everyone's orientation.
    for (const p of this.state.players) p.rotation = null;
    this.save();
  }

  /** Turn one player's panel a quarter turn clockwise (or back to the layout with null). */
  rotatePlayer(id: number, rotation?: Rotation | null) {
    const s = this.state;
    const p = this.player(id);
    if (!s || !p || this.remote) return;
    p.rotation = rotation === undefined ? (((panelRotation(s, id) + 90) % 360) as Rotation) : rotation;
    this.save();
  }

  /** Set a counter to an exact value (from the quick editor). */
  setCounter(id: number, counter: string, value: number) {
    const p = this.player(id);
    if (!p) return;
    this.changeCounter(id, counter, Math.max(0, value) - (p.counters[counter] ?? 0));
  }

  setCustom(id: number, index: number, value: number) {
    const c = this.player(id)?.custom[index];
    if (c) this.changeCustom(id, index, Math.max(0, value) - c.value);
  }

  setOption<K extends 'tableMode' | 'cmdLowersLife' | 'lowLifeFx' | 'turns'>(key: K, value: boolean) {
    if (!this.state || this.remote) return;
    this.state[key] = value;
    if (key === 'turns' && !value) {
      this.state.active = null;
      this.state.clockRunning = false;
    }
    this.save();
  }

  /** The table link host marks which joined-phone actions it has applied. */
  ack(device: string, seq: number) {
    const s = this.state;
    if (!s) return;
    s.acks = { ...(s.acks ?? {}), [device]: Math.max(seq, s.acks?.[device] ?? 0) };
  }

  /** Left a joined table: back to this device's own saved game, if any. */
  leaveRemote() {
    this.remote = null;
    this.state = load();
    this.playing = false;
    this.victory = null;
    this.victorySeen = false;
    this.ko = null;
    this.cmdFrom = null;
    this.history = [];
    this.canUndo = false;
  }

  /** Keep the table's state saved after the host changed it directly. */
  persist() {
    this.save();
  }
}

export const game = new GameStore();
