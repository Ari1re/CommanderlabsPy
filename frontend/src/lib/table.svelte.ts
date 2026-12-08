// The game table (core/src/table.rs): Commander games played in the app with
// Forge as the rules engine. This device is either the host (runs the game,
// talks to the engine) or a guest at a friend's table (talks to the host over
// the network with the lan_* commands). Both see the same "seat view".

import { api } from './api';

export interface TCard {
  id: number;
  hidden?: boolean;
  name?: string;
  faceDown?: boolean;
  realName?: string;
  set?: string;
  type?: string;
  cost?: string;
  text?: string;
  power?: number;
  toughness?: number;
  loyalty?: string;
  tapped?: boolean;
  sick?: boolean;
  token?: boolean;
  commander?: boolean;
  damage?: number;
  attacking?: boolean;
  blocking?: boolean;
  back?: boolean;
  controller?: number;
  owner?: number;
  attachedTo?: number;
  counters?: Record<string, number>;
}

export interface TPlayer {
  id: number;
  name: string;
  ai: boolean;
  life: number;
  poison: number;
  lost: boolean;
  priority: boolean;
  handCount: number;
  libraryCount: number;
  landsPlayed: number;
  mana: Record<string, number>;
  commanderDamage: { from: number; name: string; damage: number }[];
  battlefield: TCard[];
  hand: TCard[];
  graveyard: TCard[];
  exile: TCard[];
  command: TCard[];
}

export interface TStackItem {
  id: number;
  text: string;
  ability: boolean;
  trigger: boolean;
  source?: TCard;
  player?: number;
  targetCards: number[];
  targetPlayers: number[];
}

export interface TPrompt {
  seq: number;
  message: string;
  card?: number;
  ok: string | null;
  cancel: string | null;
  selectable?: number[];
  min?: number;
  max?: number;
  targets?: number[];
  chosen?: number[];
  actionable?: number[];
}

export interface TGame {
  turn: number;
  phase: string | null;
  active: number | null;
  me: number | null;
  gameOver: boolean;
  players: TPlayer[];
  stack: TStackItem[];
  combat: { attacker: number; defender?: number; defenderIsPlayer?: boolean; blockers: number[] }[];
  prompt: TPrompt;
  log: string[];
  messages: string[];
  over?: { winner: string | null; draw: boolean; turns: number };
}

export interface TOption {
  label: string;
  card?: TCard;
  player?: number;
  entity?: number;
}

export interface TAsk {
  id: number;
  kind: 'choose' | 'order' | 'confirm' | 'assign' | 'input';
  message: string;
  min?: number;
  max?: number;
  options?: TOption[];
  card?: TCard;
  source?: TCard;
  amount?: number;
  atLeastOne?: boolean;
  default?: number;
  initial?: string;
  numeric?: boolean;
  revealed?: TCard[];
  top?: string;
}

export interface TSeat {
  name: string;
  kind: 'host' | 'ai' | 'guest' | 'open';
  deck: string | null;
  commander: string | null;
  ready: boolean;
}

export interface TableView {
  version: number;
  phase: 'lobby' | 'starting' | 'playing' | 'over' | 'error';
  seat: number | null;
  seats: TSeat[];
  game: TGame | null;
  asks: TAsk[];
  notes: string[];
  result: { winner: string | null; draw: boolean; turns: number } | null;
  error: string | null;
  online?: { link: string; web?: string; web_qr?: string | null; addresses: string[]; port: number; qr: string | null };
  closed?: boolean;
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const DEVICE_KEY = 'commanderlab.device-id';

function deviceId() {
  try {
    let id = localStorage.getItem(DEVICE_KEY);
    if (!id) {
      id = Array.from(crypto.getRandomValues(new Uint8Array(8)), (b) => b.toString(16).padStart(2, '0')).join('');
      localStorage.setItem(DEVICE_KEY, id);
    }
    return id;
  } catch {
    return 'guest';
  }
}

/** Table links look like commanderlab://table/join?h=…&p=…&t=… */
export function isTableLink(text: string) {
  return /table\/join\?/.test(text) && /[?&]t=/.test(text);
}

class TableStore {
  /** host: runs the game here; guest: at a friend's table in the app; web: in a browser from a link. */
  role = $state<'host' | 'guest' | 'web' | null>(null);
  view = $state<TableView | null>(null);
  error = $state<string | null>(null);
  /** Card images by name, filled as cards appear. */
  images = $state<Record<string, string>>({});
  private gen = 0;
  private guest = { addr: '', token: '', id: deviceId() };
  private asked = new Set<string>();

