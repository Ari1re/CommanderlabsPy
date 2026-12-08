<!--
Play: Commander games in the app, with Forge as the rules engine
(core/src/table.rs). Set up a table (your deck, AI opponents from saved or
freshly generated decks, open seats for friends), invite friends with a
link/QR code, then play on the table view. Friends can also join a table
someone else is hosting.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { api, copyText, runJob, runtime, type Job } from '../lib/api';
  import { app, go } from '../lib/store.svelte';
  import { BRACKETS } from '../lib/util';
  import { isTableLink, table } from '../lib/table.svelte';
  import { checkForgeUpdate, ensureForge, updateForge, type ForgeStatus, type ForgeUpdate } from '../lib/forge';
  import Icon from '../components/Icon.svelte';
  import ForgeSetup from '../components/ForgeSetup.svelte';
  import QrScanner from '../components/QrScanner.svelte';
  import TableView from './table/TableView.svelte';

  type Opp = { kind: 'ai' | 'generate' | 'open'; deck: string };

  let status = $state<ForgeStatus | null>(null);
  let decks = $state<string[]>([]);
  let myDeck = $state('');
  let opps = $state<Opp[]>([
    { kind: 'generate', deck: '' },
    { kind: 'generate', deck: '' },
    { kind: 'generate', deck: '' },
  ]);
  let bracket = $state(3);
  let busy = $state(false);
  let building = $state(0);
  let error = $state<string | null>(null);
  /** Forge/Java being installed before the first game. */
  let installJob = $state<Job | null>(null);
  let joinLink = $state(app.pendingTable ?? '');
  let joinName = $state('');
  let joinDeck = $state('');
  let scanning = $state(false);
  let mode = $state<'host' | 'join'>(app.pendingTable ? 'join' : 'host');
  /** Forge update check: a newer supported Forge, or a newer Forge upstream. */
  let update = $state<ForgeUpdate | null>(null);
  let installError = $state<string | null>(null);
  /** The running install/update, so Start waits for it instead of starting another. */
  let installing: Promise<void> | null = null;

  /** Install Forge (and Java) if missing, or update it; one at a time. */
  function prepareForge(upgrade = false): Promise<void> {
    if (runtime.isAndroid) return Promise.resolve();
    if (installing) return installing;
    installError = null;
    installJob = {
      id: 0, kind: 'forge_install', subject: 'Forge', status: 'running', percent: 0,
      step: upgrade ? 'Updating Forge' : 'Installing Forge', detail: '', log: [], result: null, error: null,
    };
    installing = (async () => {
      try {
        status = upgrade ? await updateForge((j) => (installJob = j)) : await ensureForge((j) => (installJob = j));
        if (upgrade) app.toast('Forge is up to date.', 'success');
        update = await checkForgeUpdate();
      } catch (err) {
        installError = (err as Error).message;
        throw err;
      } finally {
        installJob = null;
        installing = null;
      }
    })();
    return installing;
  }

  // Going to host a table gets Forge ready right away, so the download is
  // done (or under way) by the time the table is set up.
  $effect(() => {
    if (mode === 'host' && !runtime.isAndroid && status && !status.ready && !installJob && !installing && !installError) {
      prepareForge().catch(() => {});
    }
  });

  let view = $derived(table.view);
  let host = $derived(table.role === 'host');

  onMount(async () => {
    try {
      decks = (await api<{ name: string }[]>('list_decks')).map((d) => d.name);
      myDeck = decks[0] ?? '';
      joinDeck = decks[0] ?? '';
      const s = await api<Record<string, any>>('settings_get');
      joinName = s.player_name ?? '';
    } catch (err) {
      error = (err as Error).message;
    }
    app.pendingTable = null;
    await table.resume();
    if (!runtime.isAndroid) {
      if (!status) status = await api<ForgeStatus>('forge_status').catch(() => null);
      update = await checkForgeUpdate();
    }
  });

  async function create() {
    error = null;
    busy = true;
    try {
      const fixed = opps.filter((o) => o.kind !== 'generate').map((o) => (o.kind === 'open' ? { kind: 'open' as const } : { kind: 'ai' as const, deck: o.deck }));
      if (fixed.some((o) => o.kind === 'ai' && !o.deck)) throw new Error('Pick a deck for each AI seat, or let Commander Lab generate one.');
      await table.create(myDeck, fixed);
      const toBuild = opps.filter((o) => o.kind === 'generate').length;
      if (fixed.some((o) => o.kind === 'open')) await api('table_online');
      building = toBuild;
      // One at a time: deck generation is heavy.
      (async () => {
        for (let i = 0; i < toBuild; i++) {
          try {
            await runJob('table_generate', { bracket }, () => {}, 1500);
          } catch (err) {
            error = `Couldn't build an AI deck: ${(err as Error).message}`;
          }
          building--;
        }
      })();
    } catch (err) {
      error = (err as Error).message;
    } finally {
      busy = false;
    }
  }

  async function start() {
    error = null;
    busy = true;
    try {
      if (installing) await installing;
      if (!status?.ready) await prepareForge();
      const r = await api<{ warning: string | null }>('table_start');
      if (r.warning) app.toast(r.warning, 'info', 9000);
    } catch (err) {
      error = (err as Error).message;
    } finally {
      busy = false;
    }
  }

  async function invite() {
    try {
      await api('table_online');
    } catch (err) {
      error = (err as Error).message;
    }
  }

  async function join() {
    error = null;
    busy = true;
    try {
      if (!isTableLink(joinLink)) throw new Error("That isn't a table link. Ask the host for the link or scan their QR code.");
      if (joinName.trim()) await app.saveSetting('player_name', joinName.trim());
      await table.join(joinLink.trim(), joinName.trim() || 'Friend', joinDeck);
    } catch (err) {
      error = (err as Error).message;
    } finally {
      busy = false;
    }
  }

  async function seatAi(index: number, deck: string) {
    try {
      await api('table_set', { index, kind: 'ai', deck });
    } catch (err) {
      error = (err as Error).message;
    }
  }

  function addOpp() {
    if (opps.length < 5) opps = [...opps, { kind: 'generate', deck: '' }];
  }

  const KIND: Record<string, string> = { host: 'Host', ai: 'AI', guest: 'Friend', open: 'Open seat' };
