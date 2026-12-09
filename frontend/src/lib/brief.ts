// A short deck brief ("Esper control B3 $150"), Manafold-style: colours
// (words, guild/shard/wedge names), bracket (B1–B5), budget ($150) and the
// words left over (theme or name), turned into a Scryfall commander search.

export interface Brief {
  /** Colour identity letters, e.g. "WUB" ("C" for colourless). */
  colors: string;
  /** A guild, shard or wedge name was typed: exactly those colours. */
  exact: boolean;
  bracket: number | null;
  budget: number | null;
  /** Leftover words: a theme or a name. */
  words: string;
  /** Scryfall terms for the commander search. */
  query: string;
  /** What was understood, for "Reading this as …". */
  read: string[];
}

const NAMED: Record<string, string> = {
  azorius: 'WU', dimir: 'UB', rakdos: 'BR', gruul: 'RG', selesnya: 'GW',
  orzhov: 'WB', izzet: 'UR', golgari: 'BG', boros: 'RW', simic: 'GU',
  bant: 'GWU', esper: 'WUB', grixis: 'UBR', jund: 'BRG', naya: 'RGW',
  abzan: 'WBG', jeskai: 'URW', sultai: 'BGU', mardu: 'RWB', temur: 'GUR',
  'five color': 'WUBRG', 'five-color': 'WUBRG', '5c': 'WUBRG', rainbow: 'WUBRG',
};
const WORD: Record<string, string> = { white: 'W', blue: 'U', black: 'B', red: 'R', green: 'G' };
const ORDER = 'WUBRG';

/** Play styles that don't show on the commander's card: kept as the theme only. */
const STYLE_ONLY = new Set(['control', 'combo', 'aggro', 'midrange', 'politic', 'group hug', 'value', 'tempo', 'cedh', 'casual', 'fun']);
/** Themes that do show on the card: what to look for in its rules text. */
const HINTS: Record<string, string> = {
  token: '(o:token or o:create)',
  voltron: '(o:equip or o:equipped or o:aura or o:enchanted or o:"double strike" or o:"commander damage")',
  stax: '(o:"can\'t" or o:"don\'t untap" or o:"costs {1} more")',
  equipment: '(o:equip or o:equipped)',
  aura: '(o:aura or o:enchanted)',
  wheel: 'o:"discard their hand"',
  mill: 'o:mill',
  storm: '(o:storm or o:"instant or sorcery")',
  sacrifice: 'o:sacrifice',
  treasure: 'o:treasure',
  dragons: 't:dragon',
  artifact: 'o:artifact',
  enchantment: 'o:enchantment',
  counter: 'o:counter',
  landfall: '(o:landfall or o:"land enters")',
  lifegain: 'o:"gain life"',
  spellslinger: '(o:instant o:sorcery)',
  aristocrat: '(o:sacrifice or o:dies)',
  reanimator: 'o:graveyard',
  graveyard: 'o:graveyard',
  blink: '(o:exile o:return)',
  clue: 'o:clue',
  dragon: 't:dragon',
  elf: 't:elf',
  zombie: 't:zombie',
  vampire: 't:vampire',
};

export function parseBrief(input: string): Brief {
  let s = ` ${input.toLowerCase()} `;
  const read: string[] = [];
  let colors = '';
  let colorless = false;
  let exact = false;

  for (const [name, c] of Object.entries(NAMED)) {
    const re = new RegExp(`\\b${name}\\b`);
    if (re.test(s)) {
      colors += c;
      exact = true;
      read.push(name.replace(/\b\w/g, (m) => m.toUpperCase()));
      s = s.replace(re, ' ');
    }
  }
  for (const [word, c] of Object.entries(WORD)) {
    const re = new RegExp(`\\b(mono[- ]?)?${word}\\b`);
    const m = s.match(re);
    if (m) {
      if (m[1]) exact = true;
      colors += c;
      read.push(word[0].toUpperCase() + word.slice(1));
      s = s.replace(re, ' ');
    }
  }
  if (/\bcolou?rless\b/.test(s)) {
    colorless = true;
    read.push('Colourless');
    s = s.replace(/\bcolou?rless\b/, ' ');
  }
  colors = [...ORDER].filter((c) => colors.includes(c)).join('');

  let bracket: number | null = null;
  const b = s.match(/\b(?:b|bracket\s*)([1-5])\b/);
  if (b) {
    bracket = +b[1];
    read.push(`Bracket ${bracket}`);
    s = s.replace(b[0], ' ');
  }
  let budget: number | null = null;
  const m = s.match(/\$\s*(\d+(?:\.\d+)?)\s*(k)?|\b(\d+(?:\.\d+)?)\s*(k)?\s*(?:dollars|bucks|usd)\b/);
  if (m) {
    budget = parseFloat(m[1] ?? m[3]) * (m[2] || m[4] ? 1000 : 1);
    read.push(`$${budget} budget`);
    s = s.replace(m[0], ' ');
  }
  const words = s.replace(/\b(commander|deck|a|an|the|with|for|and|budget|cheap)\b/g, ' ').replace(/\s+/g, ' ').trim();
  if (words) read.push(`“${words}”`);

  const parts: string[] = [];
  if (colorless) parts.push('id=c');
  else if (colors) parts.push(`id=${colors.toLowerCase()}`);
  if (words) {
    for (const w of words.split(' ')) {
      const one = w.replace(/s$/, '');
      if (STYLE_ONLY.has(one)) continue; // a play style, not something on the card
      const hint = HINTS[one];
      parts.push(hint ?? `(o:${JSON.stringify(one)} or name:${JSON.stringify(w)} or t:${JSON.stringify(one)})`);
    }
  }
  if (colorless) colors = 'C';
  return { colors, exact, bracket, budget, words, query: parts.join(' '), read };
}
