<!--
Collection: the cards you own, kept on this device only. Scan cards with
the camera (or add by name), sort them into folders, change quantity,
finish and folder, and sync with your other devices over Wi-Fi by QR code.
Data and merging live in core/src/collection.rs.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../lib/api';
  import { app } from '../lib/store.svelte';
  import { FOLDER_COLORS, type CollectionData, type CollectionEntry, type ScanHit } from '../lib/collection';
  import CardInput from '../components/CardInput.svelte';
  import CardScanner from '../components/collection/CardScanner.svelte';
  import CollectionSync from '../components/collection/CollectionSync.svelte';
  import Icon from '../components/Icon.svelte';

  let data = $state<CollectionData | null>(null);
  /** 'all', 'unsorted' or a folder id. */
  let view = $state('all');
  let query = $state('');
  let sort = $state<'added' | 'name' | 'price' | 'color'>('added');
  let scanning = $state(false);
  let autoAdd = $state(true);
  let foilNext = $state(false);
  /** Where new cards go: null = Unsorted. */
  let addTo = $state<string | null>(null);
  let syncing = $state(false);
  let syncCode = $state('');
  let newFolder = $state('');
  let editingFolder = $state<string | null>(null);
  let folderName = $state('');
  let recent = $state<{ id: string; name: string }[]>([]);

  onMount(async () => {
    await load();
    if (app.pendingSync) {
      syncCode = app.pendingSync;
      app.pendingSync = null;
      syncing = true;
    }
  });

  async function load() {
    try {
      data = await api<CollectionData>('collection');
    } catch (err) {
      app.error(err);
    }
  }

  async function run(cmd: string, args: Record<string, unknown>) {
    try {
      data = await api<CollectionData>(cmd, args);
      return true;
    } catch (err) {
      app.error(err);
      return false;
    }
  }

  async function addCard(name: string, extra: Partial<ScanHit> = {}) {
    const ok = await run('collection_add', {
      card: { name, set_code: extra.set_code ?? null, collector_number: extra.collector_number ?? null, foil: foilNext, qty: 1, folder: addTo },
    });
    if (ok && data) {
      const e = [...data.entries].sort((a, b) => b.updated - a.updated)[0];
      if (e) recent = [{ id: e.id, name: e.name }, ...recent].slice(0, 6);
      app.toast(`Added ${name}${foilNext ? ' (foil)' : ''}.`, 'success', 1800);
    }
  }

  async function undoRecent(r: { id: string; name: string }) {
    const e = data?.entries.find((x) => x.id === r.id);
    if (!e) return;
    await run('collection_update', { id: e.id, patch: { qty: e.qty - 1 } });
    recent = recent.filter((x) => x !== r);
  }

  async function createFolder() {
    const name = newFolder.trim();
    if (!name) return;
    const color = FOLDER_COLORS[(data?.folders.length ?? 0) % FOLDER_COLORS.length];
    if (await run('folder_create', { name, color })) {
      newFolder = '';
      const f = data?.folders.find((x) => x.name.toLowerCase() === name.toLowerCase());
      if (f) view = f.id;
    }
  }

  async function renameFolder(id: string) {
    if (await run('folder_update', { id, name: folderName })) editingFolder = null;
  }

  async function deleteFolder(id: string, name: string) {
    if (!confirmDelete(name)) return;
    if (await run('folder_delete', { id, move_to: null })) {
      view = 'all';
      if (addTo === id) addTo = null;
    }
  }
  // A native confirm() blocks the WebView on some Androids; ask twice instead.
  let pendingDelete = $state<string | null>(null);
  function confirmDelete(name: string) {
    if (pendingDelete === name) {
      pendingDelete = null;
      return true;
    }
    pendingDelete = name;
    app.toast(`Tap Delete again to delete ${name}. Its cards move to Unsorted.`);
    setTimeout(() => (pendingDelete = null), 4000);
    return false;
  }

  let counts = $derived.by(() => {
    const m = new Map<string, number>();
    for (const e of data?.entries ?? []) m.set(e.folder ?? 'unsorted', (m.get(e.folder ?? 'unsorted') ?? 0) + e.qty);
    return m;
  });

  const COLOR_ORDER = 'WUBRG';
  let shown = $derived.by(() => {
    const q = query.trim().toLowerCase();
    const list = (data?.entries ?? []).filter(
      (e) =>
        (view === 'all' || (view === 'unsorted' ? !e.folder : e.folder === view)) &&
        (!q || e.name.toLowerCase().includes(q) || e.type_line.toLowerCase().includes(q) || (e.set_code ?? '').toLowerCase() === q),
    );
    const colorKey = (e: CollectionEntry) => (e.colors.length > 1 ? 6 : e.colors ? COLOR_ORDER.indexOf(e.colors) : 5);
    return list.sort((a, b) =>
      sort === 'name'
        ? a.name.localeCompare(b.name)
        : sort === 'price'
          ? (b.price ?? 0) * b.qty - (a.price ?? 0) * a.qty
          : sort === 'color'
            ? colorKey(a) - colorKey(b) || a.cmc - b.cmc || a.name.localeCompare(b.name)
            : b.added - a.added,
    );
  });
  let shownCards = $derived(shown.reduce((n, e) => n + e.qty, 0));
  let shownValue = $derived(shown.reduce((n, e) => n + (e.price ?? 0) * e.qty, 0));
  let folderInfo = $derived(data?.folders.find((f) => f.id === view));
