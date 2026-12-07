<!--
Forge status and setup (core/src/forge.rs): where Forge and Java are, with
Get Forge / Get Java buttons when it isn't found. Used by the Play page and
a deck's Play & test tab.
-->
<script lang="ts" module>
  export interface ForgeStatus {
    ready: boolean;
    jar: string | null;
    java: string | null;
    java_version: number | null;
    user_dir: string;
    message: string;
    download_url: string;
    java_url: string;
  }
</script>

<script lang="ts">
  import { onMount } from 'svelte';
  import { api, openExternal } from '../lib/api';
  import { app } from '../lib/store.svelte';
  import Icon from './Icon.svelte';


  let { status = $bindable(null), compact = false }: { status?: ForgeStatus | null; compact?: boolean } = $props();
  let forgePath = $state('');
  let javaPath = $state('');
  let error = $state<string | null>(null);

  onMount(refresh);

  export async function refresh() {
    try {
      status = await api<ForgeStatus>('forge_status');
      const s = await api<Record<string, any>>('settings_get');
      forgePath = s.forge_path ?? '';
      javaPath = s.forge_java ?? '';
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
    {#if !status.ready}
      <p class="small dim">
        Games use <b>Forge</b>, a free, open-source Magic program with a full rules engine and AI players, as the rules
        engine. Download Forge, unpack it, then put its folder below. Forge needs Java 17 or newer.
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
  .field {
    display: grid;
    gap: 4px;
    margin: 6px 0;
  }
</style>