  /** Pick up a table this device is already hosting (after a page reload). */
  async resume() {
    if (this.role) return;
    try {
      const v = await api<TableView | null>('table_view', { since: 0 });
      if (v) {
        this.role = 'host';
        this.set(v);
        this.loop(++this.gen);
      }
    } catch {
      /* none */
    }
  }

  async create(deck: string, opponents: { kind: 'ai' | 'open'; deck?: string }[]) {
    this.error = null;
    const v = await api<TableView>('table_new', { deck, opponents });
    this.role = 'host';
    this.set(v);
    this.loop(++this.gen);
  }

  async join(link: string, name: string, deck: string) {
    this.error = null;
    const { addr, token } = await api<{ addr: string; token: string }>('lan_join', { link });
    const d = await api<{ deck: string; commander: string | null; dck: string }>('table_deck', { deck });
    this.guest = { addr, token, id: deviceId() };
    await api('lan_send', { ...this.guest, guest: this.guest.id, msg: { type: 'join', name, ...d } });
    this.role = 'guest';
    this.loop(++this.gen);
  }

  /** A browser that opened the table's link (guest.html): talks to the host directly. */
  async joinWeb(token: string, name: string, decklist: string) {
    this.error = null;
    this.guest = { addr: '', token, id: deviceId() };
    await this.webSend({ type: 'join', name, decklist });
    this.role = 'web';
    this.loop(++this.gen);
  }

  private webUrl(path: string, extra = '') {
    return `${path}?t=${encodeURIComponent(this.guest.token)}&g=${encodeURIComponent(this.guest.id)}${extra}`;
  }

  private async webSend(msg: Record<string, unknown>) {
    const r = await fetch(this.webUrl('/cl/msg'), { method: 'POST', body: JSON.stringify(msg) });
    if (!r.ok) throw new Error((await r.json().catch(() => ({})))?.error ?? `The table answered ${r.status}`);
  }

  async leave() {
    const role = this.role;
    this.gen++;
    this.role = null;
    this.view = null;
    try {
      if (role === 'host') await api('table_close');
      else if (role === 'guest') await this.guestSend({ type: 'leave' });
      else if (role === 'web') await this.webSend({ type: 'leave' });
    } catch {
      /* gone already */
    }
  }

  private set(v: TableView) {
    this.view = v;
    if (v.game) this.wantImages(v.game);
  }

  private async loop(gen: number) {
    let since = this.view?.version ?? 0;
    let failures = 0;
    while (gen === this.gen) {
      try {
        let v: TableView | null;
        if (this.role === 'host') {
          v = await api<TableView | null>('table_view', { since, wait: 12000 });
        } else if (this.role === 'web') {
          const res = await fetch(this.webUrl('/cl/state', `&since=${since}`));
          const r = (await res.json()) as { version: number; state: TableView | null; closed?: boolean; error?: string };
          if (!res.ok) throw new Error(r.error ?? `The table answered ${res.status}`);
          v = r.state ? { ...r.state, version: r.version } : null;
          if (r.closed) {
            this.error = 'The host closed the table.';
            this.role = null;
            this.view = null;
            return;
          }
        } else {
          const r = await api<{ version: number; state: TableView | null; closed?: boolean }>('lan_fetch', {
            ...this.guest,
            guest: this.guest.id,
            since,
          });
          v = r.state ? { ...r.state, version: r.version } : null;
          if (r.closed) {
            this.error = 'The host closed the table.';
            this.role = null;
            this.view = null;
            return;
          }
        }
        if (gen !== this.gen) return;
        failures = 0;
        if (!v) {
          if (this.role === 'host') {
            this.role = null;
            this.view = null;
            return;
          }
          await sleep(500);
          continue;
        }
        if (v.version !== since) {
          since = v.version;
          this.set(v);
        }
      } catch (err) {
        failures++;
        this.error = failures > 3 ? `Lost the table: ${(err as Error).message}` : null;
        await sleep(Math.min(5000, 500 * failures));
      }
    }
  }

