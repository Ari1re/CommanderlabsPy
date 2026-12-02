<!--
Stats from saved games, filterable by format and pod size: win rates by
player, deck and seat, matchups, game and turn length, and highlights
(streaks, archnemesis, most commander damage, first and last out).
Games saved before 0.43 have no seat, knock-out or turn-time data; they
count where they can.
-->
<script lang="ts">
  import type { GameRecord } from '../../lib/game.svelte';

  let { history }: { history: (GameRecord & { id: number })[] } = $props();

  let mode = $state('all');
  let pod = $state('all');
  let modes = $derived([...new Set(history.map((g) => g.mode).filter(Boolean))] as string[]);
  let pods = $derived([...new Set(history.map((g) => g.players.length))].sort((a, b) => a - b));
  let games = $derived(history.filter((g) => (mode === 'all' || g.mode === mode) && (pod === 'all' || g.players.length === Number(pod))));

  const pct = (w: number, n: number) => (n ? `${Math.round((w / n) * 100)}%` : '—');
  const secs = (ms: number) => {
    const s = Math.round(ms / 1000);
    return s >= 60 ? `${Math.floor(s / 60)}m ${s % 60}s` : `${s}s`;
  };

  /** Players and decks: games, wins, win rate. */
  let table = $derived.by(() => {
    const by = new Map<string, { label: string; kind: string; games: number; wins: number }>();
    for (const g of games) {
      for (const p of g.players) {
        for (const [key, label, kind] of [[`p:${p.name}`, p.name, 'Player'], ...(p.deck ? [[`d:${p.deck}`, p.deck, 'Deck']] : [])] as [string, string, string][]) {
          const row = by.get(key) ?? { label, kind, games: 0, wins: 0 };
          row.games++;
          if (p.won) row.wins++;
          by.set(key, row);
        }
      }
    }
    return [...by.values()].sort((a, b) => b.games - a.games || b.wins - a.wins).slice(0, 14);
  });

  /** Win rate by seat in turn order (1 = went first). */
  let seats = $derived.by(() => {
    const rows: { games: number; wins: number }[] = [];
    for (const g of games) {
      for (const p of g.players) {
        if (!p.seat) continue;
        const r = (rows[p.seat - 1] ??= { games: 0, wins: 0 });
        r.games++;
        if (p.won) r.wins++;
      }
    }
    return rows.map((r, i) => ({ seat: i + 1, ...r })).filter((r) => r.games);
  });

  let lengths = $derived.by(() => {
    const timed = games.filter((g) => g.minutes > 0);
    const turned = games.filter((g) => g.turns > 0);
    return {
      minutes: timed.length ? Math.round(timed.reduce((a, g) => a + g.minutes, 0) / timed.length) : null,
      turn: turned.length ? (turned.reduce((a, g) => a + g.turns, 0) / turned.length).toFixed(1) : null,
    };
  });

  /** Average turn length per player (games with turn tracking). */
  let turnTimes = $derived.by(() => {
    const by = new Map<string, { ms: number; turns: number }>();
    for (const g of games) for (const p of g.players) {
      if (!p.turnsTaken) continue;
      const r = by.get(p.name) ?? { ms: 0, turns: 0 };
      r.ms += p.turnMs ?? 0;
      r.turns += p.turnsTaken;
      by.set(p.name, r);
    }
    return [...by.entries()].map(([name, r]) => ({ name, avg: r.ms / r.turns, turns: r.turns })).sort((a, b) => b.avg - a.avg);
  });

  /** Deck against deck: how often the first beat the second when both played. */
  let matchups = $derived.by(() => {
    const by = new Map<string, { a: string; b: string; games: number; wins: number }>();
    for (const g of games) {
      const decks = g.players.filter((p) => p.deck);
      for (const x of decks) for (const y of decks) {
        if (x === y || x.deck === y.deck) continue;
        const key = `${x.deck}\u0000${y.deck}`;
        const r = by.get(key) ?? { a: x.deck!, b: y.deck!, games: 0, wins: 0 };
        r.games++;
        if (x.won) r.wins++;
        by.set(key, r);
      }
    }
    return [...by.values()].filter((r) => r.games >= 2).sort((a, b) => b.games - a.games || b.wins / b.games - a.wins / a.games).slice(0, 10);
  });

  let highlights = $derived.by(() => {
    const out: { label: string; value: string }[] = [];
    // Longest win streak (games in date order).
    const chrono = [...games].sort((a, b) => a.date - b.date);
    const streak = new Map<string, number>();
    let best = { name: '', n: 0 };
    for (const g of chrono) {
      for (const p of g.players) {
        const n = p.won ? (streak.get(p.name) ?? 0) + 1 : 0;
        streak.set(p.name, n);
        if (n > best.n) best = { name: p.name, n };
      }
    }
    if (best.n >= 2) out.push({ label: 'Longest win streak', value: `${best.name} · ${best.n} in a row` });

    // Archnemesis: who wins most of the games someone else loses.
    const nemesis = new Map<string, number>();
    for (const g of games) {
      const winners = g.players.filter((p) => p.won).map((p) => p.name);
      for (const loser of g.players.filter((p) => !p.won)) for (const w of winners) {
        const k = `${loser.name}\u0000${w}`;
        nemesis.set(k, (nemesis.get(k) ?? 0) + 1);
      }
    }
    const top = [...nemesis.entries()].sort((a, b) => b[1] - a[1])[0];
    if (top && top[1] >= 2) {
      const [loser, w] = top[0].split('\u0000');
      out.push({ label: 'Archnemesis', value: `${w} has beaten ${loser} ${top[1]} times` });
    }

    const count = (pick: (g: GameRecord) => string | null | undefined) => {
      const m = new Map<string, number>();
      for (const g of games) {
        const n = pick(g);
        if (n) m.set(n, (m.get(n) ?? 0) + 1);
      }
      return [...m.entries()].sort((a, b) => b[1] - a[1])[0];
    };
    const firstOut = count((g) => g.players.find((p) => p.outOrder === 1)?.name);
    if (firstOut) out.push({ label: 'First out most often', value: `${firstOut[0]} · ${firstOut[1]} game${firstOut[1] > 1 ? 's' : ''}` });
    const lastOut = count((g) => {
      const losers = g.players.filter((p) => !p.won && p.outOrder);
      return losers.sort((a, b) => (b.outOrder ?? 0) - (a.outOrder ?? 0))[0]?.name;
    });
    if (lastOut) out.push({ label: 'Runner-up most often', value: `${lastOut[0]} · ${lastOut[1]} game${lastOut[1] > 1 ? 's' : ''}` });

    const cmd = new Map<string, number>();
    for (const g of games) for (const p of g.players) if (p.cmdDealt) cmd.set(p.name, (cmd.get(p.name) ?? 0) + p.cmdDealt);
    const most = [...cmd.entries()].sort((a, b) => b[1] - a[1])[0];
    if (most) out.push({ label: 'Most commander damage', value: `${most[0]} · ${most[1]} total` });

    const topDeck = table.filter((r) => r.kind === 'Deck' && r.games >= 3).sort((a, b) => b.wins / b.games - a.wins / a.games)[0];
    if (topDeck) out.push({ label: 'Top deck (3+ games)', value: `${topDeck.label} · ${pct(topDeck.wins, topDeck.games)}` });
    return out;
  });
