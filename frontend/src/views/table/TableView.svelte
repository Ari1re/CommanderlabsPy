<!--
The game in progress, as this seat sees it: opponents across the top, the
turn and stack in the middle, your battlefield, hand and the prompt at the
bottom. Forge (through table.rs) decides everything; this only shows the
state and sends clicks: a card, a player, a stack item, OK/Cancel, Undo.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { app } from '../../lib/store.svelte';
  import { PHASES, table, type TCard, type TGame, type TPlayer } from '../../lib/table.svelte';
  import Icon from '../../components/Icon.svelte';
  import TableCard from './TableCard.svelte';
  import AskDialog from './AskDialog.svelte';

  let { game }: { game: TGame } = $props();

  let view = $derived(table.view!);
  let me = $derived(game.players.find((p) => p.id === game.me) ?? game.players[0]);
  let opponents = $derived(game.players.filter((p) => p.id !== me?.id));
  let prompt = $derived(game.prompt);
  /** Forge's prompt without the turn/phase/stack lines the table already shows. */
  let promptText = $derived(
    (prompt.message ?? '')
      .split('\n')
      .filter((l) => !/^(Priority|Turn|Phase|Stack):/.test(l.trim()))
      .join('\n')
      .trim() || (prompt.ok ? (game.stack.length ? 'Respond, or pass to let the top of the stack resolve.' : 'Your priority: play something or pass.') : ''),
  );
  let selectable = $derived(new Set(prompt.selectable ?? []));
  let chosen = $derived(new Set(prompt.chosen ?? []));
  let actionable = $derived(new Set(prompt.actionable ?? []));
  let targets = $derived(new Set(prompt.targets ?? []));
  let ask = $derived(view.asks[0] ?? null);
  let zone = $state<{ title: string; cards: TCard[] } | null>(null);
  let showLog = $state(false);
  let showStops = $state(false);
  let menu = $state(false);
  let phaseIndex = $derived(PHASES.findIndex((p) => p.id === game.phase));
  let activeName = $derived(game.players.find((p) => p.id === game.active)?.name ?? '');
  let myTurn = $derived(game.active === me?.id);

  // 3D table (like Manafold's) or the flat 2D one; remembered.
  const MODE_KEY = 'cl.tableMode';
  let mode = $state<'3d' | '2d'>(readMode());
  function readMode(): '3d' | '2d' {
    try {
      const m = localStorage.getItem(MODE_KEY);
      if (m === '2d' || m === '3d') return m;
    } catch {
      /* default */
    }
    return '3d';
  }
  function setMode(m: '3d' | '2d') {
    mode = m;
    try {
      localStorage.setItem(MODE_KEY, m);
    } catch {
      /* this visit only */
    }
  }
  const Table3D = import('./Table3D.svelte');

  const STOPS_KEY = 'cl.tableStops';
  let stops = $state<{ own: string[]; others: string[] }>(loadStops());
  function loadStops() {
    try {
      const s = JSON.parse(localStorage.getItem(STOPS_KEY) ?? '');
      if (Array.isArray(s.own) && Array.isArray(s.others)) return s;
    } catch {
      /* default */
    }
    return { own: ['UPKEEP', 'MAIN1', 'COMBAT_DECLARE_BLOCKERS', 'MAIN2'], others: ['COMBAT_DECLARE_BLOCKERS', 'END_OF_TURN'] };
  }
  async function saveStops() {
    try {
      localStorage.setItem(STOPS_KEY, JSON.stringify(stops));
    } catch {
      /* this visit only */
    }
    await table.stops(stops.own, stops.others);
  }
  function toggleStop(list: 'own' | 'others', id: string) {
    stops = { ...stops, [list]: stops[list].includes(id) ? stops[list].filter((x) => x !== id) : [...stops[list], id] };
    saveStops();
  }

  onMount(() => {
    saveStops();
    const key = (e: KeyboardEvent) => {
      if (ask || (e.target as HTMLElement)?.tagName === 'INPUT') return;
      if ((e.key === ' ' || e.key === 'Enter') && prompt.ok) {
        e.preventDefault();
        table.act('ok');
      } else if (e.key === 'Escape' && prompt.cancel) {
        table.act('cancel');
      } else if ((e.ctrlKey || e.metaKey) && e.key === 'z') {
        table.act('undo');
      }
    };
    window.addEventListener('keydown', key);
    return () => window.removeEventListener('keydown', key);
  });

  async function inspect(c: TCard) {
    const name = c.faceDown ? c.realName : c.name;
    if (!name) return;
    try {
      app.inspect = await api('card', { name });
    } catch {
      app.toast(`${name}: ${c.text ?? ''}`, 'info', 6000);
    }
  }

  function clickCard(c: TCard) {
    table.act('card', c.id);
  }

  function groups(p: TPlayer) {
    const attached = new Map<number, TCard[]>();
    for (const c of p.battlefield) if (c.attachedTo !== undefined) attached.set(c.attachedTo, [...(attached.get(c.attachedTo) ?? []), c]);
    const top = p.battlefield.filter((c) => c.attachedTo === undefined || !p.battlefield.some((h) => h.id === c.attachedTo));
    const isLand = (c: TCard) => /\bLand\b/.test(c.type ?? '') && !/\bCreature\b/.test(c.type ?? '');
    const isCreature = (c: TCard) => /\bCreature\b/.test(c.type ?? '');
    return {
      creatures: top.filter(isCreature),
      other: top.filter((c) => !isCreature(c) && !isLand(c)),
      lands: top.filter(isLand),
      attached,
    };
  }

  function name(id: number) {
    return game.players.find((p) => p.id === id)?.name ?? '';
  }

  const MANA: [string, string][] = [['W', '#f4efd2'], ['U', '#7fb3e8'], ['B', '#9d8fa8'], ['R', '#e8836b'], ['G', '#7cc48a'], ['C', '#c9c3bb']];
  const BYTE: Record<string, number> = { W: 1, U: 2, B: 4, R: 8, G: 16, C: 0 };
