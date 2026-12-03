<!--
Join a game running on another phone: scan its QR code (or paste the
code), then pick your seat, your name and one of your decks.
-->
<script lang="ts">
  import { app } from '../../lib/store.svelte';
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { link, isJoinLink } from '../../lib/lan.svelte';
  import { gameMode, MAX_PLAYERS, themedColor } from '../../lib/game.svelte';
  import type { DeckSummary } from '../../lib/types';
  import QrScanner from '../QrScanner.svelte';
  import Icon from '../Icon.svelte';

  let { code = '', onjoined, onclose }: { code?: string; onjoined: () => void; onclose: () => void } = $props();

  let typed = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);
  let decks = $state<DeckSummary[]>([]);
  let seat = $state<number | null>(null);
  let name = $state(link.savedName);
  let deck = $state('');

  onMount(async () => {
    if (code) connect(code);
    try {
      decks = await api<DeckSummary[]>('list_decks');
    } catch {
      decks = [];
    }
  });

  async function connect(text: string) {
    if (busy) return;
    if (!isJoinLink(text)) {
      error = "That isn't a Commander Lab game code. Scan the QR code from the table's Game menu → Invite phones.";
      return;
    }
    busy = true;
    error = null;
    try {
      await link.connect(text);
      const s = link.preview;
      // Rejoining: your old seat; else the first seat no phone holds.
      const mine = s?.players.find((p) => p.device === link.me);
      const free = s?.players.find((p) => !p.device);
      seat = mine?.id ?? free?.id ?? null;
      if (mine && !name) name = mine.name;
    } catch (err) {
      error = (err as Error).message;
    } finally {
      busy = false;
    }
  }

  async function join() {
    const d = decks.find((x) => x.name === deck);
    busy = true;
    error = null;
    try {
      await link.takeSeat(seat, {
        name: name.trim() || (d?.commanders[0]?.split(',')[0] ?? 'Player'),
        deck: d?.name ?? null,
        image: d?.image ?? '',
        partner: (d?.commanders.length ?? 0) > 1,
      });
      onjoined();
    } catch (err) {
      error = (err as Error).message;
    } finally {
      busy = false;
    }
  }

  function cancel() {
    if (!link.joined) link.leave(false);
    onclose();
  }

  let s = $derived(link.preview);
</script>

<div class="scrim" onclick={cancel} role="presentation"></div>
<div class="dialog" role="dialog" aria-modal="true" aria-label="Join a game">
  <div class="head">
    <h2>Join a game</h2>
    <button class="btn ghost icon" onclick={cancel} aria-label="Close"><Icon name="close" /></button>
  </div>

  {#if !s}
    <p class="small dim">On the table's phone: <b>Game menu → Invite phones</b>. Scan the code it shows. Both phones need the same Wi-Fi (or join the table phone's hotspot).</p>
    {#if busy}
      <p class="muted">Connecting…</p>
    {:else}
      <QrScanner onfound={(t) => connect(t)} />
      <form class="row" onsubmit={(e) => { e.preventDefault(); connect(typed); }}>
        <input class="input grow" bind:value={typed} placeholder="Or paste the game code" aria-label="Game code" />
        <button class="btn" disabled={!typed.trim()}>Connect</button>
      </form>
    {/if}
  {:else}
    <p class="small dim">{gameMode(s.mode).label} · {s.players.length} players. Pick your seat and deck.</p>
    <div class="seats" role="radiogroup" aria-label="Your seat">
      {#each s.players as p (p.id)}
        {@const taken = !!p.device && p.device !== link.me}
        <button role="radio" aria-checked={seat === p.id} class="seat" style:--pc={themedColor(p.color, app.theme)} onclick={() => (seat = p.id)}>
          <span class="dot"></span>
          <span class="seat-name">{p.name}</span>
          <span class="small muted">{taken ? 'on another phone' : p.device === link.me ? 'your seat' : `${p.life} life`}</span>
        </button>
      {/each}
      {#if s.players.length < MAX_PLAYERS}
        <button role="radio" aria-checked={seat === null} class="seat new" onclick={() => (seat = null)}>
          <Icon name="plus" size={16} /><span class="seat-name">A new seat</span>
        </button>
      {/if}
    </div>
    <label class="field">
      <span class="small">Your name</span>
      <input class="input" bind:value={name} placeholder="Your name" maxlength="40" />
    </label>
    <label class="field">
      <span class="small">Your deck</span>
      <select class="input" bind:value={deck}>
        <option value="">No deck</option>
        {#each decks as d (d.name)}<option value={d.name}>{d.name}</option>{/each}
      </select>
    </label>
    <p class="small muted">Your deck's art becomes your panel. The table saves the game with your deck's name; you can save it to your own history when it ends.</p>
    <div class="row end">
      <button class="btn ghost" onclick={cancel}>Cancel</button>
      <button class="btn primary" onclick={join} disabled={busy}><Icon name="play" size={16} /> Join</button>
    </div>
  {/if}
  {#if error}<p class="error">{error}</p>{/if}
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 75;
    background: rgba(5, 3, 9, 0.6);
  }
  .dialog {
    position: fixed;
    z-index: 76;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    width: min(480px, calc(100vw - 1.5rem));
    max-height: calc(100dvh - 1.5rem);
    overflow: auto;
    display: grid;
    gap: 0.8rem;
    padding: 1rem 1.1rem 1.1rem;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    box-shadow: var(--shadow);
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .head h2 {
    margin: 0;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .seats {
    display: grid;
    gap: 0.35rem;
  }
  .seat {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    min-height: 46px;
    padding: 0 0.85rem;
    border: 1px solid var(--line);
    border-left: 4px solid var(--pc, var(--line));
    border-radius: var(--r-sm);
    background: var(--panel-2);
    text-align: left;
    cursor: pointer;
  }
  .seat[aria-checked='true'] {
    border-color: var(--brass);
    background: color-mix(in srgb, var(--brass) 12%, var(--panel));
  }
  .seat-name {
    flex: 1;
    font-weight: 700;
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--pc);
  }
  .field {
    display: grid;
    gap: 0.25rem;
  }
  .error {
    color: var(--danger);
    margin: 0;
  }
  .end {
    justify-content: flex-end;
  }
</style>