  private guestSend(msg: Record<string, unknown>) {
    if (this.role === 'web') return this.webSend(msg);
    return api('lan_send', { ...this.guest, guest: this.guest.id, msg });
  }

  /** A click: "ok", "cancel", "card", "player", "stack", "undo", "concede", "alpha". */
  async act(kind: string, id?: number) {
    try {
      if (this.role === 'host') await api('table_act', { kind, id });
      else await this.guestSend({ type: 'act', kind, id });
    } catch (err) {
      this.error = (err as Error).message;
    }
  }

  async reply(id: number, value: unknown) {
    if (this.view) this.view = { ...this.view, asks: this.view.asks.filter((a) => a.id !== id) };
    try {
      if (this.role === 'host') await api('table_reply', { id, value });
      else await this.guestSend({ type: 'reply', id, value });
    } catch (err) {
      this.error = (err as Error).message;
    }
  }

  async stops(own: string[], others: string[]) {
    if (this.role === 'host') await api('table_stops', { own, others });
    else await this.guestSend({ type: 'stops', own, others });
  }

  private async wantImages(g: TGame) {
    const names = new Set<string>();
    const add = (c?: TCard) => {
      if (c?.name && !c.hidden && !c.faceDown && !(c.name in this.images) && !this.asked.has(c.name)) names.add(c.name);
    };
    for (const p of g.players) for (const z of [p.battlefield, p.hand, p.graveyard, p.exile, p.command]) z.forEach(add);
    g.stack.forEach((s) => add(s.source));
    if (!names.size || this.role === 'guest') {
      // Guests look images up in their own card data too.
      if (!names.size) return;
    }
    const list = [...names];
    list.forEach((n) => this.asked.add(n));
    if (this.role === 'web') {
      // In a browser there's no card database: Scryfall serves images by name.
      const found: Record<string, string> = {};
      for (const n of list) found[n] = `https://api.scryfall.com/cards/named?exact=${encodeURIComponent(n)}&format=image&version=normal`;
      this.images = { ...this.images, ...found };
      return;
    }
    try {
      const found = await api<Record<string, string>>('card_images', { names: list });
      this.images = { ...this.images, ...found };
    } catch {
      /* text cards then */
    }
  }
}

export const table = new TableStore();

export const PHASES: { id: string; short: string; label: string }[] = [
  { id: 'UNTAP', short: 'Unt', label: 'Untap' },
  { id: 'UPKEEP', short: 'Upk', label: 'Upkeep' },
  { id: 'DRAW', short: 'Drw', label: 'Draw' },
  { id: 'MAIN1', short: 'M1', label: 'Main 1' },
  { id: 'COMBAT_BEGIN', short: 'BC', label: 'Beginning of combat' },
  { id: 'COMBAT_DECLARE_ATTACKERS', short: 'Atk', label: 'Attackers' },
  { id: 'COMBAT_DECLARE_BLOCKERS', short: 'Blk', label: 'Blockers' },
  { id: 'COMBAT_FIRST_STRIKE_DAMAGE', short: 'FS', label: 'First strike damage' },
  { id: 'COMBAT_DAMAGE', short: 'Dmg', label: 'Combat damage' },
  { id: 'COMBAT_END', short: 'EC', label: 'End of combat' },
  { id: 'MAIN2', short: 'M2', label: 'Main 2' },
  { id: 'END_OF_TURN', short: 'End', label: 'End step' },
  { id: 'CLEANUP', short: 'Cln', label: 'Cleanup' },
];