</script>

{#snippet mat(p: TPlayer, mine: boolean)}
  {@const g = groups(p)}
  <section class="mat" class:mine class:active={game.active === p.id} class:lost={p.lost}>
    <header class="who">
      <button class="pbtn" class:target={targets.has(p.id)} onclick={() => table.act('player', p.id)} title="Select {p.name}">
        <span class="avatar">{p.name.slice(0, 1).toUpperCase()}</span>
        <span class="pname">{p.name}{#if p.ai}<span class="badge">AI</span>{/if}</span>
      </button>
      <span class="life" title="Life">{p.life}</span>
      {#if p.poison}<span class="chip-s poison" title="Poison">☠ {p.poison}</span>{/if}
      {#each p.commanderDamage as d (d.from)}<span class="chip-s" title="Commander damage from {d.name}">⚔ {d.damage}</span>{/each}
      <span class="spacer"></span>
      {#each MANA as [c, col] (c)}{#if p.mana[c]}<button class="pool" style:background={col} disabled={!mine} onclick={() => table.act('mana', BYTE[c])}>{p.mana[c]}</button>{/if}{/each}
      <span class="small muted" title="Hand · Library">✋{p.handCount} · 📚{p.libraryCount}</span>
      <button class="zbtn" onclick={() => (zone = { title: `${p.name} · Graveyard`, cards: p.graveyard })}>GY {p.graveyard.length}</button>
      <button class="zbtn" onclick={() => (zone = { title: `${p.name} · Exile`, cards: p.exile })}>Ex {p.exile.length}</button>
    </header>
    <div class="field">
      {#if p.command.length}
        <div class="rowc command">
          {#each p.command as c (c.id)}
            <TableCard card={c} size="sm" selectable={selectable.has(c.id)} chosen={chosen.has(c.id)} actionable={actionable.has(c.id)} onclick={clickCard} oninspect={inspect} />
          {/each}
        </div>
      {/if}
      {#each [g.creatures, g.other, g.lands] as row, r (r)}
        {#if row.length}
          <div class="rowc">
            {#each row as c (c.id)}
              <div class="stackc">
                <TableCard card={c} size={mine ? 'md' : 'sm'} selectable={selectable.has(c.id)} chosen={chosen.has(c.id)} actionable={actionable.has(c.id)} onclick={clickCard} oninspect={inspect} />
                {#each g.attached.get(c.id) ?? [] as a (a.id)}
                  <div class="attached"><TableCard card={a} size="sm" selectable={selectable.has(a.id)} chosen={chosen.has(a.id)} onclick={clickCard} oninspect={inspect} /></div>
                {/each}
              </div>
            {/each}
          </div>
        {/if}
      {/each}
      {#if !p.battlefield.length && !p.command.length}<p class="small muted empty">No permanents</p>{/if}
    </div>
  </section>
{/snippet}

<div class="table" class:three={mode === '3d'}>
  <div class="mode segmented" role="group" aria-label="Table view">
    <button aria-pressed={mode === '3d'} onclick={() => setMode('3d')}>3D</button>
    <button aria-pressed={mode === '2d'} onclick={() => setMode('2d')}>2D</button>
  </div>
  {#if mode === '3d'}
    <div class="stage">
      {#await Table3D then mod}
        <mod.default
          {game}
          {selectable}
          {chosen}
          {actionable}
          {targets}
          oncard={clickCard}
          onplayer={(id: number) => table.act('player', id)}
          oninspect={inspect}
          onzone={(title: string, cards: TCard[]) => (zone = { title, cards })}
        />
      {:catch}
        <p class="muted">The 3D table couldn't load. Use 2D.</p>
      {/await}
    </div>
  {:else}
  <div class="opps" style:--n={opponents.length}>
    {#each opponents as p (p.id)}{@render mat(p, false)}{/each}
  </div>
  {/if}

  <div class="middle">
    <div class="phases" title="{activeName}'s turn">
      <span class="turn">T{game.turn} · <b>{myTurn ? 'Your turn' : activeName}</b></span>
      {#each PHASES as ph, i (ph.id)}
        <span class="ph" class:now={i === phaseIndex} class:past={i < phaseIndex} title={ph.label}>{ph.short}</span>
      {/each}
    </div>
    {#if game.stack.length}
      <div class="stack">
        <span class="small muted">Stack</span>
        {#each game.stack as s, i (s.id)}
          <button class="sitem" class:target={targets.has(s.id)} class:top={i === 0} onclick={() => table.act('stack', s.id)}>
            {#if s.source}<TableCard card={s.source} size="sm" oninspect={inspect} />{/if}
            <span class="stext"><b>{s.player !== undefined ? name(s.player) : ''}</b> {s.text}</span>
          </button>
        {/each}
      </div>
    {/if}
  </div>

  {#if me && mode === '2d'}{@render mat(me, true)}{/if}

  <div class="dock">
    <div class="prompt" class:waiting={!prompt.ok && !prompt.cancel}>
      <p class="ptext">{promptText || (myTurn ? '' : `Waiting for ${activeName}…`)}</p>
      <div class="buttons">
        <button class="btn ghost" title="Undo (Ctrl+Z)" onclick={() => table.act('undo')}><Icon name="back" size={15} /> Undo</button>
        {#if prompt.cancel}<button class="btn" onclick={() => table.act('cancel')}>{prompt.cancel}</button>{/if}
        {#if prompt.ok}<button class="btn primary" onclick={() => table.act('ok')}>{prompt.ok}</button>{/if}
        <div class="menuwrap">
          <button class="btn ghost" aria-label="More" onclick={() => (menu = !menu)}><Icon name="more" size={16} /></button>
          {#if menu}
            <div class="menu" role="menu">
              <button role="menuitem" onclick={() => { menu = false; showStops = !showStops; }}>Where to stop…</button>
              <button role="menuitem" onclick={() => { menu = false; showLog = !showLog; }}>Game log</button>
              <button role="menuitem" onclick={() => { menu = false; table.act('alpha'); }}>Attack with everything</button>
              <button role="menuitem" class="danger" onclick={() => { menu = false; if (confirm('Concede this game?')) table.act('concede'); }}>Concede</button>
            </div>
          {/if}
        </div>
      </div>
    </div>
    <div class="hand">
      {#each me?.hand ?? [] as c (c.id)}
        <TableCard card={c} size="lg" selectable={selectable.has(c.id)} chosen={chosen.has(c.id)} actionable={actionable.has(c.id)} onclick={clickCard} oninspect={inspect} />
      {/each}
    </div>
  </div>

  {#if view.notes.length}
    <div class="note small">{view.notes[view.notes.length - 1]}</div>
  {/if}

  {#if ask}
    <div class="overlay">
      <AskDialog {ask} onanswer={(v) => table.reply(ask.id, v)} oninspect={inspect} playerName={name} />
    </div>
  {/if}

  {#if zone}
    <div class="overlay" role="presentation" onclick={(e) => { if (e.target === e.currentTarget) zone = null; }}>
      <div class="panel zone">
        <div class="row"><b>{zone.title}</b><span class="spacer"></span><button class="btn ghost" onclick={() => (zone = null)}><Icon name="close" size={16} /></button></div>
        <div class="zcards">
          {#each [...zone.cards].reverse() as c (c.id)}
            <TableCard card={c} size="md" selectable={selectable.has(c.id)} chosen={chosen.has(c.id)} onclick={clickCard} oninspect={inspect} />
          {:else}<p class="muted">Empty.</p>{/each}
        </div>
      </div>
    </div>
  {/if}

  {#if showStops}
    <div class="overlay" role="presentation" onclick={(e) => { if (e.target === e.currentTarget) showStops = false; }}>
      <div class="panel zone">
        <div class="row"><b>Where the game stops for you</b><span class="spacer"></span><button class="btn ghost" onclick={() => (showStops = false)}><Icon name="close" size={16} /></button></div>
        <p class="small muted">With an empty stack, the game passes for you everywhere else. You always get to respond when something is cast or triggers.</p>
        <table class="stops">
          <thead><tr><th></th><th>Your turn</th><th>Others' turns</th></tr></thead>
          <tbody>
            {#each PHASES as ph (ph.id)}
              <tr>
                <td>{ph.label}</td>
                <td><input type="checkbox" checked={stops.own.includes(ph.id)} onchange={() => toggleStop('own', ph.id)} /></td>
                <td><input type="checkbox" checked={stops.others.includes(ph.id)} onchange={() => toggleStop('others', ph.id)} /></td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </div>
  {/if}

  {#if showLog}
    <aside class="log panel">
      <div class="row"><b>Game log</b><span class="spacer"></span><button class="btn ghost" onclick={() => (showLog = false)}><Icon name="close" size={16} /></button></div>
      <ol>{#each game.log as l, i (i)}<li class="small">{l}</li>{/each}</ol>
    </aside>
  {/if}
</div>

<style>
  .mode {
    align-self: flex-end;
    z-index: 3;
  }
  .table.three {
    position: relative;
  }
  .stage {
    height: calc(100dvh - 260px);
    min-height: 420px;
  }
  .table.three .middle {
    position: absolute;
    top: 44px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 4;
    pointer-events: none;
    max-width: min(720px, 90%);
  }
  /* Manafold-style fanned hand: cards overlap and rise on hover. */
  .table.three .hand {
    padding-left: 34px;
    overflow: visible;
  }
  .table.three .hand > :global(.tcard) {
    margin-left: -30px;
    transition: transform 0.15s ease, margin 0.15s ease;
    box-shadow: -6px 0 14px rgba(0, 0, 0, 0.45);
  }
  .table.three .hand > :global(.tcard:hover) {
    transform: translateY(-26px) scale(1.06);
    margin-right: 22px;
    z-index: 2;
  }
  .table.three .middle > :global(*) {
    pointer-events: auto;
  }
  .table {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: calc(100dvh - 40px);
    padding-bottom: 190px;
    background: radial-gradient(ellipse at center, color-mix(in srgb, var(--brass) 6%, transparent), transparent 70%);
  }
  .opps {
    display: grid;
    gap: 8px;
    grid-template-columns: repeat(var(--n), minmax(260px, 1fr));
    overflow-x: auto;
  }
  .mat {
    border: 1px solid var(--line);
    border-radius: 12px;
    background: color-mix(in srgb, var(--panel) 85%, transparent);
    padding: 6px;
    min-width: 0;
  }
  .mat.active {
    border-color: var(--brass);
    box-shadow: 0 0 0 1px var(--brass);
  }
  .mat.lost {
    opacity: 0.45;
  }
  .who {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .pbtn {
    display: flex;
    align-items: center;
    gap: 6px;
    background: none;
    border: 1px solid transparent;
    color: inherit;
    padding: 2px 6px 2px 2px;
    border-radius: 99px;
    cursor: pointer;
  }
  .pbtn.target {
    border-color: var(--brass);
    box-shadow: 0 0 8px var(--brass);
  }
  .avatar {
    width: 26px;
    height: 26px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--brass);
    color: var(--brass-ink);
    font-weight: 700;
  }
  .pname {
    font-weight: 600;
    max-width: 150px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .life {
    font-size: 1.4em;
    font-weight: 800;
    font-variant-numeric: tabular-nums;
  }
  .chip-s {
    font-size: 0.8em;
    padding: 1px 6px;
    border-radius: 99px;
    background: var(--line-soft);
  }
  .poison {
    color: #9fe3a6;
  }
  .pool {
    border: none;
    border-radius: 50%;
    width: 22px;
    height: 22px;
    font-weight: 700;
    color: #111;
    cursor: pointer;
  }
  .zbtn {
    font-size: 0.75em;
    padding: 2px 6px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: transparent;
    color: inherit;
    cursor: pointer;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    margin-top: 4px;
  }
  .rowc {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: flex-start;
  }
  .command {
    float: right;
  }
  .stackc {
    position: relative;
    display: flex;
  }
  .attached {
    margin-left: -30px;
    margin-top: 14px;
  }
  .empty {
    margin: 6px 0;
  }
  .mine .field {
    min-height: 110px;
  }
  .middle {
    display: flex;
    flex-direction: column;
    gap: 6px;
    align-items: center;
  }
  .phases {
    display: flex;
    gap: 3px;
    align-items: center;
    flex-wrap: wrap;
    justify-content: center;
    font-size: 0.78em;
  }
  .turn {
    margin-right: 6px;
  }
  .ph {
    padding: 2px 5px;
    border-radius: 5px;
    background: var(--line-soft);
    opacity: 0.6;
  }
  .ph.past {
    opacity: 0.35;
  }
  .ph.now {
    opacity: 1;
    background: var(--brass);
    color: var(--brass-ink);
    font-weight: 700;
  }
  .stack {
    display: flex;
    flex-direction: column;
    gap: 4px;
    width: min(560px, 100%);
  }
  .sitem {
    display: flex;
    gap: 8px;
    align-items: center;
    text-align: left;
    border: 1px solid var(--line);
    border-radius: 8px;
    padding: 4px;
    background: var(--panel);
    color: inherit;
    cursor: pointer;
  }
  .sitem.top {
    border-color: var(--brass);
  }
  .sitem.target {
    box-shadow: 0 0 8px var(--brass);
  }
  .stext {
    font-size: 0.85em;
  }
  .dock {
    position: fixed;
    left: var(--rail);
    right: 0;
    bottom: 0;
    z-index: 20;
    background: linear-gradient(transparent, var(--ink) 22%);
    padding: 16px 12px 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  @media (max-width: 760px) {
    .dock {
      left: 0;
      bottom: calc(var(--tabbar) + var(--safe-bottom));
    }
    .opps {
      grid-template-columns: repeat(var(--n), minmax(230px, 85vw));
    }
    .table {
      padding-bottom: 260px;
    }
    .opps .mat {
      max-height: 34vh;
      overflow: auto;
    }
    .hand {
      justify-content: flex-start;
    }
  }
  .prompt {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
    border: 1px solid var(--brass);
    border-radius: 10px;
    padding: 6px 10px;
    background: var(--panel);
  }
  .prompt.waiting {
    border-color: var(--line);
  }
  .ptext {
    white-space: pre-line;
  }
  .prompt p {
    margin: 0;
    flex: 1;
    min-width: 160px;
    font-size: 0.92em;
  }
  .buttons {
    display: flex;
    gap: 6px;
    align-items: center;
  }
  .hand {
    display: flex;
    gap: 6px;
    overflow-x: auto;
    padding: 4px 2px;
    justify-content: center;
  }
  .menuwrap {
    position: relative;
  }
  .menu {
    position: absolute;
    right: 0;
    bottom: 110%;
    display: grid;
    min-width: 200px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 4px;
    z-index: 5;
  }
  .menu button {
    text-align: left;
    background: none;
    border: none;
    color: inherit;
    padding: 8px 10px;
    border-radius: 6px;
    cursor: pointer;
  }
  .menu button:hover {
    background: var(--line-soft);
  }
  .menu .danger {
    color: #e86a5f;
  }
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 40;
    background: rgba(0, 0, 0, 0.45);
    display: grid;
    place-items: center;
    padding: 16px;
  }
  .overlay > :global(*) {
    width: min(640px, 100%);
  }
  .zone {
    padding: 12px;
    max-height: 80vh;
    overflow: auto;
  }
  .zcards {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 8px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .spacer {
    flex: 1;
  }
  .note {
    position: fixed;
    top: 12px;
    left: 50%;
    transform: translateX(-50%);
    background: var(--panel);
    border: 1px solid var(--line);
    padding: 6px 12px;
    border-radius: 99px;
    z-index: 30;
  }
  .log {
    position: fixed;
    right: 10px;
    top: 10px;
    bottom: 200px;
    width: min(340px, 90vw);
    overflow: auto;
    z-index: 35;
    padding: 10px;
  }
  .log ol {
    padding-left: 16px;
  }
  .stops {
    width: 100%;
    border-collapse: collapse;
    margin-top: 8px;
  }
  .stops td,
  .stops th {
    padding: 4px;
    text-align: center;
    border-bottom: 1px solid var(--line-soft);
  }
  .stops td:first-child {
    text-align: left;
  }
</style>
