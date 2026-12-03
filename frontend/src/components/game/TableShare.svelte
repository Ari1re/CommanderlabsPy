<!--
Game menu → Invite phones: the QR code other players scan with Commander
Lab to join this table and pick their deck, and who has joined.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { app } from '../../lib/store.svelte';
  import { copyText } from '../../lib/api';
  import { game, themedColor } from '../../lib/game.svelte';
  import { link } from '../../lib/lan.svelte';

  let error = $state<string | null>(null);
  let starting = $state(false);

  onMount(() => {
    if (link.role !== 'host') start();
  });

  async function start() {
    starting = true;
    error = null;
    try {
      await link.startHost();
    } catch (err) {
      error = (err as Error).message;
    } finally {
      starting = false;
    }
  }

  let seats = $derived(game.state?.players.filter((p) => p.device) ?? []);
</script>

<div class="share">
  {#if error}
    <p class="error">{error}</p>
    <button class="btn" onclick={start}>Try again</button>
  {:else if starting || !link.info}
    <p class="muted">Opening the table to other phones…</p>
  {:else}
    <p class="small dim">
      Other players open <b>Commander Lab → Game → Join a game</b> and scan this, or point their camera at it. They pick a seat
      and their deck, then play from their own phone. Everyone needs to be on the same Wi-Fi, or on this phone's hotspot.
    </p>
    {#if link.info.svg}
      <div class="qr">{@html link.info.svg}</div>
    {/if}
    <details>
      <summary class="small muted">Can't scan? Copy the code</summary>
      <div class="code-row">
        <code class="small">{link.info.link}</code>
        <button class="btn small" onclick={async () => app.toast((await copyText(link.info!.link)) ? 'Copied.' : 'Copy failed.')}>Copy</button>
      </div>
      <p class="small muted">Address {link.info.addrs.join(' or ')}, port {link.info.port}.</p>
    </details>

    <div class="joined">
      <span class="small muted">Joined phones</span>
      {#if seats.length}
        <ul>
          {#each seats as p (p.id)}
            {@const live = link.guests.some((g) => g.id === p.device)}
            <li><span class="dot" style:background={themedColor(p.color, app.theme)}></span>{p.name}{p.deck ? ` · ${p.deck}` : ''}<span class="small" class:off={!live}>{live ? 'connected' : 'not seen lately'}</span></li>
          {/each}
        </ul>
      {:else}
        <p class="small muted">Nobody yet.</p>
      {/if}
    </div>
    <div class="row end">
      <button class="btn" onclick={() => link.stopHost()}>Stop sharing</button>
    </div>
  {/if}
</div>

<style>
  .share {
    display: grid;
    gap: 0.8rem;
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
  .joined ul {
    list-style: none;
    margin: 0.3rem 0 0;
    padding: 0;
    display: grid;
    gap: 0.3rem;
  }
  .joined li {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  .joined li .small {
    margin-left: auto;
    color: var(--ok);
  }
  .joined li .small.off {
    color: var(--muted);
  }
  .dot {
    width: 10px;
    height: 10px;
    border-radius: 50%;
  }
  .error {
    color: var(--danger);
  }
  .end {
    justify-content: flex-end;
  }
</style>
