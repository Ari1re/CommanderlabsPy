<!--
Card lookup (the deck editor's side panel): type a name, see the card big
with its text, price and whether it fits this deck, and add it to the
deck, sideboard or Considering, or drag it onto a group in the deck.
-->
<script lang="ts">
  import { api } from '../../lib/api';
  import { app } from '../../lib/store.svelte';
  import type { CardView, Deck, Zone } from '../../lib/types';
  import { BRACKETS_UPDATED, money, price } from '../../lib/util';
  import { endCardDrag, startCardDrag } from '../../lib/cardDrag.svelte';
  import Icon from '../../components/Icon.svelte';
  import Mana from '../../components/Mana.svelte';

  let { deck, onchange }: { deck: Deck; onchange: (d: Deck) => void } = $props();

  let query = $state('');
  let results = $state<CardView[]>([]);
  let card = $state<CardView | null>(null);
  let busy = $state(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;

  function search() {
    clearTimeout(timer);
    const q = query.trim();
    if (q.length < 2) {
      results = [];
      return;
    }
    const mine = ++seq;
    timer = setTimeout(async () => {
      try {
        const found = await api<CardView[]>('search_cards', { query: q, limit: 20 });
        if (mine !== seq) return;
        results = found;
        if (found.length && (!card || !found.some((c) => c.name === card!.name))) card = found[0];
      } catch {
        results = [];
      }
    }, 180);
  }

  /** Colors the deck may use (its commanders'), to flag off-color cards. */
  let identity = $derived(new Set(deck.entries.filter((e) => e.zone === 'commander').flatMap((e) => (e.card?.color_identity ?? '').split(''))));
  let offColor = $derived(!!card && identity.size > 0 && card.color_identity.split('').some((c) => c && !identity.has(c)));
  let inDeck = $derived(
    card
      ? deck.entries.filter((e) => e.name.toLowerCase() === card!.name.toLowerCase()).map((e) => `${e.zone === 'main' ? 'Deck' : e.zone === 'commander' ? 'Commander' : e.zone === 'sideboard' ? 'Sideboard' : 'Considering'} ×${e.quantity}`)
      : [],
  );

  async function add(zone: Zone) {
    if (!card) return;
    busy = true;
    try {
      onchange(await api<Deck>('edit_deck', { name: deck.name, action: 'add', card: card.name, zone }));
      app.toast(`Added ${card.name} to ${zone === 'main' ? 'the deck' : zone === 'sideboard' ? 'the sideboard' : 'Considering'}.`, 'success', 1800);
    } catch (err) {
      app.error(err);
    } finally {
      busy = false;
    }
  }

  function onkey(e: KeyboardEvent) {
    if (e.key === 'Enter' && card) {
      e.preventDefault();
      add('main');
    } else if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && results.length) {
      e.preventDefault();
      const i = results.findIndex((c) => c.name === card?.name);
      card = results[(i + (e.key === 'ArrowDown' ? 1 : results.length - 1)) % results.length];
    }
  }
</script>

<div class="lookup">
  <input class="input" bind:value={query} oninput={search} onkeydown={onkey} placeholder="Look up a card (Enter adds it)" aria-label="Look up a card" autocomplete="off" />

  {#if results.length > 1}
    <ul class="names" role="listbox" aria-label="Matching cards">
      {#each results as c (c.oracle_id)}
        <li>
          <button
            role="option"
            aria-selected={card?.name === c.name}
            draggable="true"
            ondragstart={(ev) => startCardDrag(ev, { name: c.name })}
            ondragend={endCardDrag}
            onclick={() => (card = c)}
          >
            <span class="n">{c.name}</span><Mana cost={c.mana_cost} size={12} />
          </button>
        </li>
      {/each}
    </ul>
  {/if}

  {#if card}
    <article class="found">
      <button
        class="img"
        draggable="true"
        ondragstart={(ev) => startCardDrag(ev, { name: card!.name })}
        ondragend={endCardDrag}
        onclick={() => app.open(card!)}
        aria-label="Open {card.name}"
        title="Drag onto the deck, or click for details"
      >
        <img class="card-img" src={card.image_uri} alt={card.name} />
      </button>
      <div class="text">
        <div class="title"><b>{card.name}</b> <Mana cost={card.mana_cost} size={14} /></div>
        <span class="small dim">{card.type_line}</span>
        <p class="small oracle">{card.oracle_text}</p>
        <div class="facts small">
          {#if price(card, app.currency) != null}<span class="num">{money(price(card, app.currency) ?? 0, app.currency)}</span>{/if}
          {#if !card.commander_legal}<span class="bad">Not Commander-legal</span>{/if}
          {#if offColor}<span class="bad">Outside the deck's colors</span>{/if}
          {#if card.game_changer}<span class="badge brass" title="On the Commander Game Changers list ({BRACKETS_UPDATED} update)">Game Changer{card.game_changer_category ? ` · ${card.game_changer_category}` : ''}</span>{/if}
          {#if inDeck.length}<span class="have">In this deck: {inDeck.join(', ')}</span>{/if}
        </div>
        <div class="row adds">
          <button class="btn small primary" disabled={busy} onclick={() => add('main')}><Icon name="plus" size={14} /> Deck</button>
          <button class="btn small" disabled={busy} onclick={() => add('sideboard')}>Sideboard</button>
          <button class="btn small" disabled={busy} onclick={() => add('considering')}>Considering</button>
        </div>
      </div>
    </article>
  {:else}
    <p class="small muted">Type a card's name. Use ↑ ↓ to move through matches, Enter to add to the deck, or drag the card onto a group on the left.</p>
  {/if}
</div>

<style>
  .lookup {
    display: grid;
    gap: 0.7rem;
  }
  .names {
    list-style: none;
    margin: 0;
    padding: 0;
    max-height: 11rem;
    overflow: auto;
    border: 1px solid var(--line-soft);
    border-radius: var(--r-sm);
  }
  .names button {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    width: 100%;
    padding: 0.35rem 0.6rem;
    border: 0;
    background: none;
    text-align: left;
    cursor: grab;
  }
  .names button[aria-selected='true'] {
    background: color-mix(in srgb, var(--brass) 14%, transparent);
  }
  .n {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .found {
    display: grid;
    grid-template-columns: minmax(120px, 42%) minmax(0, 1fr);
    gap: 0.8rem;
    align-items: start;
  }
  .img {
    padding: 0;
    border: 0;
    background: none;
    cursor: grab;
  }
  .img img {
    width: 100%;
  }
  .text {
    display: grid;
    gap: 0.35rem;
    min-width: 0;
  }
  .title {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.4rem;
  }
  .oracle {
    margin: 0;
    white-space: pre-line;
  }
  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem 0.7rem;
  }
  .bad {
    color: var(--danger);
  }
  .have {
    color: var(--ok);
  }
  .adds {
    flex-wrap: wrap;
    gap: 0.35rem;
  }
  @media (max-width: 520px) {
    .found {
      grid-template-columns: minmax(0, 1fr);
    }
  }
</style>
