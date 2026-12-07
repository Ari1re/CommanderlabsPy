<!--
The app shell: sidebar navigation, the page router (Library, Build, Game,
Settings, a deck) and app-wide pieces (toasts, the card sheet, the update
dialog, the card-data download prompt on first run).
Routing is the URL hash (#/deck/<name>/<tab>); see `lib/store.svelte.ts`.

Things to work on:
- First-run card-data download blocks most features; show what works
  without it (Game tracker, importing a list).
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { app, go } from './lib/store.svelte';
  import { invokeNative, openExternal, runJob, runtime } from './lib/api';
  import UpdateDialog from './components/UpdateDialog.svelte';
  import Icon from './components/Icon.svelte';
  import CardSheet from './components/CardSheet.svelte';
  import Library from './views/Library.svelte';
  import Build from './views/Build.svelte';
  import DeckView from './views/DeckView.svelte';
  import Settings from './views/Settings.svelte';
  import Game from './views/Game.svelte';
  import Play from './views/Play.svelte';
  import Collection from './views/Collection.svelte';
  import ThemeEmblem from './components/ThemeEmblem.svelte';
  import { marquee } from './lib/marquee';

  let ready = $state(false);

  /** Android draws the app under the status bar but WebView reports no
   * safe-area inset, so reserve the standard status-bar height ourselves. */
  function fixStatusBar() {
    const probe = document.createElement('div');
    probe.style.cssText = 'position:fixed;top:0;padding-top:env(safe-area-inset-top,0px);visibility:hidden';
    document.body.appendChild(probe);
    const inset = parseFloat(getComputedStyle(probe).paddingTop) || 0;
    probe.remove();
    if (inset === 0 && runtime.isAndroid && runtime.isTauri) {
      document.documentElement.style.setProperty('--safe-top', '36px');
    }
  }

  onMount(async () => {
    fixStatusBar();
    await app.load();
    ready = true;
    // Look for a newer build once things have settled.
    setTimeout(() => app.checkUpdate(), 4000);
    // Keep looking while the app stays open (Android keeps apps alive for days),
    // and whenever it comes back to the foreground.
    setInterval(() => app.checkUpdate(), 60 * 60 * 1000);
    let lastFocusCheck = Date.now();
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'visible' && Date.now() - lastFocusCheck > 15 * 60 * 1000) {
        lastFocusCheck = Date.now();
        app.checkUpdate();
      }
    });
    // In the desktop/Android app, open outside links in the system browser.
    if (runtime.isTauri) {
      // Share QR scanned with the phone camera: the app opens with
      // commanderlab://deck/CLD2.… — show Add deck with that code — or
      // commanderlab://game/join?… — join that game (Game tab).
      const openLinks = async () => {
        try {
          const links = (await invokeNative<string[]>('take_deep_links')).reverse();
          // commanderlab://game/join?… : join a game on another phone.
          const sync = links.find((l) => /collection\/sync\?/.test(l));
          if (sync) {
            app.pendingSync = sync;
            go({ page: 'collection' });
            return;
          }
          // commanderlab://table/join?… : a friend's game table (Play).
          const tableLink = links.find((l) => /table\/join\?/.test(l));
          if (tableLink) {
            app.pendingTable = tableLink;
            go({ page: 'play' });
            return;
          }
          // commanderlab://forge?h=…&p=… : a friend's Forge lobby.
          const forge = links.find((l) => /\/\/forge\?/.test(l));
          if (forge) {
            const q = new URLSearchParams(forge.split('?')[1] ?? '');
            app.pendingForge = `${q.get('h') ?? ''}:${q.get('p') ?? '36743'}`;
            app.toast(`Forge lobby ${app.pendingForge}: open a deck's Play & test tab to join with it.`, 'success', 8000);
            go({ page: 'library' });
            return;
          }
          const join = links.find((l) => /game\/join\?/.test(l));
          if (join) {
            app.pendingJoin = join;
            go({ page: 'game' });
            return;
          }
          const link = links.find((l) => /CLD[12][.:]/.test(decodeURIComponent(l)));
          if (link) {
            app.pendingShare = decodeURIComponent(link);
            go({ page: 'library' });
          }
        } catch {
          /* older app build without deep links */
        }
      };
      openLinks();
      const { listen } = await import('@tauri-apps/api/event');
      listen('deep-link', openLinks);
      document.addEventListener('click', (e) => {
        const a = (e.target as HTMLElement)?.closest?.('a[target="_blank"]') as HTMLAnchorElement | null;
        if (a?.href && /^https?:/.test(a.href)) {
          e.preventDefault();
          openExternal(a.href);
        }
      });
    }
  });
  let updateDismissed = $state(false);

  async function updateCards() {
    app.updatingCards = { percent: 0, step: 'Starting' };
    try {
      const res = await runJob('update_cards', {}, (job) => {
        app.updatingCards = { percent: job.percent, step: job.detail || job.step };
      });
      app.toast(`Card data updated: ${res.cards.toLocaleString()} cards.`, 'success');
      await app.refreshStatus();
    } catch (err) {
      app.error(err);
    } finally {
      app.updatingCards = null;
    }
  }

  const nav = [
    { page: 'library', label: 'Decks', icon: 'library' },
    { page: 'build', label: 'Build', icon: 'build' },
    { page: 'collection', label: 'Collection', icon: 'cards' },
    { page: 'play', label: 'Play', icon: 'swords' },
    { page: 'game', label: 'Life', icon: 'life' },
    { page: 'settings', label: 'Settings', icon: 'settings' },
  ] as const;

  let section = $derived(app.route.page === 'deck' ? 'library' : app.route.page);
