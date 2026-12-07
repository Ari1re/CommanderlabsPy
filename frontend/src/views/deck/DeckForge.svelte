<!--
Play & test tab: real games through Forge (core/src/forge.rs), a free
open-source MTG program with a full rules engine and AI players.

- Test vs AI: Forge's AI pilots this deck and up to three opponents (other
  saved decks and/or decks Commander Lab generates at a bracket, saved so
  their generation can be checked) with no game window. Win rates and how
  each game ended; the last 10 runs are kept per deck.
- Play vs AI: puts this deck and the opponents in Forge's deck folder and
  opens Forge to play them yourself.
- Online: Forge's own lobby (host or join, Wi-Fi or internet).
Forge needs a computer with Java, so none of this runs on Android.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { api, copyText, openExternal, runJob, runtime, type Job } from '../../lib/api';
  import { app, go } from '../../lib/store.svelte';
  import { BRACKETS } from '../../lib/util';
  import Icon from '../../components/Icon.svelte';

  let { name, bracket }: { name: string; bracket: number } = $props();

  interface Status {
    ready: boolean;
    jar: string | null;
    java: string | null;
    java_version: number | null;
    user_dir: string;
    message: string;
    download_url: string;
    java_url: string;
  }
  interface SimDeck { name: string; wins: number; win_rate: number; losses: string[] }
  interface SimGame { number: number; winner: number | null; millis: number; turns: number | null; notes: string[] }
  interface Run {
    when: string;
    games: number;
    bracket: number;
    generated: string[];
    report: { decks: SimDeck[]; games: SimGame[]; draws: number; average_minutes: number; average_turns: number | null; problems: string[] };
  }

  let status = $state<Status | null>(null);
  let decks = $state<string[]>([]);
  let opponents = $state<string[]>([]);
  let generate = $state(2);
  let level = $state(3);
  let games = $state(5);
  let runs = $state<Run[]>([]);
  let job = $state<Job | null>(null);
  let error = $state<string | null>(null);
  let played = $state<any>(null);
  let lobby = $state<any>(null);
  let joinAddress = $state(app.pendingForge ?? '');
  let forgePath = $state('');
  let javaPath = $state('');

  let seats = $derived(opponents.length + generate);

  onMount(async () => {
    level = bracket;
    if (runtime.isAndroid) return;
    await refresh();
    try {
      decks = (await api<{ name: string }[]>('list_decks')).map((d) => d.name).filter((n) => n !== name);
      runs = await api<Run[]>('forge_tests', { name });
    } catch {
      /* shown by status */
    }
    if (app.pendingForge) app.pendingForge = null;
  });

  async function refresh() {
    try {
      status = await api<Status>('forge_status');
      const s = await api<Record<string, any>>('settings_get');
      forgePath = s.forge_path ?? '';
      javaPath = s.forge_java ?? '';
    } catch (err) {
      error = (err as Error).message;
    }
  }

  async function savePaths() {
    await app.saveSetting('forge_path', forgePath.trim() || null);
    await app.saveSetting('forge_java', javaPath.trim() || null);
    await refresh();
  }

  function toggle(deck: string) {
    if (opponents.includes(deck)) opponents = opponents.filter((d) => d !== deck);
    else if (seats < 3) opponents = [...opponents, deck];
  }

  async function runTest() {
    error = null;
    job = { id: 0, kind: 'forge_test', subject: name, status: 'running', percent: 0, step: 'Starting', detail: '', log: [], result: null, error: null };
    try {
      const run = await runJob<Run>('forge_test', { name, opponents, generate, bracket: level, games }, (j) => (job = j), 1000);
      runs = [run, ...runs].slice(0, 10);
      if (run.generated.length) decks = [...decks, ...run.generated];
    } catch (err) {
      error = (err as Error).message;
    } finally {
      job = null;
    }
  }

  async function play() {
    error = null;
    try {
      played = await api('forge_play', { name, opponents });
    } catch (err) {
      error = (err as Error).message;
    }
  }

  async function host() {
    error = null;
    try {
      lobby = await api('forge_lobby', { name, host: true });
    } catch (err) {
      error = (err as Error).message;
    }
  }

  async function join() {
    error = null;
    try {
      await api('forge_lobby', { name, host: false });
      lobby = { joining: joinAddress.trim() };
    } catch (err) {
      error = (err as Error).message;
    }
  }

  const pct = (n: number) => `${Math.round(n)}%`;
  /** Most common ways a deck lost, with counts. */
  function lossSummary(losses: string[]) {
    const counts = new Map<string, number>();
    for (const l of losses) counts.set(l, (counts.get(l) ?? 0) + 1);
    return [...counts].sort((a, b) => b[1] - a[1]).map(([l, n]) => (n > 1 ? `${l} ×${n}` : l));
  }
  const when = (w: string) => (/^\d+$/.test(w) ? new Date(Number(w) * 1000).toLocaleString() : w);