</script>

<header class="head">
  <div class="title-row">
    <h1>Collection</h1>
    <div class="row">
      <button class="btn" onclick={() => { syncCode = ''; syncing = true; }}><Icon name="refresh" size={16} /> Sync</button>
      <button class="btn primary" onclick={() => (scanning = !scanning)}><Icon name={scanning ? 'close' : 'search'} size={16} /> {scanning ? 'Stop scanning' : 'Scan cards'}</button>
    </div>
  </div>
  <p class="dim">
    {#if data}
      {data.cards.toLocaleString()} card{data.cards === 1 ? '' : 's'} · about ${data.value.toLocaleString(undefined, { maximumFractionDigits: 0 })}.
    {/if}
    Kept on this device only. Sync copies it to your other devices over Wi-Fi.
  </p>
</header>

{#if syncing}
  <CollectionSync code={syncCode} onsynced={load} onclose={() => (syncing = false)} />
{/if}

<section class="add panel">
  <div class="add-opts">
    <label class="field">
      <span class="small muted">Add to</span>
      <select class="input" bind:value={addTo}>
        <option value={null}>Unsorted</option>
        {#each data?.folders ?? [] as f (f.id)}<option value={f.id}>{f.name}</option>{/each}
      </select>
    </label>
    <label class="check"><input type="checkbox" bind:checked={foilNext} /> Foil</label>
  </div>
  {#if scanning}
    <CardScanner bind:auto={autoAdd} onadd={(h) => addCard(h.name, h)} />
  {/if}
  <CardInput label="Add a card by name" placeholder="Add a card by name" onpick={(n) => addCard(n)} />
  {#if recent.length}
    <div class="recent small">
      <span class="muted">Just added:</span>
      {#each recent as r, i (r.id + i)}
        <button class="chip" onclick={() => undoRecent(r)} title="Take one back out">{r.name} <Icon name="close" size={11} /></button>
      {/each}
    </div>
  {/if}
</section>

<nav class="folders" aria-label="Folders">
  <button class="folder" class:on={view === 'all'} onclick={() => (view = 'all')}>All <span class="n">{data?.cards ?? 0}</span></button>
  <button class="folder" class:on={view === 'unsorted'} onclick={() => (view = 'unsorted')}>Unsorted <span class="n">{counts.get('unsorted') ?? 0}</span></button>
  {#each data?.folders ?? [] as f (f.id)}
    <button class="folder" class:on={view === f.id} style:--fc={f.color || 'var(--brass)'} onclick={() => (view = f.id)}>
      <i class="dot"></i>{f.name} <span class="n">{counts.get(f.id) ?? 0}</span>
    </button>
  {/each}
  <form class="new-folder" onsubmit={(e) => { e.preventDefault(); createFolder(); }}>
    <input class="input" bind:value={newFolder} placeholder="New folder" aria-label="New folder name" maxlength="60" />
    <button class="btn small" disabled={!newFolder.trim()} aria-label="Create folder"><Icon name="plus" size={14} /></button>
  </form>
</nav>

{#if folderInfo}
  <div class="folder-bar">
    {#if editingFolder === folderInfo.id}
      <form class="row" onsubmit={(e) => { e.preventDefault(); renameFolder(folderInfo!.id); }}>
        <input class="input" bind:value={folderName} aria-label="Folder name" maxlength="60" />
        <button class="btn small primary">Save</button>
        <button type="button" class="btn small ghost" onclick={() => (editingFolder = null)}>Cancel</button>
      </form>
    {:else}
      <div class="swatches" role="radiogroup" aria-label="Folder colour">
        {#each FOLDER_COLORS as c (c)}
          <button role="radio" aria-checked={folderInfo.color === c} class="sw" style:background={c} aria-label="Colour" onclick={() => run('folder_update', { id: folderInfo!.id, color: c })}></button>
        {/each}
      </div>
      <button class="btn small ghost" onclick={() => { editingFolder = folderInfo!.id; folderName = folderInfo!.name; }}><Icon name="edit" size={14} /> Rename</button>
      <button class="btn small ghost danger" onclick={() => deleteFolder(folderInfo!.id, folderInfo!.name)}><Icon name="trash" size={14} /> {pendingDelete === folderInfo.name ? 'Tap again to delete' : 'Delete'}</button>
    {/if}
  </div>
{/if}

<div class="toolbar">
  <input class="input search" bind:value={query} placeholder="Search name, type or set code" aria-label="Search the collection" />
  <select class="input" bind:value={sort} aria-label="Sort">
    <option value="added">Newest first</option>
    <option value="name">Name</option>
    <option value="color">Color, then mana value</option>
    <option value="price">Value</option>
  </select>
  <span class="small muted">{shownCards} card{shownCards === 1 ? '' : 's'} · ${shownValue.toFixed(0)}</span>
</div>

{#if data && !data.entries.length}
  <div class="empty panel">
    <b>No cards yet</b>
    <p class="small dim">Tap <b>Scan cards</b> and hold cards up to the camera one by one, or add them by name. Make folders for binders, boxes or decks-in-progress.</p>
  </div>
{:else if data && !shown.length}
  <p class="muted">Nothing here{query ? ` matches "${query}"` : ''}.</p>
{/if}

<ul class="cards">
  {#each shown as e (e.id)}
    <li class="entry" class:foil={e.foil}>
      <button class="thumb" onclick={async () => { try { app.open(await api('card', { name: e.name })); } catch (err) { app.error(err); } }} aria-label="View {e.name}">
        {#if e.image}<img src={e.image} alt="" loading="lazy" />{/if}
        {#if e.foil}<span class="foil-tag">Foil</span>{/if}
      </button>
      <div class="info">
        <b class="name">{e.name}</b>
        <span class="small muted">{e.set_code ? `${e.set_code} #${e.collector_number}` : 'Any printing'}{e.price != null ? ` · $${(e.price * e.qty).toFixed(2)}` : ''}</span>
        <div class="controls">
          <div class="qty" role="group" aria-label="Quantity">
            <button onclick={() => run('collection_update', { id: e.id, patch: { qty: e.qty - 1 } })} aria-label="One fewer">−</button>
            <span class="num">{e.qty}</span>
            <button onclick={() => run('collection_update', { id: e.id, patch: { qty: e.qty + 1 } })} aria-label="One more">+</button>
          </div>
          <select class="input small-select" value={e.folder ?? ''} onchange={(ev) => run('collection_update', { id: e.id, patch: { folder: (ev.target as HTMLSelectElement).value || null } })} aria-label="Folder for {e.name}">
            <option value="">Unsorted</option>
            {#each data?.folders ?? [] as f (f.id)}<option value={f.id}>{f.name}</option>{/each}
          </select>
          <button class="btn small ghost icon" aria-label={e.foil ? 'Mark not foil' : 'Mark foil'} title={e.foil ? 'Foil (tap for non-foil)' : 'Non-foil (tap for foil)'} onclick={() => run('collection_update', { id: e.id, patch: { foil: !e.foil } })}><Icon name="sparkle" size={14} /></button>
          <button class="btn small ghost icon" aria-label="Remove {e.name}" onclick={() => run('collection_remove', { id: e.id })}><Icon name="trash" size={14} /></button>
        </div>
      </div>
    </li>
  {/each}
</ul>

<style>
  .head {
    display: grid;
    gap: 0.4rem;
    margin-bottom: 1.1rem;
  }
  .title-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    flex-wrap: wrap;
  }
  .add {
    display: grid;
    gap: 0.7rem;
    padding: 0.9rem;
    margin-bottom: 1.1rem;
  }
  .add-opts {
    display: flex;
    align-items: end;
    gap: 0.9rem;
    flex-wrap: wrap;
  }
  .field {
    display: grid;
    gap: 0.2rem;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 0.45rem;
    min-height: 40px;
    cursor: pointer;
  }
  .check input {
    accent-color: var(--brass);
    width: 18px;
    height: 18px;
  }
  .recent {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.35rem;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    padding: 0.15rem 0.55rem;
    border-radius: 99px;
    border: 1px solid var(--line);
    background: var(--panel-2);
    cursor: pointer;
    font-size: 0.8rem;
  }
  .folders {
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem;
    align-items: center;
    margin-bottom: 0.7rem;
  }
  .folder {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    min-height: 36px;
    padding: 0 0.8rem;
    border-radius: 99px;
    border: 1px solid var(--line);
    background: var(--panel);
    font-weight: 700;
    font-size: 0.88rem;
    cursor: pointer;
  }
  .folder.on {
    border-color: var(--fc, var(--brass));
    background: color-mix(in srgb, var(--fc, var(--brass)) 16%, var(--panel));
  }
  .folder .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--fc);
  }
  .n {
    color: var(--muted);
    font-weight: 400;
  }
  .new-folder {
    display: flex;
    gap: 0.3rem;
  }
  .new-folder .input {
    width: 9.5rem;
    min-height: 36px;
  }
  .folder-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
    margin-bottom: 0.8rem;
  }
  .swatches {
    display: flex;
    gap: 0.3rem;
  }
  .sw {
    width: 24px;
    height: 24px;
    border-radius: 50%;
    border: 2px solid transparent;
    cursor: pointer;
  }
  .sw[aria-checked='true'] {
    border-color: var(--text);
  }
  .danger {
    color: var(--danger);
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
    margin-bottom: 0.8rem;
  }
  .search {
    flex: 1;
    min-width: 12rem;
  }
  .empty {
    display: grid;
    gap: 0.3rem;
    padding: 1rem;
  }
  .cards {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(290px, 1fr));
    gap: 0.6rem;
  }
  .entry {
    display: flex;
    gap: 0.7rem;
    padding: 0.55rem;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--panel);
  }
  .entry.foil {
    background: linear-gradient(135deg, color-mix(in srgb, #7df9ff 6%, var(--panel)), var(--panel) 40%, color-mix(in srgb, #ff6ad5 6%, var(--panel)));
  }
  .thumb {
    position: relative;
    flex-shrink: 0;
    width: 64px;
    padding: 0;
    border: 0;
    background: var(--ink-2);
    border-radius: 4px;
    aspect-ratio: 63 / 88;
    overflow: hidden;
    cursor: zoom-in;
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .foil-tag {
    position: absolute;
    left: 2px;
    bottom: 2px;
    padding: 0 4px;
    border-radius: 3px;
    background: rgba(0, 0, 0, 0.7);
    color: #f2d58a;
    font-size: 0.62rem;
    font-weight: 700;
  }
  .info {
    flex: 1;
    min-width: 0;
    display: grid;
    gap: 0.15rem;
    align-content: start;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .controls {
    display: flex;
    align-items: center;
    gap: 0.35rem;
    margin-top: 0.3rem;
    flex-wrap: wrap;
  }
  .qty {
    display: inline-flex;
    align-items: center;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    overflow: hidden;
  }
  .qty button {
    width: 30px;
    height: 30px;
    border: 0;
    background: var(--panel-2);
    font-weight: 700;
    cursor: pointer;
  }
  .qty span {
    min-width: 28px;
    text-align: center;
    font-weight: 700;
  }
  .small-select {
    max-width: 9rem;
    min-height: 32px;
    padding-top: 0;
    padding-bottom: 0;
    font-size: 0.85rem;
  }
</style>
