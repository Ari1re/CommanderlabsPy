<!--
Dice, coins and random picks for the Game menu: d4–d100, several at once,
a coin flip, a random player and who goes first.
-->
<script lang="ts">
  import { game, outReason } from '../../lib/game.svelte';

  const DICE = [4, 6, 8, 10, 12, 20, 100];
  let count = $state(1);
  let result = $state<{ label: string; values: string[]; total: number | null; at: number } | null>(null);

  function roll(sides: number) {
    const values = Array.from({ length: count }, () => 1 + Math.floor(Math.random() * sides));
    result = {
      label: `${count > 1 ? count : ''}d${sides}`,
      values: values.map(String),
      total: count > 1 ? values.reduce((a, b) => a + b, 0) : null,
      at: Date.now(),
    };
    navigator.vibrate?.(12);
  }

  function coin() {
    const values = Array.from({ length: count }, () => (Math.random() < 0.5 ? 'Heads' : 'Tails'));
    const heads = values.filter((v) => v === 'Heads').length;
    result = { label: count > 1 ? `${count} coins` : 'Coin', values, total: count > 1 ? heads : null, at: Date.now() };
  }

  function randomPlayer() {
    const s = game.state;
    if (!s) return;
    const alive = s.players.filter((p) => !outReason(s, p));
    const p = alive[Math.floor(Math.random() * alive.length)];
    result = { label: 'Random player', values: [p?.name ?? '—'], total: null, at: Date.now() };
  }

  function first() {
    const id = game.pickFirst();
    result = { label: 'Goes first', values: [game.player(id ?? -1)?.name ?? '—'], total: null, at: Date.now() };
  }
</script>

<div class="tray">
  <div class="count" role="group" aria-label="How many">
    <span class="small muted">How many</span>
    {#each [1, 2, 3, 4, 5] as n (n)}
      <button aria-pressed={count === n} onclick={() => (count = n)}>{n}</button>
    {/each}
  </div>
  <div class="dice">
    {#each DICE as d (d)}
      <button class="die" onclick={() => roll(d)} aria-label="Roll {count} d{d}"><span>d{d}</span></button>
    {/each}
    <button class="die coin" onclick={coin}><span>Coin</span></button>
  </div>
  <div class="row">
    <button class="btn" onclick={randomPlayer}>Random player</button>
    <button class="btn" onclick={first}>Who goes first</button>
  </div>

  {#if result}
    {#key result.at}
      <div class="result" aria-live="polite">
        <span class="small muted">{result.label}</span>
        <div class="values">
          {#each result.values as v, i (i)}<b class="value">{v}</b>{/each}
        </div>
        {#if result.total != null}
          <span class="small">{result.label.includes('coin') ? `${result.total} heads` : `Total ${result.total}`}</span>
        {/if}
      </div>
    {/key}
  {/if}
</div>

<style>
  .tray {
    display: grid;
    gap: 0.9rem;
  }
  .count {
    display: flex;
    align-items: center;
    gap: 0.35rem;
  }
  .count span {
    margin-right: 0.3rem;
  }
  .count button {
    width: 38px;
    height: 34px;
    border-radius: var(--r-sm);
    border: 1px solid var(--line);
    background: var(--panel-2);
    font-weight: 700;
    cursor: pointer;
  }
  .count button[aria-pressed='true'] {
    border-color: var(--brass);
    color: var(--brass-strong);
  }
  .dice {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 0.5rem;
  }
  .die {
    display: grid;
    place-items: center;
    aspect-ratio: 1.25;
    border: 1px solid var(--line);
    border-radius: 12px;
    background: linear-gradient(150deg, var(--panel-2), var(--ink-2));
    font-family: var(--display);
    font-size: 1.25rem;
    cursor: pointer;
  }
  .die:active {
    transform: scale(0.95);
  }
  .die.coin {
    font-family: var(--body);
    font-weight: 700;
    font-size: 0.95rem;
  }
  .result {
    display: grid;
    justify-items: center;
    gap: 0.3rem;
    padding: 0.8rem;
    border-radius: var(--r-sm);
    background: var(--ink-2);
  }
  .values {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 0.6rem;
  }
  .value {
    display: grid;
    place-items: center;
    min-width: 3.2rem;
    padding: 0.1rem 0.6rem;
    border-radius: 10px;
    background: var(--panel-2);
    border: 1px solid var(--line);
    font-family: var(--display);
    font-size: 2.3rem;
    font-weight: 400;
    color: var(--brass-strong);
    animation: tumble 0.5s cubic-bezier(0.2, 1.4, 0.4, 1) both;
  }
  .value:nth-child(2) {
    animation-delay: 0.05s;
  }
  .value:nth-child(3) {
    animation-delay: 0.1s;
  }
  .value:nth-child(4) {
    animation-delay: 0.15s;
  }
  .value:nth-child(5) {
    animation-delay: 0.2s;
  }
  @keyframes tumble {
    from {
      transform: rotate(-200deg) scale(0.3);
      opacity: 0;
    }
  }
</style>
