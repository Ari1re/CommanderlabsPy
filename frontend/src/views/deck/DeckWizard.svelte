<!--
Deck Wizard: Manafold-style goal sliders for a finished deck. Move a slider
(Synergy, Theme, Ramp, Card draw, Removal, Board wipes) and the wizard
re-ranks every card and proposes swaps. It keeps what the deck was built
under: the play styles stay locked, combo pieces stay, the bracket holds
(Game Changer and fast-mana Game Changer limits, no cEDH staples below High-Power), and with a budget set
no swap goes over it. Swaps apply as one version (History can undo them).
`compact` lays it out for the narrow summary column.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { app } from '../../lib/store.svelte';
  import type { Deck } from '../../lib/types';
  import { money } from '../../lib/util';
  import Icon from '../../components/Icon.svelte';
  import { DEFAULT_WEIGHTS, loadSettings, saveSettings, wizard, type WizardWeights } from '../../lib/wizard.svelte';

  let { deck, bracket, onchange, compact = false }: { deck: Deck; bracket: number; onchange: (d: Deck) => void; compact?: boolean } = $props();

  const SLIDERS: { key: keyof WizardWeights; label: string; low: string; high: string }[] = [
    { key: 'synergy', label: 'Synergy', low: 'Staples', high: 'Commander synergy' },
    { key: 'theme', label: 'Theme', low: 'Loose', high: 'All-in on your play styles' },
    { key: 'ramp', label: 'Ramp', low: 'Few', high: 'Lots' },
    { key: 'draw', label: 'Card draw', low: 'Few', high: 'Lots' },
    { key: 'removal', label: 'Removal', low: 'Few', high: 'Lots' },
    { key: 'wipes', label: 'Board wipes', low: 'None', high: 'Several' },
  ];

  let weights = $state<WizardWeights>({ ...DEFAULT_WEIGHTS });
  let budget = $state<number | null>(null);
  let targetBracket = $state<number | null>(null);
  let picked = $state<Set<number>>(new Set());
  let applying = $state(false);

  let result = $derived(wizard.results[deck.name]);
  let busy = $derived(wizard.running[deck.name]);
  let error = $derived(wizard.errors[deck.name]);
  let bracketNow = $derived(targetBracket ?? bracket);

  onMount(() => {
    const s = loadSettings(deck.name);
    weights = s.weights;
    budget = s.budget;
    targetBracket = s.bracket;
    if (!wizard.results[deck.name] && !wizard.running[deck.name]) rerun();
  });

  let timer: ReturnType<typeof setTimeout> | undefined;
  /** Re-rank shortly after the last slider move. */
  function changed() {
    saveSettings(deck.name, { weights, budget, bracket: targetBracket });
    clearTimeout(timer);
    timer = setTimeout(rerun, 450);
  }

  async function rerun() {
    try {
      const r = await wizard.run(deck.name, { weights: { ...weights }, budget, bracket: targetBracket });
      picked = new Set(r.swaps.map((_, i) => i));
    } catch {
      /* shown from wizard.errors */
    }
  }

  function reset() {
    weights = { ...DEFAULT_WEIGHTS };
    changed();
  }

  async function apply(only?: number) {
    if (!result) return;
    const chosen = only != null ? [result.swaps[only]] : result.swaps.filter((_, i) => picked.has(i));
    if (!chosen.length) return;
    applying = true;
    try {
      const d = await api<Deck>('apply_swaps', { name: deck.name, swaps: chosen.map((s) => [s.cut, s.add]) });
      onchange(d);
      app.toast(`Applied ${chosen.length} swap${chosen.length === 1 ? '' : 's'}. Cut cards are in the sideboard; History can undo it.`, 'success');
      wizard.forget(deck.name);
      await rerun();
    } catch (err) {
      app.error(err);
    } finally {
      applying = false;
    }
  }

  let added = $state<Set<string>>(new Set());
  async function addCard(name: string, zone: 'main' | 'considering') {
    try {
      onchange(await api<Deck>('edit_deck', { name: deck.name, action: 'add', card: name, zone }));
      added = new Set([...added, name]);
      app.toast(zone === 'main' ? `Added ${name}.` : `Added ${name} to Considering.`, 'success');
    } catch (err) {
      app.error(err);
    }
  }

  function toggle(i: number) {
    const next = new Set(picked);
    next.has(i) ? next.delete(i) : next.add(i);
    picked = next;
  }

  let overBy = $derived(result?.budget != null ? result.price_before - result.budget : null);
