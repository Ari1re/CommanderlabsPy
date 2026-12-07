<!--
One card on the table: its image (or a text card if the image isn't known),
turned sideways when tapped, with counters, P/T, damage and combat marks.
Clicks go to the game; right-click / long-press opens the card details.
-->
<script lang="ts">
  import { table, type TCard } from '../../lib/table.svelte';

  let {
    card,
    size = 'md',
    selectable = false,
    chosen = false,
    actionable = false,
    onclick,
    oninspect,
  }: {
    card: TCard;
    size?: 'sm' | 'md' | 'lg';
    selectable?: boolean;
    chosen?: boolean;
    actionable?: boolean;
    onclick?: (card: TCard) => void;
    oninspect?: (card: TCard) => void;
  } = $props();

  let failed = $state(false);
  let img = $derived(!failed && card.name && !card.faceDown && !card.hidden ? table.images[card.name] : undefined);
  let counters = $derived(Object.entries(card.counters ?? {}));
  let press: ReturnType<typeof setTimeout> | null = null;
  let pressed = false;

  function down() {
    pressed = false;
    press = setTimeout(() => {
      pressed = true;
      if (!card.hidden) oninspect?.(card);
    }, 450);
  }
  function up() {
    if (press) clearTimeout(press);
    press = null;
  }
  function click() {
    if (pressed) return;
    onclick?.(card);
  }
</script>

<button
  class="tcard {size}"
  class:tapped={card.tapped}
  class:selectable
  class:chosen
  class:actionable
  class:attacking={card.attacking}
  class:blocking={card.blocking}
  class:back={card.hidden || card.faceDown}
  title={card.hidden ? 'Hidden card' : card.name}
  onclick={click}
  oncontextmenu={(e) => { e.preventDefault(); if (!card.hidden) oninspect?.(card); }}
  onpointerdown={down}
  onpointerup={up}
  onpointerleave={up}
>
  {#if img}
    <img src={img} alt={card.name} loading="lazy" draggable="false" onerror={() => (failed = true)} />
  {:else if card.hidden || card.faceDown}
    <span class="cardback">{card.faceDown && card.realName ? card.realName : ''}</span>
  {:else}
    <span class="textcard">
      <b>{card.name}</b>
      {#if card.cost}<span class="cost">{card.cost}</span>{/if}
      <span class="type">{card.type}</span>
    </span>
  {/if}
  {#if card.power !== undefined && card.toughness !== undefined}
    <span class="pt">{card.power}/{card.toughness - (card.damage ?? 0)}</span>
  {:else if card.loyalty}
    <span class="pt loyalty">{card.loyalty}</span>
  {/if}
  {#if counters.length}
    <span class="counters">
      {#each counters as [k, n] (k)}<span title={k}>{n}{k === 'P1P1' ? '+' : k === 'M1M1' ? '−' : ' ' + k.slice(0, 3).toLowerCase()}</span>{/each}
    </span>
  {/if}
  {#if card.sick}<span class="sick" title="Summoning sick">z</span>{/if}
</button>

<style>
  .tcard {
    position: relative;
    padding: 0;
    border: 2px solid transparent;
    border-radius: 7%/5%;
    background: #1d1a24;
    overflow: hidden;
    flex: none;
    cursor: pointer;
    transition: transform 0.15s ease, box-shadow 0.15s ease;
    aspect-ratio: 63 / 88;
    touch-action: manipulation;
    -webkit-user-select: none;
    user-select: none;
  }
  .sm { width: 52px; }
  .md { width: 72px; }
  .lg { width: 96px; }
  .tapped {
    transform: rotate(90deg) scale(0.86);
    margin: 0 10px;
  }
  .tcard img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .selectable {
    border-color: var(--brass);
    box-shadow: 0 0 10px color-mix(in srgb, var(--brass) 70%, transparent);
  }
  .actionable {
    border-color: color-mix(in srgb, var(--brass) 55%, transparent);
  }
  .chosen {
    border-color: #6fd38a;
    box-shadow: 0 0 12px #6fd38a;
  }
  .attacking {
    box-shadow: 0 0 0 2px #e05a4f, 0 0 14px #e05a4f;
  }
  .blocking {
    box-shadow: 0 0 0 2px #5a8de0, 0 0 14px #5a8de0;
  }
  .cardback {
    position: absolute;
    inset: 0;
    background: repeating-linear-gradient(45deg, #3a2f4f 0 6px, #2b2340 6px 12px);
    display: grid;
    place-items: center;
    font-size: 9px;
    color: #ddd;
    padding: 4px;
    text-align: center;
  }
  .textcard {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 4px;
    font-size: 9px;
    line-height: 1.15;
    text-align: left;
    color: #f1ecf7;
    background: linear-gradient(#3a3147, #221c2b);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: inherit;
  }
  .textcard .cost { color: #d8b45c; }
  .textcard b { font-size: 10px; }
  .textcard .type { opacity: 0.75; }
  .pt {
    position: absolute;
    right: 2px;
    bottom: 2px;
    background: rgba(10, 8, 14, 0.85);
    color: #fff;
    font-size: 11px;
    font-weight: 700;
    padding: 0 4px;
    border-radius: 4px;
  }
  .loyalty { background: #2d2350; }
  .counters {
    position: absolute;
    left: 2px;
    top: 2px;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .counters span {
    background: rgba(10, 8, 14, 0.85);
    color: #9fe3a6;
    font-size: 10px;
    font-weight: 700;
    padding: 0 3px;
    border-radius: 3px;
  }
  .sick {
    position: absolute;
    right: 3px;
    top: 2px;
    font-size: 10px;
    color: #cfc7ff;
    font-style: italic;
  }
</style>
