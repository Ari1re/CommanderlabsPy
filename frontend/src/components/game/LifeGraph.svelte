<!--
Life over the game, one line per player, drawn from the life log.
-->
<script lang="ts">
  import { app } from '../../lib/store.svelte';
  import { themedColor, type GameState } from '../../lib/game.svelte';

  let { s }: { s: GameState } = $props();

  const W = 400;
  const H = 150;
  const PAD = 6;

  let series = $derived.by(() => {
    // One step per logged change, oldest first, so every change is visible
    // however quickly it happened.
    const chrono = [...s.log].reverse();
    const steps = chrono.length + 1;
    const lines = s.players.map((p) => {
      let v = s.archenemy?.player === p.id ? Math.max(40, s.startLife) : s.startLife;
      const pts: [number, number][] = [[0, v]];
      chrono.forEach((e, i) => {
        if (e.player === p.id) v = e.life;
        pts.push([i + 1, v]);
      });
      pts.push([steps, p.life]);
      return { p, pts };
    });
    const all = lines.flatMap((l) => l.pts.map((q) => q[1]));
    const hi = Math.max(...all, 1);
    const lo = Math.min(0, ...all);
    const x = (t: number) => PAD + (t / steps) * (W - PAD * 2);
    const y = (v: number) => PAD + (1 - (v - lo) / Math.max(1, hi - lo)) * (H - PAD * 2);
    return {
      zero: y(0),
      lines: lines.map(({ p, pts }) => ({
        p,
        // Step line: life holds until the next change.
        d: pts.map(([t, v], i) => `${i ? `L${x(t).toFixed(1)},${y(pts[i - 1][1]).toFixed(1)} ` : 'M'}${x(t).toFixed(1)},${y(v).toFixed(1)}`).join(' '),
      })),
    };
  });
</script>

<figure class="graph">
  <svg viewBox="0 0 {W} {H}" preserveAspectRatio="none" role="img" aria-label="Life totals over the game">
    <line x1="0" x2={W} y1={series.zero} y2={series.zero} class="zero" />
    {#each series.lines as l (l.p.id)}
      <path d={l.d} stroke={themedColor(l.p.color, app.theme)} />
    {/each}
  </svg>
  <figcaption class="small">
    {#each series.lines as l (l.p.id)}
      <span><i style:background={themedColor(l.p.color, app.theme)}></i>{l.p.name} <span class="num muted">{l.p.life}</span></span>
    {/each}
  </figcaption>
</figure>

<style>
  .graph {
    margin: 0 1.1rem 0.8rem;
    display: grid;
    gap: 0.4rem;
  }
  svg {
    width: 100%;
    height: 150px;
    background: var(--ink-2);
    border-radius: var(--r-sm);
  }
  path {
    fill: none;
    stroke-width: 2.2;
    vector-effect: non-scaling-stroke;
    stroke-linejoin: round;
  }
  .zero {
    stroke: var(--line);
    stroke-dasharray: 4 4;
    vector-effect: non-scaling-stroke;
  }
  figcaption {
    display: flex;
    flex-wrap: wrap;
    gap: 0.3rem 0.9rem;
  }
  figcaption i {
    display: inline-block;
    width: 9px;
    height: 9px;
    border-radius: 50%;
    margin-right: 0.3rem;
  }
</style>
