<!--
Game tracker: life totals, commander damage, counters (poison, commander
tax, speed, the Ring, custom ones), storm, turns and a chess clock (with
Blitz increments), with each format's rules (Commander, Pauper Commander,
Two-Headed Giant, duels…) and the Planechase, Archenemy and best-of-three
variants. Up to 8 players. The game in progress survives closing the app;
finished games are saved (`game_record`) for history and stats
(components/game/GameStats.svelte). State lives in lib/game.svelte.ts.
Other phones can join the table over the local network and play their
own seat (lib/lan.svelte.ts): Invite phones in the game menu, Join a game
on the setup screen.

Things to work on:
- ~1,150 lines; player layout code could move into components/game/.
-->
<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { api } from '../lib/api';
  import { app } from '../lib/store.svelte';
  import { cmdLethalOf, game, screen, GAME_MODES, gameMode, LAYOUTS, layoutOf, MANA_COLORS, MAX_PLAYERS, newPlayer, outReason, panelRotation, PLAYER_COLORS, shuffled, variantDecks, type GameRecord, type Layout, type Player, type VariantCard, themedColor } from '../lib/game.svelte';
  import { link } from '../lib/lan.svelte';
  import type { CardView, DeckSummary } from '../lib/types';
  import { symbolUrl } from '../lib/util';
  import Icon from '../components/Icon.svelte';
  import ThemeEmblem from '../components/ThemeEmblem.svelte';
  import { THEMES } from '../lib/themes';
  import PlayerPanel from '../components/game/PlayerPanel.svelte';
  import CountersSheet from '../components/game/CountersSheet.svelte';
  import DiceTray from '../components/game/DiceTray.svelte';
  import VariantSheet from '../components/game/VariantSheet.svelte';
  import Victory from '../components/game/Victory.svelte';
  import LifeGraph from '../components/game/LifeGraph.svelte';
  import GameStats from '../components/game/GameStats.svelte';
  import TableShare from '../components/game/TableShare.svelte';
  import JoinTable from '../components/game/JoinTable.svelte';

  // --- Setup ----------------------------------------------------------------
  const saved = game.state;
  let count = $state(saved?.players.length ?? 4);
  let mode = $state(saved?.mode ?? 'commander');
  let startLife = $state(saved?.startLife ?? 40);
  let customLife = $state('');
  let layout = $state<Layout>(saved ? layoutOf(saved) : 'table');
  let cmdLowersLife = $state(saved?.cmdLowersLife ?? true);
  let lowLifeFx = $state(saved?.lowLifeFx ?? true);
  let turns = $state(saved?.turns ?? true);
  let clockMinutes = $state(saved?.clockMinutes ?? 0);
  let clockIncrement = $state(saved?.clockIncrement ?? 0);
  let planechase = $state(!!saved?.planar);
  let archenemy = $state(!!saved?.archenemy);
  let archPlayer = $state(saved?.archenemy?.player ?? 0);
  let bestOf3 = $state(!!saved?.match);
  let players = $state<Player[]>(saved?.players.filter((p) => !p.device).map((p) => ({ ...p, device: null })) ?? Array.from({ length: MAX_PLAYERS }, (_, i) => newPlayer(i, 40)));
  while (players.length < MAX_PLAYERS) players.push(newPlayer(players.length, 40));
  /** Join a game on another phone: the dialog, and a code from a scanned link. */
  let joining = $state(false);
  let joinCode = $state('');
  let decks = $state<DeckSummary[]>([]);
  let history = $state<(GameRecord & { id: number })[]>([]);

  onMount(async () => {
    try {
      decks = await api<DeckSummary[]>('list_decks');
    } catch {
      decks = [];
    }
    loadHistory();
    // Opened from a scanned "join this game" QR code (commanderlab://game/…).
    if (app.pendingJoin) {
      joinCode = app.pendingJoin;
      app.pendingJoin = null;
      joining = true;
    }
    // Back on a joined table (e.g. after switching tabs).
    if (link.joined && !game.playing) enterPlay();
  });

  async function loadHistory() {
    try {
      history = await api('games');
    } catch {
      history = [];
    }
  }

  function pickDeck(p: Player, name: string) {
    const d = decks.find((x) => x.name === name);
    p.deck = d?.name ?? null;
    p.image = d?.image ?? '';
    if (d) {
      p.partner = d.commanders.length > 1;
      if (/^Player \d+$/.test(p.name) || decks.some((x) => x.name === p.name || x.commanders[0]?.split(',')[0] === p.name)) {
        p.name = d.commanders[0]?.split(',')[0] || d.name;
      }
    }
  }

  let modeInfo = $derived(gameMode(mode));

  function pickMode(id: string) {
    const m = gameMode(id);
    mode = m.id;
    startLife = m.life;
    count = m.players;
  }
  /** Two-Headed Giant needs exactly four seats. */
  let teams = $derived(!!modeInfo.teams);

  /** Planes or schemes from the card data (cached for the session). */
  async function loadVariant(kind: 'planechase' | 'archenemy'): Promise<VariantCard[]> {
    if (!variantDecks[kind]?.length) {
      try {
        variantDecks[kind] = await api<VariantCard[]>('variant_cards', { kind });
      } catch {
        variantDecks[kind] = [];
      }
    }
    return variantDecks[kind];
  }

  async function start() {
    const life = startLife === 0 ? Math.max(1, parseInt(customLife) || 40) : startLife;
    const seats = teams ? 4 : count;
    const planes = planechase ? await loadVariant('planechase') : [];
    const schemes = archenemy && !teams ? await loadVariant('archenemy') : [];
    if (planechase && !planes.length) app.toast('No planes in your card data: update it in Settings to get the planar deck.', 'error');
    if (archenemy && !teams && !schemes.length) app.toast('No schemes in your card data: update it in Settings to get the scheme deck.', 'error');
    const planeOrder = shuffled(planes.map((c) => c.name));
    game.start({
      players: players.slice(0, seats).map((p, i) => ({ ...p, id: i, name: p.name.trim() || `Player ${i + 1}` })),
      teams,
      clockIncrement: clockMinutes > 0 ? clockIncrement : 0,
      planar: planechase ? { order: planeOrder, index: 0, current: planes.find((c) => c.name === planeOrder[0]) ?? null, rollsThisTurn: 0, lastRoll: null } : null,
      archenemy: archenemy && !teams && seats > 2 ? { player: Math.min(archPlayer, seats - 1), order: shuffled(schemes.map((c) => c.name)), index: 0, current: null, ongoing: [] } : null,
      match: bestOf3 ? { id: Date.now(), bestOf: 3, game: 1, wins: {}, draws: 0 } : null,
      startLife: life,
      tableMode: layout !== 'facing',
      layout,
      mode,
      cmdLethal: modeInfo.cmd,
      cmdLowersLife,
      lowLifeFx,
      turns,
      clockMinutes,
    });
    enterPlay();
  }

  // --- Play -------------------------------------------------------------------
  let menu = $state(false);
  let countersFor = $state<number | null>(null);
  let editing = $state<number | null>(null);
  let editValue = $state('');
  let roll = $state<{ label: string; value: string } | null>(null);
  let panel = $state<'main' | 'log' | 'lookup' | 'dice' | 'share'>('main');
  let variantOpen = $state<'planechase' | 'archenemy' | null>(null);
  let stormOpen = $state(false);
  let guest = $derived(!!game.remote);
  let manaOpen = $state(false);
  let ending = $state(false);
  let winner = $state<number | null>(null);
  let lookup = $state('');
  let lookupResults = $state<CardView[]>([]);
  let lookupTimer: ReturnType<typeof setTimeout> | undefined;
  let wakeLock: any = null;
  let ticker: ReturnType<typeof setInterval> | undefined;

  async function enterPlay() {
    game.playing = true;
    clearInterval(ticker);
    ticker = setInterval(() => game.tick(), 1000);
    try {
      wakeLock = await (navigator as any).wakeLock?.request('screen');
    } catch {
      /* not supported */
    }
  }

  function leavePlay() {
    game.playing = false;
    menu = false;
    variantOpen = null;
    countersFor = null;
    game.cmdFrom = null;
    clearInterval(ticker);
    try {
      wakeLock?.release();
    } catch {
      /* ignore */
    }
    wakeLock = null;
  }

  onDestroy(leavePlay);

  /** Esc leaves the table on desktop when nothing else is open. */
  function onkey(e: KeyboardEvent) {
    if (e.key !== 'Escape' || !game.playing) return;
    if (menu || ending || editing !== null || countersFor !== null || manaOpen || variantOpen || game.victory || game.cmdFrom) return;
    leavePlay();
  }

  let s = $derived(game.state);
  let clockOn = $derived((s?.clockMinutes ?? 0) > 0);
  /** Best of three score: "1–0" one-on-one, else who has won a game. */
  let matchScore = $derived.by(() => {
    const m = s?.match;
    if (!s || !m) return '';
    if (s.players.length === 2) return s.players.map((p) => m.wins[p.id] ?? 0).join('–');
    const leaders = s.players.filter((p) => m.wins[p.id]).map((p) => `${p.name} ${m.wins[p.id]}`);
    return leaders.length ? leaders.join(', ') : 'no wins yet';
  });
  let rows = $derived.by(() => {
    if (!s) return [] as Player[][];
    const ps = s.players;
    const top = Math.floor(ps.length / 2);
    return ps.length === 1 ? [ps] : [ps.slice(0, top), ps.slice(top)];
  });
  const rot = (id: number) => (s ? panelRotation(s, id) : 0);
  /** Sides layout on a tall screen with 3 players: the lone player at the end
   *  needs less height than the two turned sideways along the long edges. */
  let rowSizes = $derived(
    s && rows.length === 2 && layoutOf(s) === 'sides' && !screen.wide && rows[0].length === 1 && rows[1].length >= 2 ? '1fr 2fr' : undefined,
  );
  let activePlayer = $derived(s?.active != null ? s.players.find((p) => p.id === s!.active) : null);

  function openEdit(id: number) {
    const p = game.player(id);
    if (!p) return;
    editing = id;
    editValue = String(p.life);
  }
  function nudgeEdit(by: number) {
    editValue = String((parseInt(editValue) || 0) + by);
  }
  function saveEdit() {
    if (editing != null) game.setLife(editing, parseInt(editValue));
    editing = null;
  }

  function first() {
    const id = game.pickFirst();
    roll = { label: 'Goes first', value: s?.players.find((x) => x.id === id)?.name ?? '' };
  }

  function searchLookup() {
    clearTimeout(lookupTimer);
    const q = lookup.trim();
    if (q.length < 2) {
      lookupResults = [];
      return;
    }
    lookupTimer = setTimeout(async () => {
      try {
        lookupResults = await api<CardView[]>('search_cards', { query: q, limit: 10 });
      } catch {
        lookupResults = [];
      }
    }, 250);
  }

  function beginEnd() {
    const alive = s?.players.filter((p) => !outReason(s!, p)) ?? [];
    winner = alive.length === 1 || (s?.teams && alive.length === 2 && alive[0].id >> 1 === alive[1].id >> 1) ? alive[0].id : null;
    ending = true;
  }

  async function finish(saveIt: boolean) {
    const record = game.record(winner);
    if (saveIt && record) {
      try {
        await api('game_record', { game: record });
        app.toast(record.winner ? `Saved: ${record.winner} won.` : 'Game saved.', 'success');
      } catch (err) {
        app.error(err);
      }
    }
    ending = false;
    game.victory = null;
    // Best of three: keep the table for the next game until someone takes it.
    if (saveIt && s?.match) {
      const champ = game.nextMatchGame(winner);
      if (champ == null) {
        app.toast(`Game ${s.match.game} of ${s.match.bestOf}: ${matchScore}. The loser chooses who goes first.`);
        loadHistory();
        return;
      }
      app.toast(`${game.player(champ)?.name} wins the match!`, 'success', 6000);
    }
    await link.announceEnd(saveIt ? record : null);
    game.end();
    leavePlay();
    loadHistory();
  }

  /** Victory screen → save straight away with the winner it showed. */
  function saveVictory() {
    winner = game.victory?.winner ?? null;
    finish(true);
  }

  /** Joined phone: the table ended the game. */
  async function saveEndedHere() {
    if (link.ended) {
      try {
        await api('game_record', { game: link.ended });
        app.toast('Saved to your game history.', 'success');
      } catch (err) {
        app.error(err);
      }
    }
    leaveJoined();
  }

  function leaveJoined() {
    link.leave();
    leavePlay();
    loadHistory();
  }

  function elapsed(ms: number) {
    const m = Math.floor((Date.now() - ms) / 60000);
    return m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${m % 60} min`;
  }

  function when(ms: number) {
    return new Date(ms).toLocaleDateString([], { month: 'short', day: 'numeric' });
  }

  function playerName(id: number) {
    return s?.players.find((p) => p.id === id)?.name ?? '';
  }
</script>

<svelte:window onkeydown={onkey} />

{#if game.playing && s}
  <div class="table" class:wide={s.players.length <= 2} style:grid-template-rows={rowSizes}>
    {#each rows as row, r (r)}
      <div class="trow" style:--cols={row.length}>
        {#each row as p (p.id)}
          <div class="cell">
            <PlayerPanel
              player={p}
              rotation={rot(p.id)}
              compact={row.length >= 3}
              onopen={() => (countersFor = p.id)}
            />
          </div>
        {/each}
      </div>
    {/each}

    <button class="leave" onclick={leavePlay} aria-label="Leave the table (the game is kept)" title="Leave the table (Esc). The game is kept.">
      <Icon name="back" size={16} /> Leave table
    </button>

    <button class="hub" class:linked={!!link.role} onclick={() => { game.cmdFrom = null; panel = 'main'; menu = true; }} aria-label="Game menu">
      {#if app.theme === 'vaporwave' || app.theme === 'jesus' || !['Basics', 'Styles', undefined].includes(THEMES.find((t) => t.id === app.theme)?.group)}
        <span class="hub-emblem"><ThemeEmblem theme={app.theme} size={28} /></span>
      {:else}
        <img src="/icon.svg" alt="" width="30" height="30" />
      {/if}
      {#if link.role === 'host' && s.players.some((p) => p.device)}<span class="hub-badge" title="Phones joined">{s.players.filter((p) => p.device).length}</span>{/if}
    </button>

    <div class="side-pills">
      {#if s.match}<span class="spill" title="Best of {s.match.bestOf}">Game {s.match.game} · {matchScore}</span>{/if}
      {#if s.planar?.current}<button class="spill" onclick={() => (variantOpen = 'planechase')}>⟁ {s.planar.current.name}</button>{/if}
      {#if s.archenemy}<button class="spill" onclick={() => (variantOpen = 'archenemy')}>☠ {s.archenemy.current?.name ?? 'Schemes'}{s.archenemy.ongoing.length ? ` +${s.archenemy.ongoing.length}` : ''}</button>{/if}
      {#if stormOpen || s.storm}
        <span class="spill storm">
          Storm <b class="num">{s.storm ?? 0}</b>
          <button class="mini" onclick={() => game.changeStorm(-1)} aria-label="Storm down">−</button>
          <button class="mini" onclick={() => game.changeStorm(1)} aria-label="Storm up">+</button>
        </span>
      {/if}
      {#if guest && link.status !== 'connected'}
        <button class="spill warn" onclick={leaveJoined}>{link.status === 'closed' ? 'Table closed · leave' : 'Reconnecting…'}</button>
      {/if}
    </div>

    {#if game.cmdFrom}
      <button class="pill under" onclick={() => (game.cmdFrom = null)}><Icon name="check" size={16} /> Done with combat</button>
    {:else if s.turns}
      <div class="pill under turn">
        {#if activePlayer}
          <span class="small">Turn {s.turn} · {activePlayer.name}</span>
          {#if clockOn}<button class="mini" onclick={() => game.toggleClock()} aria-label={s.clockRunning ? 'Pause clock' : 'Resume clock'}>{s.clockRunning ? '❚❚' : '▶'}</button>{/if}
          <button class="next" onclick={() => game.nextTurn()}>Next turn</button>
        {:else}
          <button class="next" onclick={() => game.pickFirst()}>Pick who goes first</button>
        {/if}
      </div>
    {/if}
    {#if s.dayNight}<span class="pill over">{s.dayNight === 'day' ? '☀ Day' : '☾ Night'}</span>{/if}

    {#if manaOpen}
      <div class="mana" role="group" aria-label="Mana pool">
        {#each MANA_COLORS as c (c)}
          <button
            class="mana-btn"
            onclick={() => game.changeMana(c, 1)}
            oncontextmenu={(e) => { e.preventDefault(); game.changeMana(c, -1); }}
            aria-label="{c} mana: {s.mana[c] ?? 0}. Tap to add, long-press to remove"
          >
            <img src={symbolUrl(c)} alt="" width="22" height="22" />
            <span class="num">{s.mana[c] ?? 0}</span>
          </button>
        {/each}
        <button class="mana-btn clear" onclick={() => game.clearMana()} aria-label="Empty mana pool">↺</button>
        <button class="mana-btn clear" onclick={() => (manaOpen = false)} aria-label="Hide mana pool"><Icon name="close" size={14} /></button>
      </div>
    {/if}

    {#if game.dragging}
      <span class="drag-ghost" style:left="{game.dragging.x}px" style:top="{game.dragging.y}px">{game.dragging.kind === 'monarch' ? '♛' : '⚔'}</span>
    {/if}
  </div>

  {#if countersFor !== null}
    {@const cp = s.players.find((p) => p.id === countersFor)}
    {#if cp}<CountersSheet player={cp} rotation={rot(cp.id)} onclose={() => (countersFor = null)} onedit={() => openEdit(countersFor ?? -1)} />{/if}
  {/if}

  {#if editing !== null}
    {@const ep = s.players.find((p) => p.id === editing)}
    <div class="scrim" onclick={() => (editing = null)} role="presentation"></div>
    <form class="dialog edit rot{ep ? rot(ep.id) : 0}" onsubmit={(e) => { e.preventDefault(); saveEdit(); }} aria-label="Set life">
      <h2>{ep?.name}'s life</h2>
      <input class="input life-entry num" type="number" inputmode="numeric" bind:value={editValue} aria-label="Life total" />
      <div class="nudges">
        {#each [-100, -10, -5, -1, 1, 5, 10, 100] as n (n)}
          <button type="button" class="nudge" onclick={() => nudgeEdit(n)}>{n > 0 ? `+${n}` : n}</button>
        {/each}
      </div>
      <div class="row end">
        <button type="button" class="btn ghost" onclick={() => (editing = null)}>Cancel</button>
        <button class="btn primary">Set life</button>
      </div>
    </form>
  {/if}

  {#if menu}
    <div class="scrim" onclick={() => (menu = false)} role="presentation"></div>
    <div class="dialog menu" role="dialog" aria-modal="true" aria-label="Game menu">
      <div class="menu-head">
        {#if panel !== 'main'}<button class="btn ghost icon" onclick={() => (panel = 'main')} aria-label="Back"><Icon name="back" /></button>{/if}
        <h2>{panel === 'log' ? 'Life log' : panel === 'lookup' ? 'Look up a card' : panel === 'dice' ? 'Dice and coins' : panel === 'share' ? 'Invite phones' : 'Game'}</h2>
        {#if panel === 'main'}<span class="small muted">{gameMode(s.mode).label} · {elapsed(s.startedAt)}{s.turns && s.turn ? ` · turn ${s.turn}` : ''}</span>{/if}
        <span class="spacer"></span>
        <button class="btn ghost icon" onclick={() => (menu = false)} aria-label="Close"><Icon name="close" /></button>
      </div>

      {#if panel === 'main'}
        <div class="menu-body">
          {#if guest}
            <p class="small dim joined-note">You're playing on {link.status === 'connected' ? 'the table’s phone' : 'a table that isn’t answering'}. Your taps go to the table; it keeps the score.</p>
          {/if}
          <div class="grid3">
            {#if !guest}<button class="tile" onclick={() => game.undo()} disabled={!game.canUndo}>Undo</button>{/if}
            <button class="tile" onclick={() => (panel = 'dice')}>Dice and coins</button>
            <button class="tile" onclick={first}>Pick first player</button>
            <button class="tile" onclick={() => { stormOpen = !stormOpen; menu = false; }}>{stormOpen ? 'Hide storm' : 'Storm count'}</button>
            {#if s.planar}<button class="tile" onclick={() => { variantOpen = 'planechase'; menu = false; }}>Planechase</button>{/if}
            {#if s.archenemy}<button class="tile" onclick={() => { variantOpen = 'archenemy'; menu = false; }}>Schemes</button>{/if}
            {#if !guest}<button class="tile" onclick={() => (panel = 'share')}>{link.role === 'host' ? 'Phones joined' : 'Invite phones'}</button>{/if}
            <button class="tile" onclick={() => game.setDayNight(s.dayNight === 'day' ? 'night' : s.dayNight === 'night' ? null : 'day')}>
              {s.dayNight === 'day' ? 'It is day' : s.dayNight === 'night' ? 'It is night' : 'Day / night'}
            </button>
            <button class="tile" onclick={() => { manaOpen = !manaOpen; menu = false; }}>{manaOpen ? 'Hide mana pool' : 'Mana pool'}</button>
            <button class="tile" onclick={() => (panel = 'log')}>Life log</button>
            <button class="tile" onclick={() => (panel = 'lookup')}>Look up a card</button>
          </div>

          {#if roll}
            <div class="roll" aria-live="polite"><span class="small muted">{roll.label}</span><b>{roll.value}</b></div>
          {/if}

          <div class="tokens-row">
            <span class="small muted">Tokens</span>
            <div class="row">
              {#each s.players as p (p.id)}
                <button class="chip-btn" class:on={s.monarch === p.id} onclick={() => game.setDesignation('monarch', p.id)} aria-label="Give Monarch to {p.name}">♛ {p.name}</button>
              {/each}
            </div>
            <div class="row">
              {#each s.players as p (p.id)}
                <button class="chip-btn" class:on={s.initiative === p.id} onclick={() => game.setDesignation('initiative', p.id)} aria-label="Give Initiative to {p.name}">⚔ {p.name}</button>
              {/each}
            </div>
          </div>

          {#if !guest}
          <div class="layout-pick">
            <span class="lbl">Panels face</span>
            <div class="segmented" role="group" aria-label="Life counter layout">
              {#each LAYOUTS as l (l.id)}
                <button aria-pressed={layoutOf(s) === l.id} title={l.hint} onclick={() => game.setLayout(l.id)}>{l.label}</button>
              {/each}
            </div>
            <p class="small dim">{LAYOUTS.find((l) => l.id === layoutOf(s!))?.hint}. Anyone can turn their own panel from their menu.</p>
          </div>

          <div class="opts">
            <label><input type="checkbox" checked={s.turns} onchange={(e) => game.setOption('turns', (e.target as HTMLInputElement).checked)} /> Track turns{clockOn ? ' and chess clock' : ''}</label>
            {#if cmdLethalOf(s) != null}
            <label><input type="checkbox" checked={s.cmdLowersLife} onchange={(e) => game.setOption('cmdLowersLife', (e.target as HTMLInputElement).checked)} /> Commander damage also lowers life</label>
            {/if}
            <label><input type="checkbox" checked={s.lowLifeFx} onchange={(e) => game.setOption('lowLifeFx', (e.target as HTMLInputElement).checked)} /> Pulse when a player is at 10 life or less</label>
          </div>

          <p class="small muted">Leave table goes back to the app (and the setup screen, to edit players). The game is kept; tap Resume to come back.</p>
          <div class="row end">
            <button class="btn" onclick={() => { game.restart(); menu = false; }}><Icon name="refresh" size={16} /> Restart</button>
            <button class="btn" onclick={leavePlay}><Icon name="back" size={16} /> Leave table</button>
            <button class="btn primary" onclick={() => { menu = false; beginEnd(); }}>End game</button>
          </div>
          {:else}
          <div class="row end">
            <button class="btn" onclick={() => { menu = false; leaveJoined(); }}><Icon name="back" size={16} /> Leave this table</button>
          </div>
          {/if}
        </div>
      {:else if panel === 'dice'}
        <div class="menu-body"><DiceTray /></div>
      {:else if panel === 'share'}
        <div class="menu-body"><TableShare /></div>
      {:else if panel === 'log'}
        {#if s.log.length}<LifeGraph {s} />{/if}
        <ol class="log">
          {#if !s.log.length}<li class="muted small">Nothing yet. Every life and counter change shows up here.</li>{/if}
          {#each s.log as e, i (i)}
            {@const p = s.players.find((x) => x.id === e.player)}
            <li>
              <span class="dot" style:background={themedColor(p?.color, app.theme)}></span>
              <span class="who">{p?.name}</span>
              <span class="what">{e.text}</span>
              <span class="num muted small">{e.life}</span>
            </li>
          {/each}
        </ol>
      {:else}
        <div class="menu-body">
          <input class="input" bind:value={lookup} oninput={searchLookup} placeholder="Card name" aria-label="Card name" />
          <ul class="results">
            {#each lookupResults as c (c.oracle_id)}
              <li><button onclick={() => app.open(c)}>{c.name} <span class="small muted">{c.type_line}</span></button></li>
            {/each}
          </ul>
        </div>
      {/if}
    </div>
  {/if}

  {#if variantOpen}
    <VariantSheet kind={variantOpen} onclose={() => (variantOpen = null)} />
  {/if}

  {#if game.victory && !ending && !(guest && link.ended)}
    <Victory winner={game.victory.winner} {guest} onsave={saveVictory} onclose={() => (game.victory = null)} />
  {/if}

  {#if guest && link.ended}
    <div class="scrim" role="presentation"></div>
    <div class="dialog menu" role="dialog" aria-modal="true" aria-label="Game over">
      <div class="menu-head"><h2>Game over</h2></div>
      <div class="menu-body">
        <p>{link.ended.winner ? `${link.ended.winner} won.` : 'No winner.'} {link.ended.minutes} min{link.ended.turns ? ` · ${link.ended.turns} turns` : ''}.</p>
        <p class="small muted">The table saved the game. Save it on this phone too, for your own stats?</p>
        <div class="row end">
          <button class="btn" onclick={leaveJoined}>Close</button>
          <button class="btn primary" onclick={saveEndedHere}>Save to my history</button>
        </div>
      </div>
    </div>
  {/if}

  {#if ending}
    <div class="scrim" role="presentation"></div>
    <div class="dialog menu" role="dialog" aria-modal="true" aria-label="Who won?">
      <div class="menu-head"><h2>Who won?</h2></div>
      <div class="menu-body">
        <div class="winners">
          {#each s.players as p (p.id)}
            <button class="winner" class:on={winner === p.id} style:--pc={themedColor(p.color, app.theme)} onclick={() => (winner = p.id)}>
              <span class="dot"></span>{p.name}<span class="num small muted">{p.life}</span>
            </button>
          {/each}
          <button class="winner" class:on={winner === null} onclick={() => (winner = null)}>No winner / draw</button>
        </div>
        <p class="small muted">Saved games build your win rates by player and deck below the setup.</p>
        <div class="row end">
          <button class="btn ghost" onclick={() => (ending = false)}>Keep playing</button>
          <button class="btn" onclick={() => finish(false)}>End without saving</button>
          <button class="btn primary" onclick={() => finish(true)}>Save game</button>
        </div>
      </div>
    </div>
  {/if}
{:else}
  <header class="head">
    <h1>Game</h1>
    <p class="dim">A life counter for the whole table: life, commander damage, poison and every other counter, turns and a chess clock, Planechase, Archenemy and best-of-three. Set it up, then put your phone in the middle, or have everyone join from their own phone.</p>
    <div>
      <button class="btn" onclick={() => { joinCode = ''; joining = true; }}><Icon name="link" size={16} /> Join a game on another phone</button>
    </div>
  </header>

  {#if joining}
    <JoinTable code={joinCode} onjoined={() => { joining = false; enterPlay(); }} onclose={() => (joining = false)} />
  {/if}

  {#if link.joined && !game.playing}
    <div class="resume panel">
      <div>
        <b>You're at another phone's table</b>
        <p class="small dim">{game.state?.players.map((p) => `${p.name} ${p.life}`).join(' · ')}</p>
      </div>
      <div class="row">
        <button class="btn" onclick={leaveJoined}>Leave</button>
        <button class="btn primary" onclick={enterPlay}><Icon name="play" size={16} /> Back to the table</button>
      </div>
    </div>
  {:else if game.state && !game.playing}
    <div class="resume panel">
      <div>
        <b>{gameMode(game.state.mode).label} game in progress</b>
        <p class="small dim">{game.state.players.map((p) => `${p.name} ${p.life}`).join(' · ')}</p>
      </div>
      <button class="btn primary" onclick={enterPlay}><Icon name="play" size={16} /> Resume</button>
    </div>
  {/if}

  <section class="setup">
    <div class="field-row">
      <span class="lbl">Game mode</span>
      <div class="segmented modes" role="group" aria-label="Game mode">
        {#each GAME_MODES as m (m.id)}
          <button aria-pressed={mode === m.id} onclick={() => pickMode(m.id)}>{m.label}</button>
        {/each}
      </div>
      <span class="small dim mode-hint">{modeInfo.hint}</span>
    </div>
    <div class="field-row">
      <span class="lbl">Players</span>
      <div class="segmented" role="group" aria-label="Number of players">
        {#each [2, 3, 4, 5, 6, 7, 8] as n (n)}
          <button aria-pressed={(teams ? 4 : count) === n} disabled={teams && n !== 4} onclick={() => (count = n)}>{n}</button>
        {/each}
      </div>
    </div>
    <div class="field-row">
      <span class="lbl">Starting life</span>
      <div class="segmented" role="group" aria-label="Starting life">
        {#each [20, 30, 40] as n (n)}
          <button aria-pressed={startLife === n} onclick={() => (startLife = n)}>{n}</button>
        {/each}
        <button aria-pressed={startLife === 0} onclick={() => (startLife = 0)}>Other</button>
      </div>
      {#if startLife === 0}
        <input class="input life-input" type="number" min="1" inputmode="numeric" bind:value={customLife} placeholder="40" aria-label="Custom starting life" />
      {/if}
    </div>
    <div class="field-row">
      <span class="lbl">Chess clock</span>
      <div class="segmented" role="group" aria-label="Chess clock minutes per player">
        {#each [0, 10, 20, 30, 45] as n (n)}
          <button aria-pressed={clockMinutes === n} onclick={() => { clockMinutes = n; if (n) turns = true; }}>{n ? `${n} min` : 'Off'}</button>
        {/each}
      </div>
    </div>
    {#if clockMinutes > 0}
      <div class="field-row">
        <span class="lbl">Blitz</span>
        <div class="segmented" role="group" aria-label="Seconds added each turn">
          {#each [0, 5, 10, 30] as n (n)}
            <button aria-pressed={clockIncrement === n} onclick={() => (clockIncrement = n)}>{n ? `+${n}s` : 'None'}</button>
          {/each}
        </div>
        <span class="small dim mode-hint">Seconds added to your clock each time you pass the turn.</span>
      </div>
    {/if}

    <div class="field-row variants">
      <span class="lbl">Variants</span>
      <label class="check"><input type="checkbox" bind:checked={planechase} /> Planechase</label>
      <label class="check"><input type="checkbox" bind:checked={archenemy} disabled={teams || count < 3} /> Archenemy</label>
      {#if archenemy && !teams && count >= 3}
        <select class="input arch" bind:value={archPlayer} aria-label="Who is the archenemy">
          {#each players.slice(0, count) as p, i (i)}<option value={i}>{p.name} is the archenemy</option>{/each}
        </select>
      {/if}
      <label class="check"><input type="checkbox" bind:checked={bestOf3} /> Best of three</label>
      <span class="small dim mode-hint">
        {[planechase && 'Planechase: a planar deck from your card data and the planar die.', archenemy && !teams && count >= 3 && 'Archenemy: one player starts at 40 life with the scheme deck against everyone.', bestOf3 && 'Best of three: the table stays for the next game until someone wins two.'].filter(Boolean).join(' ') || 'Planechase and Archenemy decks come from your card data.'}
      </span>
    </div>

    <div class="field-row">
      <span class="lbl">Panels face</span>
      <div class="segmented" role="group" aria-label="Life counter layout">
        {#each LAYOUTS as l (l.id)}
          <button aria-pressed={layout === l.id} onclick={() => (layout = l.id)}>{l.label}</button>
        {/each}
      </div>
      <span class="small dim layout-hint">{LAYOUTS.find((l) => l.id === layout)?.hint}</span>
    </div>

    <ol class="players">
      {#each players.slice(0, teams ? 4 : count) as p, i (i)}
        <li class="player panel" style:--pc={themedColor(p.color, app.theme)}>
          {#if teams}<span class="small muted team-tag">Team {i < 2 ? 1 : 2}</span>{/if}
          <div class="p-top">
            <span class="swatch" aria-hidden="true"></span>
            <input class="input name" bind:value={p.name} aria-label="Player {i + 1} name" />
          </div>
          <div class="colors" role="radiogroup" aria-label="Player {i + 1} color">
            {#each PLAYER_COLORS as c (c)}
              <button role="radio" aria-checked={p.color === c} aria-label="Color" class="color" style:background={themedColor(c, app.theme)} onclick={() => (p.color = c)}></button>
            {/each}
          </div>
          <div class="p-bottom">
            <select class="input deck" value={p.deck ?? ''} onchange={(e) => pickDeck(p, (e.target as HTMLSelectElement).value)} aria-label="Player {i + 1} deck">
              <option value="">No deck linked</option>
              {#each decks as d (d.name)}<option value={d.name}>{d.name}</option>{/each}
            </select>
            <label class="check"><input type="checkbox" bind:checked={p.partner} /> Partner</label>
          </div>
        </li>
      {/each}
    </ol>

    <div class="opts">
      <label><input type="checkbox" bind:checked={turns} /> Track turns (whose turn it is, turn count)</label>
      {#if modeInfo.cmd != null}
      <label><input type="checkbox" bind:checked={cmdLowersLife} /> Commander damage also lowers life</label>
      {/if}
      <label><input type="checkbox" bind:checked={lowLifeFx} /> Pulse when a player is at 10 life or less</label>
    </div>

    <div>
      <button class="btn primary big" onclick={start}><Icon name="play" size={18} /> {game.state ? 'Start a new game' : 'Start game'}</button>
    </div>
    <ul class="tips small muted">
      <li>Tap a side of a panel for ±1. Hold for ±10.</li>
      <li>Everyone has the app? Start the game, then Game menu → Invite phones: each player scans the code and plays their own seat with their own deck.</li>
      <li>Set an exact life total from the player's menu.</li>
      <li>Swipe up or down on a panel (or tap ⋯) for that player's menu: commander damage, counters, tokens, background art.</li>
      <li>“Deal commander damage” turns every other panel into a damage counter for that commander.</li>
    </ul>
  </section>

  {#if history.length}
    <section class="history">
      <h2>History</h2>
      <GameStats {history} />
      <h3 class="recent">Recent games</h3>
      <ul class="games">
        {#each history.slice(0, 10) as g (g.id)}
          <li>
            <span class="small muted">{when(g.date)}</span>
            <span>{g.winner ? `${g.winner} won` : 'No winner'}</span>
            <span class="small dim">{g.mode ? `${g.mode} · ` : ''}{g.players.map((p) => p.name).join(', ')} · {g.minutes} min{g.turns ? ` · ${g.turns} turns` : ''}</span>
            <button class="btn ghost small icon" aria-label="Delete this game" onclick={async () => (history = await api('game_delete', { id: g.id }))}><Icon name="trash" size={14} /></button>
          </li>
        {/each}
      </ul>
    </section>
  {/if}
{/if}

<style>
  .hub-emblem {
    display: grid;
    place-items: center;
    color: var(--table-accent);
  }
  .head {
    display: grid;
    gap: 0.4rem;
    margin-bottom: 1.5rem;
  }
  .head p {
    max-width: 62ch;
  }
  .resume {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    flex-wrap: wrap;
    padding: 0.9rem 1.1rem;
    margin-bottom: 1.5rem;
    border-color: var(--brass);
  }
  .setup {
    display: grid;
    gap: 1.1rem;
    max-width: 52rem;
  }
  .field-row {
    display: flex;
    align-items: center;
    gap: 0.9rem;
    flex-wrap: wrap;
  }
  .lbl {
    min-width: 7rem;
    font-weight: 700;
  }
  .segmented button {
    min-width: 2.75rem;
    min-height: 40px;
  }
  .life-input {
    width: 6rem;
  }
  .players {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 0.75rem;
  }
  .player {
    display: grid;
    gap: 0.55rem;
    padding: 0.75rem;
    border-left: 4px solid var(--pc);
  }
  .p-top,
  .p-bottom {
    display: flex;
    gap: 0.5rem;
    align-items: center;
  }
  .swatch {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--pc);
    flex-shrink: 0;
  }
  .name,
  .deck {
    flex: 1;
    min-width: 0;
  }
  .colors {
    display: flex;
    gap: 0.4rem;
  }
  .color {
    width: 32px;
    height: 32px;
    border-radius: 50%;
    border: 2px solid transparent;
    cursor: pointer;
  }
  .color[aria-checked='true'] {
    border-color: var(--text);
    box-shadow: 0 0 0 2px var(--ink);
  }
  .check,
  .opts label {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    cursor: pointer;
    white-space: nowrap;
    min-height: 36px;
  }
  .opts {
    display: grid;
    gap: 0.25rem;
  }
  .opts label {
    white-space: normal;
  }
  .check input,
  .opts input {
    accent-color: var(--brass);
    width: 20px;
    height: 20px;
    flex-shrink: 0;
  }
  .big {
    min-height: 48px;
    padding: 0 1.5rem;
    font-size: 1rem;
  }
  .tips {
    margin: 0;
    padding-left: 1.1rem;
    display: grid;
    gap: 0.2rem;
  }
  .history {
    display: grid;
    gap: 0.9rem;
    max-width: 52rem;
    margin-top: 2.5rem;
  }
  .games {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
  }
  .games li {
    display: grid;
    grid-template-columns: 4rem minmax(0, 1fr) auto;
    grid-template-areas: 'd w x' 'd p x';
    column-gap: 0.75rem;
    padding: 0.5rem 0;
    border-bottom: 1px solid var(--line-soft);
    align-items: center;
  }
  .games li > :nth-child(1) {
    grid-area: d;
  }
  .games li > :nth-child(2) {
    grid-area: w;
    font-weight: 700;
  }
  .games li > :nth-child(3) {
    grid-area: p;
  }
  .games li > :nth-child(4) {
    grid-area: x;
  }

  /* --- Full-screen table -------------------------------------------------- */
  .table {
    position: fixed;
    inset: 0;
    z-index: 70;
    display: grid;
    grid-auto-rows: 1fr;
    gap: 6px;
    padding: max(6px, var(--safe-top)) max(6px, env(safe-area-inset-right)) max(6px, env(safe-area-inset-bottom)) max(6px, env(safe-area-inset-left));
    background: var(--table);
    height: 100vh;
    height: 100dvh;
    overscroll-behavior: none;
  }
  .trow {
    display: grid;
    grid-template-columns: repeat(var(--cols), minmax(0, 1fr));
    gap: 6px;
    min-height: 0;
  }
  /* Each panel sits in a cell it can measure, so sideways panels can swap
     their width and height. */
  .cell {
    position: relative;
    container-type: size;
    min-width: 0;
    min-height: 0;
  }
  @media (orientation: landscape) {
    .table.wide {
      grid-auto-flow: column;
      grid-auto-columns: 1fr;
      grid-auto-rows: auto;
    }
  }
  .hub {
    position: absolute;
    left: 50%;
    top: 50%;
    transform: translate(-50%, -50%);
    z-index: 5;
    display: grid;
    place-items: center;
    width: 56px;
    height: 56px;
    border-radius: 50%;
    border: 3px solid var(--table);
    background: var(--table-2);
    box-shadow: 0 4px 18px rgba(0, 0, 0, 0.55);
    cursor: pointer;
  }
  /* Desktop: a visible way back to the app (on phones it's in the game menu). */
  .leave {
    display: none;
    position: absolute;
    top: max(10px, var(--safe-top));
    left: 50%;
    transform: translateX(-50%);
    z-index: 6;
    align-items: center;
    gap: 0.35rem;
    min-height: 36px;
    padding: 0 0.9rem;
    border-radius: 99px;
    border: 1px solid rgba(255, 255, 255, 0.25);
    background: color-mix(in srgb, var(--table) 85%, transparent);
    color: #fff;
    font-weight: 700;
    font-size: 0.85rem;
    cursor: pointer;
  }
  .leave:hover {
    background: var(--table-3);
  }
  @media (hover: hover) and (pointer: fine), (min-width: 1000px) {
    .leave {
      display: inline-flex;
    }
  }
  .pill {
    position: absolute;
    left: 50%;
    z-index: 5;
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    transform: translateX(-50%);
    padding: 0.2rem 0.3rem 0.2rem 0.75rem;
    border-radius: 99px;
    background: var(--table-2);
    border: 2px solid var(--table);
    color: #fff;
    white-space: nowrap;
    font-weight: 700;
  }
  .pill.under {
    top: calc(50% + 34px);
  }
  .pill.over {
    top: calc(50% - 64px);
    padding: 0.1rem 0.7rem;
    color: var(--table-accent);
    font-size: 0.8rem;
  }
  button.pill {
    min-height: 40px;
    padding: 0 1rem;
    background: var(--table-accent);
    color: var(--table-on-accent);
    cursor: pointer;
  }
  .next,
  .mini {
    min-height: 34px;
    padding: 0 0.85rem;
    border: 0;
    border-radius: 99px;
    background: var(--table-accent);
    color: var(--table-on-accent);
    font-weight: 700;
    cursor: pointer;
  }
  .mini {
    padding: 0 0.6rem;
    background: rgba(255, 255, 255, 0.12);
    color: #fff;
  }
  .mana {
    position: absolute;
    left: 50%;
    top: calc(50% - 96px);
    z-index: 6;
    transform: translateX(-50%);
    display: flex;
    gap: 4px;
    padding: 5px;
    border-radius: 99px;
    background: var(--table-2);
    border: 2px solid var(--table);
    box-shadow: 0 4px 18px rgba(0, 0, 0, 0.5);
    max-width: calc(100vw - 16px);
  }
  .mana-btn {
    display: grid;
    place-items: center;
    gap: 1px;
    min-width: 38px;
    padding: 3px 4px;
    border: 0;
    border-radius: 99px;
    background: rgba(255, 255, 255, 0.06);
    color: #fff;
    font-weight: 700;
    font-size: 0.85rem;
    cursor: pointer;
  }
  .mana-btn.clear {
    min-width: 32px;
  }
  .drag-ghost {
    position: fixed;
    z-index: 90;
    transform: translate(-50%, -60%);
    display: grid;
    place-items: center;
    width: 50px;
    height: 50px;
    border-radius: 50%;
    border: 2px solid var(--table-accent);
    background: color-mix(in srgb, var(--table) 90%, transparent);
    color: var(--table-accent);
    font-size: 1.5rem;
    pointer-events: none;
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.6);
  }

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
    width: min(460px, calc(100vw - 1.5rem));
    max-height: calc(100dvh - 1.5rem);
    overflow: auto;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    box-shadow: var(--shadow);
  }
  .dialog.rot180 {
    transform: translate(-50%, -50%) rotate(180deg);
  }
  .dialog.rot90,
  .dialog.rot270 {
    width: min(460px, calc(100dvh - 1.5rem));
    max-height: calc(100dvw - 1.5rem);
  }
  .dialog.rot90 {
    transform: translate(-50%, -50%) rotate(90deg);
  }
  .dialog.rot270 {
    transform: translate(-50%, -50%) rotate(270deg);
  }
  .layout-pick {
    display: grid;
    gap: 0.35rem;
    margin-bottom: 0.6rem;
  }
  .layout-pick p,
  .layout-hint {
    margin: 0;
  }
  .edit {
    display: grid;
    gap: 0.9rem;
    padding: 1.1rem;
  }
  .life-entry {
    font-family: var(--display);
    font-size: 2.6rem;
    text-align: center;
    min-height: 64px;
  }
  .nudges {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 0.4rem;
  }
  .nudge {
    min-height: 44px;
    border-radius: var(--r-sm);
    border: 1px solid var(--line);
    background: var(--panel-2);
    font-weight: 700;
    cursor: pointer;
  }
  .menu-head {
    position: sticky;
    top: 0;
    z-index: 1;
    display: flex;
    align-items: center;
    gap: 0.6rem;
    padding: 0.8rem 0.8rem 0.4rem 1.1rem;
    background: var(--panel);
  }
  .menu-body {
    display: grid;
    gap: 1rem;
    padding: 0.4rem 1.1rem 1.1rem;
  }
  .grid3 {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 0.5rem;
  }
  .tile {
    display: grid;
    place-items: center;
    min-height: 56px;
    padding: 0.4rem;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--panel-2);
    font-weight: 700;
    font-size: 0.85rem;
    cursor: pointer;
    text-align: center;
  }
  .tile:disabled {
    opacity: 0.45;
  }
  .roll {
    display: flex;
    align-items: baseline;
    justify-content: center;
    gap: 0.7rem;
    padding: 0.6rem;
    border-radius: var(--r-sm);
    background: var(--ink-2);
  }
  .roll b {
    font-family: var(--display);
    font-size: 2rem;
    font-weight: 400;
    color: var(--brass-strong);
  }
  .tokens-row {
    display: grid;
    gap: 0.35rem;
  }
  .chip-btn {
    min-height: 34px;
    padding: 0 0.7rem;
    border-radius: 99px;
    border: 1px solid var(--line);
    background: transparent;
    font-size: 0.82rem;
    font-weight: 700;
    cursor: pointer;
  }
  .chip-btn.on {
    border-color: var(--brass);
    color: var(--brass-strong);
    background: color-mix(in srgb, var(--brass) 12%, transparent);
  }
  .end {
    justify-content: flex-end;
  }
  .log {
    list-style: none;
    margin: 0;
    padding: 0.2rem 1.1rem 1.1rem;
    display: grid;
    max-height: 65dvh;
    overflow: auto;
  }
  .log li {
    display: grid;
    grid-template-columns: 10px auto minmax(0, 1fr) auto;
    gap: 0.5rem;
    align-items: center;
    padding: 0.45rem 0;
    border-bottom: 1px solid var(--line-soft);
    font-size: 0.9rem;
  }
  .log .who {
    font-weight: 700;
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
    background: var(--pc, var(--muted));
  }
  .results {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .results button {
    display: grid;
    width: 100%;
    text-align: left;
    padding: 0.55rem 0.3rem;
    border: 0;
    border-bottom: 1px solid var(--line-soft);
    background: none;
    cursor: pointer;
  }
  .winners {
    display: grid;
    gap: 0.4rem;
  }
  .winner {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    min-height: 46px;
    padding: 0 0.9rem;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--panel-2);
    font-weight: 700;
    text-align: left;
    cursor: pointer;
  }
  .winner .num {
    margin-left: auto;
  }
  .winner.on {
    border-color: var(--brass);
    background: color-mix(in srgb, var(--brass) 14%, var(--panel));
  }

  @media (max-width: 640px) {
    .lbl {
      min-width: 100%;
    }
    .players {
      grid-template-columns: minmax(0, 1fr);
    }
    .segmented {
      flex-wrap: wrap;
    }
    .games li {
      grid-template-columns: 3.5rem minmax(0, 1fr) auto;
    }
  }
  .hub {
    overflow: visible;
  }
  .hub.linked {
    border-color: var(--table-accent);
  }
  .hub-badge {
    position: absolute;
    top: -4px;
    right: -4px;
    display: grid;
    place-items: center;
    min-width: 20px;
    height: 20px;
    padding: 0 4px;
    border-radius: 99px;
    background: var(--table-accent);
    color: var(--table-on-accent);
    font-size: 0.72rem;
    font-weight: 700;
  }
  .side-pills {
    position: absolute;
    left: 50%;
    top: calc(50% + 82px);
    transform: translateX(-50%);
    z-index: 5;
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 6px;
    width: min(92vw, 520px);
    pointer-events: none;
  }
  .spill {
    pointer-events: auto;
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    max-width: 100%;
    min-height: 32px;
    padding: 0 0.75rem;
    border-radius: 99px;
    border: 2px solid var(--table);
    background: var(--table-2);
    color: var(--table-accent);
    font-weight: 700;
    font-size: 0.8rem;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  button.spill {
    cursor: pointer;
  }
  .spill.storm {
    padding-right: 0.25rem;
    color: #fff;
  }
  .spill.storm .mini {
    min-height: 26px;
  }
  .spill.warn {
    background: var(--table-accent);
    color: var(--table-on-accent);
  }
  .joined-note {
    margin: 0;
  }
  .variants .check {
    white-space: nowrap;
  }
  .arch {
    width: auto;
  }
  .team-tag {
    font-weight: 700;
  }
  .recent {
    margin: 0.5rem 0 0;
    font-size: 1rem;
  }
  .segmented.modes {
    flex-wrap: wrap;
  }
  .mode-hint {
    flex-basis: 100%;
  }
</style>