</script>

<div class="filters">
  <label>
    <span class="small muted">Format</span>
    <select class="input" bind:value={mode}>
      <option value="all">All formats</option>
      {#each modes as m (m)}<option value={m}>{m}</option>{/each}
    </select>
  </label>
  <label>
    <span class="small muted">Pod size</span>
    <select class="input" bind:value={pod}>
      <option value="all">Any</option>
      {#each pods as n (n)}<option value={String(n)}>{n} players</option>{/each}
    </select>
  </label>
  <span class="small muted count">{games.length} game{games.length === 1 ? '' : 's'}</span>
</div>

{#if !games.length}
  <p class="muted">No saved games match.</p>
{:else}
  <div class="tiles">
    <div class="tile"><span class="small muted">Average game</span><b>{lengths.minutes != null ? `${lengths.minutes} min` : '—'}</b></div>
    <div class="tile"><span class="small muted">Usually ends on turn</span><b>{lengths.turn ?? '—'}</b></div>
    {#each highlights as h (h.label)}
      <div class="tile"><span class="small muted">{h.label}</span><b class="hl">{h.value}</b></div>
    {/each}
  </div>

  <table class="stats">
    <thead><tr><th>Player or deck</th><th class="num">Games</th><th class="num">Wins</th><th class="num">Win rate</th></tr></thead>
    <tbody>
      {#each table as r (r.kind + r.label)}
        <tr><td>{r.label} <span class="small muted">{r.kind}</span></td><td class="num">{r.games}</td><td class="num">{r.wins}</td><td class="num">{pct(r.wins, r.games)}</td></tr>
      {/each}
    </tbody>
  </table>

  {#if seats.length}
    <h3>Win rate by seat</h3>
    <div class="bars">
      {#each seats as r (r.seat)}
        <div class="bar">
          <span class="small">{r.seat === 1 ? 'Went first' : `Seat ${r.seat}`}</span>
          <span class="track"><i style:width={pct(r.wins, r.games)}></i></span>
          <span class="num small">{pct(r.wins, r.games)} <span class="muted">of {r.games}</span></span>
        </div>
      {/each}
    </div>
  {/if}

  {#if turnTimes.length}
    <h3>Average turn length</h3>
    <div class="bars">
      {#each turnTimes as r (r.name)}
        <div class="bar">
          <span class="small">{r.name}</span>
          <span class="track"><i style:width="{Math.min(100, (r.avg / turnTimes[0].avg) * 100)}%"></i></span>
          <span class="num small">{secs(r.avg)} <span class="muted">· {r.turns} turns</span></span>
        </div>
      {/each}
    </div>
  {/if}

  {#if matchups.length}
    <h3>Deck matchups</h3>
    <table class="stats">
      <thead><tr><th>Deck</th><th>Against</th><th class="num">Games</th><th class="num">Win rate</th></tr></thead>
      <tbody>
        {#each matchups as r (r.a + r.b)}
          <tr><td>{r.a}</td><td>{r.b}</td><td class="num">{r.games}</td><td class="num">{pct(r.wins, r.games)}</td></tr>
        {/each}
      </tbody>
    </table>
  {/if}
{/if}

<style>
  .filters {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 0.75rem;
  }
  .filters label {
    display: grid;
    gap: 0.2rem;
  }
  .count {
    margin-left: auto;
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
    gap: 0.5rem;
  }
  .tile {
    display: grid;
    gap: 0.2rem;
    padding: 0.7rem 0.8rem;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--panel);
  }
  .tile b {
    font-family: var(--display);
    font-size: 1.4rem;
    font-weight: 400;
    color: var(--brass-strong);
  }
  .tile b.hl {
    font-family: var(--body);
    font-size: 0.95rem;
    font-weight: 700;
    color: var(--text);
  }
  h3 {
    margin: 0.5rem 0 0;
    font-size: 1rem;
  }
  .stats {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.92rem;
  }
  .stats th {
    text-align: left;
    font-weight: 700;
    color: var(--text-2);
    padding: 0.4rem 0.5rem;
    border-bottom: 1px solid var(--line);
  }
  .stats td {
    padding: 0.45rem 0.5rem;
    border-bottom: 1px solid var(--line-soft);
  }
  .stats .num {
    text-align: right;
  }
  .bars {
    display: grid;
    gap: 0.35rem;
  }
  .bar {
    display: grid;
    grid-template-columns: 7.5rem minmax(0, 1fr) 8rem;
    align-items: center;
    gap: 0.6rem;
  }
  .track {
    height: 8px;
    border-radius: 99px;
    background: var(--line-soft);
    overflow: hidden;
  }
  .track i {
    display: block;
    height: 100%;
    background: var(--brass);
  }
</style>