</script>

<div class="shell">
  <nav class="rail" aria-label="Main">
    <a class="mark" href="#/" aria-label="Commander Lab home">
      <img src="/icon.svg" alt="" width="38" height="38" />
    </a>
    {#if app.theme !== 'dark' && app.theme !== 'light' && app.theme !== 'system'}
      <span class="rail-emblem" title="{app.theme[0].toUpperCase() + app.theme.slice(1)} theme"><ThemeEmblem theme={app.theme} size={22} /></span>
    {/if}
    {#each nav as item (item.page)}
      <a
        class="nav-item"
        href={item.page === 'library' ? '#/' : `#/${item.page}`}
        aria-current={section === item.page ? 'page' : undefined}
      >
        <Icon name={item.icon} size={22} />
        <span>{item.label}</span>
      </a>
    {/each}
    {#if app.update?.available}
      <button class="nav-item update-btn" onclick={() => (app.updateOpen = true)} title="Update to {app.update.latest_version}">
        <span class="dot-wrap"><Icon name="download" size={22} /><i class="dot"></i></span>
        <span>Update</span>
      </button>
    {/if}
  </nav>

  <main class="main">
    {#if app.build && app.route.page !== 'build' && app.build.status !== 'error'}
      {@const b = app.build}
      {@const pct = Math.round(b.job.percent)}
      <div class="build-bar" class:done={b.status === 'done'}>
        <button
          class="build-open"
          onclick={() => app.openBuild()}
          aria-label={b.status === 'done' ? `${b.deck} is ready. Open the deck.` : `Building ${b.title}, ${pct}%. Open the build.`}
        >
          <span class="build-line">
            <Icon name={b.status === 'done' ? 'check' : 'build'} size={16} />
            <span class="build-text small">
              <span class="build-scroll" use:marquee>
                {#if b.status === 'done'}
                  <b>{b.deck}</b> is ready <span class="dim">· tap to open</span>
                {:else}
                  <b>Building {b.title}</b> <span class="dim">· {b.job.step}</span>
                {/if}
              </span>
            </span>
            <span class="num build-pct">{b.status === 'done' ? 100 : pct}%</span>
          </span>
          <span class="progress" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow={b.status === 'done' ? 100 : pct}>
            <i style:width="{b.status === 'done' ? 100 : b.job.percent}%"></i>
          </span>
        </button>
        {#if b.status === 'done'}
          <button class="btn small ghost icon" aria-label="Dismiss" onclick={() => (app.build = null)}><Icon name="close" size={14} /></button>
        {/if}
      </div>
    {/if}
    {#if app.update?.available && !updateDismissed && app.route.page !== 'game'}
      <div class="update-bar">
        <Icon name="download" size={16} />
        <span class="small"><b>Commander Lab {app.update.latest_version}</b> is available.</span>
        <button class="btn small primary" onclick={() => (app.updateOpen = true)}>Update</button>
        <button class="btn small ghost icon" aria-label="Hide" onclick={() => (updateDismissed = true)}><Icon name="close" size={14} /></button>
      </div>
    {/if}
    {#if ready && app.status?.card_data_ready && app.status.format_data_ready === false}
      <section class="setup slim">
        <p class="small">
          Update the card data once to use <b>Pauper Commander</b> and <b>Canadian Highlander</b> (their rules need rarity and format details older downloads don't have).
        </p>
        {#if app.updatingCards}
          <div class="setup-progress">
            <div class="progress"><i style:width="{app.updatingCards.percent}%"></i></div>
            <span class="small dim">{app.updatingCards.step}</span>
          </div>
        {:else}
          <button class="btn small primary" onclick={updateCards}><Icon name="refresh" size={15} /> Update card data</button>
        {/if}
      </section>
    {/if}
    {#if ready && app.status && !app.status.card_data_ready}
      <section class="setup">
        <div>
          <h2>Download the card database</h2>
          <p class="dim">
            Commander Lab needs Scryfall's card data before it can analyze or build decks. It's
            about a minute, and you can refresh it any time from Settings.
          </p>
        </div>
        {#if app.updatingCards}
          <div class="setup-progress">
            <div class="progress"><i style:width="{app.updatingCards.percent}%"></i></div>
            <span class="small dim">{app.updatingCards.step}</span>
          </div>
        {:else}
          <button class="btn primary" onclick={updateCards}>
            <Icon name="download" size={18} /> Download card data
          </button>
        {/if}
      </section>
    {/if}

    {#if !ready}
      <div class="loading"></div>
    {:else if app.route.page === 'library'}
      <Library />
    {:else if app.route.page === 'build'}
      <Build />
    {:else if app.route.page === 'game'}
      <Game />
    {:else if app.route.page === 'play'}
      <Play />
    {:else if app.route.page === 'collection'}
      <Collection />
    {:else if app.route.page === 'settings'}
      <Settings onUpdateCards={updateCards} />
    {:else if app.route.page === 'deck'}
      {#key app.route.name}
        <DeckView name={app.route.name} />
      {/key}
    {/if}
  </main>

  <nav class="tabbar" aria-label="Main">
    {#each nav as item (item.page)}
      <a
        href={item.page === 'library' ? '#/' : `#/${item.page}`}
        aria-current={section === item.page ? 'page' : undefined}
        onclick={() => go({ page: item.page } as any)}
      >
        {#if item.page === 'settings' && app.update?.available}
          <span class="dot-wrap"><Icon name={item.icon} size={22} /><i class="dot"></i></span>
        {:else}
          <Icon name={item.icon} size={22} />
        {/if}
        <span>{item.label}</span>
      </a>
    {/each}
  </nav>
</div>

{#if app.updateOpen}
  <UpdateDialog onclose={() => (app.updateOpen = false)} />
{/if}

{#if app.inspect}
  <CardSheet card={app.inspect} onclose={() => app.close()} />
{/if}

<!-- The theme's emblem, faint, behind the page. -->
<!-- The theme's background and emblem, on one fixed layer the browser
     composites once instead of repainting while you scroll. -->
<div class="backdrop" aria-hidden="true">
  <div class="watermark">
    <span class="shadow"><ThemeEmblem theme={app.theme} size={520} /></span>
    <ThemeEmblem theme={app.theme} size={520} />
  </div>
</div>

<div class="toasts" role="status" aria-live="polite">
  {#each app.toasts as t (t.id)}
    <div class="toast {t.kind}">{t.text}</div>
  {/each}
</div>

<style>
  .shell {
    display: grid;
    grid-template-columns: var(--rail) minmax(0, 1fr);
    min-height: 100vh;
  }

  .rail {
    position: sticky;
    top: 0;
    height: 100vh;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.35rem;
    padding: 1rem 0;
    border-right: 1px solid var(--line-soft);
    background: var(--ink-2);
  }
  .mark {
    margin-bottom: 1rem;
  }
  .rail-emblem {
    display: grid;
    place-items: center;
    margin: -0.6rem 0 0.6rem;
    color: var(--brass);
  }
  /* The theme's emblem behind the page: big, in both guild colours, faint
     enough to read over. */
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 0;
    pointer-events: none;
    background: var(--app-bg, var(--ink));
    overflow: hidden;
    contain: strict;
    /* Its own compositing layer: scrolling moves the page over it without
       repainting it. */
    transform: translateZ(0);
    will-change: transform;
  }
  .watermark {
    position: absolute;
    right: max(2vw, 12px);
    top: 50%;
    transform: translateY(-50%) rotate(-8deg);
    width: min(62vw, 520px);
    aspect-ratio: 1;
    color: var(--brass);
    opacity: var(--emblem-opacity, 0.11);
  }
  /* The offset "shadow" is a second flat copy (a drop-shadow filter on a
     masked shape is slow to draw in WebKit). */
  .watermark > :global(*) {
    position: absolute;
    inset: 0;
  }
  .watermark .shadow {
    transform: translate(18px, 18px);
    color: color-mix(in srgb, var(--accent-2, var(--brass)) 70%, transparent);
  }
  /* Phones: centred behind the page. */
  @media (max-width: 760px) {
    .watermark {
      left: 50%;
      right: auto;
      width: min(80vw, 420px);
      transform: translate(-50%, -50%) rotate(-8deg);
    }
  }
  .watermark :global(svg),
  .watermark :global(.guild),
  .watermark .shadow {
    display: block;
    width: 100% !important;
    height: 100% !important;
  }
  /* Above the emblem watermark (the page background is drawn over
     anything with a negative z-index). */
  .shell {
    position: relative;
    z-index: 1;
  }
  .nav-item {
    display: grid;
    justify-items: center;
    gap: 0.15rem;
    width: 62px;
    padding: 0.55rem 0;
    border-radius: var(--r-md);
    color: var(--muted);
    text-decoration: none;
    font-size: 0.74rem;
    font-weight: 700;
  }
  .nav-item:hover {
    color: var(--text);
    background: var(--panel);
  }
  .nav-item[aria-current='page'] {
    box-shadow: inset 3px 0 0 var(--accent-2, transparent);
    color: var(--brass-strong);
    background: var(--panel);
  }

  .main {
    min-width: 0;
    padding: clamp(1rem, 3vw, 2.25rem);
    padding-top: max(clamp(1rem, 3vw, 2.25rem), var(--safe-top));
    padding-bottom: 4rem;
  }

  .setup {
    display: flex;
    align-items: center;
    gap: 1.5rem;
    flex-wrap: wrap;
    justify-content: space-between;
    padding: 1.25rem 1.5rem;
    margin-bottom: 1.75rem;
    border: 1px solid var(--brass);
    border-radius: var(--r-md);
    background: color-mix(in srgb, var(--brass) 8%, var(--panel));
  }
  .setup > div:first-child {
    max-width: 42rem;
    display: grid;
    gap: 0.35rem;
  }
  .setup-progress {
    display: grid;
    gap: 0.4rem;
    min-width: 240px;
  }

  .loading {
    height: 40vh;
  }

  .tabbar {
    display: none;
  }

  .toasts {
    position: fixed;
    right: 1rem;
    bottom: 1rem;
    display: grid;
    gap: 0.5rem;
    z-index: 100;
    max-width: min(26rem, calc(100vw - 2rem));
  }
  .toast {
    padding: 0.7rem 1rem;
    border-radius: var(--r-sm);
    background: var(--panel-2);
    border: 1px solid var(--line);
    box-shadow: var(--shadow);
    font-size: 0.92rem;
  }
  .toast.error {
    border-color: var(--danger);
  }
  .toast.success {
    border-color: var(--ok);
  }

  @media (max-width: 760px) {
    .shell {
      grid-template-columns: minmax(0, 1fr);
    }
    .rail {
      display: none;
    }
    .main {
      padding-bottom: calc(var(--tabbar) + var(--safe-bottom) + 2rem);
    }
    .tabbar {
      display: grid;
      grid-template-columns: repeat(6, minmax(0, 1fr));
      position: fixed;
      left: 0;
      right: 0;
      bottom: 0;
      height: calc(var(--tabbar) + var(--safe-bottom));
      padding-bottom: var(--safe-bottom);
      background: var(--ink-2);
      border-top: 1px solid var(--line-soft);
      z-index: 50;
    }
    .tabbar a {
      display: grid;
      place-items: center;
      align-content: center;
      gap: 0.1rem;
      color: var(--muted);
      text-decoration: none;
      font-size: 0.74rem;
      font-weight: 700;
    }
    .tabbar a[aria-current='page'] {
      color: var(--brass-strong);
    }
    .toasts {
      bottom: calc(var(--tabbar) + var(--safe-bottom) + 0.75rem);
      left: 1rem;
    }
  }
  .update-btn {
    border: 0;
    background: none;
    font: inherit;
    cursor: pointer;
    color: var(--brass-strong);
  }
  .dot-wrap {
    position: relative;
    display: inline-grid;
  }
  .dot {
    position: absolute;
    top: -2px;
    right: -4px;
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--brass);
    box-shadow: 0 0 0 2px var(--panel);
  }
  .update-bar {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    flex-wrap: wrap;
    padding: 0.5rem 0.75rem;
    margin-bottom: 1rem;
    border: 1px solid var(--brass);
    border-radius: var(--r-sm);
    background: color-mix(in srgb, var(--brass) 10%, var(--panel));
  }
  .update-bar > span {
    flex: 1;
    min-width: 0;
  }
  .setup.slim {
    padding: 0.75rem 1rem;
  }

  /* Deck build progress, pinned to the top of every tab but Build. */
  .build-bar {
    min-width: 0;
    max-width: 100%;
    position: sticky;
    top: var(--safe-top, 0px);
    z-index: 40;
    display: flex;
    align-items: center;
    gap: 0.4rem;
    margin-bottom: 1rem;
    border: 1px solid var(--brass);
    border-radius: var(--r-sm);
    background: color-mix(in srgb, var(--brass) 10%, var(--panel));
    box-shadow: var(--shadow);
  }
  .build-bar.done {
    border-color: var(--ok);
    background: color-mix(in srgb, var(--ok) 10%, var(--panel));
  }
  /* The bar never grows past the screen: the button may shrink below its
     text (buttons don't by default), the text scrolls instead
     (lib/marquee.ts), and the percentage keeps its place on the right. */
  .build-open {
    flex: 1;
    min-width: 0;
    width: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.4rem;
    padding: 0.55rem 0.75rem;
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
    text-align: left;
    cursor: pointer;
    overflow: hidden;
  }
  .build-line {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-width: 0;
    color: var(--brass-strong);
  }
  .build-line > :global(svg) {
    flex-shrink: 0;
  }
  .build-bar.done .build-line {
    color: var(--ok);
  }
  .build-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--text);
    white-space: nowrap;
    mask-image: linear-gradient(90deg, #000 calc(100% - 14px), transparent);
  }
  .build-scroll {
    display: inline-block;
    white-space: nowrap;
  }
  .build-scroll:global(.marquee-on) {
    animation: build-marquee var(--marquee-time, 8s) ease-in-out infinite;
  }
  @keyframes build-marquee {
    0%,
    18% {
      transform: translateX(0);
    }
    50%,
    68% {
      transform: translateX(var(--marquee-shift, 0));
    }
    100% {
      transform: translateX(0);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .build-scroll:global(.marquee-on) {
      animation: none;
    }
    .build-text {
      text-overflow: ellipsis;
    }
  }
  .build-pct {
    flex-shrink: 0;
    font-weight: 700;
    font-size: 0.9rem;
  }
  .build-open .progress {
    display: block;
    width: 100%;
    min-width: 0;
  }
  .build-bar.done .progress > i {
    background: var(--ok);
  }
</style>
