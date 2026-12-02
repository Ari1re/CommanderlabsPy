// Table link: other phones join the game on this one over the local network
// (same Wi-Fi, or this phone's hotspot). No server: the engine opens a small
// listener (core/src/lan.rs) and the QR code carries its address.
//
// Host: publishes the game state whenever it changes and applies what joined
// phones send (join requests, taps). Guest: long-polls the table's state and
// sends its taps; game.remote makes the store forward every change.

import { api } from './api';
import { game, type GameRecord, type GameState, type RemoteMethod } from './game.svelte';

const GUEST_KEY = 'commanderlab.device-id';
const NAME_KEY = 'commanderlab.player-name';

function randomId() {
  return Array.from(crypto.getRandomValues(new Uint8Array(8)), (b) => b.toString(16).padStart(2, '0')).join('');
}

/** This device's id at other tables (kept, so rejoining keeps your seat). */
function deviceId() {
  try {
    let id = localStorage.getItem(GUEST_KEY);
    if (!id) {
      id = randomId();
      localStorage.setItem(GUEST_KEY, id);
    }
    return id;
  } catch {
    return randomId();
  }
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Join codes look like commanderlab://game/join?h=…&p=…&t=… */
export function isJoinLink(text: string) {
  return /game\/join\?/.test(text) && /[?&]t=/.test(text);
}

export interface HostInfo {
  link: string;
  addrs: string[];
  port: number;
  svg: string | null;
}

export interface JoinInfo {
  name: string;
  deck: string | null;
  image: string;
  partner: boolean;
}

/** What the joined phone shows while a send hasn't been applied yet. */
const ACK_WAIT_MS = 2500;
/** Messages for guests: the log is trimmed so every update stays small. */
const GUEST_LOG = 80;

class TableLink {
  role = $state<'host' | 'guest' | null>(null);

  // --- host -------------------------------------------------------------------
  info = $state<HostInfo | null>(null);
  guests = $state<{ id: string; name: string }[]>([]);
  private version = 0;
  private lastJson = '';
  private dirty = true;
  private gen = 0;

  // --- guest ------------------------------------------------------------------
  readonly me = deviceId();
  status = $state<'idle' | 'connecting' | 'connected' | 'reconnecting' | 'closed'>('idle');
  error = $state<string | null>(null);
  /** The table's state before taking a seat (to pick one). */
  preview = $state<GameState | null>(null);
  joined = $state(false);
  /** The table ended the game: its record, to save on this phone too. */
  ended = $state<GameRecord | null>(null);
  private addr = '';
  private token = '';
  private seq = 0;
  private lastSent = 0;
  private sending: Promise<unknown> = Promise.resolve();

  get savedName() {
    try {
      return localStorage.getItem(NAME_KEY) ?? '';
    } catch {
      return '';
    }
  }

  // ===========================================================================
  // Host
  // ===========================================================================

  /** Open this table to other phones; returns the QR code to show. */
  async startHost() {
    if (this.role === 'guest') throw new Error('Leave the table you joined first.');
    const r = await api<{ info: Omit<HostInfo, 'svg'>; svg: string | null }>('lan_host_start');
    this.info = { ...r.info, svg: r.svg };
    if (this.role === 'host') return;
    this.role = 'host';
    this.dirty = true;
    game.onChange = () => (this.dirty = true);
    this.hostLoop(++this.gen);
  }

  async stopHost() {
    if (this.role !== 'host') return;
    this.role = null;
    this.gen++;
    game.onChange = null;
    this.info = null;
    this.guests = [];
    try {
      await api('lan_host_stop');
    } catch {
      /* already stopped */
    }
  }

  private async hostLoop(gen: number) {
    while (this.role === 'host' && gen === this.gen) {
      await this.hostSync();
      await sleep(250);
    }
  }

  private forGuests(s: GameState): GameState {
    return { ...s, log: s.log.slice(0, GUEST_LOG) };
  }

  private async hostSync(extra?: Partial<GameState>) {
    const args: Record<string, unknown> = {};
    if (this.dirty || extra) {
      this.dirty = false;
      if (game.state) {
        const json = JSON.stringify({ ...this.forGuests(game.state), ...extra });
        if (json !== this.lastJson) {
          this.lastJson = json;
          args.version = ++this.version;
          args.state = JSON.parse(json);
        }
      }
    }
    try {
      const r = await api<{ messages: any[]; guests: { id: string; name: string }[] }>('lan_host_sync', args);
      this.guests = r.guests;
      for (const m of r.messages) this.handle(m);
    } catch {
      /* stopped meanwhile */
    }
  }

  private handle(m: any) {
    if (!game.state || typeof m?.guest !== 'string') return;
    if (m.kind === 'join') {
      game.claimSeat(m.guest, typeof m.seat === 'number' ? m.seat : null, {
        name: typeof m.name === 'string' ? m.name : undefined,
        deck: typeof m.deck === 'string' ? m.deck : null,
        image: typeof m.image === 'string' ? m.image : '',
        partner: !!m.partner,
      });
    } else if (m.kind === 'action' && typeof m.method === 'string') {
      // Only the seat this phone holds… or the shared bits (turns, dice,
      // mana, planes): phones can tap anything a player at the table could.
      game.applyRemote(m.method, Array.isArray(m.args) ? m.args : []);
      if (typeof m.seq === 'number') game.ack(m.guest, m.seq);
      game.persist();
    } else if (m.kind === 'leave') {
      game.releaseSeat(m.guest);
    }
  }

  /** The table ended the game: send joined phones the result, then close. */
  async announceEnd(record: GameRecord | null) {
    if (this.role !== 'host') return;
    if (record && game.state) await this.hostSync({ ended: record });
    setTimeout(() => this.stopHost(), 1500);
  }

  // ===========================================================================
  // Guest
  // ===========================================================================

  /** Connect to a table from its QR code / link and load its seats. */
  async connect(link: string) {
    if (this.role === 'host') await this.stopHost();
    this.leave(false);
    this.status = 'connecting';
    this.error = null;
    try {
      const r = await api<{ addr: string; token: string }>('lan_join', { link: link.trim() });
      this.addr = r.addr;
      this.token = r.token;
      const first = await api<{ version: number; state: GameState | null }>('lan_fetch', { addr: this.addr, token: this.token, guest: this.me, since: 0 });
      this.version = first.version;
      this.preview = first.state;
      this.role = 'guest';
      this.status = 'connected';
      this.guestLoop(++this.gen);
    } catch (err) {
      this.status = 'idle';
      this.error = (err as Error).message;
      throw err;
    }
  }

  /** Take a seat (or a new one with `seat` null) with your name and deck. */
  async takeSeat(seat: number | null, info: JoinInfo) {
    if (this.role !== 'guest' || !this.preview) return;
    try {
      localStorage.setItem(NAME_KEY, info.name);
    } catch {
      /* fine */
    }
    await this.send({ kind: 'join', seat, ...info });
    game.remote = (method, args) => this.sendAction(method, args);
    game.receive(this.preview);
    this.joined = true;
  }

  private sendAction(method: RemoteMethod, args: unknown[]) {
    this.seq += 1;
    this.lastSent = Date.now();
    this.send({ kind: 'action', seq: this.seq, method, args }).catch(() => (this.status = 'reconnecting'));
  }

  /** Sends go one at a time, so the table applies taps in order. */
  private send(msg: Record<string, unknown>) {
    const next = this.sending.then(() => api('lan_send', { addr: this.addr, token: this.token, guest: this.me, msg }));
    this.sending = next.catch(() => undefined);
    return next;
  }

  private async guestLoop(gen: number) {
    let fails = 0;
    while (this.role === 'guest' && gen === this.gen) {
      try {
        const r = await api<{ version: number; state: GameState | null; closed?: boolean }>('lan_fetch', {
          addr: this.addr,
          token: this.token,
          guest: this.me,
          since: this.version,
        });
        if (gen !== this.gen) return;
        fails = 0;
        this.status = 'connected';
        if (r.closed) {
          this.status = 'closed';
          this.error = this.ended ? null : 'The table stopped sharing the game.';
          return;
        }
        if (r.version > this.version && r.state) {
          this.version = r.version;
          if (r.state.ended) this.ended = r.state.ended;
          if (!this.joined) {
            this.preview = r.state;
          } else if ((r.state.acks?.[this.me] ?? 0) >= this.seq || Date.now() - this.lastSent > ACK_WAIT_MS) {
            // Wait for the table to have applied our own taps, so the
            // numbers don't jump back for a moment.
            game.receive(r.state);
          }
        }
      } catch (err) {
        if (gen !== this.gen) return;
        fails += 1;
        this.status = 'reconnecting';
        if (fails > 20) {
          this.status = 'closed';
          this.error = (err as Error).message;
          return;
        }
        await sleep(Math.min(5000, 400 * fails));
      }
    }
  }

  /** Leave the joined table (your seat stays there, under its control). */
  leave(tell = true) {
    if (this.role !== 'guest') return;
    if (tell && this.joined) this.send({ kind: 'leave' }).catch(() => undefined);
    this.role = null;
    this.gen++;
    this.joined = false;
    this.preview = null;
    this.ended = null;
    this.status = 'idle';
    this.seq = 0;
    this.version = 0;
    if (game.remote) game.leaveRemote();
  }
}

export const link = new TableLink();
