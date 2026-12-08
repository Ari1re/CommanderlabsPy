<!--
The table in a browser, for friends without Commander Lab: they opened the
host's link (http://host:port/play?t=…), give a name and paste a decklist
(Moxfield/Archidekt text export, "1 Card Name" per line, commander first or
marked), then play on the same table view as the app.
-->
<script lang="ts">
  import { table } from './lib/table.svelte';
  import TableView from './views/table/TableView.svelte';

  const token = new URLSearchParams(location.search).get('t') ?? '';
  let name = $state(localStorage.getItem('cl.guestName') ?? '');
  let decklist = $state(localStorage.getItem('cl.guestDeck') ?? '');
  let busy = $state(false);
  let error = $state<string | null>(null);
  let view = $derived(table.view);

  async function join() {
    error = null;
    busy = true;
    try {
      localStorage.setItem('cl.guestName', name);
      localStorage.setItem('cl.guestDeck', decklist);
      await table.joinWeb(token, name.trim() || 'Friend', decklist);
    } catch (err) {
      error = (err as Error).message;
    } finally {
      busy = false;
    }
  }
  const KIND: Record<string, string> = { host: 'Host', ai: 'AI', guest: 'Friend', open: 'Open seat' };
</script>

<main class="guest">
  {#if view?.game && (view.phase === 'playing' || view.phase === 'over')}
    {#if view.phase === 'over'}
      <div class="panel over"><b>{view.result?.draw ? 'Draw.' : view.result?.winner ? `${view.result.winner} wins.` : 'Game over.'}</b></div>
    {/if}
    <TableView game={view.game} />
  {:else}
    <header>
      <h1>Commander Lab</h1>
      <p class="dim">You've been invited to a Commander game.</p>
    </header>
    {#if !token}
      <p class="error">This link is missing its table code. Ask the host for the link again.</p>
    {:else if !view}
      <div class="panel form">
        <label class="field">Your name <input class="input" bind:value={name} placeholder="Shown to the table" /></label>
        <label class="field">Your deck
          <textarea class="input" rows="12" bind:value={decklist} placeholder={'Paste a decklist (Moxfield / Archidekt "Export → Text"):\n1 Atraxa, Praetors\' Voice *CMDR*\n1 Sol Ring\n1 Command Tower\n…'}></textarea>
        </label>
        <button class="btn primary" disabled={busy || decklist.trim().length < 20} onclick={join}>Join the table</button>
        {#if error}<p class="error">{error}</p>{/if}
        {#if table.error}<p class="error">{table.error}</p>{/if}
      </div>
    {:else}
      <div class="panel">
        <h2>{view.phase === 'starting' ? 'Shuffling up…' : 'Waiting for the host to start'}</h2>
        {#each view.notes as n, i (i)}<p class="warn small">{n}</p>{/each}
        {#if view.error}<p class="error">{view.error}</p>{/if}
        <ol class="seats">
          {#each view.seats as s, i (i)}
            <li class:me={view.seat === i}><span class="badge">{KIND[s.kind]}</span> <b>{s.name}</b> <span class="small muted">{s.commander ?? ''}</span></li>
          {/each}
        </ol>
        <button class="btn ghost" onclick={() => table.leave()}>Leave</button>
      </div>
    {/if}
  {/if}
</main>

<style>
  .guest {
    padding: 16px;
    max-width: 1500px;
    margin: 0 auto;
    display: grid;
    gap: 14px;
  }
  h1 {
    margin: 0;
    font-family: var(--display);
  }
  .panel {
    padding: 14px;
  }
  .form {
    display: grid;
    gap: 12px;
    max-width: 640px;
  }
  .field {
    display: grid;
    gap: 6px;
  }
  textarea {
    font-family: ui-monospace, monospace;
    font-size: 0.85rem;
  }
  .seats {
    list-style: none;
    padding: 0;
    display: grid;
    gap: 6px;
  }
  .seats li.me b {
    color: var(--brass-strong);
  }
</style>
