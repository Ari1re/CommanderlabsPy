<!--
Forge status and setup (core/src/forge.rs): where Forge and Java are, with
Get Forge / Get Java buttons when it isn't found. Used by the Play page and
a deck's Play & test tab.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { api, openExternal } from '../lib/api';
  import { app } from '../lib/store.svelte';
  import Icon from './Icon.svelte';
  import { checkForgeUpdate, ensureForge, updateForge, type ForgeStatus, type ForgeUpdate } from '../lib/forge';
  import type { Job } from '../lib/api';
  export type { ForgeStatus };


  let { status = $bindable(null), compact = false }: { status?: ForgeStatus | null; compact?: boolean } = $props();
  let forgePath = $state('');
  let javaPath = $state('');
  let error = $state<string | null>(null);
  let job = $state<Job | null>(null);
  let update = $state<ForgeUpdate | null>(null);

  /** Replace an older Forge with the release the table is built for. */
  async function upgrade() {
    error = null;
    job = { id: 0, kind: 'forge_install', subject: 'Forge', status: 'running', percent: 0, step: 'Updating Forge', detail: '', log: [], result: null, error: null };
    try {
      status = await updateForge((j) => (job = j));
      await refresh();
      app.toast('Forge is up to date.', 'success');
    } catch (err) {
      error = (err as Error).message;
    } finally {
      job = null;
    }
  }

  /** Download whatever's missing (Java, Forge). */
  export async function install() {
    error = null;
    job = { id: 0, kind: 'forge_install', subject: 'Forge', status: 'running', percent: 0, step: 'Starting', detail: '', log: [], result: null, error: null };
    try {
      status = await ensureForge((j) => (job = j));
      await refresh();
    } catch (err) {
      error = (err as Error).message;
    } finally {
      job = null;
    }
  }

  onMount(refresh);

  export async function refresh() {
    try {
      status = await api<ForgeStatus>('forge_status');
      const s = await api<Record<string, any>>('settings_get');
      forgePath = s.forge_path ?? '';
      javaPath = s.forge_java ?? '';
      if (!compact) checkForgeUpdate().then((u) => (update = u));
    } catch (err) {
      error = (err as Error).message;
    }
  }

  async function save() {
    await app.saveSetting('forge_path', forgePath.trim() || null);
    await app.saveSetting('forge_java', javaPath.trim() || null);
    await refresh();
  }
</script>

{#if status && !(compact && status.ready)}
  <div class="panel setup" class:ok={status.ready}>
    <div class="row">
      <Icon name={status.ready ? 'check' : 'swords'} size={18} />
      <b>{status.message}</b>
    </div>
    {#if !compact && update?.installed}
      <p class="small dim">
        Forge {update.installed}{update.update_available ? ` · Forge ${update.supported} is available` : update.ahead ? ` · the table is tested with ${update.supported}` : ' · up to date'}{update.newer_upstream ? ` · Forge ${update.latest} is out, supported after the next bridge update` : ''}.
      </p>
      {#if update.update_available && !job}
        <button class="btn primary small" onclick={upgrade}><Icon name="download" size={14} /> Update Forge to {update.supported}</button>
      {/if}
      {#if job && status.ready}
        <div class="row"><b class="small">{job.step}</b><span class="spacer"></span><span class="small num">{job.percent}%</span></div>
        <div class="progress"><i style:width="{job.percent}%"></i></div>
        <p class="small muted">{job.detail}</p>
      {/if}
    {/if}
    {#if !status.ready}
      <p class="small dim">
        Games use <b>Forge</b>, a free, open-source Magic program with a full rules engine and AI players, as the rules
        engine. Commander Lab installs it (and Java, if this computer doesn't have it) when you start your first game, about
        350 MB. Already have Forge? Put its folder below.
      </p>
      {#if job}
        <div class="row"><b class="small">{job.step}</b><span class="spacer"></span><span class="small num">{job.percent}%</span></div>
        <div class="progress"><i style:width="{job.percent}%"></i></div>
        <p class="small muted">{job.detail}</p>
      {:else}
        <div class="row">
          <button class="btn primary" onclick={install}><Icon name="download" size={15} /> Install now</button>
          <button class="btn ghost small" onclick={() => openExternal(status!.download_url)}><Icon name="external" size={14} /> Forge's site</button>
        </div>
      {/if}
    {/if}
    <details open={!status.ready}>
      <summary class="small">Forge folder and Java</summary>
      <label class="field">Forge folder <input class="input" bind:value={forgePath} placeholder="e.g. ~/forge or C:\Forge" /></label>
      <label class="field">Java (optional) <input class="input" bind:value={javaPath} placeholder="found automatically" /></label>
      <div class="row">
        <button class="btn" onclick={save}>Save</button>
        {#if status.jar}<span class="small muted">{status.jar}</span>{/if}
      </div>
    </details>
  </div>
{/if}
{#if error}<p class="error">{error}</p>{/if}

<style>
  .setup {
    padding: 14px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .spacer {
    flex: 1;
  }
  .field {
    display: grid;
    gap: 4px;
    margin: 6px 0;
  }
</style>
