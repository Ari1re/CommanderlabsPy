// Plain-English card search (Manafold's "sac outlets under $5"). Turns a
// phrase into Scryfall syntax for the Search tab, and into a test on a card
// for the deck's own filter box. Anything already written in Scryfall
// syntax (has `:`, `<`, `>` or `=`) is left alone.

import type { CardView } from './types';

export interface PlainQuery {
  /** Scryfall query to send. */
  scryfall: string;
  /** True when at least one phrase was understood (the box shows "Searching for …"). */
  understood: boolean;
  /** Test a card the deck already has. */
  test: (card: CardView | null, tags?: string[]) => boolean;
}

const STOP = new Set(
  'a an and any all the of for with that which cards card me some find show give i want need my good best cheap to in on or by is are'.split(' '),
);

type Test = (c: CardView) => boolean;

interface Rule {
  re: RegExp;
  sf: (m: RegExpMatchArray) => string;
  test: (m: RegExpMatchArray) => Test;
}

const text = (c: CardView) => `${c.type_line}\n${c.oracle_text}`.toLowerCase();
const role = (r: string): Test => (c) => !!(c.roles as unknown as Record<string, boolean>)?.[r];
const money = (s: string) => parseFloat(s.replace(/[$,]/g, ''));

const RULES: Rule[] = [
  // Price
  { re: /\b(?:under|below|less than|cheaper than|at most|max)\s*\$\s*(\d+(?:\.\d+)?)|\b(?:under|below|less than|cheaper than)\s*(\d+(?:\.\d+)?)\s*(?:dollars|bucks|usd)\b/, sf: (m) => `usd<${m[1] ?? m[2]}`, test: (m) => (c) => (c.price_usd ?? Infinity) < money(m[1] ?? m[2]) },
  { re: /\b(?:over|above|more than|at least)\s*\$\s*(\d+(?:\.\d+)?)/, sf: (m) => `usd>${m[1]}`, test: (m) => (c) => (c.price_usd ?? 0) > money(m[1]) },
  // Mana value
  { re: /\b(\d+)\s*(?:mana|mv|cmc)?\s*or (?:less|lower|fewer|under)\b|\b(?:under|at most)\s*(\d+)\s*(?:mana|mv|cmc)\b|\b(?:mv|cmc)\s*(\d+)\s*or less\b/, sf: (m) => `mv<=${m[1] ?? m[2] ?? m[3]}`, test: (m) => (c) => c.cmc <= +(m[1] ?? m[2] ?? m[3]) },
  { re: /\b(\d+)\s*(?:mana|mv|cmc)?\s*or (?:more|higher|greater)\b/, sf: (m) => `mv>=${m[1]}`, test: (m) => (c) => c.cmc >= +m[1] },
  { re: /\b(\d+)[-\s]?drops?\b|\b(?:costs?|mana value|mv|cmc)\s*(?:of\s*)?(\d+)\b/, sf: (m) => `mv=${m[1] ?? m[2]}`, test: (m) => (c) => c.cmc === +(m[1] ?? m[2]) },
  // Roles (Scryfall Tagger oracle tags)
  { re: /\bsac(?:rifice)? outlets?\b/, sf: () => 'otag:sacrifice-outlet', test: () => (c) => /sacrifice (a|an|another) [^:]*:/.test(text(c)) },
  { re: /\bmana rocks?\b/, sf: () => 'otag:mana-rock', test: () => (c) => c.type_line.includes('Artifact') && role('ramp')(c) },
  { re: /\bmana dorks?\b/, sf: () => 'otag:mana-dork', test: () => (c) => c.type_line.includes('Creature') && role('ramp')(c) },
  { re: /\bramp\b/, sf: () => 'otag:ramp', test: () => role('ramp') },
  { re: /\b(?:card draw|draw(?:ing)?|card advantage)\b/, sf: () => 'otag:card-draw', test: () => role('draw') },
  { re: /\b(?:board ?wipes?|wraths?|sweepers?|mass removal)\b/, sf: () => 'otag:sweeper', test: () => role('wipe') },
  { re: /\b(?:spot )?removal\b|\bkill spells?\b/, sf: () => 'otag:removal', test: () => role('removal') },
  { re: /\bcounter ?spells?\b|\bcounters? magic\b/, sf: () => 'otag:counterspell', test: () => role('counter') },
  { re: /\btutors?\b/, sf: () => 'otag:tutor', test: () => role('tutor') },
  { re: /\brecursion\b|\breanimat\w*/, sf: () => 'otag:recursion', test: () => role('recursion') },
  { re: /\bprotection\b|\bprotect\w*/, sf: () => 'otag:protects-permanent', test: () => role('protection') },
  { re: /\btokens?(?: makers?| generators?)?\b/, sf: () => 'o:"create" o:token', test: () => (c) => /create[^.]*token/.test(text(c)) },
  { re: /\blife ?gain\b|\bgain life\b/, sf: () => 'otag:lifegain', test: () => (c) => /gain[s]? \d* ?life|gain life/.test(text(c)) },
  { re: /\bgame changers?\b/, sf: () => 'is:gamechanger', test: () => (c) => c.game_changer },
  { re: /\binstant[- ]speed\b|\bflash\b/, sf: () => '(t:instant or kw:flash)', test: () => (c) => c.type_line.includes('Instant') || /\bflash\b/.test(text(c)) },
  { re: /\blegendary\b|\blegends?\b/, sf: () => 't:legendary', test: () => (c) => c.type_line.includes('Legendary') },
  // Card types
  ...(['creature', 'artifact', 'enchantment', 'instant', 'sorcery', 'land', 'planeswalker', 'battle'] as const).map(
    (t): Rule => ({
      re: new RegExp(`\\b${t === 'sorcery' ? 'sorcer(?:y|ies)' : `${t}s?`}\\b`),
      sf: () => `t:${t}`,
      test: () => (c) => c.type_line.toLowerCase().includes(t),
    }),
  ),
  // Colours
  ...(
    [
      ['white', 'w'],
      ['blue', 'u'],
      ['black', 'b'],
      ['red', 'r'],
      ['green', 'g'],
    ] as const
  ).map(
    ([word, c]): Rule => ({ re: new RegExp(`\\b${word}\\b`), sf: () => `c:${c}`, test: () => (card) => card.color_identity.toLowerCase().includes(c) }),
  ),
  { re: /\bcolou?rless\b/, sf: () => 'c:c', test: () => (c) => c.color_identity === '' },
];

