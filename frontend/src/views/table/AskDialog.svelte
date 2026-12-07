<!--
A question the game asks this seat (bridge "ask"): pick cards or options,
yes/no, put things in order, split damage, or type a value. The game waits
until it's answered.
-->
<script lang="ts">
  import type { TAsk, TCard } from '../../lib/table.svelte';
  import TableCard from './TableCard.svelte';

  let { ask, onanswer, oninspect, playerName }: {
    ask: TAsk;
    onanswer: (value: unknown) => void;
    oninspect: (c: TCard) => void;
    playerName: (id: number) => string;
  } = $props();

  let picked = $state<number[]>([]);
  let order = $state<number[]>([]);
  let amounts = $state<number[]>([]);
  let text = $state('');

  $effect(() => {
    // New question: reset the answer.
    ask.id;
    picked = [];
    order = (ask.options ?? []).map((_, i) => i);
    const n = ask.options?.length ?? 0;
    amounts = (ask.options ?? []).map((_, i) => (i === 0 ? ask.amount ?? 0 : 0));
    if (ask.kind === 'assign' && n > 1 && ask.atLeastOne) amounts = (ask.options ?? []).map((_, i) => (i === 0 ? (ask.amount ?? 0) - (n - 1) : 1));
    text = ask.initial ?? '';
  });

  let min = $derived(ask.min ?? 1);
  let max = $derived(ask.max && ask.max > 0 ? ask.max : (ask.options?.length ?? 1));
  let total = $derived(amounts.reduce((a, b) => a + (Number(b) || 0), 0));

  function toggle(i: number) {
    if (picked.includes(i)) picked = picked.filter((x) => x !== i);
    else if (max === 1) picked = [i];
    else if (picked.length < max) picked = [...picked, i];
  }
  function move(pos: number, dir: number) {
    const to = pos + dir;
    if (to < 0 || to >= order.length) return;
    const o = [...order];
    [o[pos], o[to]] = [o[to], o[pos]];
    order = o;
  }
  function label(i: number) {
    const o = ask.options![i];
    if (o.player !== undefined && !o.card) return playerName(o.player) || o.label;
    return o.label;
  }
</script>

<div class="ask panel" role="dialog" aria-label="The game asks">
  <p class="q">{ask.message}</p>
  {#if ask.card || ask.source}
    <div class="ref"><TableCard card={(ask.card ?? ask.source)!} size="lg" oninspect={oninspect} /></div>
  {/if}
  {#if ask.revealed?.length}
    <div class="row cards">{#each ask.revealed as c (c.id)}<TableCard card={c} size="sm" oninspect={oninspect} />{/each}</div>
  {/if}

  {#if ask.kind === 'confirm'}
    <div class="row wrap">
      {#each ask.options ?? [] as o, i (i)}
        <button class="btn" class:primary={i === (ask.default ?? 0)} onclick={() => onanswer(i)}>{o.label}</button>
      {/each}
    </div>
  {:else if ask.kind === 'choose'}
    {@const withCards = (ask.options ?? []).some((o) => o.card)}
    <div class="opts" class:cards={withCards}>
      {#each ask.options ?? [] as o, i (i)}
        {#if o.card}
          <div class="copt">
            <TableCard card={o.card} size="md" selectable={!picked.includes(i)} chosen={picked.includes(i)} onclick={() => toggle(i)} oninspect={oninspect} />
          </div>
        {:else}
          <button class="opt" class:on={picked.includes(i)} onclick={() => toggle(i)}>{label(i)}</button>
        {/if}
      {/each}
    </div>
    <div class="row">
      <span class="small muted">{min === max ? `Pick ${min}` : `Pick ${min}–${max}`} · {picked.length} picked</span>
      <span class="spacer"></span>
      {#if min === 0}<button class="btn ghost" onclick={() => onanswer([])}>None</button>{/if}
      <button class="btn primary" disabled={picked.length < min || picked.length > max} onclick={() => onanswer(picked)}>Done</button>
    </div>
  {:else if ask.kind === 'order'}
    {#if ask.top}<p class="small muted">{ask.top}</p>{/if}
    <ol class="order">
      {#each order as idx, pos (idx)}
        {@const o = ask.options![idx]}
        <li>
          {#if o.card}<TableCard card={o.card} size="sm" oninspect={oninspect} />{/if}
          <span class="grow">{o.card?.name ?? label(idx)}</span>
          <button class="btn tiny" disabled={pos === 0} onclick={() => move(pos, -1)} aria-label="Up">▲</button>
          <button class="btn tiny" disabled={pos === order.length - 1} onclick={() => move(pos, 1)} aria-label="Down">▼</button>
        </li>
      {/each}
    </ol>
    <div class="row"><span class="small muted">First = top / first.</span><span class="spacer"></span><button class="btn primary" onclick={() => onanswer(order)}>Done</button></div>
  {:else if ask.kind === 'assign'}
    <div class="assign">
      {#each ask.options ?? [] as o, i (i)}
        <label class="row">
          {#if o.card}<TableCard card={o.card} size="sm" oninspect={oninspect} />{/if}
          <span class="grow">{o.card?.name ?? label(i)}</span>
          <input class="input num" type="number" min="0" max={ask.amount} bind:value={amounts[i]} />
        </label>
      {/each}
    </div>
    <div class="row">
      <span class="small" class:warn={total !== ask.amount}>{total} of {ask.amount}</span>
      <span class="spacer"></span>
      <button class="btn ghost" onclick={() => onanswer(null)}>Automatic</button>
      <button class="btn primary" disabled={total !== ask.amount} onclick={() => onanswer(amounts.map((n) => Number(n) || 0))}>Done</button>
    </div>
  {:else if ask.kind === 'input'}
    <div class="row">
      <input class="input grow" type={ask.numeric ? 'number' : 'text'} bind:value={text} />
      <button class="btn primary" onclick={() => onanswer(String(text))}>OK</button>
    </div>
  {/if}
</div>

<style>
  .ask {
    padding: 14px;
    display: grid;
    gap: 10px;
    max-height: 70vh;
    overflow: auto;
    box-shadow: 0 10px 40px rgba(0, 0, 0, 0.5);
  }
  .q {
    margin: 0;
    font-weight: 600;
  }
  .ref {
    display: flex;
    justify-content: center;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .wrap {
    flex-wrap: wrap;
  }
  .cards {
    flex-wrap: wrap;
  }
  .spacer,
  .grow {
    flex: 1;
  }
  .opts {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .opts.cards {
    flex-direction: row;
    flex-wrap: wrap;
  }
  .opt {
    text-align: left;
    padding: 8px 10px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: transparent;
    color: inherit;
    cursor: pointer;
  }
  .opt.on {
    border-color: var(--brass);
    background: color-mix(in srgb, var(--brass) 15%, transparent);
  }
  .order {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    gap: 4px;
  }
  .order li {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .assign {
    display: grid;
    gap: 6px;
  }
  .num {
    width: 70px;
  }
  .warn {
    color: var(--brass);
  }
  .btn.tiny {
    padding: 2px 8px;
  }
</style>
