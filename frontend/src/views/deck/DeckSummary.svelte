<!--
The deck at a glance, beside the Cards tab on wide screens (laid out like
Manafold's deck page): the commander's card, the play styles, bracket,
price, card count, cards per type and the mana curve. Read-only; every
number comes from the deck and its analysis, nothing here changes the deck.
-->
<script lang="ts">
  import { app } from '../../lib/store.svelte';
  import type { Analysis, Deck } from '../../lib/types';
  import { entryImage, money } from '../../lib/util';
  import Identity from '../../components/Identity.svelte';

  import type { Snippet } from 'svelte';
  let { deck, analysis, count, total, fmt, children }: { deck: Deck; analysis: Analysis | null; count: number; total: number; fmt: string; children?: Snippet } = $props();

  let commanders = $derived(deck.entries.filter((e) => e.zone === 'commander'));
  let lead = $derived(commanders[0]);
  let styles = $derived(deck.plan?.primary_tags ?? []);
  const target = 100;
  let complete = $derived(fmt === 'canlander' ? count >= 100 : count === 100);
  const TYPES = ['Creatures', 'Planeswalkers', 'Instants', 'Sorceries', 'Artifacts', 'Enchantments', 'Battles', 'Lands'];
  let types = $derived(TYPES.map((t) => [t, analysis?.types?.[t.toLowerCase()] ?? 0] as const).filter(([t, n]) => n > 0 || t !== 'Battles'));
  let curve = $derived((analysis?.curve ?? []).slice(0, 8));
  let peak = $derived(Math.max(1, ...curve));
  const BRACKET_DOT = ['', '#7cc48a', '#7fb3e8', '#d8b45c', '#e8836b', '#c55fd1'];
</script>

<aside class="summary" aria-label="Deck summary">
  {#if lead}
    <button class="cmd" onclick={() => lead.card && app.open(lead.card, { deck: deck.name, entry: lead })} aria-label="Open {lead.name}">
      {#if entryImage(lead)}<img src={entryImage(lead)} alt={lead.name} />{:else}<span class="ph">{lead.name}</span>{/if}
    </button>
    <div class="cmd-name">
      <b>{commanders.map((c) => c.name).join(' + ')}</b>
      <Identity identity={analysis?.identity ?? lead.card?.color_identity ?? ''} size={14} />
    </div>
  {/if}

  {#if styles.length}
    <div class="styles">
      {#each styles.slice(0, 3) as s, i (s)}
        <span class="style"><span class="lbl">{i === 0 ? 'Primary' : i === 1 ? 'Secondary' : 'Also'}</span>{s}</span>
      {/each}
    </div>
  {/if}

  {#if analysis && fmt !== 'canlander'}
    <div class="block">
      <div class="bracket">
        <span class="dot" style:background={BRACKET_DOT[analysis.bracket.bracket] ?? 'var(--brass)'}></span>
        <b>Bracket {analysis.bracket.bracket} · {analysis.bracket.label}</b>
      </div>
      <p class="small muted">{analysis.bracket.game_changers.length} Game Changer{analysis.bracket.game_changers.length === 1 ? '' : 's'}{analysis.bracket.fast_mana_game_changers?.length ? ` (${analysis.bracket.fast_mana_game_changers.length} fast mana)` : ''}{analysis.bracket.two_card_combos ? ` · ${analysis.bracket.two_card_combos} two-card combo${analysis.bracket.two_card_combos === 1 ? '' : 's'}` : analysis.bracket.ruthless_combos ? ` · ${analysis.bracket.ruthless_combos} early combo${analysis.bracket.ruthless_combos === 1 ? '' : 's'}` : ''}.</p>
    </div>
  {/if}

  <div class="block kv">
    {#if total > 0}<div class="row"><span class="muted">Price</span><span class="num">{money(total, app.currency)}</span></div>{/if}
    <div class="row count">
      <span class="big num">{count}</span><span class="muted">/ {target}</span>
      <span class="spacer"></span>
      <span class="state" class:ok={complete}>{complete ? 'Complete' : count < target ? `${target - count} to go` : `${count - target} over`}</span>
    </div>
  </div>

  {#if analysis}
    <ul class="block types">
      {#each types as [t, n] (t)}
        <li class:zero={n === 0}><span>{t}</span><span class="num">{n}</span></li>
      {/each}
    </ul>

    {#if curve.length}
      <div class="block">
        <div class="row"><b class="small">Mana curve</b><span class="spacer"></span><span class="small muted">avg MV {analysis.avg_cmc.toFixed(2)}</span></div>
        <div class="curve">
          {#each curve as n, i (i)}
            <div class="col">
              <span class="n small">{n || ''}</span>
              <i style:height="{(n / peak) * 100}%"></i>
              <span class="mv small muted">{i === 7 ? '7+' : i}</span>
            </div>
          {/each}
        </div>
      </div>
    {/if}
  {/if}

  {@render children?.()}
</aside>

<style>
  .summary {
    position: sticky;
    top: 3.9rem;
    display: grid;
    gap: 0.9rem;
    align-content: start;
    max-height: calc(100vh - 4.6rem);
    overflow: auto;
    padding-right: 0.2rem;
    scrollbar-width: thin;
  }
  .cmd {
    padding: 0;
    border: 0;
    background: none;
    cursor: zoom-in;
    border-radius: 4.75% / 3.5%;
    overflow: hidden;
    box-shadow: 0 10px 30px rgba(0, 0, 0, 0.45), 0 0 0 1px var(--line);
  }
  .cmd img {
    display: block;
    width: 100%;
    height: auto;
  }
  .ph {
    display: grid;
    place-items: center;
    aspect-ratio: 63 / 88;
    background: var(--panel);
  }
  .cmd-name {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    justify-content: space-between;
  }
  .cmd-name b {
    font-family: var(--display);
    font-variant: small-caps;
    letter-spacing: 0.04em;
    font-size: 1.05rem;
  }
  .styles {
    display: flex;
    flex-wrap: wrap;
    gap: 0.35rem;
  }
  .style {
    display: inline-flex;
    gap: 0.4rem;
    align-items: baseline;
    padding: 0.2rem 0.6rem;
    border: 1px solid var(--line);
    border-radius: 99px;
    font-size: 0.8rem;
  }
  .lbl {
    font-size: 0.62rem;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--muted);
  }
  .block {
    padding-top: 0.8rem;
    border-top: 1px solid var(--line-soft);
    margin: 0;
  }
  .bracket {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    box-shadow: 0 0 8px currentColor;
  }
  .row {
    display: flex;
    align-items: baseline;
    gap: 0.4rem;
  }
  .spacer {
    flex: 1;
  }
  .kv {
    display: grid;
    gap: 0.3rem;
  }
  .big {
    font-family: var(--display);
    font-size: 1.9rem;
    line-height: 1;
  }
  .state {
    font-size: 0.8rem;
    color: var(--brass-strong);
  }
  .state.ok {
    color: var(--ok);
  }
  .types {
    list-style: none;
    padding-left: 0;
    display: grid;
    gap: 0.25rem;
    font-size: 0.88rem;
  }
  .types li {
    display: flex;
    justify-content: space-between;
  }
  .types li.zero {
    opacity: 0.45;
  }
  .curve {
    display: grid;
    grid-template-columns: repeat(8, 1fr);
    gap: 0.25rem;
    height: 86px;
    margin-top: 0.5rem;
  }
  .col {
    display: grid;
    grid-template-rows: auto 1fr auto;
    align-items: end;
    justify-items: center;
    min-height: 0;
  }
  .col i {
    width: 100%;
    min-height: 2px;
    border-radius: 3px 3px 0 0;
    background: linear-gradient(var(--brass), color-mix(in srgb, var(--brass) 40%, transparent));
    align-self: end;
  }
  .n {
    color: var(--muted);
  }
</style>
