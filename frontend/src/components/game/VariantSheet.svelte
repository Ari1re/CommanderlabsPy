<!--
Planechase and Archenemy at the table: the plane you're on with the planar
die (each extra roll in a turn costs one more mana), or the archenemy's
current scheme and the ongoing ones.
-->
<script lang="ts">
  import { game, rollPlanarDie } from '../../lib/game.svelte';
  import Icon from '../Icon.svelte';

  let { kind, onclose }: { kind: 'planechase' | 'archenemy'; onclose: () => void } = $props();

  let s = $derived(game.state!);
  let pl = $derived(s.planar);
  let ae = $derived(s.archenemy);
  let rolledAt = $state(0);
  let archName = $derived(ae ? game.player(ae.player)?.name : '');

  function roll() {
    game.planarRoll(rollPlanarDie());
    rolledAt = Date.now();
    navigator.vibrate?.(15);
  }
</script>

<div class="scrim" onclick={onclose} role="presentation"></div>
<div class="sheet" role="dialog" aria-modal="true" aria-label={kind === 'planechase' ? 'Planechase' : 'Archenemy'}>
  <div class="head">
    <h2>{kind === 'planechase' ? 'Planechase' : `Archenemy · ${archName}`}</h2>
    <button class="btn ghost icon" onclick={onclose} aria-label="Close"><Icon name="close" /></button>
  </div>

  {#if kind === 'planechase' && pl}
    {#if pl.current}
      <figure class="card wide">
        {#if pl.current.image_uri}<img src={pl.current.image_uri} alt={pl.current.name} />{/if}
        <figcaption>
          <b>{pl.current.name}</b> <span class="small muted">{pl.current.type_line}</span>
          <p class="small">{pl.current.oracle_text}</p>
        </figcaption>
      </figure>
    {:else}
      <p class="muted">No planes in your card data. Update the card data in Settings, then start a new game.</p>
    {/if}
    <div class="die-row">
      {#key rolledAt}
        <span class="face" class:spin={rolledAt > 0} aria-live="polite">
          {pl.lastRoll === 'planeswalk' ? '⟳' : pl.lastRoll === 'chaos' ? '✷' : pl.lastRoll === 'blank' ? '' : '?'}
        </span>
      {/key}
      <div class="die-text">
        <b>{pl.lastRoll === 'planeswalk' ? 'Planeswalk!' : pl.lastRoll === 'chaos' ? 'Chaos: the plane’s chaos ability happens' : pl.lastRoll === 'blank' ? 'Blank: nothing happens' : 'Roll the planar die'}</b>
        <span class="small muted">This turn: {pl.rollsThisTurn} roll{pl.rollsThisTurn === 1 ? '' : 's'} · the next costs {pl.rollsThisTurn} mana</span>
      </div>
    </div>
    <div class="row end">
      <button class="btn" onclick={() => game.planeswalk()} disabled={!pl.order.length}>Planeswalk</button>
      <button class="btn primary" onclick={roll} disabled={!pl.order.length}>Roll the planar die{pl.rollsThisTurn ? ` (${pl.rollsThisTurn} mana)` : ''}</button>
    </div>
  {:else if kind === 'archenemy' && ae}
    {#if ae.current}
      <figure class="card wide">
        {#if ae.current.image_uri}<img src={ae.current.image_uri} alt={ae.current.name} />{/if}
        <figcaption>
          <b>{ae.current.name}</b> <span class="small muted">{ae.current.type_line}</span>
          <p class="small">{ae.current.oracle_text}</p>
        </figcaption>
      </figure>
    {:else}
      <p class="muted">{ae.order.length ? `${archName} sets a scheme in motion at the start of each of their turns.` : 'No schemes in your card data. Update the card data in Settings, then start a new game.'}</p>
    {/if}
    {#if ae.ongoing.length}
      <p class="small muted">Ongoing schemes</p>
      <ul class="ongoing">
        {#each ae.ongoing as c (c.name)}
          <li><span>{c.name}</span><button class="btn small ghost" onclick={() => game.schemeAbandon(c.name)}>Abandon</button></li>
        {/each}
      </ul>
    {/if}
    <div class="row end">
      <button class="btn primary" onclick={() => game.schemeNext()} disabled={!ae.order.length}>Set a scheme in motion</button>
    </div>
  {/if}
</div>

<style>
  .scrim {
    position: fixed;
    inset: 0;
    z-index: 75;
    background: rgba(5, 3, 9, 0.6);
  }
  .sheet {
    position: fixed;
    z-index: 76;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    width: min(560px, calc(100vw - 1.5rem));
    max-height: calc(100dvh - 1.5rem);
    overflow: auto;
    display: grid;
    gap: 0.9rem;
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
  .card {
    margin: 0;
    display: grid;
    gap: 0.6rem;
  }
  .card img {
    width: 100%;
    max-height: 46dvh;
    object-fit: contain;
    border-radius: 12px;
  }
  .card p {
    margin: 0.3rem 0 0;
    white-space: pre-line;
  }
  .die-row {
    display: flex;
    align-items: center;
    gap: 0.9rem;
  }
  .face {
    display: grid;
    place-items: center;
    width: 58px;
    height: 58px;
    flex-shrink: 0;
    border-radius: 12px;
    border: 2px solid var(--brass);
    background: var(--ink-2);
    color: var(--brass-strong);
    font-size: 2rem;
  }
  .face.spin {
    animation: spin 0.55s cubic-bezier(0.2, 1.3, 0.4, 1);
  }
  @keyframes spin {
    from {
      transform: rotate(-270deg) scale(0.4);
    }
  }
  .die-text {
    display: grid;
    gap: 0.15rem;
  }
  .ongoing {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 0.3rem;
  }
  .ongoing li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.6rem;
    padding: 0.3rem 0;
    border-bottom: 1px solid var(--line-soft);
  }
  .end {
    justify-content: flex-end;
  }
</style>
