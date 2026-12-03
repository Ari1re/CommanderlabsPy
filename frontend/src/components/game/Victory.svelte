<!--
Victory screen: shown when one player (or Two-Headed Giant team) is left.
Save the game, keep playing (a mistake?) or undo the last change.
-->
<script lang="ts">
  import { app } from '../../lib/store.svelte';
  import { game, teamOf, themedColor } from '../../lib/game.svelte';
  import { artCrop } from '../../lib/util';

  let {
    winner,
    guest = false,
    onsave,
    onclose,
  }: { winner: number | null; guest?: boolean; onsave: () => void; onclose: () => void } = $props();

  let s = $derived(game.state!);
  let names = $derived(winner == null ? [] : teamOf(s, winner).map((id) => game.player(id)?.name ?? ''));
  let p = $derived(winner == null ? null : game.player(winner));
  let m = $derived(s.match);
  let need = $derived(m ? Math.ceil(m.bestOf / 2) : 0);
  let matchPoint = $derived(m && winner != null && (m.wins[winner] ?? 0) + 1 >= need);
  const PIECES = Array.from({ length: 36 }, (_, i) => ({
    left: (i * 37) % 100,
    delay: (i % 12) * 0.12,
    hue: (i * 47) % 360,
    dur: 2.2 + (i % 5) * 0.35,
  }));
</script>

<div class="victory" role="dialog" aria-modal="true" aria-label="Game over" style:--pc={themedColor(p?.color, app.theme)} style:--art={p?.image ? `url("${artCrop(p.image)}")` : 'none'}>
  <div class="bg" aria-hidden="true"></div>
  <div class="confetti" aria-hidden="true">
    {#each PIECES as c, i (i)}
      <i style:left="{c.left}%" style:animation-delay="{c.delay}s" style:animation-duration="{c.dur}s" style:background="hsl({c.hue} 80% 62%)"></i>
    {/each}
  </div>
  <div class="body">
    {#if winner == null}
      <h1>It's a draw</h1>
      <p>Nobody is left standing.</p>
    {:else}
      <span class="crown" aria-hidden="true">♛</span>
      <h1>{names.join(' & ')} {names.length > 1 ? 'win' : 'wins'}!</h1>
      {#if m}
        <p>{matchPoint ? `That takes the match.` : `Game ${m.game} of best of ${m.bestOf}.`}</p>
      {:else if p?.deck}
        <p>Playing {p.deck}</p>
      {/if}
    {/if}
    <div class="actions">
      {#if guest}
        <button class="btn primary big" onclick={onclose}>Nice!</button>
      {:else}
        <button class="btn primary big" onclick={onsave}>{m && !matchPoint ? 'Save and play the next game' : 'Save the game'}</button>
        <div class="row">
          <button class="btn" onclick={onclose}>Keep playing</button>
          <button class="btn" onclick={() => { game.undo(); onclose(); }} disabled={!game.canUndo}>Undo last change</button>
        </div>
      {/if}
    </div>
  </div>
</div>

<style>
  .victory {
    position: fixed;
    inset: 0;
    z-index: 80;
    display: grid;
    place-items: center;
    overflow: hidden;
    color: #fff;
    animation: fade 0.4s ease;
  }
  .bg {
    position: absolute;
    inset: 0;
    background:
      radial-gradient(circle at 50% 40%, color-mix(in srgb, var(--pc) 45%, transparent), color-mix(in srgb, var(--table) 92%, transparent) 70%),
      var(--art) center / cover no-repeat,
      var(--table);
    filter: saturate(1.1);
  }
  .body {
    position: relative;
    display: grid;
    justify-items: center;
    gap: 0.6rem;
    padding: 1.5rem;
    text-align: center;
    max-width: 34rem;
  }
  .crown {
    font-size: 3.2rem;
    color: var(--table-accent);
    text-shadow: 0 0 24px rgba(242, 213, 138, 0.8);
    animation: pop 0.7s cubic-bezier(0.2, 1.6, 0.4, 1) both;
  }
  h1 {
    margin: 0;
    font-family: var(--display);
    font-size: clamp(2rem, 8vw, 3.6rem);
    line-height: 1.05;
    text-shadow: 0 4px 18px rgba(0, 0, 0, 0.7);
    animation: pop 0.7s 0.1s cubic-bezier(0.2, 1.6, 0.4, 1) both;
  }
  p {
    margin: 0;
    opacity: 0.85;
  }
  .actions {
    display: grid;
    justify-items: center;
    gap: 0.6rem;
    margin-top: 1rem;
  }
  .big {
    min-height: 50px;
    padding: 0 1.6rem;
    font-size: 1.05rem;
  }
  .confetti i {
    position: absolute;
    top: -12px;
    width: 9px;
    height: 15px;
    border-radius: 2px;
    animation: fall linear infinite;
  }
  @keyframes fall {
    to {
      transform: translateY(110vh) rotate(720deg);
    }
  }
  @keyframes pop {
    from {
      transform: scale(0.3);
      opacity: 0;
    }
  }
  @keyframes fade {
    from {
      opacity: 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .confetti {
      display: none;
    }
  }
</style>
