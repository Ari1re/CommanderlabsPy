// Deck Wizard state (Manafold-style goal sliders), shared by the wizard
// panel and the Cards tab (which shows "+73 syn" badges and sorts by the
// wizard score). One result per deck, kept for the session; slider
// positions are remembered per deck.

import { runJob } from './api';

export interface WizardWeights {
  synergy: number;
  theme: number;
  ramp: number;
  draw: number;
  removal: number;
  wipes: number;
}

export interface WizardScore {
  name: string;
  score: number;
  synergy: number | null;
  inclusion: number | null;
}

export interface WizardRole {
  role: 'ramp' | 'draw' | 'removal' | 'wipes';
  label: string;
  current: number;
  target: number;
  after: number;
}

export interface WizardSwap {
  cut: string;
  add: string;
  cut_score: number;
  add_score: number;
  add_synergy: number | null;
  price_change: number;
  reason: string;
}

export interface WizardResult {
  weights: WizardWeights;
  scores: WizardScore[];
  roles: WizardRole[];
  swaps: WizardSwap[];
  /** Best cards to add for these sliders (not already a swap). */
  suggestions: WizardScore[];
  price_before: number;
  price_after: number;
  budget: number | null;
  deck_score_before: number;
  deck_score_after: number;
  notes: string[];
  cards: Record<string, any>;
  styles: string[];
  bracket: number;
}

export const DEFAULT_WEIGHTS: WizardWeights = { synergy: 50, theme: 50, ramp: 50, draw: 50, removal: 50, wipes: 50 };

const KEY = (deck: string) => `wizard:${deck}`;

export function loadSettings(deck: string): { weights: WizardWeights; budget: number | null; bracket: number | null } {
  try {
    const raw = localStorage.getItem(KEY(deck));
    if (raw) {
      const v = JSON.parse(raw);
      return { weights: { ...DEFAULT_WEIGHTS, ...(v.weights ?? {}) }, budget: v.budget ?? null, bracket: v.bracket ?? null };
    }
  } catch {
    /* storage unavailable */
  }
  return { weights: { ...DEFAULT_WEIGHTS }, budget: null, bracket: null };
}

export function saveSettings(deck: string, s: { weights: WizardWeights; budget: number | null; bracket: number | null }) {
  try {
    localStorage.setItem(KEY(deck), JSON.stringify(s));
  } catch {
    /* storage unavailable */
  }
}

class WizardStore {
  results = $state<Record<string, WizardResult>>({});
  running = $state<Record<string, string>>({});
  errors = $state<Record<string, string>>({});

  /** Card name (lowercase) → score, for one deck. */
  scoresFor(deck: string): Map<string, WizardScore> {
    const r = this.results[deck];
    return new Map((r?.scores ?? []).map((s) => [s.name.toLowerCase(), s]));
  }

  async run(deck: string, opts?: { weights?: WizardWeights; budget?: number | null; bracket?: number | null }) {
    const s = { ...loadSettings(deck), ...(opts ?? {}) };
    saveSettings(deck, s);
    this.running = { ...this.running, [deck]: 'Starting' };
    const { [deck]: _, ...rest } = this.errors;
    this.errors = rest;
    try {
      const res = await runJob<WizardResult>(
        'wizard',
        { name: deck, weights: s.weights, budget: s.budget ?? undefined, bracket: s.bracket ?? undefined, max_swaps: 12 },
        (j) => (this.running = { ...this.running, [deck]: j.step || 'Working' }),
      );
      this.results = { ...this.results, [deck]: res };
      return res;
    } catch (err) {
      this.errors = { ...this.errors, [deck]: (err as Error).message };
      throw err;
    } finally {
      const { [deck]: _r, ...left } = this.running;
      this.running = left;
    }
  }

  forget(deck: string) {
    const { [deck]: _, ...rest } = this.results;
    this.results = rest;
  }
}

export const wizard = new WizardStore();