/** Has Scryfall syntax already. */
export function isSyntax(q: string) {
  return /[:<>=]/.test(q);
}

export function plainQuery(input: string): PlainQuery {
  let q = ` ${input.toLowerCase().trim()} `;
  const parts: string[] = [];
  const tests: Test[] = [];
  for (const rule of RULES) {
    const m = q.match(rule.re);
    if (!m) continue;
    parts.push(rule.sf(m));
    tests.push(rule.test(m));
    q = q.replace(m[0], ' ');
  }
  const understood = parts.length > 0;
  // What's left: creature types, keywords, names ("elves", "flying").
  const words = q
    .split(/[^a-z0-9'+/-]+/)
    .filter((w) => w && !STOP.has(w) && !/^\$?\d+$/.test(w));
  for (const w of words) {
    const one = w.replace(/(ves)$/, 'f').replace(/(ies)$/, 'y').replace(/([^s])s$/, '$1');
    parts.push(`(t:${one} or o:${JSON.stringify(w)} or name:${JSON.stringify(w)})`);
    tests.push((c) => {
      const hay = `${c.name}\n${c.type_line}\n${c.oracle_text}`.toLowerCase();
      return hay.includes(one) || hay.includes(w);
    });
  }
  return {
    scryfall: parts.join(' '),
    understood,
    test: (card, tags = []) => {
      if (!card) return false;
      if (!understood && words.length) {
        // Plain name/tag filter, as before.
        const hay = `${card.name} ${card.type_line} ${tags.join(' ')}`.toLowerCase();
        return hay.includes(input.trim().toLowerCase());
      }
      return tests.every((t) => t(card));
    },
  };
}
