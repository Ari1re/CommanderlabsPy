<!--
Settings: appearance, updates, Deck generation (deep learning or
peer-based), card data, AI model (on-device models, online APIs, Ollama
under Advanced), storage cleanup and about.

Things to work on:
- AI model presets for online services hard-code model names that will
  date; "List models" fetches the real ones.
- Settings is one long page; it may want sections or a search box as it
  grows.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import { api, runJob } from '../lib/api';
  import { app } from '../lib/store.svelte';
  import Icon from '../components/Icon.svelte';
  import SuggestInput from '../components/SuggestInput.svelte';
  import { THEME_GROUPS, THEMES } from '../lib/themes';
  import ThemeEmblem from '../components/ThemeEmblem.svelte';
  import { symbolUrl } from '../lib/util';

  let checking = $state(false);

  interface StorageCategory {
    id: string;
    label: string;
    description: string;
    bytes: number;
    files: number;
    warning: string | null;
  }
  interface Storage {
    total: number;
    cleanable: StorageCategory[];
    card_db: number;
    kept: { label: string; bytes: number }[];
    other: number;
    folder: string;
  }
  let storage = $state<Storage | null>(null);
  let cleanPick = $state<string[]>([]);
  let compact = $state(false);
  let cleaning = $state(false);

  function bytes(n: number) {
    if (n < 1024) return `${n} B`;
    if (n < 1024 ** 2) return `${(n / 1024).toFixed(0)} KB`;
    if (n < 1024 ** 3) return `${(n / 1024 ** 2).toFixed(n < 10 * 1024 ** 2 ? 1 : 0)} MB`;
    return `${(n / 1024 ** 3).toFixed(2)} GB`;
  }

  async function loadStorage() {
    try {
      storage = await api<Storage>('storage');
    } catch (err) {
      app.error(err);
    }
  }

  /** Caches only: everything cleanable except AI models (big, and needed for AI). */
  function pickCaches() {
    cleanPick = (storage?.cleanable ?? []).filter((c) => c.id !== 'models' && c.bytes > 0).map((c) => c.id);
    compact = true;
  }

  let picked = $derived(
    (storage?.cleanable ?? []).filter((c) => cleanPick.includes(c.id)).reduce((n, c) => n + c.bytes, 0),
  );

  async function cleanStorage() {
    cleaning = true;
    try {
      const res = await api<{ freed: number; problems: string[]; storage: Storage }>('storage_clean', { ids: cleanPick, compact });
      storage = res.storage;
      cleanPick = [];
      compact = false;
      app.toast(res.problems.length ? `Freed ${bytes(res.freed)}. Some files couldn't be removed: ${res.problems.join('; ')}` : `Freed ${bytes(res.freed)}. Your decks weren't touched.`, res.problems.length ? 'error' : 'success');
    } catch (err) {
      app.error(err);
    } finally {
      cleaning = false;
    }
  }

  let { onUpdateCards }: { onUpdateCards: () => void } = $props();

  let ai = $state<any>(null);
  let apiKey = $state('');
  let starting = $state(false);

  onMount(async () => {
    loadStorage();
    loadLegality();
    await app.refreshStatus();
    // Opening Settings always asks GitHub, so a new build shows up right away.
    checking = true;
    app.checkUpdate(true, false).finally(() => (checking = false));
    try {
      ai = await api('ai_status');
    } catch (err) {
      app.error(err);
    }
  });

  /** The theme gallery folds shut; remembered for this visit. */
  let themesOpen = $state(false);
  let current = $derived(THEMES.find((t) => t.id === app.theme) ?? THEMES[0]);

  function setTheme(theme: string) {
    app.setTheme(theme);
  }

  /** Settings → Graphics (Linux desktop): read by the app at start-up. */
  let graphics = $state('auto');
  let linuxDesktop = $derived(app.status?.os === 'linux' && app.status?.platform === 'desktop');
  $effect(() => {
    if (linuxDesktop) api<Record<string, any>>('settings_get').then((s) => (graphics = s.linux_graphics ?? 'auto')).catch(() => undefined);
  });
  async function setGraphics(mode: string) {
    graphics = mode;
    try {
      await app.saveSetting('linux_graphics', mode);
      app.toast('Graphics mode saved. Close and reopen Commander Lab to use it.', 'success', 6000);
    } catch (err) {
      app.error(err);
    }
  }

  /** Settings → Allow rule 0 cards, and what the legality rules changed. */
  let rule0 = $state(false);
  let legality = $state<{ new_secret_lair: number; banned_reskins: number; rule0: number; needs_update: boolean } | null>(null);
  async function loadLegality() {
    try {
      rule0 = !!(await api<Record<string, any>>('settings_get')).allow_rule0;
      legality = await api('legality_summary');
    } catch {
      legality = null;
    }
  }
  async function setRule0(on: boolean) {
    rule0 = on;
    try {
      await app.saveSetting('allow_rule0', on);
      legality = await api('legality_summary');
      app.toast(on ? 'Rule 0 cards are allowed: banned and not-legal cards count as legal.' : 'Rule 0 cards are off: only Commander-legal cards.', 'success');
    } catch (err) {
      app.error(err);
    }
  }

  async function setGeneration(value: typeof app.generation) {
    app.generation = value;
    await app.saveSetting('generation', value);
    app.toast(value === 'deep' ? 'New decks use deep learning generation.' : 'New decks use peer-based generation.', 'success');
  }

  async function setCurrency(currency: typeof app.currency) {
    app.currency = currency;
    await app.saveSetting('currency', currency);
  }

  async function setAi(patch: Record<string, unknown>) {
    try {
      ai = await api('ai_config_set', patch);
      app.toast('AI settings saved.', 'success');
    } catch (err) {
      app.error(err);
    }
  }

  async function startAi() {
    starting = true;
    try {
      await runJob('ai_start', {}, undefined, 1500);
      ai = await api('ai_status');
    } catch (err) {
      app.error(err);
    } finally {
      starting = false;
    }
  }

  async function stopAi() {
    ai = await api('ai_stop');
  }

  // Built-in model downloads: model id → progress text.
  let downloading = $state<Record<string, string>>({});

  async function downloadModel(model: string) {
    downloading[model] = 'Starting…';
    try {
      ai = await runJob('ai_model_download', { model }, (job) => {
        downloading[model] = job.detail || `${job.percent}%`;
      }, 1000);
      app.toast('Model downloaded. AI is ready to start.', 'success');
    } catch (err) {
      app.error(err);
    } finally {
      delete downloading[model];
    }
  }

  // Online services with OpenAI-compatible APIs.
  const ONLINE = [
    { id: 'openai', name: 'OpenAI', base: 'https://api.openai.com/v1', model: 'gpt-4.1-mini', keys: 'https://platform.openai.com/api-keys' },
    { id: 'anthropic', name: 'Anthropic (Claude)', base: 'https://api.anthropic.com/v1', model: 'claude-haiku-5-5', keys: 'https://console.anthropic.com/settings/keys' },
    { id: 'gemini', name: 'Google Gemini', base: 'https://generativelanguage.googleapis.com/v1beta/openai', model: 'gemini-3.8-flash', keys: 'https://aistudio.google.com/apikey' },
    { id: 'openrouter', name: 'OpenRouter', base: 'https://openrouter.ai/api/v1', model: 'openrouter/auto', keys: 'https://openrouter.ai/keys' },
    { id: 'groq', name: 'Groq', base: 'https://api.groq.com/openai/v1', model: 'llama-3.3-70b-versatile', keys: 'https://console.groq.com/keys' },
    { id: 'mistral', name: 'Mistral', base: 'https://api.mistral.ai/v1', model: 'mistral-small-latest', keys: 'https://console.mistral.ai/api-keys' },
    { id: 'custom', name: 'Other', base: '', model: '', keys: '' },
  ];

  let onlineId = $state<string | null>(null);
  let apiBase = $state('');
  let apiModel = $state('');
  let apiModels = $state<string[]>([]);
  let listing = $state(false);
  let testing = $state(false);
  let testResult = $state<{ ok: boolean; text: string } | null>(null);

  // Open the online form on the service already configured.
  $effect(() => {
    if (ai && onlineId === null && ai.config.provider === 'api') {
      const base = (ai.config.api_base_url ?? '').replace(/\/+$/, '');
      onlineId = ONLINE.find((o) => o.base && base.startsWith(o.base.replace(/\/v1$/, '')))?.id ?? 'custom';
      apiBase = ai.config.api_base_url;
      apiModel = ai.config.api_model;
    }
  });

  let usingLabel = $derived.by(() => {
    if (!ai) return '';
    if (ai.config.provider === 'api') return `Online: ${ai.config.api_model || 'no model set'}`;
    if (ai.config.provider === 'ollama') return `Ollama: ${ai.config.model}`;
    if (ai.uses_built_in) {
      const m = ai.models?.find((x: any) => x.model === ai.config.model && x.installed) ?? ai.models?.find((x: any) => x.installed);
      return m ? `On this device: ${m.name}` : 'Nothing yet. Download a model or connect an online AI.';
    }
    return `llama.cpp server: ${ai.config.base_url}`;
  });

  function pickOnline(o: (typeof ONLINE)[number]) {
    onlineId = o.id;
    apiBase = o.base || apiBase;
    apiModel = o.model || apiModel;
    apiModels = [];
  }

  async function useOnline() {
    if (!apiBase.trim() || !apiModel.trim()) {
      app.toast('Fill in the API address and model first.');
      return;
    }
    const patch: Record<string, unknown> = { provider: 'api', api_base_url: apiBase.trim(), api_model: apiModel.trim() };
    if (apiKey.trim()) patch.api_key = apiKey.trim();
    await setAi(patch);
    apiKey = '';
  }

  async function loadApiModels() {
    listing = true;
    try {
      const res = await api<{ models: string[] }>('ai_api_models', { api_base_url: apiBase.trim(), api_key: apiKey.trim() });
      apiModels = res.models;
      app.toast(res.models.length ? `${res.models.length} models found. Pick one in the Model box.` : 'The service listed no models; type one in.');
    } catch (err) {
      app.error(err);
    } finally {
      listing = false;
    }
  }

  async function testAi() {
    testing = true;
    testResult = null;
    try {
      const r = await api<any>('ai_test');
      testResult = { ok: true, text: `Working: ${r.provider} ${r.model} answered "${r.reply}" in ${r.seconds}s.` };
      ai = await api('ai_status');
    } catch (err) {
      testResult = { ok: false, text: `Not working: ${(err as Error).message}` };
    } finally {
      testing = false;
    }
  }

  async function deleteModel(model: string, name: string) {
    if (!confirm(`Delete the ${name} model? You can download it again later.`)) return;
    try {
      ai = await api('ai_model_delete', { model });
    } catch (err) {
      app.error(err);
    }
  }
