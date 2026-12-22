<!--
One deck's page: header (name, commanders, size check, price, bracket),
actions (export, share, rename, change commander, format) and the tabs:
Cards, Search, Suggestions, Analysis, Combos, How to play, History,
Proxies, Sources, AI Agent. Each tab is its own component in views/deck/.

Things to work on:
- ~650 lines of mostly header/dialog logic; the action dialogs could move
  into components.
-->
<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { api, copyText, download, openExternal, runJob, runtime } from '../lib/api';
  import { app, go } from '../lib/store.svelte';
  import type { Analysis, CardView, Deck } from '../lib/types';
  import { artCrop, BRACKETS, FORMATS, hasBrackets, money, price } from '../lib/util';
  import Icon from '../components/Icon.svelte';
  import Identity from '../components/Identity.svelte';
  import Modal from '../components/Modal.svelte';
  import CommanderPicker from '../components/CommanderPicker.svelte';
  import DeckCards from './deck/DeckCards.svelte';
  import DeckAnalysis from './deck/DeckAnalysis.svelte';
  import DeckCombos from './deck/DeckCombos.svelte';
  import DeckProxies from './deck/DeckProxies.svelte';
  import DeckSources from './deck/DeckSources.svelte';
  import DeckAgent from './deck/DeckAgent.svelte';
  import DeckSuggestions from './deck/DeckSuggestions.svelte';
  import DeckSearch from './deck/DeckSearch.svelte';
  import DeckGuide from './deck/DeckGuide.svelte';
  import DeckHistory from './deck/DeckHistory.svelte';
  import ShareDialog from '../components/ShareDialog.svelte';
  import CardLookup from './deck/CardLookup.svelte';
  import DeckForge from './deck/DeckForge.svelte';
  import DeckSummary from './deck/DeckSummary.svelte';
  import DeckWizard from './deck/DeckWizard.svelte';

  let { name }: { name: string } = $props();

  // --- Editing workbench (wide screens): the deck on the left, a search
  // panel on the right, like Moxfield. Shown while the Cards tab is in edit
  // mode; the panel's tab, width and whether it's open are remembered.
  let editing = $state(false);
  const WIDE = '(min-width: 1100px)';
  let wide = $state(typeof window !== 'undefined' && window.matchMedia(WIDE).matches);
  onMount(() => {
    const mq = window.matchMedia(WIDE);
    const on = () => (wide = mq.matches);
    mq.addEventListener('change', on);
    return () => mq.removeEventListener('change', on);
  });
  function remembered(key: string, fallback: string) {
    try {
      return localStorage.getItem(key) ?? fallback;
    } catch {
      return fallback;
    }
  }
  function remember(key: string, value: string) {
    try {
      localStorage.setItem(key, value);
    } catch {
      /* this session only */
    }
  }
  let panelTab = $state<'search' | 'lookup' | 'suggestions' | 'wizard'>(remembered('cl.sidePanel', 'search') as 'search' | 'lookup' | 'suggestions' | 'wizard');
  let panelOpen = $state(remembered('cl.sidePanelOpen', '1') === '1');
  let panelWidth = $state(Math.max(360, Number(remembered('cl.sidePanelWidth', '540')) || 540));
  function setPanelTab(t: typeof panelTab) {
    panelTab = t;
    remember('cl.sidePanel', t);
  }
  function setPanelOpen(on: boolean) {
    panelOpen = on;
    remember('cl.sidePanelOpen', on ? '1' : '0');
  }
  /** Drag the divider to resize the panel. */
  function startResize(ev: PointerEvent) {
    ev.preventDefault();
    const target = ev.currentTarget as HTMLElement;
    target.setPointerCapture(ev.pointerId);
    const move = (e: PointerEvent) => {
      const max = Math.min(960, window.innerWidth * 0.62);
      panelWidth = Math.round(Math.min(max, Math.max(360, window.innerWidth - e.clientX - 24)));
    };
    const up = () => {
      target.removeEventListener('pointermove', move);
      target.removeEventListener('pointerup', up);
      remember('cl.sidePanelWidth', String(panelWidth));
    };
    target.addEventListener('pointermove', move);
    target.addEventListener('pointerup', up);
  }
  function resizeKey(e: KeyboardEvent) {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    e.preventDefault();
    panelWidth = Math.min(960, Math.max(360, panelWidth + (e.key === 'ArrowLeft' ? 40 : -40)));
    remember('cl.sidePanelWidth', String(panelWidth));
  }
  const PANEL_TABS = [
    { id: 'search', label: 'Scryfall', icon: 'search' },
    { id: 'lookup', label: 'Card lookup', icon: 'cards' },
    { id: 'suggestions', label: 'Suggestions', icon: 'plus' },
    { id: 'wizard', label: 'Wizard', icon: 'sparkle' },
  ] as const;

  let deck = $state<Deck | null>(null);
  let analysis = $state<Analysis | null>(null);
  let loadError = $state<string | null>(null);
  let menu = $state(false);
  let dialog = $state<null | 'bracket' | 'rename' | 'duplicate' | 'delete' | 'text' | 'export' | 'share' | 'format' | 'commander'>(null);
  /** Change commander: the new pick(s) and where the old commander goes. */
  let newCommanders = $state<CardView[]>([]);
  let oldTo = $state<'main' | 'sideboard' | 'considering' | 'remove'>('main');
  let changingCommander = $state(false);

  function openCommander() {
    menu = false;
    newCommanders = [];
    oldTo = 'main';
    dialog = 'commander';
  }

  async function changeCommander() {
    if (!deck || !newCommanders.length) return;
    changingCommander = true;
    try {
      const next = await api<Deck>('set_commanders', { name: deck.name, commanders: newCommanders.map((c) => c.name), old_to: oldTo });
      updated(next);
      const identity = new Set(newCommanders.flatMap((c) => (c.color_identity ?? '').split('')));
      const outside = next.entries.filter(
        (e) => e.zone === 'main' && (e.card?.color_identity ?? '').split('').some((c) => c && !identity.has(c)),
      ).length;
      app.toast(
        outside
          ? `${newCommanders.map((c) => c.name).join(' + ')} is your commander. ${outside} card${outside === 1 ? ' is' : 's are'} outside the new colors; they're listed under the legality badge.`
          : `${newCommanders.map((c) => c.name).join(' + ')} is your commander.`,
        outside ? 'info' : 'success',
      );
      dialog = null;
    } catch (err) {
      app.error(err);
    } finally {
      changingCommander = false;
    }
  }
  /** Bumped on every change so tabs that summarise the deck reload. */
  let version = $state(0);
  let input = $state('');
  let exportText = $state('');
  let exportPath = $state('');
  let exportTarget = $state<'moxfield' | 'archidekt' | 'tts' | 'arena'>('moxfield');
  /** Arena export: cards that aren't on MTG Arena (Arena refuses the import). */
  let notOnArena = $state<string[]>([]);
  let tts = $state<{ json: string; file_name: string; path: string; installed_path: string | null; cards: number } | null>(null);

  const SITES = {
    moxfield: { label: 'Moxfield', url: 'https://moxfield.com/decks/personal', steps: 'In Moxfield, choose Create deck, then Import, and paste.' },
    archidekt: { label: 'Archidekt', url: 'https://archidekt.com/', steps: 'In Archidekt, make a New deck, open Import cards and paste. The commander goes straight into the Commander category.' },
    arena: { label: 'MTG Arena', url: '', steps: 'In MTG Arena, open Decks, choose Import (bottom of the deck list) and it reads your clipboard. Set the deck to Brawl if Arena asks.' },
  } as const;

  async function exportTo(target: 'moxfield' | 'archidekt' | 'tts' | 'arena') {
    exportTarget = target;
    dialog = 'export';
    exportText = '';
    tts = null;
    notOnArena = [];
    try {
      if (target === 'tts') {
        tts = await api('export_tts', { name });
        return;
      }
      if (target === 'arena') {
        const res = await api<{ text: string; path: string; not_on_arena: string[] }>('export_arena', { name });
        exportText = res.text;
        exportPath = res.path;
        notOnArena = res.not_on_arena;
        if (await copyText(res.text)) app.toast('Copied for MTG Arena.', 'success');
        return;
      }
      const res = await api<{ text: string; path: string }>(target === 'moxfield' ? 'export_moxfield' : 'export_archidekt', { name });
      exportText = res.text;
      exportPath = res.path;
      if (await copyText(res.text)) app.toast(`Copied for ${SITES[target].label}.`, 'success');
    } catch (err) {
      app.error(err);
    }
  }

  const tabs = [
    { id: 'cards', label: 'Cards', icon: 'cards' },
    { id: 'wizard', label: 'Deck Wizard', icon: 'sparkle' },
    { id: 'search', label: 'Search', icon: 'search' },
    { id: 'suggestions', label: 'Suggestions', icon: 'plus' },
    { id: 'analysis', label: 'Analysis', icon: 'chart' },
    { id: 'combos', label: 'Combos', icon: 'combo' },
    { id: 'play', label: 'How to play', icon: 'play' },
    { id: 'history', label: 'History', icon: 'refresh' },
    { id: 'proxies', label: 'Proxies', icon: 'print' },
    { id: 'sources', label: 'Sources', icon: 'link' },
    { id: 'agent', label: 'AI Agent', icon: 'sparkle' },
    { id: 'forge', label: 'Play & test', icon: 'swords' },
  ];
  let tab = $derived(app.route.page === 'deck' ? app.route.tab : 'cards');

  async function load() {
    try {
      deck = await api<Deck>('deck', { name });
      loadError = null;
    } catch (err) {
      loadError = (err as Error).message;
      return;
    }
    refreshAnalysis();
  }

  async function refreshAnalysis() {
    try {
      analysis = await api<Analysis>('analyze', { name });
    } catch {
      analysis = null;
    }
  }

  onMount(() => {
    load();
    app.deckUpdated = updated;
  });
  onDestroy(() => {
    if (app.deckUpdated === updated) app.deckUpdated = null;
  });

  function updated(next: Deck) {
    deck = next;
    version += 1;
    refreshAnalysis();
  }

  let commanders = $derived(deck?.entries.filter((e) => e.zone === 'commander') ?? []);
  let hero = $derived(
    commanders.find((e) => e.card?.image_uri)?.card?.image_uri ??
      deck?.entries.find((e) => e.zone === 'main' && e.card?.image_uri && !e.card.type_line.includes('Land'))?.card?.image_uri ??
      '',
  );
  let fmt = $derived(deck?.format ?? 'commander');
  let check = $derived(deck?.format_check);
  let legal = $derived(fmt === 'commander' ? (analysis?.legal ?? true) : !check?.problems.length);
  let problems = $derived(fmt === 'commander' ? (analysis?.legality_issues ?? []) : (check?.problems ?? []));

  // The bracket the deck is meant for vs. what its cards make it. Tools
  // (Wizard, agent, combos, forge) aim for the target when there is one.
  let target = $derived(deck?.target_bracket ?? null);
  let estimate = $derived(analysis?.bracket.bracket ?? null);
  let toolBracket = $derived(target ?? estimate ?? 3);
  let poweringUp = $state<string | null>(null);

  async function setTarget(b: number | null) {
    try {
      updated(await api<Deck>('set_target_bracket', { name, bracket: b }));
    } catch (err) {
      app.error(err);
    }
  }

  async function powerUp() {
    if (!deck || !target) return;
    poweringUp = 'Starting';
    try {
      const direction = deck.plan?.primary_tags?.join(' + ') || null;
      const res = await runJob<{ name: string }>('upgrade', { name, bracket: target, direction }, (j) => (poweringUp = j.step), 800);
      dialog = null;
      app.toast(`Saved ${res.name}.`, 'success');
      go({ page: 'deck', name: res.name, tab: 'cards' });
    } catch (err) {
      app.error(err);
    } finally {
      poweringUp = null;
    }
  }

  async function setFormat(f: string) {
    try {
      const next = await api<Deck>('set_format', { name, format: f });
      dialog = null;
      updated(next);
      app.toast(`Now a ${next.format_label} deck.`, 'success');
    } catch (err) {
      app.error(err);
    }
  }
  let count = $derived(
    deck?.entries.filter((e) => (e.zone === 'main' || e.zone === 'commander')).reduce((n, e) => n + e.quantity, 0) ?? 0,
  );
  let total = $derived(
    deck?.entries
      .filter((e) => (e.zone === 'main' || e.zone === 'commander'))
      .reduce((sum, e) => sum + (price(e.card, app.currency) ?? 0) * e.quantity, 0) ?? 0,
  );
  let identity = $derived.by(() => {
    // No commander (Canadian Highlander): the deck's colors come from its cards.
    if (deck?.format === 'canlander' || !commanders.length) {
      const used = new Set(deck?.entries.flatMap((e) => (e.card?.color_identity ?? '').split('')) ?? []);
      return ['W', 'U', 'B', 'R', 'G'].filter((c) => used.has(c)).join('');
    }
    return analysis?.identity ?? [...new Set(commanders.flatMap((c) => (c.card?.color_identity ?? '').split('')))].join('');
  });

  async function exportMoxfield() {
    try {
      const res = await api<{ text: string; path: string }>('export_moxfield', { name });
      exportText = res.text;
      exportPath = res.path;
      const copied = await copyText(res.text);
      dialog = 'export';
      if (copied) app.toast('Moxfield list copied to the clipboard.', 'success');
    } catch (err) {
      app.error(err);
    }
  }

  async function openText() {
    menu = false;
    try {
      input = (await api<{ text: string }>('deck_text', { name })).text;
      dialog = 'text';
    } catch (err) {
      app.error(err);
    }
  }

  async function saveText() {
    try {
      await api('save_deck_text', { name, text: input, overwrite: true });
      dialog = null;
      await load();
      version += 1;
      app.toast('Decklist saved.', 'success');
    } catch (err) {
      app.error(err);
    }
  }

  async function rename(dup: boolean) {
    try {
      const res = await api<{ name: string }>(dup ? 'duplicate_deck' : 'rename_deck', { name, new_name: input });
      dialog = null;
      go({ page: 'deck', name: res.name, tab });
    } catch (err) {
      app.error(err);
    }
  }

  async function remove() {
    try {
      await api('delete_deck', { name });
      app.toast(`Deleted ${name}.`);
      go({ page: 'library' });
    } catch (err) {
      app.error(err);
    }
  }