</script>

{#snippet forgeNotes()}
  {#if installJob}
    <div class="panel install">
      <div class="row"><b class="small">{installJob.step}</b><span class="spacer"></span><span class="small num">{installJob.percent}%</span></div>
      <div class="progress"><i style:width="{installJob.percent}%"></i></div>
      <p class="small muted">{installJob.detail || 'Getting Forge (the rules engine) ready for hosting. You can set up the table meanwhile.'}</p>
    </div>
  {:else if installError}
    <div class="panel"><p class="error small">Couldn't install Forge: {installError}</p><button class="btn small" onclick={() => prepareForge().catch(() => {})}>Try again</button></div>
  {:else if update?.update_available}
    <div class="panel update row wrap">
      <Icon name="download" size={18} />
      <span class="grow"><b>Forge {update.supported} is available.</b> <span class="small muted">You have Forge {update.installed}; Commander Lab's table is built and tested for {update.supported}.{update.managed ? '' : ' Your own Forge folder is left alone; Commander Lab installs its copy beside it.'}</span></span>
      <button class="btn primary" onclick={() => prepareForge(true).catch(() => {})}>Update Forge</button>
    </div>
  {:else if update?.newer_upstream}
    <p class="small muted">Forge {update.latest} is out. The table moves to it once Commander Lab's bridge is updated for it; this page offers the update then.</p>
  {/if}
  {#if update?.ahead && !installJob}
    <p class="small muted">You have Forge {update.installed}, newer than the {update.supported} the table is tested with. It usually works; if games misbehave, point Settings at a Forge {update.supported} folder.</p>
  {/if}
{/snippet}

<div class="play">
  {#if view?.game && (view.phase === 'playing' || view.phase === 'over')}
    {#if view.phase === 'over'}
      <div class="panel over">
        <b>{view.result?.draw ? 'Draw.' : view.result?.winner ? `${view.result.winner} wins.` : 'Game over.'}</b>
        {#if view.result?.turns}<span class="small muted">Turn {view.result.turns}</span>{/if}
        <span class="spacer"></span>
        {#each view.seats.filter((s) => s.kind === 'ai' && s.deck) as s (s.name)}
          <button class="btn small" onclick={() => go({ page: 'deck', name: s.deck!, tab: 'cards' })}>Open {s.deck}</button>
        {/each}
        <button class="btn" onclick={() => table.leave()}>Close table</button>
      </div>
    {/if}
    <TableView game={view.game} />
  {:else}
    <header class="head">
      <h1>Play</h1>
      <p class="dim">Commander games against the AI and friends, with Forge's full rules engine.</p>
    </header>

    {#if table.error}<p class="error">{table.error}</p>{/if}
    {#if error}<p class="error">{error}</p>{/if}

    {#if view}
      <!-- Lobby -->
      <div class="panel lobby">
        <div class="row">
          <h2>{view.phase === 'starting' ? 'Shuffling up…' : view.phase === 'error' ? 'The game stopped' : 'Table'}</h2>
          <span class="spacer"></span>
          <button class="btn ghost" onclick={() => table.leave()}>{host ? 'Close table' : 'Leave'}</button>
        </div>
        {#if view.error}<pre class="error small">{view.error}</pre>{/if}
        <ol class="seats">
          {#each view.seats as s, i (i)}
            <li class:me={view.seat === i}>
              <span class="badge">{KIND[s.kind]}</span>
              <b>{s.name}</b>
              <span class="small muted">{s.commander ?? (s.kind === 'open' ? 'Waiting for a friend to join' : '')}</span>
              <span class="spacer"></span>
              {#if host && view.phase === 'lobby' && s.kind !== 'host'}
                {#if s.kind === 'open'}
                  <select class="input small" onchange={(e) => seatAi(i, (e.target as HTMLSelectElement).value)}>
                    <option value="">Give to the AI…</option>
                    {#each decks as d (d)}<option value={d}>{d}</option>{/each}
                  </select>
                {/if}
                <button class="btn ghost small" aria-label="Remove seat" onclick={() => api('table_remove', { index: i }).catch((e) => (error = e.message))}><Icon name="close" size={14} /></button>
              {/if}
            </li>
          {/each}
          {#if building > 0}<li class="muted"><span class="spin"></span> Building {building} AI deck{building > 1 ? 's' : ''} at Bracket {bracket}…</li>{/if}
        </ol>

        {#if host && view.phase === 'lobby'}
          <div class="row wrap">
            <button class="btn" disabled={view.seats.length >= 6} onclick={() => api('table_add', { kind: 'open' }).then(invite).catch((e) => (error = e.message))}>+ Open seat</button>
            <button class="btn" disabled={view.seats.length >= 6 || building > 0} onclick={() => { building++; runJob('table_generate', { bracket }, () => {}, 1500).catch((e) => (error = e.message)).finally(() => building--); }}>+ AI (generated)</button>
            {#if !view.online}<button class="btn" onclick={invite}><Icon name="link" size={15} /> Invite friends</button>{/if}
            <span class="spacer"></span>
            <button class="btn primary" disabled={busy || building > 0 || view.seats.some((s) => s.kind === 'open')} onclick={start}>
              <Icon name="play" size={15} /> Start game
            </button>
          </div>
          {@render forgeNotes()}
          {#if !installJob && status && !status.ready}
            <p class="small muted">Starting the game installs Forge (the rules engine){status.java_version && status.java_version >= 17 ? '' : ' and Java'} first, about 350 MB, once.</p>
          {/if}
        {:else if !host && view.phase === 'lobby'}
          <p class="small muted">Waiting for the host to start the game.</p>
        {/if}

        {#if host && view.online}
          <div class="invite">
            {#if view.online.qr}<div class="qr">{@html view.online.qr}</div>{/if}
            <div>
              <p class="small">Friends with Commander Lab scan this or open the link, then pick their deck.
                {#if view.online.internet}<b>Friends anywhere can join with this link:</b> your router opened the table to the internet ({view.online.internet}) and closes it again when you close the table.{:else}Same Wi-Fi works right away. Your router didn't open the table to the internet (UPnP is off or not supported), so for friends elsewhere turn on UPnP in the router, or forward port {view.online.port} to this computer.{/if}</p>
              <div class="row"><code class="link">{view.online.link}</code><button class="btn tiny" onclick={() => copyText(view.online!.link)}><Icon name="copy" size={13} /></button></div>
            </div>
          </div>
        {/if}
      </div>
    {:else}
      {#if !runtime.isAndroid}
        {#if !installJob}<ForgeSetup bind:status compact />{/if}
        {#if mode === 'host'}{@render forgeNotes()}{/if}
      {/if}

      <div class="tabs-s">
        <button class:on={mode === 'host'} onclick={() => (mode = 'host')}>Start a table</button>
        <button class:on={mode === 'join'} onclick={() => (mode = 'join')}>Join a friend</button>
      </div>

      {#if mode === 'host'}
        {#if runtime.isAndroid}
          <div class="panel"><p class="dim">Hosting runs Forge, which needs a computer. On a phone, join a table hosted on Commander Lab for desktop.</p></div>
        {:else}
          <div class="panel form">
            <label class="field">Your deck
              <select class="input" bind:value={myDeck}>{#each decks as d (d)}<option value={d}>{d}</option>{/each}</select>
            </label>
            <div class="field">
              <span>Opponents</span>
              {#each opps as o, i (i)}
                <div class="row">
                  <select class="input" bind:value={o.kind}>
                    <option value="generate">AI · new deck</option>
                    <option value="ai">AI · saved deck</option>
                    <option value="open">Friend (open seat)</option>
                  </select>
                  {#if o.kind === 'ai'}
                    <select class="input grow" bind:value={o.deck}>
                      <option value="">Pick a deck…</option>
                      {#each decks as d (d)}<option value={d}>{d}</option>{/each}
                    </select>
                  {:else}<span class="grow small muted">{o.kind === 'generate' ? `Commander Lab builds one at Bracket ${bracket} (saved so you can check it)` : 'Invite with a link or QR code'}</span>{/if}
                  <button class="btn ghost small" aria-label="Remove" disabled={opps.length <= 1} onclick={() => (opps = opps.filter((_, j) => j !== i))}><Icon name="close" size={14} /></button>
                </div>
              {/each}
              <div class="row">
                <button class="btn ghost small" disabled={opps.length >= 5} onclick={addOpp}>+ Opponent</button>
                <span class="spacer"></span>
                <label class="small">New AI decks at
                  <select class="input small" bind:value={bracket}>{#each BRACKETS as b (b.n)}<option value={b.n}>Bracket {b.n}: {b.name}</option>{/each}</select>
                </label>
              </div>
            </div>
            <button class="btn primary" disabled={busy || !myDeck} onclick={create}><Icon name="swords" size={15} /> Set up the table</button>
          </div>
        {/if}
      {:else}
        <div class="panel form">
          <label class="field">Table link
            <div class="row">
              <input class="input grow" bind:value={joinLink} placeholder="commanderlab://table/join?…" />
              <button class="btn" onclick={() => (scanning = !scanning)}>Scan QR</button>
            </div>
          </label>
          {#if scanning}<QrScanner onfound={(t) => { joinLink = t; scanning = false; }} />{/if}
          <label class="field">Your name <input class="input" bind:value={joinName} placeholder="Shown to the table" /></label>
          <label class="field">Your deck
            <select class="input" bind:value={joinDeck}>{#each decks as d (d)}<option value={d}>{d}</option>{/each}</select>
          </label>
          <button class="btn primary" disabled={busy || !joinLink || !joinDeck} onclick={join}>Join the table</button>
        </div>
      {/if}
    {/if}
  {/if}
</div>

<style>
  .play {
    padding: 16px;
    display: grid;
    gap: 14px;
    align-content: start;
  }
  .head h1 {
    margin: 0;
  }
  .panel {
    padding: 14px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .wrap {
    flex-wrap: wrap;
  }
  .grow,
  .spacer {
    flex: 1;
  }
  .form {
    display: grid;
    gap: 12px;
    max-width: 720px;
  }
  .field {
    display: grid;
    gap: 6px;
  }
  .tabs-s {
    display: flex;
    gap: 6px;
  }
  .tabs-s button {
    border: 1px solid var(--line);
    background: transparent;
    color: inherit;
    border-radius: 99px;
    padding: 6px 14px;
    cursor: pointer;
  }
  .tabs-s button.on {
    background: var(--brass);
    color: var(--brass-ink);
    border-color: var(--brass);
  }
  .lobby h2 {
    margin: 0;
  }
  .seats {
    list-style: none;
    padding: 0;
    display: grid;
    gap: 6px;
  }
  .seats li {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px;
    border: 1px solid var(--line-soft);
    border-radius: 8px;
  }
  .seats li.me {
    border-color: var(--brass);
  }
  .update {
    border-color: var(--brass);
  }
  .install {
    margin-top: 10px;
    display: grid;
    gap: 6px;
  }
  .invite {
    display: flex;
    gap: 14px;
    align-items: flex-start;
    margin-top: 10px;
  }
  .qr {
    width: 150px;
    flex: none;
    background: #fff;
    padding: 6px;
    border-radius: 8px;
  }
  .qr :global(svg) {
    width: 100%;
    height: auto;
  }
  .link {
    word-break: break-all;
    font-size: 0.8em;
  }
  .over {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .spin {
    display: inline-block;
    width: 12px;
    height: 12px;
    border: 2px solid var(--line);
    border-top-color: var(--brass);
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .btn.tiny {
    padding: 2px 6px;
  }
  pre.error {
    white-space: pre-wrap;
  }
</style>
