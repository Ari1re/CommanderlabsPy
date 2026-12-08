<!--
Find a commander the way Manafold's wizard does: describe the deck in a
few words ("Esper control B3 $150") or browse popular and new commanders.
The colours, theme, bracket and budget in the words are read out and passed
up (`onread`) so the Build screen can fill them in; matching commanders
come from Scryfall (most played first).
-->
<script lang="ts">
  import { api } from '../lib/api';
  import type { CardView } from '../lib/types';
  import { parseBrief, type Brief } from '../lib/brief';

  let { format = 'commander', onpick, onread }: { format?: string; onpick: (card: CardView) => void; onread?: (brief: Brief) => void } = $props();

  interface Hit {
    name: string;
    image: string;
    card: CardView | null;
  }

  let text = $state('');
  let list = $state<'popular' | 'new' | 'search'>('popular');
  let hits = $state<Hit[]>([]);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let brief = $derived(parseBrief(text));
  const legal = $derived(format === 'brawl' ? 'f:brawl game:arena' : format === 'pdh' ? 'f:paupercommander' : 'f:commander');

  async function load(q: string, order: string) {
    busy = true;
    error = null;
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

  function browse(which: 'popular' | 'new') {
    list = which;
    const base = format === 'pdh' ? `is:commander ${legal}` : `is:commander ${legal} -is:digital`;
    load(base, which === 'new' ? 'released' : 'edhrec');
  }

  let timer: ReturnType<typeof setTimeout> | undefined;
  function typed() {
    clearTimeout(timer);
    timer = setTimeout(() => {
      onread?.(brief);
      if (!text.trim()) return browse(list === 'search' ? 'popular' : list);
      list = 'search';
      load(`is:commander ${legal} ${brief.query}`.trim(), 'edhrec');
    }, 450);
  }

  $effect(() => {
    void format;
    browse('popular');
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
    <button aria-pressed={list === 'new'} onclick={() => { text = ''; browse('new'); }}>Newest</button>
    {#if list === 'search'}<button aria-pressed="true">Matches</button>{/if}
  </div>
  {#if error}<p class="small error">{error}</p>{/if}
  <div class="grid" class:busy>
    {#each hits as h (h.name)}
      <button class="pick" onclick={() => h.card && onpick(h.card)} title={h.name}>
        <img src={h.image} alt={h.name} loading="lazy" />
        <span class="small">{h.name}</span>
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