</script>

{#if loadError}
  <div class="empty">
    <h2>Couldn't open this deck</h2>
    <p class="dim">{loadError}</p>
    <a class="btn" href="#/">Back to your decks</a>
  </div>
{:else if !deck}
  <div class="hero skeleton"></div>
{:else}
  <header class="hero">
    <div class="hero-art" style:background-image={hero ? `url("${artCrop(hero)}")` : 'none'}></div>
    <div class="hero-body">
      <a class="back small" href="#/"><Icon name="back" size={16} /> Decks</a>
      <h1>{deck.name}</h1>
      <p class="dim">
        {#if fmt === 'canlander'}Canadian Highlander · no commander{:else}{commanders.map((c) => c.name).join(' + ') || 'No commander set'}{/if}
      </p>
      <div class="facts">
        <Identity identity={identity} size={14} />
        <span class:warn={fmt === 'canlander' ? count < 100 : count !== 100}>{count}{fmt === 'canlander' ? '' : ' / 100'} cards</span>
        {#if total > 0}<span class="num">{money(total, app.currency)}</span>{/if}
        {#if fmt !== 'commander'}
          <button class="badge format" onclick={() => (dialog = 'format')} title="Change format">{deck.format_label}</button>
        {/if}
        {#if fmt === 'canlander' && check}
          <span class="badge brass" class:danger={check.points > (check.max_points ?? 10)} title={check.pointed_cards.map(([n, p]) => `${n}: ${p}`).join('\n') || 'No pointed cards'}>
            {check.points} / {check.max_points} points
          </span>
        {:else if analysis && hasBrackets(fmt)}
          <button class="badge brass bracket-pill" title={analysis.bracket.reasons.join('\n')} onclick={() => (dialog = 'bracket')}>
            <span class="bdot b{analysis.bracket.bracket}"></span>Bracket {analysis.bracket.bracket} · {analysis.bracket.label}
          </button>
          {#if target && target !== analysis.bracket.bracket}
            <button class="badge danger" onclick={() => (dialog = 'bracket')} title="The deck was meant for Bracket {target}">Aimed at {target}</button>
          {/if}
        {/if}
        {#if !legal}<span class="badge danger" title={problems.join('\n')}>Not legal</span>{/if}
      </div>
      <div class="row actions">
        <button class="btn primary" onclick={() => exportTo(fmt === 'brawl' ? 'arena' : exportTarget === 'tts' ? 'moxfield' : exportTarget)}><Icon name="download" size={17} /> Export</button>
        <button class="btn" onclick={() => (dialog = 'share')}><Icon name="link" size={17} /> Share</button>
        <div class="menu-wrap">
          <button class="btn icon" aria-label="More deck actions" aria-expanded={menu} onclick={() => (menu = !menu)}>
            <Icon name="more" />
          </button>
          {#if menu}
            <div class="menu" role="menu">
              <button role="menuitem" onclick={openText}><Icon name="edit" size={16} /> Edit as text</button>
              <button role="menuitem" onclick={() => { menu = false; dialog = 'format'; }}><Icon name="cards" size={16} /> Format: {deck.format_label}</button>
              {#if fmt !== 'canlander'}
                <button role="menuitem" onclick={openCommander}><Icon name="build" size={16} /> Change commander…</button>
              {/if}
              <button role="menuitem" onclick={() => { menu = false; input = deck!.name; dialog = 'rename'; }}><Icon name="edit" size={16} /> Rename</button>
              <button role="menuitem" onclick={() => { menu = false; input = `${deck!.name} copy`; dialog = 'duplicate'; }}><Icon name="copy" size={16} /> Duplicate</button>
              <button role="menuitem" class="danger" onclick={() => { menu = false; dialog = 'delete'; }}><Icon name="trash" size={16} /> Delete</button>
            </div>
          {/if}
        </div>
      </div>
    </div>
  </header>

  <nav class="tabs" aria-label="Deck sections">
    {#each tabs as t (t.id)}
      <a href={`#/deck/${encodeURIComponent(name)}/${t.id}`} aria-current={tab === t.id ? 'page' : undefined}>
        <Icon name={t.icon} size={17} /> {t.label}
      </a>
    {/each}
  </nav>

  <section class="tab-body">
    {#if tab === 'cards'}
      {@const splitOn = editing && wide && panelOpen}
      {@const summaryOn = wide && !splitOn && fmt !== 'canlander'}
      <div class="workbench" class:on={splitOn} class:with-summary={summaryOn} style:--panel-w="{panelWidth}px">
        {#if summaryOn}
          <DeckSummary {deck} {analysis} {count} {total} {fmt}>
            <DeckWizard {deck} bracket={toolBracket} onchange={updated} compact />
          </DeckSummary>
        {/if}
        <div class="deck-pane">
          {#if editing && wide && !panelOpen}
            <button class="btn small open-panel" onclick={() => setPanelOpen(true)}><Icon name="search" size={14} /> Show the search panel</button>
          {/if}
          <DeckCards {deck} onchange={updated} bind:editing split={splitOn} />
        </div>
        {#if splitOn}
          <button
            type="button"
            class="divider"
            aria-label="Resize the search panel (drag, or arrow keys)"
            onpointerdown={startResize}
            onkeydown={resizeKey}
          ></button>
          <aside class="side-panel" aria-label="Find cards to add">
            <div class="panel-tabs" role="tablist">
              {#each PANEL_TABS as t (t.id)}
                <button role="tab" aria-selected={panelTab === t.id} onclick={() => setPanelTab(t.id)}><Icon name={t.icon} size={15} /> {t.label}</button>
              {/each}
              <span class="spacer"></span>
              <button class="btn small ghost icon" onclick={() => setPanelOpen(false)} aria-label="Hide the search panel" title="Hide the search panel"><Icon name="close" size={14} /></button>
            </div>
            <p class="small muted panel-hint">Drag a card onto the deck, Sideboard, Considering or a tag group, or use its add buttons.</p>
            <div class="panel-body">
              {#if panelTab === 'search'}
                <DeckSearch {deck} onchange={updated} />
              {:else if panelTab === 'lookup'}
                <CardLookup {deck} onchange={updated} />
              {:else if panelTab === 'wizard'}
                <DeckWizard {deck} bracket={toolBracket} onchange={updated} compact />
              {:else}
                <DeckSuggestions {deck} onchange={updated} />
              {/if}
            </div>
          </aside>
        {/if}
      </div>
    {:else if tab === 'wizard'}
      <DeckWizard {deck} bracket={toolBracket} onchange={updated} />
    {:else if tab === 'search'}
      <DeckSearch {deck} onchange={updated} />
    {:else if tab === 'suggestions'}
      <DeckSuggestions {deck} onchange={updated} />
    {:else if tab === 'analysis'}
      <DeckAnalysis {name} {analysis} format={fmt} onchange={updated} />
    {:else if tab === 'play'}
      <DeckGuide {name} {version} />
    {:else if tab === 'history'}
      <DeckHistory {name} {version} onchange={updated} />
    {:else if tab === 'combos'}
      <DeckCombos {name} format={fmt} deckBracket={toolBracket} />
    {:else if tab === 'proxies'}
      <DeckProxies {name} />
    {:else if tab === 'sources'}
      <DeckSources {name} report={deck?.plan?.report ?? null} />
    {:else if tab === 'agent'}
      <DeckAgent {name} format={fmt} bracket={toolBracket} onsaved={(n) => go({ page: 'deck', name: n, tab: 'cards' })} />
    {:else if tab === 'forge'}
      <DeckForge {name} bracket={toolBracket} />
    {/if}
  </section>
{/if}

{#if dialog === 'share'}
  <ShareDialog {name} onclose={() => (dialog = null)} />
{:else if dialog === 'commander'}
  <Modal title="Change commander" onclose={() => (dialog = null)}>
    <div class="stack">
      <p class="dim">
        Pick the new commander, for example to rebuild a precon around another legend. Your other cards stay; any outside the
        new colors are flagged so you can swap them.
      </p>
      {#each newCommanders as c (c.name)}
        <div class="row picked">
          <Identity identity={c.color_identity} />
          <b>{c.name}</b>
          <span class="spacer"></span>
          <button class="btn ghost small" onclick={() => (newCommanders = newCommanders.filter((x) => x.name !== c.name))}>Remove</button>
        </div>
      {/each}
      {#if newCommanders.length < 2}
        <CommanderPicker
          format={fmt}
          label={newCommanders.length ? 'Partner or Background (optional)' : 'New commander'}
          placeholder={newCommanders.length ? 'Add a partner' : 'Search for a commander'}
          onpick={(c) => { if (!newCommanders.some((x) => x.name === c.name)) newCommanders = [...newCommanders, c]; }}
        />
      {/if}
      {#if deck?.entries.some((e) => e.zone === 'commander')}
        <label class="field">
          <span class="small">Current commander ({deck.entries.filter((e) => e.zone === 'commander').map((e) => e.name).join(' + ')})</span>
          <select class="input" bind:value={oldTo}>
            <option value="main">Move it into the deck</option>
            <option value="sideboard">Move it to the sideboard</option>
            <option value="considering">Move it to Considering</option>
            <option value="remove">Remove it</option>
          </select>
        </label>
      {/if}
    </div>
    {#snippet footer()}
      <button class="btn" onclick={() => (dialog = null)}>Cancel</button>
      <button class="btn primary" onclick={changeCommander} disabled={!newCommanders.length || changingCommander}>
        {changingCommander ? 'Changing…' : 'Change commander'}
      </button>
    {/snippet}
  </Modal>
{:else if dialog === 'bracket' && analysis}
  <Modal title="Bracket" onclose={() => (dialog = null)}>
    <div class="stack">
      <p>
        Plays as <b>Bracket {analysis.bracket.bracket} · {analysis.bracket.label}</b>{#if target}; meant for <b>Bracket {target} · {BRACKETS[target - 1]?.name}</b>{/if}.
      </p>
      <ul class="small dim">{#each analysis.bracket.reasons as r (r)}<li>{r}</li>{/each}</ul>
      <label class="stack">
        <span class="small">Target bracket</span>
        <select class="input" value={target ? String(target) : ''} onchange={(e) => { const v = (e.currentTarget as HTMLSelectElement).value; setTarget(v ? parseInt(v) : null); }}>
          <option value="">None</option>
          {#each BRACKETS as b (b.n)}<option value={String(b.n)}>{b.n} · {b.name}</option>{/each}
        </select>
      </label>
      <p class="small muted">Wizard, agent and combo tools aim for the target.</p>
      {#if target && estimate !== null && estimate < target}
        <button class="btn primary" disabled={!!poweringUp} onclick={powerUp}>
          {poweringUp ? poweringUp : `Power up to Bracket ${target}`}
        </button>
        <p class="small muted">Builds an upgraded copy; this deck stays as it is.</p>
      {/if}
    </div>
  </Modal>
{:else if dialog === 'format'}
  <Modal title="Deck format" onclose={() => (dialog = null)}>
    <div class="stack">
      <p class="dim">The format sets which rules the deck is checked against. Your cards don't change.</p>
      {#each FORMATS as f (f.id)}
        <button class="format-pick" class:on={fmt === f.id} onclick={() => setFormat(f.id)}>
          <b>{f.label}</b>
          <span class="small dim">{f.summary}</span>
        </button>
      {/each}
      {#if problems.length}
        <div class="problems">
          <b class="small">Problems for {deck?.format_label}</b>
          <ul class="small">{#each problems.slice(0, 12) as p (p)}<li>{p}</li>{/each}</ul>
          {#if problems.length > 12}<p class="small muted">…and {problems.length - 12} more.</p>{/if}
        </div>
      {/if}
      <p class="small muted">Canadian Highlander has no commander, so switching to it moves the commander into the deck.</p>
    </div>
  </Modal>
{:else if dialog === 'export'}
  <Modal title="Export {deck?.name ?? ''}" onclose={() => (dialog = null)} wide>
    <div class="stack">
      <div class="segmented export-tabs" role="group" aria-label="Export to">
        <button aria-pressed={exportTarget === 'moxfield'} onclick={() => exportTo('moxfield')}>Moxfield</button>
        <button aria-pressed={exportTarget === 'archidekt'} onclick={() => exportTo('archidekt')}>Archidekt</button>
        <button aria-pressed={exportTarget === 'tts'} onclick={() => exportTo('tts')}>Tabletop Simulator</button>
        <button aria-pressed={exportTarget === 'arena'} onclick={() => exportTo('arena')}>MTG Arena</button>
      </div>
      {#if exportTarget === 'tts'}
        {#if !tts}
          <p class="muted">Making the Tabletop Simulator deck…</p>
        {:else}
          {#if tts.installed_path}
            <p class="ok-line"><Icon name="check" size={16} /> Saved straight into Tabletop Simulator.</p>
            <p class="dim">In Tabletop Simulator, open <b>Objects → Saved Objects</b> and click <b>{tts.file_name.replace(/\.json$/, '')}</b> to spawn the deck ({tts.cards} cards) with its commander face up beside it.</p>
          {:else}
            <p class="dim">
              Put <b>{tts.file_name}</b> in Tabletop Simulator's <b>Saved Objects</b> folder, then spawn it from <b>Objects → Saved Objects</b>.
              The deck ({tts.cards} cards) appears with its commander face up beside it.
            </p>
            <ul class="small dim">
              <li>Windows: Documents\My Games\Tabletop Simulator\Saves\Saved Objects</li>
              <li>Linux: ~/.local/share/Tabletop Simulator/Saves/Saved Objects</li>
              <li>Mac: ~/Library/Tabletop Simulator/Saves/Saved Objects</li>
            </ul>
          {/if}
          <p class="small muted">Card images load from Scryfall, using the printings you picked. Double-faced cards flip with the number keys. Also saved to {tts.path}</p>
        {/if}
      {:else if exportTarget === 'arena'}
        <p class="dim">Copied to your clipboard. {SITES.arena.steps} Cards are listed by the names Arena uses (front faces for double-faced cards), with Arena's own printings.</p>
        {#if notOnArena.length}
          <p class="danger-line small">
            Not on MTG Arena (Arena won't import the deck until these are swapped out): {notOnArena.join(', ')}.
          </p>
        {/if}
        <textarea class="input" rows="10" readonly value={exportText}></textarea>
        <p class="small muted">Also saved to {exportPath}</p>
      {:else}
        <p class="dim">
          Copied to your clipboard. {SITES[exportTarget].steps} Each line keeps its set and collector number, so you get the same printings.
          Neither site lets other apps create decks in your account, so this is the quickest way in.
        </p>
        <textarea class="input" rows="10" readonly value={exportText}></textarea>
        <p class="small muted">Also saved to {exportPath}</p>
      {/if}
    </div>
    {#snippet footer()}
      {#if exportTarget === 'tts'}
        {#if tts && (!runtime.isTauri || runtime.isMobile)}
          <button class="btn primary" onclick={() => download(tts!.file_name, tts!.json, 'application/json')}><Icon name="download" size={16} /> Download {tts.file_name}</button>
        {/if}
      {:else}
        {#if !runtime.isTauri}
          <button class="btn" onclick={() => download(`${name}.${exportTarget}.txt`, exportText)}><Icon name="download" size={16} /> Download</button>
        {/if}
        <button class="btn" onclick={async () => { await copyText(exportText); app.toast('Copied.', 'success'); }}><Icon name="copy" size={16} /> Copy again</button>
        {#if exportTarget !== 'arena'}
          <button class="btn primary" onclick={() => openExternal(SITES[exportTarget as 'moxfield' | 'archidekt'].url)}>Open {SITES[exportTarget as 'moxfield' | 'archidekt'].label} <Icon name="external" size={14} /></button>
        {/if}
      {/if}
    {/snippet}
  </Modal>
{:else if dialog === 'text'}
  <Modal title="Edit as text" onclose={() => (dialog = null)} wide>
    <textarea class="input" rows="20" bind:value={input}></textarea>
    {#snippet footer()}
      <button class="btn ghost" onclick={() => (dialog = null)}>Cancel</button>
      <button class="btn primary" onclick={saveText}>Save decklist</button>
    {/snippet}
  </Modal>
{:else if dialog === 'rename' || dialog === 'duplicate'}
  <Modal title={dialog === 'rename' ? 'Rename deck' : 'Duplicate deck'} onclose={() => (dialog = null)}>
    <label class="field"><span>Deck name</span><input class="input" bind:value={input} /></label>
    {#snippet footer()}
      <button class="btn ghost" onclick={() => (dialog = null)}>Cancel</button>
      <button class="btn primary" disabled={!input.trim()} onclick={() => rename(dialog === 'duplicate')}>
        {dialog === 'rename' ? 'Rename' : 'Duplicate'}
      </button>
    {/snippet}
  </Modal>
{:else if dialog === 'delete'}
  <Modal title="Delete {name}?" onclose={() => (dialog = null)}>
    <p class="dim">The decklist, its game plan, sources and agent history are removed. This can't be undone.</p>
    {#snippet footer()}
      <button class="btn ghost" onclick={() => (dialog = null)}>Keep it</button>
      <button class="btn primary" style="background:var(--danger);border-color:var(--danger)" onclick={remove}>Delete deck</button>
    {/snippet}
  </Modal>
{/if}

<style>
  .picked {
    align-items: center;
    gap: 0.6rem;
    padding: 0.5rem 0.75rem;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
  }
  .hero {
    position: relative;
    display: grid;
    min-height: 300px;
    margin: calc(-1 * clamp(1rem, 3vw, 2.25rem));
    margin-bottom: 0;
    align-items: end;
    z-index: 20;
  }
  .hero.skeleton {
    background: var(--panel);
  }
  .hero-art {
    position: absolute;
    inset: 0;
    overflow: hidden;
    background: var(--panel) center 25% / cover no-repeat;
  }
  .hero-art::after {
    content: '';
    position: absolute;
    inset: 0;
    background:
      linear-gradient(to top, var(--ink) 4%, color-mix(in srgb, var(--ink) 55%, transparent) 55%, transparent),
      linear-gradient(to right, color-mix(in srgb, var(--ink) 80%, transparent), transparent 70%);
  }
  .hero-body {
    position: relative;
    display: grid;
    gap: 0.4rem;
    padding: calc(3.5rem + var(--safe-top)) clamp(1rem, 3vw, 2.25rem) 1.25rem;
    max-width: 60rem;
  }
  .back {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    min-height: 40px;
    margin: -0.5rem 0;
    color: var(--text-2);
    text-decoration: none;
    width: fit-content;
  }
  h1 {
    font-size: clamp(2rem, 4.5vw, 3.4rem);
    font-variant: small-caps;
    letter-spacing: 0.03em;
    text-shadow: 0 2px 18px rgba(0, 0, 0, 0.5);
  }
  .facts {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.9rem;
    color: var(--text-2);
    margin-top: 0.2rem;
  }
  .warn {
    color: var(--danger);
  }
  .actions {
    margin-top: 0.7rem;
  }
  .menu-wrap {
    position: relative;
  }
  .menu {
    position: absolute;
    right: 0;
    top: calc(100% + 6px);
    z-index: 30;
    display: grid;
    min-width: 190px;
    padding: 0.3rem;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    box-shadow: var(--shadow);
  }
  .menu button {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    padding: 0.5rem 0.65rem;
    border: 0;
    background: none;
    border-radius: var(--r-sm);
    cursor: pointer;
    text-align: left;
  }
  .menu button:hover {
    background: var(--panel-2);
  }
  .menu .danger {
    color: var(--danger);
  }

  .tabs {
    position: sticky;
    top: 0;
    z-index: 15;
    display: flex;
    gap: 0.2rem;
    overflow-x: auto;
    scrollbar-width: none;
    margin: 0 calc(-1 * clamp(1rem, 3vw, 2.25rem)) 1.5rem;
    padding: 0 clamp(1rem, 3vw, 2.25rem);
    background: var(--ink);
    border-bottom: 1px solid var(--line-soft);
  }
  .tabs a {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    padding: 0.85rem 0.85rem 0.75rem;
    color: var(--muted);
    text-decoration: none;
    font-weight: 700;
    font-size: 0.92rem;
    border-bottom: 2px solid transparent;
    white-space: nowrap;
  }
  .tabs a:hover {
    color: var(--text);
  }
  .tabs a[aria-current='page'] {
    color: var(--brass-strong);
    border-bottom-color: var(--brass);
  }
  textarea {
    font-size: 0.9rem;
  }
  /* Manafold-style: the deck at a glance on the left, the cards on the right. */
  .workbench.with-summary {
    display: grid;
    grid-template-columns: 270px minmax(0, 1fr);
    gap: 1.75rem;
    align-items: start;
  }
  .bracket-pill {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    border-radius: 99px;
  }
  .bdot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--brass);
  }
  .bdot.b1 { background: #7cc48a; }
  .bdot.b2 { background: #7fb3e8; }
  .bdot.b4 { background: #e8836b; }
  .bdot.b5 { background: #c55fd1; }
  .workbench.on {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 14px var(--panel-w, 540px);
    gap: 0.6rem;
    align-items: start;
  }
  .deck-pane {
    min-width: 0;
  }
  .open-panel {
    float: right;
    margin-left: 0.6rem;
  }
  .divider {
    padding: 0;
    border: 0;
    position: sticky;
    top: 3.6rem;
    height: calc(100vh - 4.6rem);
    border-radius: 99px;
    cursor: col-resize;
    background: linear-gradient(90deg, transparent 6px, var(--line) 6px 8px, transparent 8px);
    touch-action: none;
  }
  .divider:hover,
  .divider:focus-visible {
    background: linear-gradient(90deg, transparent 5px, var(--brass) 5px 9px, transparent 9px);
  }
  .side-panel {
    position: sticky;
    /* Below the deck's sticky tab bar. */
    top: 3.6rem;
    display: grid;
    grid-template-rows: auto auto minmax(0, 1fr);
    height: calc(100vh - 4.6rem);
    min-width: 0;
    background: var(--panel);
    border: 1px solid var(--line-soft);
    border-radius: var(--r-md);
    overflow: hidden;
  }
  .panel-tabs {
    display: flex;
    align-items: center;
    gap: 0.25rem;
    padding: 0.4rem 0.5rem 0;
    border-bottom: 1px solid var(--line-soft);
  }
  .panel-tabs [role='tab'] {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    padding: 0.5rem 0.7rem;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--text-2);
    font-weight: 700;
    font-size: 0.88rem;
    cursor: pointer;
  }
  .panel-tabs [role='tab'][aria-selected='true'] {
    color: var(--brass-strong);
    border-bottom-color: var(--brass);
  }
  .panel-tabs .spacer {
    flex: 1;
  }
  .panel-hint {
    margin: 0;
    padding: 0.45rem 0.9rem 0;
  }
  .panel-body {
    overflow: auto;
    padding: 0.7rem 0.9rem 1rem;
    min-height: 0;
  }

  @media (max-width: 760px) {
    .hero {
      min-height: 250px;
    }
    .hero-body {
      padding-top: 3rem;
    }
  }
  .badge.format {
    cursor: pointer;
    border: 1px solid var(--brass);
    background: transparent;
    color: var(--brass-strong);
    font: inherit;
    font-size: 0.78rem;
    font-weight: 700;
  }
  .format-pick {
    display: grid;
    gap: 0.2rem;
    text-align: left;
    padding: 0.75rem 1rem;
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--panel);
    cursor: pointer;
  }
  .format-pick.on {
    border-color: var(--brass);
    background: color-mix(in srgb, var(--brass) 10%, var(--panel));
  }
  .problems ul {
    margin: 0.3rem 0 0;
    padding-left: 1.1rem;
    color: var(--danger);
  }
  .export-tabs {
    flex-wrap: wrap;
    justify-self: start;
  }
  .ok-line {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    color: var(--ok);
    font-weight: 700;
  }
  .danger-line {
    color: var(--danger);
  }
</style>