</script>

<div class="forge">
  {#if runtime.isAndroid}
    <div class="panel">
      <h3>Play and test in Forge</h3>
      <p class="dim">
        Real games with a full rules engine run through Forge, which needs a computer with Java. Open this deck in the
        Commander Lab desktop app to test it against AI opponents, play it, or join a friend's lobby.
      </p>
    </div>
  {:else if !status}
    <p class="small muted">Looking for Forge…</p>
  {:else}
    <div class="panel setup" class:ok={status.ready}>
      <div class="row">
        <Icon name={status.ready ? 'check' : 'swords'} size={18} />
        <b>{status.message}</b>
      </div>
      {#if !status.ready}
        <p class="small dim">
          Commander Lab plays real games through <b>Forge</b>, a free, open-source Magic program with a full rules engine
          and AI players. Download Forge, unpack it, then put its folder below. Forge needs Java 17 or newer.
        </p>
        <div class="row">
          <button class="btn primary" onclick={() => openExternal(status!.download_url)}><Icon name="external" size={15} /> Get Forge</button>
          <button class="btn" onclick={() => openExternal(status!.java_url)}><Icon name="external" size={15} /> Get Java</button>
        </div>
      {/if}
      <details open={!status.ready}>
        <summary class="small">Forge folder and Java</summary>
        <label class="field">Forge folder <input class="input" bind:value={forgePath} placeholder="e.g. ~/forge or C:\Forge" /></label>
        <label class="field">Java (optional) <input class="input" bind:value={javaPath} placeholder="found automatically" /></label>
        <div class="row">
          <button class="btn" onclick={savePaths}>Save</button>
          {#if status.jar}<span class="small muted">{status.jar}</span>{/if}
        </div>
      </details>
    </div>

    {#if error}<p class="error">{error}</p>{/if}

    <div class="panel">
      <h3>Opponents</h3>
      <p class="small dim">A pod has up to four players. Pick saved decks, let Commander Lab generate some, or both.</p>
      <div class="row wrap">
        <label class="field small">Generate
          <select class="input" bind:value={generate}>
            {#each [0, 1, 2, 3] as n (n)}<option value={n} disabled={n + opponents.length > 3}>{n}</option>{/each}
          </select>
        </label>
        <label class="field small">at
          <select class="input" bind:value={level}>
            {#each BRACKETS as b (b.n)}<option value={b.n}>Bracket {b.n}: {b.name}</option>{/each}
          </select>
        </label>
      </div>
      {#if decks.length}
        <div class="picks">
          {#each decks as d (d)}
            <button class="chip" class:on={opponents.includes(d)} disabled={!opponents.includes(d) && seats >= 3} onclick={() => toggle(d)}>{d}</button>
          {/each}
        </div>
      {/if}
      <p class="small muted">{1 + seats} players: this deck{opponents.length ? `, ${opponents.length} saved` : ''}{generate ? `, ${generate} generated` : ''}.</p>
    </div>

    <div class="grid">
      <div class="panel">
        <h3>Test vs AI</h3>
        <p class="small dim">Forge's AI pilots every deck with no game window. Generated opponents are saved so you can open them and check how they were built.</p>
        <div class="row">
          <label class="field small">Games
            <select class="input" bind:value={games}>{#each [1, 3, 5, 10, 20] as n (n)}<option value={n}>{n}</option>{/each}</select>
          </label>
          <span class="spacer"></span>
          <button class="btn primary" disabled={!status.ready || !!job || seats === 0} onclick={runTest}><Icon name="play" size={15} /> Run games</button>
        </div>
        <p class="small muted">A Commander game takes Forge a few minutes.</p>
      </div>
      <div class="panel">
        <h3>Play vs AI</h3>
        <p class="small dim">Puts this deck{opponents.length ? ' and the picked opponents' : ''} in Forge and opens it. Start a Commander game there and pick the decks named “CL - …” and “CL AI - …”.</p>
        <button class="btn" disabled={!status.ready} onclick={play}><Icon name="swords" size={15} /> Open in Forge</button>
        {#if played}
          <p class="small ok-text">Added “{played.your_deck}”{played.opponents.length ? ` and ${played.opponents.length} opponents` : ''}. In Forge: Constructed → Commander, choose the decks, Start.</p>
        {/if}
      </div>
      <div class="panel">
        <h3>Play online</h3>
        <p class="small dim">Forge's own lobby, on the same Wi-Fi or over the internet (the host forwards port 36743, or the router allows UPnP).</p>
        <div class="row wrap">
          <button class="btn" disabled={!status.ready} onclick={host}>Host</button>
          <input class="input grow" bind:value={joinAddress} placeholder="Host address, e.g. 192.168.1.20:36743" />
          <button class="btn" disabled={!status.ready || !joinAddress.trim()} onclick={join}>Join</button>
        </div>
        {#if lobby?.joining}
          <p class="small ok-text">Forge is opening with your deck. Go to Online Multiplayer → Lobby → Join a Game and enter <b>{lobby.joining}</b> <button class="btn tiny" onclick={() => copyText(lobby.joining)}><Icon name="copy" size={13} /></button></p>
        {:else if lobby}
          <div class="lobby">
            {#if lobby.qr}<div class="qr">{@html lobby.qr}</div>{/if}
            <div>
              <p class="small">Forge is opening. Go to Online Multiplayer → Lobby → Host a Game. Friends join with:</p>
              {#each lobby.addresses as a (a)}
                <p><b class="num">{a}</b> <button class="btn tiny" onclick={() => copyText(a)}><Icon name="copy" size={13} /></button></p>
              {:else}
                <p class="small warn">No network address found. Check the computer is on Wi-Fi or Ethernet.</p>
              {/each}
              <p class="small muted">Over the internet, give them your public IP instead, with port {lobby.port}.</p>
            </div>
          </div>
        {/if}
      </div>
    </div>

    {#if job}
      <div class="panel running">
        <div class="row"><b>{job.step}</b><span class="spacer"></span><span class="num small">{job.percent}%</span></div>
        <div class="progress"><i style:width="{job.percent}%"></i></div>
        <p class="small dim">{job.detail}</p>
      </div>
    {/if}

    {#each runs as run, i (run.when + i)}
      {@const r = run.report}
      <div class="panel result">
        <div class="row">
          <b>{i === 0 ? 'Latest test' : 'Earlier test'}</b>
          <span class="small muted">{when(run.when)} · {r.games.length} games · Bracket {run.bracket}</span>
        </div>
        <table>
          <thead><tr><th>Deck</th><th>Wins</th><th>Rate</th><th>How it lost</th></tr></thead>
          <tbody>
            {#each r.decks as d, k (k)}
              <tr class:me={k === 0}>
                <td>
                  {#if k === 0}<b>{d.name}</b> <span class="badge">You</span>
                  {:else}<a href={`#/deck/${encodeURIComponent(d.name)}/cards`} onclick={(e) => { e.preventDefault(); go({ page: 'deck', name: d.name, tab: 'cards' }); }}>{d.name}</a>
                    {#if run.generated.includes(d.name)}<span class="badge">Generated</span>{/if}{/if}
                </td>
                <td class="num">{d.wins}</td>
                <td class="num">{pct(d.win_rate)}</td>
                <td class="small dim">{lossSummary(d.losses).join(', ') || '—'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
        <p class="small muted">
          Average game {r.average_minutes.toFixed(1)} min{r.average_turns ? `, ${r.average_turns.toFixed(1)} turns` : ''}{r.draws ? ` · ${r.draws} draws` : ''}.
        </p>
        {#each r.problems as p (p)}<p class="small warn">{p}</p>{/each}
      </div>
    {/each}
  {/if}
</div>

<style>
  .forge {
    display: grid;
    gap: 14px;
  }
  .panel {
    padding: 14px;
  }
  h3 {
    margin: 0 0 6px;
  }
  .setup.ok {
    border-color: var(--good, var(--line));
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .wrap {
    flex-wrap: wrap;
  }
  .spacer {
    flex: 1;
  }
  .grow {
    flex: 1;
    min-width: 180px;
  }
  .field {
    display: grid;
    gap: 4px;
    margin: 6px 0;
  }
  .grid {
    display: grid;
    gap: 14px;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
  }
  .picks {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 8px 0;
    max-height: 160px;
    overflow: auto;
  }
  .chip {
    border: 1px solid var(--line);
    background: transparent;
    color: inherit;
    border-radius: 99px;
    padding: 4px 10px;
    font-size: 0.85em;
    cursor: pointer;
  }
  .chip.on {
    background: var(--accent);
    color: var(--accent-ink, #fff);
    border-color: var(--accent);
  }
  .chip:disabled {
    opacity: 0.45;
    cursor: default;
  }
  table {
    width: 100%;
    border-collapse: collapse;
    margin: 8px 0;
  }
  th,
  td {
    text-align: left;
    padding: 6px 4px;
    border-bottom: 1px solid var(--line-soft);
  }
  tr.me td {
    background: color-mix(in srgb, var(--accent) 8%, transparent);
  }
  .lobby {
    display: flex;
    gap: 12px;
    align-items: flex-start;
    margin-top: 8px;
  }
  .qr {
    width: 120px;
    flex: none;
    background: #fff;
    padding: 6px;
    border-radius: 8px;
  }
  .qr :global(svg) {
    width: 100%;
    height: auto;
  }
  .ok-text {
    color: var(--good, inherit);
  }
  .btn.tiny {
    padding: 2px 6px;
  }
</style>
