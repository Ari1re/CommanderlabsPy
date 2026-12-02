<!--
Sync the collection between two of your devices over Wi-Fi, no server:
one shows a QR code, the other scans it. Both end up with everything from
both (newest change wins; deletions stay deleted).
-->
<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { api, copyText } from '../../lib/api';
  import { app } from '../../lib/store.svelte';
  import { isSyncLink, type MergeReport } from '../../lib/collection';
  import QrScanner from '../QrScanner.svelte';
  import Icon from '../Icon.svelte';

  let { code = '', onsynced, onclose }: { code?: string; onsynced: () => void; onclose: () => void } = $props();

  // Opened from a scanned link: go straight to syncing with it.
  // svelte-ignore state_referenced_locally
  let mode = $state<'choose' | 'show' | 'scan'>(code ? 'scan' : 'choose');
  let info = $state<{ link: string; addrs: string[]; port: number } | null>(null);
  let svg = $state<string | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  let typed = $state('');
  let log = $state<string[]>([]);
  let poller: ReturnType<typeof setInterval> | undefined;

  const deviceName = /android/i.test(navigator.userAgent) ? 'phone' : 'computer';

  function describe(r: MergeReport) {
    const parts = [
      r.added && `${r.added} new card stack${r.added === 1 ? '' : 's'}`,
      r.updated && `${r.updated} updated`,
      r.removed && `${r.removed} removed`,
      r.folders && `${r.folders} new folder${r.folders === 1 ? '' : 's'}`,
    ].filter(Boolean);
    return parts.length ? parts.join(', ') : 'already up to date';
  }

  onMount(() => {
    if (code) join(code);
  });

  async function show() {
    mode = 'show';
    error = null;
    try {
      const r = await api<{ info: { link: string; addrs: string[]; port: number }; svg: string | null }>('collection_sync_start');
      info = r.info;
      svg = r.svg;
      poller = setInterval(poll, 1000);
    } catch (err) {
      error = (err as Error).message;
    }
  }

  async function poll() {
    try {
      const r = await api<{ merged: { from: string; report: MergeReport }[] }>('collection_sync_poll');
      for (const m of r.merged) {
        log = [`Synced with the other ${m.from ?? 'device'}: ${describe(m.report)}.`, ...log];
        onsynced();
      }
    } catch {
      /* stopped */
    }
  }

  async function join(text: string) {
    if (busy) return;
    if (!isSyncLink(text)) {
      error = "That isn't a collection sync code. On the other device: Collection → Sync → Show my code.";
      return;
    }
    busy = true;
    error = null;
    try {
      const r = await api<{ report: MergeReport; cards: number }>('collection_sync_join', { link: text.trim(), device: deviceName });
      app.toast(`Synced: ${describe(r.report)}. ${r.cards.toLocaleString()} cards on this device.`, 'success', 6000);
      onsynced();
      close();
    } catch (err) {
      error = (err as Error).message;
    } finally {
      busy = false;
    }
  }

  async function close() {
    clearInterval(poller);
    if (mode === 'show') await api('collection_sync_stop').catch(() => undefined);
    onclose();
  }

  onDestroy(() => {
    clearInterval(poller);
    if (mode === 'show') api('collection_sync_stop').catch(() => undefined);
  });
</script>

<div class="scrim" onclick={close} role="presentation"></div>
<div class="dialog" role="dialog" aria-modal="true" aria-label="Sync your collection">
  <div class="head">
    <h2>Sync your collection</h2>
    <button class="btn ghost icon" onclick={close} aria-label="Close"><Icon name="close" /></button>
  </div>

  {#if mode === 'choose'}
    <p class="small dim">Copies your collection between two of your devices over Wi-Fi, both ways. Nothing goes to a server. Both need to be on the same Wi-Fi (or one on the other's hotspot).</p>
    <div class="choices">
      <button class="choice" onclick={show}><b>Show my code</b><span class="small muted">On this device. The other one scans it.</span></button>
      <button class="choice" onclick={() => (mode = 'scan')}><b>Scan a code</b><span class="small muted">The other device is showing its code.</span></button>
    </div>
  {:else if mode === 'show'}
    {#if svg}
      <div class="qr">{@html svg}</div>
      <p class="small dim">On the other device: <b>Collection → Sync → Scan a code</b>. Keep this open until it says it's synced.</p>
      <details>
        <summary class="small muted">Can't scan? Copy the code</summary>
        <div class="code-row">
          <code class="small">{info?.link}</code>
          <button class="btn small" onclick={async () => app.toast((await copyText(info?.link ?? '')) ? 'Copied.' : 'Copy failed.')}>Copy</button>
        </div>
      </details>
      {#each log as line, i (i)}<p class="small ok">{line}</p>{/each}
    {:else if !error}
      <p class="muted">Starting…</p>
    {/if}
  {:else}
    {#if busy}
      <p class="muted">Syncing…</p>
    {:else}
      <QrScanner onfound={(t) => join(t)} />
      <form class="row" onsubmit={(e) => { e.preventDefault(); join(typed); }}>
        <input class="input grow" bind:value={typed} placeholder="Or paste the sync code" aria-label="Sync code" />
        <button class="btn" disabled={!typed.trim()}>Sync</button>
      </form>
    {/if}
  {/if}
  {#if error}<p class="error">{error}</p>{/if}
</div>

<style>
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
    width: min(480px, calc(100vw - 1.5rem));
    max-height: calc(100dvh - 1.5rem);
    overflow: auto;
    display: grid;
    gap: 0.8rem;
    padding: 1rem 1.1rem 1.1rem;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    box-shadow: var(--shadow);
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .choices {
    display: grid;
    gap: 0.5rem;
  }
  .choice {
    display: grid;
    gap: 0.15rem;
    padding: 0.8rem 0.9rem;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--panel-2);
    text-align: left;
    cursor: pointer;
  }
  .qr {
    justify-self: center;
    width: min(260px, 70vw);
    padding: 0.5rem;
    border-radius: var(--r-sm);
    background: #fff;
  }
  .qr :global(svg) {
    display: block;
    width: 100%;
    height: auto;
  }
  .code-row {
    display: flex;
    gap: 0.5rem;
    align-items: center;
    margin-top: 0.4rem;
  }
  code {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .ok {
    color: var(--ok);
    margin: 0;
  }
  .error {
    color: var(--danger);
    margin: 0;
  }
</style>
