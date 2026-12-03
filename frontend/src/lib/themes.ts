// App themes: Dark/Light (and Match system), Vaporwave and the ten Ravnica
// guilds. The colours live in app.css under [data-theme='<id>']; this list
// drives the Settings gallery (name, group, preview swatch, mana pair).

export interface ThemeDef {
  id: string;
  label: string;
  group: 'Basics' | 'Styles' | 'Guilds';
  /** Preview: background, panel, accent. */
  swatch: [string, string, string];
  /** Guild colours, shown as mana symbols. */
  mana?: string[];
  blurb?: string;
  /** The theme's display font, to preview its name in. */
  font?: string;
  /** Hidden until unlocked (see `HIDDEN_THEME_UNLOCKS`). */
  hidden?: boolean;
}

export const THEMES: ThemeDef[] = [
  { id: 'dark', label: 'Dark', group: 'Basics', swatch: ['#1a1622', '#2c2638', '#c9a45c'] },
  { id: 'light', label: 'Light', group: 'Basics', swatch: ['#f2f0f6', '#ffffff', '#9a7426'] },
  { id: 'system', label: 'Match system', group: 'Basics', swatch: ['#1a1622', '#f2f0f6', '#c9a45c'] },
  { id: 'vaporwave', label: 'Vaporwave', group: 'Styles', swatch: ['#1a0b2e', '#ff6ad5', '#7df9ff'], blurb: 'Neon pink and cyan on a sunset grid', font: "'Righteous'" },
  { id: 'jesus', label: 'Jesus', group: 'Styles', swatch: ['#ead2ba', '#fbf4ea', '#e0901c'], blurb: 'A hidden theme, unlocked by a deck named for Him', font: "'Cinzel'", hidden: true },
  { id: 'azorius', label: 'Azorius', group: 'Guilds', swatch: ['#eef2f8', '#ffffff', '#2a5fb0'], mana: ['W', 'U'], blurb: 'Law and order', font: "'Cinzel'" },
  { id: 'dimir', label: 'Dimir', group: 'Guilds', swatch: ['#0c1018', '#1b2232', '#4f86c6'], mana: ['U', 'B'], blurb: 'Secrets and shadows', font: "'Cormorant Garamond'" },
  { id: 'rakdos', label: 'Rakdos', group: 'Guilds', swatch: ['#1a0c0e', '#331618', '#d6402b'], mana: ['B', 'R'], blurb: 'The show must go on', font: "'Pirata One'" },
  { id: 'gruul', label: 'Gruul', group: 'Guilds', swatch: ['#18120c', '#2e2218', '#d8642c'], mana: ['R', 'G'], blurb: 'Wild and untamed', font: "'Uncial Antiqua'" },
  { id: 'selesnya', label: 'Selesnya', group: 'Guilds', swatch: ['#f1f4ea', '#fffdf6', '#3f8a4a'], mana: ['G', 'W'], blurb: 'Many voices, one', font: "'Philosopher'" },
  { id: 'orzhov', label: 'Orzhov', group: 'Guilds', swatch: ['#141317', '#28262e', '#d9c27a'], mana: ['W', 'B'], blurb: 'Gold and obligation', font: "'Cinzel Decorative'" },
  { id: 'izzet', label: 'Izzet', group: 'Guilds', swatch: ['#0f1420', '#212b40', '#e2603a'], mana: ['U', 'R'], blurb: 'Mad science', font: "'Audiowide'" },
  { id: 'golgari', label: 'Golgari', group: 'Guilds', swatch: ['#12140e', '#252a1c', '#8fae4a'], mana: ['B', 'G'], blurb: 'Rot and regrowth', font: "'Grenze Gotisch'" },
  { id: 'boros', label: 'Boros', group: 'Guilds', swatch: ['#1c1210', '#35211c', '#e8b84a'], mana: ['R', 'W'], blurb: 'Charge!', font: "'Oswald'" },
  { id: 'simic', label: 'Simic', group: 'Guilds', swatch: ['#0b1718', '#182d30', '#3fb59a'], mana: ['G', 'U'], blurb: 'Adapt and evolve', font: "'Quicksand'" },
];

export function themeExists(id: string) {
  return THEMES.some((t) => t.id === id);
}

/** Hidden themes and what unlocks them: a deck whose name matches. Once
 *  unlocked a theme stays unlocked (kept in settings as `unlocked_themes`). */
export const HIDDEN_THEME_UNLOCKS: { id: string; deckName: RegExp }[] = [{ id: 'jesus', deckName: /jesus/i }];

/** The hidden themes that `deckNames` unlock. */
export function themesUnlockedBy(deckNames: string[]): string[] {
  return HIDDEN_THEME_UNLOCKS.filter((u) => deckNames.some((n) => u.deckName.test(n))).map((u) => u.id);
}
