<!--
Find a commander the way Manafold's wizard does: describe the deck in a
few words ("Esper control B3 $150") or browse popular and new commanders.
The colours, theme, bracket and budget in the words are read out and passed
up (`onread`) so the Build screen can fill them in; matching commanders
come from Scryfall.

"Most played" and "Trending" come from the source that tracks decks for
the format (api popular_commanders): EDHREC for Commander, EDHREC limited
to Arena cards for Brawl, PDHREC for Pauper Commander. Scryfall's own
ranking is only a fallback: it ranks cards by EDHREC use in all decks,
not by how often they lead one.
-->
<script lang="ts">
  import { untrack } from 'svelte';
  import { api } from '../lib/api';
  import type { CardView } from '../lib/types';
  import { parseBrief, type Brief } from '../lib/brief';

  let { format = 'commander', onpick, onread }: { format?: string; onpick: (card: CardView) => void; onread?: (brief: Brief) => void } = $props();

  interface Hit {
    name: string;
    image: string;
    card: CardView | null;
    /** Partner pairs: both cards. */
    cards?: CardView[];
    decks?: number;
  }

  let text = $state('');
  let list = $state<'popular' | 'trending' | 'new' | 'search'>('popular');
  /** Where the list came from ("EDHREC · past year"), and a link. */
  let source = $state<{ label: string; url?: string } | null>(null);
  let hits = $state<Hit[]>([]);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let brief = $derived(parseBrief(text));
  // Who can lead a deck: legendary commanders, or for Pauper Commander any
  // creature printed at uncommon (Scryfall's is:commander only knows the
  // first kind).
  const leaders = $derived(
    format === 'pdh' ? 't:creature in:uncommon game:paper -t:token' : format === 'brawl' ? 'is:commander f:brawl game:arena' : 'is:commander f:commander',
  );

  async function load(q: string, order: string) {
    busy = true;
    error = null;
    source = order === 'released' ? { label: 'Scryfall · newest first' } : { label: 'Scryfall' };
    try {
      const res = await api<{ cards: Hit[] }>('scryfall_search', { q, order, dir: order === 'released' ? 'desc' : 'auto', unique: 'cards', page: 1 });
      hits = res.cards.filter((h) => h.card).slice(0, 18);
    } catch (err) {
      error = (err as Error).message;
      hits = [];
    } finally {
      busy = false;
    }
  }

  /** Most played / trending from EDHREC or PDHREC. */
  async function loadPopular(period: 'year' | 'week', filter?: { words?: string; colors?: string; exact?: boolean }) {
    busy = true;
    error = null;
    try {
      const res = await api<{ source: string; url: string; tag: string | null; commanders: { names: string[]; decks: number; cards: CardView[] }[] }>('popular_commanders', { format, period, ...(filter ?? {}) });
      hits = res.commanders.map((c) => ({
        name: c.names.join(' + '),
        image: c.cards[0]?.image_uri ?? '',
        card: c.cards[0] ?? null,
        cards: c.cards,
        decks: c.decks,
      }));
      source = { label: res.source, url: res.url };
      if (filter && !hits.length) {
        // Nothing on the list fits: search every commander's card text.
        await load(`${leaders} ${brief.query}`.trim(), 'edhrec');
        source = { label: `${res.source} had none${brief.colors ? ' in these colours' : ''}, so these are commanders whose card text fits “${brief.words}” (Scryfall)` };
      }
    } catch (err) {
      if (filter) {
        // No EDHREC theme for these words (or PDH): search card text instead.
        await load(`${leaders} ${brief.query}`.trim(), 'edhrec');
        source = { label: `Commanders whose card text fits “${brief.words}” (Scryfall)` };
        return;
      }
      // Fall back to Scryfall, and say so.
      const base = format === 'pdh' ? leaders : `${leaders} -is:digital`;
      await load(base, 'edhrec');
      source = { label: `${format === 'pdh' ? 'PDHREC' : 'EDHREC'} couldn't be reached (${(err as Error).message}). Showing Scryfall's ranking instead, which follows how often each card is played in any deck, not as a commander.` };
    } finally {
      busy = false;
    }
  }

  function browse(which: 'popular' | 'trending' | 'new') {
    list = which;
    if (which === 'new') {
      const base = format === 'pdh' ? leaders : `${leaders} -is:digital`;
      load(base, 'released');
    } else loadPopular(which === 'trending' ? 'week' : 'year');
  }

  function choose(h: Hit) {
    for (const c of h.cards?.length ? h.cards : h.card ? [h.card] : []) onpick(c);
  }

  let timer: ReturnType<typeof setTimeout> | undefined;
  function typed() {
    clearTimeout(timer);
    timer = setTimeout(() => {
      onread?.(brief);
      if (!text.trim()) return browse('popular');
      list = 'search';
      const named = !brief.words || /^[a-z' ,-]+$/i.test(brief.words);
      if (brief.words && named) {
        // A theme ("voltron", "elves") → the commanders EDHREC lists for it,
        // in the typed colours; anything else is searched as card text/name.
        loadPopular('year', { words: brief.words, colors: brief.colors, exact: brief.exact });
      } else if (brief.colors) {
        loadPopular('year', { colors: brief.colors, exact: brief.exact });
      } else {
        load(`${leaders} ${brief.query}`.trim(), 'edhrec');
      }
    }, 450);
  }

  // Reload when the format changes (only then: switching lists or searching
  // must not set this off again).
  $effect(() => {
    void format;
    untrack(() => {
      if (list === 'search' && text.trim()) return typed();
      if (list === 'trending' && format === 'pdh') list = 'popular';
      browse(list === 'search' ? 'popular' : list);
    });
  });
</script>

<div class="finder">
  <input
    class="input"
    bind:value={text}
    oninput={typed}
    placeholder="Describe it: Esper control B3 $150, or a name"
    aria-label="Search commanders by name, colours, theme, bracket or budget"
  />
  {#if text.trim() && brief.read.length}
    <p class="small muted">Reading this as: {brief.read.join(' · ')}</p>
  {/if}
  <div class="segmented small-seg" role="group" aria-label="Commander list">
    <button aria-pressed={list === 'popular'} onclick={() => { text = ''; browse('popular'); }}>Most played</button>
    {#if format !== 'pdh'}<button aria-pressed={list === 'trending'} onclick={() => { text = ''; browse('trending'); }}>Trending</button>{/if}
    <button aria-pressed={list === 'new'} onclick={() => { text = ''; browse('new'); }}>Newest</button>
    {#if list === 'search'}<button aria-pressed="true">Matches</button>{/if}
  </div>
  {#if source && !busy}
    <p class="small muted">{#if source.url}From <a href={source.url} target="_blank" rel="noreferrer">{source.label}</a>{:else}{source.label}{/if}</p>
  {/if}
  {#if error}<p class="small error">{error}</p>{/if}
  <div class="grid" class:busy>
    {#each hits as h (h.name)}
      <button class="pick" onclick={() => choose(h)} title={h.decks ? `${h.name} · ${h.decks.toLocaleString()} decks` : h.name}>
        <span class="art">
          <img src={h.image} alt={h.name} loading="lazy" />
          {#if h.cards && h.cards.length > 1}<img class="partner" src={h.cards[1].image_uri} alt="" loading="lazy" />{/if}
        </span>
        <span class="small">{h.name}</span>
        {#if h.decks}<span class="small muted num">{h.decks.toLocaleString()} decks</span>{/if}
      </button>
    {:else}
      {#if !busy}<p class="small muted">No commanders found. Try fewer words.</p>{/if}
    {/each}
  </div>
</div>

<style>
  .finder {
    display: grid;
    gap: 0.5rem;
  }
  .small-seg {
    justify-self: start;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(96px, 1fr));
    gap: 0.5rem;
    max-height: 360px;
    overflow: auto;
    transition: opacity 0.2s;
  }
  .grid.busy {
    opacity: 0.5;
  }
  .pick {
    display: grid;
    gap: 0.2rem;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    cursor: pointer;
    text-align: left;
  }
  .pick img {
    width: 100%;
    aspect-ratio: 63 / 88;
    object-fit: cover;
    border-radius: 4.75% / 3.5%;
    box-shadow: 0 4px 12px rgba(0, 0, 0, 0.35);
  }
  .art {
    position: relative;
    display: block;
  }
  .art .partner {
    position: absolute;
    width: 55%;
    right: -4px;
    bottom: -4px;
    box-shadow: 0 4px 10px rgba(0, 0, 0, 0.5);
  }
  .pick:hover img {
    outline: 2px solid var(--brass);
  }
  .pick span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .error {
    color: var(--danger, #e06c5b);
  }
</style>
