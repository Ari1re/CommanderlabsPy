// App-wide state: the current route (URL hash), app status, settings
// (theme, currency, deck generation engine), toasts and the card sheet.
// `load()` runs once at start: reads settings and status.

import { api, runJob, waitJob, type Job } from './api';
import type { CardView, Deck, Entry, Status, UpdateInfo } from './types';
import type { Currency } from './util';
import { themeExists, themesUnlockedBy, THEMES } from './themes';

/** The theme is also kept in the WebView's own storage: it's applied the
 *  moment the app opens (no flash of the default theme), and it survives
 *  even if saving to the engine's settings failed. */
const THEME_KEY = 'commanderlab.theme';
function savedTheme(): string | null {
  try {
    return localStorage.getItem(THEME_KEY);
  } catch {
    return null;
  }
}

export type Route =
  | { page: 'library' }
  | { page: 'deck'; name: string; tab: string }
  | { page: 'build' }
  | { page: 'game' }
  | { page: 'play' }
  | { page: 'collection' }
  | { page: 'settings' };

/**
 * Read the route from the URL hash: #/deck/<name>/<tab>, #/build, #/game,
 * #/settings, else the library. The tab is the last segment, so deck names
 * with "/" still work (everything between is the name).
 */
function parseHash(): Route {
  const raw = decodeURIComponent(location.hash.replace(/^#\/?/, ''));
  const [page, ...rest] = raw.split('/');
  if (page === 'deck' && rest.length) {
    const tab = rest.length > 1 ? rest[rest.length - 1] : 'cards';
    const name = rest.length > 1 ? rest.slice(0, -1).join('/') : rest[0];
    return { page: 'deck', name, tab };
  }
  if (page === 'build') return { page: 'build' };
  if (page === 'game') return { page: 'game' };
  if (page === 'play') return { page: 'play' };
  if (page === 'collection') return { page: 'collection' };
  if (page === 'settings') return { page: 'settings' };
  return { page: 'library' };
}

/**
 * Navigate by setting the hash. The hashchange listener updates
 * `app.route`, so the back button and links behave the same way.
 */
export function go(route: Route) {
  let hash = '#/';
  if (route.page === 'deck') hash = `#/deck/${encodeURIComponent(route.name)}/${route.tab}`;
  else if (route.page !== 'library') hash = `#/${route.page}`;
  if (location.hash !== hash) location.hash = hash;
}

export interface Toast {
  id: number;
  text: string;
  kind: 'info' | 'error' | 'success';
}

/**
 * A deck being generated. Kept app-wide (not in the Build screen) so the
 * build keeps going, and its progress stays visible, on every other tab.
 */
export interface BuildRun {
  job: Job;
  /** "Kefka, Court Mage" or "a Canadian Highlander deck". */
  title: string;
  /** The commander's art for the building panel, if there is one. */
  art: string | null;
  status: 'running' | 'done' | 'error';
  /** The saved deck's name once it's done. */
  deck?: string;
  error?: string;
}

class AppState {
  route = $state<Route>(parseHash());
  status = $state<Status | null>(null);
  toasts = $state<Toast[]>([]);
  /** dark, light, system, or a named theme (lib/themes.ts). */
  theme = $state<string>('dark');
  currency = $state<Currency>('usd');
  /** Deck generator: deep learning (default) or the original peer-based one. */
  generation = $state<'deep' | 'peer'>('deep');
  /** Card shown in the floating/side preview. */
  preview = $state<CardView | null>(null);
  /** Card opened in the detail sheet. */
  inspect = $state<CardView | null>(null);
  /** When the inspected card is in an open deck: lets the sheet change its printing. */
  inspectEntry = $state<{ deck: string; entry: Entry } | null>(null);
  /** Set by the open deck view so other components can push an updated deck. */
  deckUpdated: ((deck: Deck) => void) | null = null;
  updatingCards = $state<{ percent: number; step: string } | null>(null);
  /** A share code from a scanned QR link, waiting for the Library's Add deck dialog. */
  pendingShare = $state<string | null>(null);
  /** A "join this game" code from a scanned QR link, waiting for the Game tab. */
  pendingJoin = $state<string | null>(null);
  /** A Forge lobby address (IP:port) from a scanned commanderlab://forge link. */
  pendingForge = $state<string | null>(null);
  /** A table link (commanderlab://table/join?…) waiting for the Play page. */
  pendingTable = $state<string | null>(null);
  /** A brief for the AI Agent tab (from the Deck Wizard's goals). */
  pendingAgentBrief = $state<string | null>(null);
  /** A collection sync code from a scanned QR link, waiting for the Collection tab. */
  pendingSync = $state<string | null>(null);
  /** Latest release info from GitHub (null until checked). */
  update = $state<UpdateInfo | null>(null);
  /** The update dialog is open. */
  updateOpen = $state(false);
  /** Why the last update check failed, if it did. */
  updateError = $state<string | null>(null);
  /** The deck generation in progress (or just finished), shown on every tab. */
  build = $state<BuildRun | null>(null);
  private toastId = 0;

  /**
   * Start generating a deck. Runs here rather than in the Build screen so
   * leaving the screen doesn't lose it; the progress bar at the top of every
   * other tab shows it and leads back.
   */
  async startBuild(args: Record<string, unknown>, title: string, art: string | null) {
    const job: Job = { id: 0, kind: 'generate', subject: String(args.commander ?? ''), status: 'running', percent: 0, step: 'Starting', detail: '', log: [], result: null, error: null };
    this.build = { job, title, art, status: 'running' };
    try {
      const res = await runJob<{ name: string }>('generate', args, (j) => this.trackBuild(j), 800);
      this.finishBuild(res.name);
    } catch (err) {
      this.failBuild(err);
    }
  }

  /**
   * After a reload (browser edition: the server kept running), pick up a
   * deck generation that's still going.
   */
  async resumeBuild() {
    if (this.build) return;
    try {
      const jobs = await api<Job[]>('jobs');
      const job = jobs.find((j) => j.kind === 'generate' && j.status === 'running');
      if (!job) return;
      this.build = { job, title: job.subject || 'a deck', art: null, status: 'running' };
      const res = await waitJob<{ name: string }>(job.id, (j) => this.trackBuild(j), 800);
      this.finishBuild(res.name);
    } catch (err) {
      if (this.build?.status === 'running') this.failBuild(err);
    }
  }

  private trackBuild(job: Job) {
    if (this.build) this.build = { ...this.build, job };
  }

  private finishBuild(name: string) {
    if (this.route.page === 'build') {
      // Watching it: open the new deck right away.
      this.build = null;
      this.toast(`Built ${name}.`, 'success');
      go({ page: 'deck', name, tab: 'cards' });
    } else if (this.build) {
      // Elsewhere: don't pull them off what they're doing. The bar at the top
      // turns into "Deck ready" and opens it when tapped.
      this.build = { ...this.build, status: 'done', deck: name, job: { ...this.build.job, percent: 100 } };
      this.toast(`${name} is ready. Tap the bar at the top to open it.`, 'success', 6000);
    }
  }

  private failBuild(err: unknown) {
    const error = (err as Error)?.message ?? String(err);
    if (this.build) this.build = { ...this.build, status: 'error', error };
    if (this.route.page !== 'build') this.toast(`The deck build failed: ${error}`, 'error', 7000);
  }

  /** Open what the build bar points at: the finished deck, or the Build screen. */
  openBuild() {
    const b = this.build;
    if (b?.status === 'done' && b.deck) {
      this.build = null;
      go({ page: 'deck', name: b.deck, tab: 'cards' });
    } else {
      go({ page: 'build' });
    }
  }

  /** Check GitHub for a newer build. Quiet unless `force` (Settings). */
  async checkUpdate(force = false, loud = force) {
    try {
      this.update = await api<UpdateInfo>('update_check', { force });
      this.updateError = null;
      return this.update;
    } catch (err) {
      this.updateError = err instanceof Error ? err.message : String(err);
      if (loud) this.error(err);
      return null;
    }
  }

  constructor() {
    window.addEventListener('hashchange', () => (this.route = parseHash()));
    const local = savedTheme();
    if (local) {
      this.theme = local;
      this.applyTheme();
    }
  }

  /** Hidden themes this player has unlocked (Settings → Theme shows them). */
  unlockedThemes = $state<string[]>([]);

  /** Unlock any hidden theme these deck names earn ("Jesus" in a deck
   *  name unlocks the Jesus theme), once, with a note saying where it is. */
  async checkHiddenThemes(deckNames: string[]) {
    const fresh = themesUnlockedBy(deckNames).filter((id) => !this.unlockedThemes.includes(id));
    if (!fresh.length) return;
    this.unlockedThemes = [...this.unlockedThemes, ...fresh];
    try {
      await this.saveSetting('unlocked_themes', this.unlockedThemes);
    } catch {
      /* stays unlocked for this session */
    }
    const names = fresh.map((id) => THEMES.find((t) => t.id === id)?.label ?? id).join(', ');
    this.toast(`Hidden theme unlocked: ${names}. Find it in Settings → Theme.`, 'success', 8000);
  }

  /** Pick a theme: shown at once, kept on this device and in settings. */
  async setTheme(theme: string) {
    this.theme = theme;
    this.applyTheme();
    try {
      localStorage.setItem(THEME_KEY, theme);
    } catch {
      /* storage blocked: settings still keep it */
    }
    try {
      await this.saveSetting('theme', theme);
    } catch (err) {
      this.toast(`The theme is set on this device, but saving it to settings failed: ${(err as Error)?.message ?? err}`, 'error', 7000);
    }
  }

  async load() {
    try {
      const settings = await api<Record<string, any>>('settings_get');
      const local = savedTheme();
      if (settings.theme) {
        this.theme = settings.theme;
        try {
          localStorage.setItem(THEME_KEY, settings.theme);
        } catch {
          /* fine */
        }
      } else if (local) {
        // Settings lost the theme (an earlier save failed): put it back.
        this.saveSetting('theme', local).catch(() => undefined);
      }
      if (Array.isArray(settings.unlocked_themes)) this.unlockedThemes = settings.unlocked_themes;
      if (settings.currency) this.currency = settings.currency;
      if (settings.generation === 'peer') this.generation = 'peer';
    } catch {
      /* first run */
    }
    this.applyTheme();
    await this.refreshStatus();
    this.resumeBuild();
    // Decks named before the theme existed unlock it too.
    api<{ name: string }[]>('list_decks')
      .then((decks) => this.checkHiddenThemes(decks.map((d) => d.name)))
      .catch(() => undefined);
  }

  async refreshStatus() {
    try {
      this.status = await api<Status>('status');
    } catch (err) {
      this.toast(String((err as Error).message), 'error');
    }
  }

  applyTheme() {
    if (this.theme !== 'system' && this.theme !== 'dark' && this.theme !== 'light' && themeExists(this.theme)) {
      document.documentElement.dataset.theme = this.theme;
      return;
    }
    const dark =
      this.theme === 'dark' ||
      (this.theme !== 'light' && window.matchMedia('(prefers-color-scheme: dark)').matches);
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  }

  async saveSetting(key: string, value: unknown) {
    await api('settings_set', { settings: { [key]: value } });
  }

  toast(text: string, kind: Toast['kind'] = 'info', ms = 4200) {
    const id = ++this.toastId;
    this.toasts = [...this.toasts, { id, text, kind }];
    setTimeout(() => (this.toasts = this.toasts.filter((t) => t.id !== id)), ms);
  }

  open(card: CardView, ctx?: { deck: string; entry: Entry }) {
    this.inspect = card;
    this.inspectEntry = ctx ?? null;
  }

  close() {
    this.inspect = null;
    this.inspectEntry = null;
  }

  error(err: unknown) {
    this.toast((err as Error)?.message ?? String(err), 'error', 7000);
  }
}

export const app = new AppState();
