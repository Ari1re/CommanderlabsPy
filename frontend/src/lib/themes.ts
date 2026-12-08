// App themes: Dark/Light (and Match system), Vaporwave, the ten Ravnica
// guilds, and more from across Magic: the five basic lands and the Eldrazi,
// the Tarkir clans, the Strixhaven colleges, the New Capenna families, and
// Phyrexia and Mirrodin. The colours live in app.css under [data-theme='<id>']; this list
// drives the Settings gallery (name, group, preview swatch, mana pair).

export type ThemeGroup = 'Basics' | 'Styles' | 'Guilds' | 'Lands' | 'Clans' | 'Colleges' | 'Families' | 'Planes';

/** Gallery sections, in order, with a line about each. */
export const THEME_GROUPS: { id: ThemeGroup; label: string; blurb: string }[] = [
  { id: 'Basics', label: 'Basics', blurb: 'Dark, light or your system setting' },
  { id: 'Styles', label: 'Styles', blurb: 'Just for fun' },
  { id: 'Guilds', label: 'Ravnica guilds', blurb: 'The ten two-colour guilds' },
  { id: 'Lands', label: 'Basic lands', blurb: 'One colour each, plus the colourless Eldrazi' },
  { id: 'Clans', label: 'Tarkir clans', blurb: 'The five three-colour wedges' },
  { id: 'Colleges', label: 'Strixhaven colleges', blurb: 'Five schools of magic' },
  { id: 'Families', label: 'New Capenna families', blurb: 'The five crime families (shards)' },
  { id: 'Planes', label: 'Planes', blurb: 'Worlds of the Multiverse' },
];

export interface ThemeDef {
  id: string;
  label: string;
  group: ThemeGroup;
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
  { id: 'plains', label: 'Plains', group: 'Lands', swatch: ['#f6f1e3', '#fffdf7', '#b07c14'], mana: ['W'], blurb: 'Sunlit order', font: "'Cinzel'" },
  { id: 'island', label: 'Island', group: 'Lands', swatch: ['#0b1a2a', '#13263b', '#4aa3e0'], mana: ['U'], blurb: 'Deep water, clear thought', font: "'Philosopher'" },
  { id: 'swamp', label: 'Swamp', group: 'Lands', swatch: ['#121014', '#211c24', '#a77fc2'], mana: ['B'], blurb: 'Ambition at any price', font: "'Cormorant Garamond'" },
  { id: 'mountain', label: 'Mountain', group: 'Lands', swatch: ['#1c0f0b', '#31190f', '#e0552c'], mana: ['R'], blurb: 'Fire and freedom', font: "'Uncial Antiqua'" },
  { id: 'forest', label: 'Forest', group: 'Lands', swatch: ['#0e170e', '#1a291a', '#5fae54'], mana: ['G'], blurb: 'Growth and instinct', font: "'Philosopher'" },
  { id: 'eldrazi', label: 'Eldrazi', group: 'Lands', swatch: ['#121214', '#1f1f24', '#b9b9c6'], mana: ['C'], blurb: 'Colorless hunger from beyond', font: "'Audiowide'" },
  { id: 'abzan', label: 'Abzan', group: 'Clans', swatch: ['#17130c', '#2a2216', '#d2b06a'], mana: ['W', 'B', 'G'], blurb: 'Endurance', font: "'Cinzel'" },
  { id: 'jeskai', label: 'Jeskai', group: 'Clans', swatch: ['#0f1622', '#1d2a3d', '#e0a040'], mana: ['U', 'R', 'W'], blurb: 'Cunning', font: "'Philosopher'" },
  { id: 'sultai', label: 'Sultai', group: 'Clans', swatch: ['#0a1614', '#142a26', '#3fb08a'], mana: ['B', 'G', 'U'], blurb: 'Ruthlessness', font: "'Cormorant Garamond'" },
  { id: 'mardu', label: 'Mardu', group: 'Clans', swatch: ['#1a0e0e', '#2e1818', '#d44a3a'], mana: ['R', 'W', 'B'], blurb: 'Speed', font: "'Oswald'" },
  { id: 'temur', label: 'Temur', group: 'Clans', swatch: ['#0e1719', '#1a2a2e', '#6ec0d8'], mana: ['G', 'U', 'R'], blurb: 'Savagery', font: "'Uncial Antiqua'" },
  { id: 'lorehold', label: 'Lorehold', group: 'Colleges', swatch: ['#1d140e', '#33241a', '#e0a050'], mana: ['R', 'W'], blurb: 'History, made loud', font: "'Cinzel Decorative'" },
  { id: 'prismari', label: 'Prismari', group: 'Colleges', swatch: ['#160f1d', '#2a1c33', '#f06a3a'], mana: ['U', 'R'], blurb: 'Elemental art', font: "'Righteous'" },
  { id: 'quandrix', label: 'Quandrix', group: 'Colleges', swatch: ['#0a1716', '#12302c', '#4fd0a8'], mana: ['G', 'U'], blurb: 'Nature by numbers', font: "'Audiowide'" },
  { id: 'silverquill', label: 'Silverquill', group: 'Colleges', swatch: ['#f3f1ee', '#ffffff', '#3a3a4a'], mana: ['W', 'B'], blurb: 'Words with an edge', font: "'Cormorant Garamond'" },
  { id: 'witherbloom', label: 'Witherbloom', group: 'Colleges', swatch: ['#12140c', '#22261a', '#a6c84a'], mana: ['B', 'G'], blurb: 'Life and decay', font: "'Grenze Gotisch'" },
  { id: 'obscura', label: 'Obscura', group: 'Families', swatch: ['#0d1120', '#1a2138', '#8ea6e0'], mana: ['W', 'U', 'B'], blurb: 'Secrets for sale', font: "'Cinzel'" },
  { id: 'maestros', label: 'Maestros', group: 'Families', swatch: ['#150c14', '#2a1628', '#c25478'], mana: ['U', 'B', 'R'], blurb: 'Art of the kill', font: "'Cormorant Garamond'" },
  { id: 'riveteers', label: 'Riveteers', group: 'Families', swatch: ['#15120e', '#29231a', '#d88a3a'], mana: ['B', 'R', 'G'], blurb: 'Built tough', font: "'Oswald'" },
  { id: 'cabaretti', label: 'Cabaretti', group: 'Families', swatch: ['#1a0f14', '#301a24', '#e86a9a'], mana: ['R', 'G', 'W'], blurb: 'The party never ends', font: "'Righteous'" },
  { id: 'brokers', label: 'Brokers', group: 'Families', swatch: ['#eef5f0', '#ffffff', '#2f8a5a'], mana: ['G', 'W', 'U'], blurb: 'Every deal in writing', font: "'Philosopher'" },
  { id: 'phyrexia', label: 'Phyrexia', group: 'Planes', swatch: ['#efeceb', '#faf8f7', '#a8202a'], mana: ['B'], blurb: 'All will be one', font: "'Grenze Gotisch'" },
  { id: 'mirrodin', label: 'Mirrodin', group: 'Planes', swatch: ['#111417', '#1f252b', '#9fb6c6'], mana: ['C'], blurb: 'A world of metal', font: "'Audiowide'" },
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