</script>

<h1 class="title">Settings</h1>

<div class="sections">
  <section>
    <h2>Appearance</h2>
    <details class="themes-box" bind:open={themesOpen}>
      <summary class="setting theme-summary">
        <span>Theme</span>
        <span class="current">
          <span class="mini" aria-hidden="true" style:--s0={current.swatch[0]} style:--s1={current.swatch[1]} style:--s2={current.swatch[2]}><i></i><i></i><i></i></span>
          <span style:font-family={current.font}>{current.label}</span>
          <span class="small muted">{themesOpen ? 'Hide' : `Change · ${THEMES.filter((t) => !t.hidden).length} themes`}</span>
          <Icon name="chevron-down" size={16} />
        </span>
      </summary>
      <div class="themes-gallery">
        {#each THEME_GROUPS as group (group.id)}
          {@const list = THEMES.filter((t) => t.group === group.id && (!t.hidden || app.unlockedThemes.includes(t.id) || app.theme === t.id))}
          {#if list.length}
            <details class="theme-section" open={list.some((t) => t.id === app.theme) || group.id === 'Basics'}>
              <summary>
                <b>{group.label}</b>
                <span class="small muted">{group.blurb} · {list.length}</span>
                <Icon name="chevron-down" size={14} />
              </summary>
              <div class="theme-grid" role="radiogroup" aria-label="{group.label} themes">
                {#each list as t (t.id)}
                  <button
                    class="theme-pick"
                    role="radio"
                    aria-checked={app.theme === t.id}
                    onclick={() => setTheme(t.id)}
                    title={t.blurb ?? t.label}
                    style:--s0={t.swatch[0]}
                    style:--s1={t.swatch[1]}
                    style:--s2={t.swatch[2]}
                  >
                    <span class="swatch" aria-hidden="true"><i></i><i></i><i></i>{#if t.group !== 'Basics'}<b class="emblem"><ThemeEmblem theme={t.id} size={22} /></b>{/if}</span>
                    <span class="theme-name" style:font-family={t.font}>
                      {t.label}
                      {#if t.mana}<span class="mana-pair">{#each t.mana as m (m)}<img src={symbolUrl(m)} alt="" width="14" height="14" />{/each}</span>{/if}
                    </span>
                  </button>
                {/each}
              </div>
            </details>
          {/if}
        {/each}
      </div>
    </details>
    <div class="setting">
      <span>Prices</span>
      <div class="segmented" role="group" aria-label="Currency">
        <button aria-pressed={app.currency === 'usd'} onclick={() => setCurrency('usd')}>US dollars</button>
        <button aria-pressed={app.currency === 'eur'} onclick={() => setCurrency('eur')}>Euros</button>
        <button aria-pressed={app.currency === 'tix'} onclick={() => setCurrency('tix')}>MTGO tix</button>
      </div>
    </div>
  </section>

  <section>
    <h2>Updates {#if app.update?.available}<span class="badge brass">New</span>{/if}</h2>
    <p class="dim">
      {#if app.update?.available}
        Commander Lab {app.update.latest_version} is available. You have {app.update.current_version}{app.update.current_build ? ` (build ${app.update.current_build})` : ''}.
      {:else if app.update}
        {app.update.install === 'none' ? app.update.how : `You have the latest version (${app.update.current_version}${app.update.current_build ? `, build ${app.update.current_build}` : ''}).`}
      {:else if app.updateError}
        Couldn't check GitHub for updates: {app.updateError}
      {:else}
        Commander Lab {app.status?.version}{app.status?.build ? ` (build ${app.status.build})` : ''}. It checks GitHub for new builds when it starts.
      {/if}
    </p>
    <div class="row">
      <button class="btn" disabled={checking} onclick={async () => { checking = true; const u = await app.checkUpdate(true); checking = false; if (u && !u.available) app.toast(u.install === 'none' ? 'Development build: no automatic updates.' : 'You have the latest version.', 'success'); }}>
        <Icon name="refresh" size={16} /> {checking ? 'Checking…' : 'Check for updates'}
      </button>
      <a class="btn ghost" href="https://github.com/Ari1re/CommanderlabsPy/releases/latest" target="_blank" rel="noreferrer">
        Releases <Icon name="external" size={14} />
      </a>
      {#if app.update?.available}
        <button class="btn primary" onclick={() => (app.updateOpen = true)}><Icon name="download" size={16} /> Update now</button>
      {/if}
    </div>
  </section>

  <section>
    <h2>Deck generation</h2>
    <div class="setting">
      <div>
        <span>Generator</span>
        <p class="small muted">
          {#if app.generation === 'deep'}
            Reads the commander's own rules text, gathers EDHREC, decklists, Commander Spellbook and a full rules-text
            search, sorts every card into commonly played, synergy, staples and could use, and builds by role with a power
            floor for the bracket. Each deck gets a report of its sources and why each card is in it. Works on its own;
            turn on AI help when building for even better picks.
          {:else}
            The original generator: builds mostly from what EDHREC and other players' decklists run for the commander.
          {/if}
        </p>
      </div>
      <select class="input gen" value={app.generation} onchange={(e) => setGeneration((e.target as HTMLSelectElement).value as typeof app.generation)} aria-label="Deck generator">
        <option value="deep">Deep learning generation (recommended)</option>
        <option value="peer">Peer-based generation</option>
      </select>
    </div>
    <div class="setting">
      <div>
        <span>Allow rule 0 cards</span>
        <p class="small muted">
          For playgroups that agree to it: banned cards and other paper cards that aren't Commander-legal (Un-cards,
          Acorn and old Secret Lair oddities like the My Little Pony cards) can be built with and count as legal.
          New Secret Lair cards are always allowed while Scryfall catches up, unless they're a reskin of a banned card.
        </p>
        {#if legality}
          <p class="small dim">
            {#if legality.needs_update}
              Update the card data (Card data, below) once to use these rules.
            {:else}
              {legality.new_secret_lair} new Secret Lair card{legality.new_secret_lair === 1 ? '' : 's'} counted as legal{legality.banned_reskins ? `, ${legality.banned_reskins} left out as reskins of banned cards` : ''}{rule0 ? `; Rule 0 allows ${legality.rule0} more` : ''}.
            {/if}
          </p>
        {/if}
      </div>
      <input type="checkbox" role="switch" class="switch" checked={rule0} onchange={(e) => setRule0((e.target as HTMLInputElement).checked)} aria-label="Allow rule 0 cards" />
    </div>
    {#if linuxDesktop}
      <div class="setting">
        <div>
          <span>Graphics (Linux)</span>
          <p class="small muted">
            How the app is drawn. If it lags or flickers, try another mode, then close and reopen the app. Auto uses
            Compatibility on NVIDIA graphics, which are slow with the default renderer.
          </p>
          {#if app.status?.graphics}<p class="small dim">Now: {app.status.graphics}</p>{/if}
        </div>
        <select class="input gen" value={graphics} onchange={(e) => setGraphics((e.target as HTMLSelectElement).value)} aria-label="Graphics mode">
          <option value="auto">Auto (recommended)</option>
          <option value="gpu">GPU (WebKit default)</option>
          <option value="compat">Compatibility</option>
          <option value="x11">X11 / XWayland (for Wayland)</option>
          <option value="software">Software (slowest, most compatible)</option>
        </select>
      </div>
    {/if}
  </section>

  <section>
    <h2>Storage</h2>
    {#if !storage}
      <p class="small muted">Measuring…</p>
    {:else}
      <p class="dim">
        Commander Lab uses <b>{bytes(storage.total)}</b>. Clean the caches below to free space; your decks, their history,
        settings and game log are never deleted.
      </p>
      <div class="storage">
        {#each storage.cleanable as c (c.id)}
          <label class="store-row" class:empty={c.bytes === 0}>
            <input type="checkbox" checked={cleanPick.includes(c.id)} disabled={c.bytes === 0}
              onchange={(e) => (cleanPick = (e.target as HTMLInputElement).checked ? [...cleanPick, c.id] : cleanPick.filter((x) => x !== c.id))} />
            <span class="store-text">
              <b>{c.label}</b>
              <span class="small dim">{c.description}</span>
              {#if c.warning && cleanPick.includes(c.id)}<span class="small warn">{c.warning}</span>{/if}
            </span>
            <span class="num store-size">{bytes(c.bytes)}</span>
          </label>
        {/each}
        <label class="store-row">
          <input type="checkbox" bind:checked={compact} />
          <span class="store-text">
            <b>Compact the card database</b>
            <span class="small dim">Needed for everything, so it's kept, but compacting reclaims space left over from card data updates.</span>
          </span>
          <span class="num store-size">{bytes(storage.card_db)}</span>
        </label>
        {#each storage.kept as k (k.label)}
          <div class="store-row kept">
            <span class="lock" aria-hidden="true"><Icon name="check" size={14} /></span>
            <span class="store-text"><b>{k.label}</b><span class="small dim">Kept</span></span>
            <span class="num store-size">{bytes(k.bytes)}</span>
          </div>
        {/each}
      </div>
      <div class="row">
        <button class="btn" onclick={pickCaches}>Select all caches</button>
        <button class="btn primary" onclick={cleanStorage} disabled={cleaning || (!cleanPick.length && !compact)}>
          <Icon name="trash" size={15} />
          {cleaning ? 'Cleaning…' : cleanPick.length ? `Clean ${bytes(picked)}${compact ? ' and compact' : ''}` : compact ? 'Compact' : 'Clean'}
        </button>
        <button class="btn ghost" onclick={loadStorage} disabled={cleaning}><Icon name="refresh" size={15} /> Measure again</button>
      </div>
      <p class="small muted">Stored in {storage.folder}</p>
    {/if}
  </section>

  <section>
    <h2>Card data</h2>
    <div class="setting">
      <div>
        <span>Scryfall card database</span>
        <p class="small muted">
          {app.status?.card_data_ready ? `${app.status.cards.toLocaleString()} cards. Update for new sets and today's prices.` : 'Not downloaded yet.'}
        </p>
      </div>
      {#if app.updatingCards}
        <div class="upd">
          <div class="progress"><i style:width="{app.updatingCards.percent}%"></i></div>
          <span class="small dim">{app.updatingCards.step}</span>
        </div>
      {:else}
        <button class="btn" onclick={onUpdateCards}><Icon name="refresh" size={16} /> Update card data</button>
      {/if}
    </div>
  </section>

  {#if ai}
    <section>
      <h2>AI model</h2>
      <p class="small dim">
        Optional. Powers "Ask about this deck", the agent's written plans, and AI help when building decks. Without one,
        Commander Lab answers from its own analysis.
      </p>

      <div class="setting current panel">
        <div>
          <span>In use: <b>{usingLabel}</b></span>
          <p class="small muted">{ai.running ? ai.status : 'Not started. It also starts by itself the first time something asks it.'}</p>
        </div>
        {#if ai.running}
          <button class="btn" onclick={stopAi}><Icon name="stop" size={15} /> Stop</button>
        {:else}
          <button class="btn" onclick={startAi} disabled={starting}><Icon name="play" size={15} /> {starting ? 'Starting…' : 'Start'}</button>
        {/if}
        <button class="btn ghost" onclick={testAi} disabled={testing}>{testing ? 'Testing…' : 'Test'}</button>
      </div>
      {#if testResult}<p class="small {testResult.ok ? 'ok' : 'err'}">{testResult.text}</p>{/if}

      {#if ai.built_in}
        <h3>On this device</h3>
        <p class="small dim">
          Runs offline. It only works while answering, so it doesn't drain the battery in the background.
          {#if ai.disk_mb}Models use {(ai.disk_mb / 1000).toFixed(1)} GB.{/if}
        </p>
        {#each ai.models as m (m.model)}
          <div class="setting">
            <div>
              <span>
                {m.name}
                {#if ai.uses_built_in && ai.config.model === m.model && m.installed}<span class="badge ok">In use</span>{/if}
                {#if ai.loaded === m.model}<span class="badge">Loaded</span>{/if}
              </span>
              <p class="small muted">{m.description} · {(m.size_mb / 1000).toFixed(1)} GB</p>
            </div>
            {#if downloading[m.model]}
              <span class="small dim">{downloading[m.model]}</span>
            {:else if !m.installed}
              <button class="btn" onclick={() => downloadModel(m.model)}><Icon name="download" size={15} /> Download</button>
            {:else}
              <div class="row">
                {#if !(ai.uses_built_in && ai.config.model === m.model)}
                  <button class="btn" onclick={() => setAi({ provider: 'llama_cpp', model: m.model })}>Use</button>
                {/if}
                <button class="btn ghost" onclick={() => deleteModel(m.model, m.name)}>Delete</button>
              </div>
            {/if}
          </div>
        {/each}
      {/if}

      <h3>Online AI</h3>
      <p class="small dim">Any service with an OpenAI-compatible API. Pick one, paste your key, and test it. Your key stays on this device.</p>
      <div class="presets">
        {#each ONLINE as o (o.id)}
          <button class="chip" class:chosen={onlineId === o.id} onclick={() => pickOnline(o)}>{o.name}</button>
        {/each}
      </div>
      {#if onlineId}
        {@const o = ONLINE.find((x) => x.id === onlineId)}
        <div class="setting">
          <label class="field grow"><span>API address</span><input class="input" bind:value={apiBase} placeholder="https://…/v1" /></label>
          <div class="field grow"><span>Model</span>
            <SuggestInput bind:value={apiModel} options={apiModels} placeholder={o?.model ?? 'model name'} label="Model" />
          </div>
        </div>
        <div class="setting">
          <label class="field grow"><span>API key {ai.config.has_api_key ? '(one is saved)' : ''}</span>
            <input class="input" type="password" bind:value={apiKey} placeholder={ai.config.has_api_key ? 'Leave empty to keep the saved key' : 'Paste your key'} />
          </label>
          {#if o?.keys}<a class="small" href={o.keys} target="_blank" rel="noreferrer">Get a key <Icon name="external" size={12} /></a>{/if}
        </div>
        <div class="row">
          <button class="btn primary" onclick={useOnline}>{ai.config.provider === 'api' ? 'Save' : 'Use this online AI'}</button>
          <button class="btn ghost" onclick={loadApiModels} disabled={listing}>{listing ? 'Listing…' : 'List models'}</button>
        </div>
      {/if}

      {#if app.status?.platform !== 'android'}
        <details class="advanced">
          <summary class="small dim">Advanced: a local server (Ollama or your own llama.cpp)</summary>
          <div class="setting">
            <span>Ollama</span>
            {#if ai.config.provider === 'ollama'}
              <select class="input model" value={ai.config.model} onchange={(e) => setAi({ model: (e.target as HTMLSelectElement).value })}>
                {#each ai.presets.ollama as p (p.model)}<option value={p.model}>{p.name} — {p.description}</option>{/each}
                {#if !ai.presets.ollama.some((p: any) => p.model === ai.config.model)}<option value={ai.config.model}>{ai.config.model}</option>{/if}
              </select>
            {:else}
              <button class="btn" onclick={() => setAi({ provider: 'ollama' })}>Use Ollama</button>
            {/if}
          </div>
        </details>
      {/if}

      <div class="setting">
        <span>Research the web while optimizing</span>
        <input type="checkbox" class="switch" checked={ai.config.web_research} onchange={(e) => setAi({ web_research: (e.target as HTMLInputElement).checked })} />
      </div>
    </section>
  {/if}

  <section>
    <h2>About</h2>
    <p class="small dim">
      Commander Lab {app.status?.version}. Your decks, card data and exports are stored in
      <b>{app.status?.data_dir}</b>.
    </p>
  </section>
</div>

<style>
  .themes-box > summary {
    list-style: none;
    cursor: pointer;
  }
  .themes-box > summary::-webkit-details-marker,
  .theme-section > summary::-webkit-details-marker {
    display: none;
  }
  .current {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    font-weight: 700;
  }
  .current :global(svg),
  .theme-section > summary :global(svg) {
    transition: transform 0.15s;
  }
  .themes-box[open] > summary .current :global(svg:last-child),
  .theme-section[open] > summary :global(svg) {
    transform: rotate(180deg);
  }
  .mini {
    display: inline-grid;
    grid-template-columns: 2fr 1fr 1fr;
    width: 34px;
    height: 18px;
    border-radius: 4px;
    overflow: hidden;
    border: 1px solid rgba(127, 127, 127, 0.3);
  }
  .mini i:nth-child(1) {
    background: var(--s0);
  }
  .mini i:nth-child(2) {
    background: var(--s1);
  }
  .mini i:nth-child(3) {
    background: var(--s2);
  }
  .theme-section > summary {
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
    list-style: none;
    cursor: pointer;
    padding: 0.35rem 0;
  }
  .theme-section > summary :global(svg) {
    margin-left: auto;
    align-self: center;
  }
  .theme-section .theme-grid {
    margin: 0.2rem 0 0.5rem;
  }
  .themes-gallery {
    display: grid;
    gap: 0.45rem;
    margin: 0.2rem 0 0.8rem;
  }
  .theme-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(132px, 1fr));
    gap: 0.5rem;
  }
  .theme-pick {
    display: grid;
    gap: 0.4rem;
    padding: 0.45rem;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--panel);
    text-align: left;
    cursor: pointer;
  }
  .theme-pick[aria-checked='true'] {
    border-color: var(--brass);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--brass) 45%, transparent);
  }
  .swatch {
    position: relative;
    display: grid;
    grid-template-columns: 2fr 1fr 1fr;
    height: 38px;
    border-radius: 6px;
    overflow: hidden;
    border: 1px solid rgba(127, 127, 127, 0.25);
  }
  .swatch i:nth-child(1) {
    background: var(--s0);
  }
  .swatch i:nth-child(2) {
    background: var(--s1);
  }
  .swatch i:nth-child(3) {
    background: var(--s2);
  }
  .emblem {
    position: absolute;
    inset: 0 auto 0 0;
    display: grid;
    place-items: center;
    width: 50%;
    color: var(--s2);
  }
  .theme-name {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.3rem;
    font-weight: 700;
    font-size: 0.88rem;
  }
  .mana-pair {
    display: inline-flex;
    gap: 2px;
  }
  .storage {
    display: grid;
    gap: 1px;
    border: 1px solid var(--line-soft);
    border-radius: var(--r-md);
    overflow: hidden;
    background: var(--line-soft);
    margin-bottom: 0.75rem;
  }
  .store-row {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    gap: 0.75rem;
    align-items: start;
    padding: 0.65rem 0.85rem;
    background: var(--panel);
    cursor: pointer;
  }
  .store-row.kept {
    cursor: default;
    background: var(--ink-2);
  }
  .store-row.empty {
    opacity: 0.55;
  }
  .store-row input {
    margin-top: 0.2rem;
  }
  .store-text {
    display: grid;
    gap: 0.1rem;
  }
  .store-size {
    white-space: nowrap;
    font-weight: 700;
  }
  .lock {
    color: var(--ok);
    margin-top: 0.15rem;
  }
  .warn {
    color: var(--warn, var(--brass-strong));
  }
  .title {
    margin-bottom: 1.5rem;
  }
  .sections {
    display: grid;
    gap: 2.25rem;
    max-width: 52rem;
  }
  section {
    display: grid;
    gap: 0.75rem;
  }
  .current {
    padding: 0.75rem 1rem;
  }
  .gen {
    max-width: 22rem;
  }
  .presets {
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem;
  }
  .chip {
    padding: 0.35rem 0.75rem;
    border-radius: 99px;
    border: 1px solid var(--line);
    background: var(--panel);
    color: var(--text-2);
    font: inherit;
    font-size: 0.85rem;
    font-weight: 700;
    cursor: pointer;
  }
  .chip.chosen {
    border-color: var(--brass);
    color: var(--brass-strong);
  }
  .advanced {
    margin-top: 0.75rem;
  }
  .ok {
    color: var(--ok);
  }
  .err {
    color: var(--danger);
  }
  .setting {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    flex-wrap: wrap;
    padding: 0.75rem 0;
    border-bottom: 1px solid var(--line-soft);
  }
  .grow {
    flex: 1 1 240px;
  }
  .model {
    width: auto;
    max-width: 100%;
  }
  .upd {
    display: grid;
    gap: 0.3rem;
    min-width: 220px;
  }
  .switch {
    accent-color: var(--brass);
    width: 20px;
    height: 20px;
  }
</style>