</script>

<section class="wizard" class:compact aria-label="Deck Wizard">
  <header class="row">
    <b><Icon name="sparkle" size={15} /> Deck Wizard</b>
    <span class="spacer"></span>
    {#if busy}<span class="small muted busy">{busy}…</span>{/if}
    <button class="btn ghost small" onclick={reset} title="Put every slider back in the middle">Reset</button>
  </header>

  {#if result?.styles?.length}
    <p class="small muted">Locked to {result.styles.join(' + ')}. Sliders never change your play styles.</p>
  {/if}

  <div class="sliders">
    {#each SLIDERS as s (s.key)}
      <label class="slider">
        <span class="row"><span>{s.label}</span><span class="spacer"></span><span class="num small muted">{weights[s.key]}</span></span>
        <input type="range" min="0" max="100" step="5" bind:value={weights[s.key]} oninput={changed} aria-label={s.label} />
        <span class="ends small muted"><span>{s.low}</span><span>{s.high}</span></span>
      </label>
    {/each}
  </div>

  <div class="limits">
    <label class="small">Budget
      <input class="input" type="number" min="0" step="5" placeholder="No limit" value={budget ?? ''}
        onchange={(e) => { const v = parseFloat((e.currentTarget as HTMLInputElement).value); budget = Number.isFinite(v) && v > 0 ? v : null; changed(); }} />
    </label>
    <label class="small">Bracket
      <select class="input" value={String(bracketNow)} onchange={(e) => { targetBracket = parseInt((e.currentTarget as HTMLSelectElement).value); changed(); }}>
        {#each [1, 2, 3, 4, 5] as b (b)}<option value={String(b)}>{b}</option>{/each}
      </select>
    </label>
  </div>

  {#if overBy != null}
    <p class="budget small" class:over={overBy > 0}>
      {overBy > 0 ? `Over the budget by ${money(overBy, 'usd')}` : `${money(-overBy, 'usd')} under budget`}
    </p>
  {/if}

  {#if error}
    <p class="small error">{error}</p>
  {/if}

  {#if result}
    <div class="roles">
      {#each result.roles as r (r.role)}
        <div class="role small">
          <span>{r.label}</span>
          <span class="num" class:low={r.current < r.target} class:high={r.current > r.target + 2}>{r.current}</span>
          <span class="muted">/ {r.target}</span>
          {#if r.after !== r.current}<span class="num after">→ {r.after}</span>{/if}
        </div>
      {/each}
    </div>
    <p class="small muted">
      Deck score {result.deck_score_before}{#if result.swaps.length} → <b>{result.deck_score_after}</b>{/if} for these sliders.
    </p>
    {#each result.notes as n (n)}<p class="small muted">{n}</p>{/each}

    {#if result.swaps.length}
      <ul class="swaps">
        {#each result.swaps as s, i (s.cut + s.add)}
          <li>
            <input type="checkbox" checked={picked.has(i)} onchange={() => toggle(i)} aria-label="Use swap {s.cut} for {s.add}" />
            <div class="swap">
              <span><span class="cut">{s.cut}</span> → <button class="link add" onclick={() => result?.cards[s.add] && app.open(result.cards[s.add])}>{s.add}</button>
                {#if s.add_synergy != null}<span class="syn">{s.add_synergy >= 0 ? '+' : ''}{s.add_synergy} syn</span>{/if}</span>
              <span class="small muted">{s.reason}{s.price_change ? ` · ${s.price_change > 0 ? '+' : '−'}${money(Math.abs(s.price_change), 'usd')}` : ''}</span>
            </div>
            <button class="btn ghost small icon" aria-label="Apply only this swap" title="Apply only this swap" disabled={applying} onclick={() => apply(i)}><Icon name="swap" size={14} /></button>
          </li>
        {/each}
      </ul>
      <button class="btn primary" disabled={applying || !picked.size} onclick={() => apply()}>
        <Icon name="check" size={15} /> Apply {picked.size} swap{picked.size === 1 ? '' : 's'}
      </button>
    {:else if !busy}
      <p class="small muted">The deck already fits these sliders. Move one to see swaps.</p>
    {/if}

    {#if result.suggestions?.length}
      <details class="adds" open={!compact}>
        <summary class="small"><b>Best adds for these sliders</b> <span class="muted">({result.suggestions.length})</span></summary>
        <ul>
          {#each result.suggestions as c (c.name)}
            <li class:done={added.has(c.name)}>
              <button class="link" onclick={() => result?.cards[c.name] && app.open(result.cards[c.name])}>{c.name}</button>
              {#if c.synergy != null}<span class="syn">{c.synergy >= 0 ? '+' : ''}{c.synergy} syn</span>{/if}
              {#if c.inclusion != null}<span class="small muted">{c.inclusion}% of decks</span>{/if}
              <span class="spacer"></span>
              <span class="small muted num">{c.score}</span>
              {#if added.has(c.name)}<span class="small ok">Added</span>{:else}
                <button class="btn ghost small" onclick={() => addCard(c.name, 'main')}>Add</button>
                <button class="btn ghost small" title="Add to Considering" onclick={() => addCard(c.name, 'considering')}>Maybe</button>
              {/if}
            </li>
          {/each}
        </ul>
      </details>
    {/if}
  {:else if busy}
    <p class="small muted">Scoring every card for your commander…</p>
  {/if}
</section>

<style>
  .wizard {
    display: grid;
    gap: 0.7rem;
    padding: 0.9rem;
    border: 1px solid var(--line);
    border-radius: var(--r-md, 10px);
    background: color-mix(in srgb, var(--panel) 70%, transparent);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 0.4rem;
  }
  .spacer {
    flex: 1;
  }
  .sliders {
    display: grid;
    gap: 0.6rem;
    grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
  }
  .compact .sliders {
    grid-template-columns: 1fr;
  }
  .slider {
    display: grid;
    gap: 0.15rem;
  }
  .slider input {
    width: 100%;
    accent-color: var(--brass);
  }
  .ends {
    display: flex;
    justify-content: space-between;
    font-size: 0.68rem;
  }
  .limits {
    display: flex;
    gap: 0.6rem;
  }
  .limits label {
    display: grid;
    gap: 0.2rem;
    flex: 1;
  }
  .budget {
    margin: 0;
    color: var(--ok);
  }
  .budget.over {
    color: var(--danger, #e06c5b);
    font-weight: 700;
  }
  .error {
    color: var(--danger, #e06c5b);
  }
  .roles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(130px, 1fr));
    gap: 0.3rem;
  }
  .role {
    display: flex;
    gap: 0.3rem;
    align-items: baseline;
  }
  .role span:first-child {
    flex: 1;
  }
  .low {
    color: var(--brass-strong);
    font-weight: 700;
  }
  .high {
    color: var(--muted);
  }
  .after {
    color: var(--ok);
  }
  .swaps {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    gap: 0.45rem;
  }
  .swaps li {
    display: grid;
    grid-template-columns: auto 1fr auto;
    gap: 0.5rem;
    align-items: start;
  }
  .swap {
    display: grid;
    gap: 0.1rem;
    min-width: 0;
  }
  .cut {
    text-decoration: line-through;
    opacity: 0.7;
  }
  .link {
    background: none;
    border: 0;
    padding: 0;
    color: var(--brass-strong);
    cursor: pointer;
    font: inherit;
  }
  .syn {
    margin-left: 0.35rem;
    padding: 0 0.35rem;
    border-radius: 99px;
    font-size: 0.7rem;
    background: color-mix(in srgb, var(--ok) 22%, transparent);
    color: var(--ok);
  }
  .busy {
    font-style: italic;
  }
  .adds ul {
    list-style: none;
    padding: 0;
    margin: 0.4rem 0 0;
    display: grid;
    gap: 0.25rem;
  }
  .adds li {
    display: flex;
    align-items: center;
    gap: 0.35rem;
    flex-wrap: wrap;
  }
  .adds li.done {
    opacity: 0.55;
  }
  .ok {
    color: var(--ok);
  }
  p {
    margin: 0;
  }
</style>
