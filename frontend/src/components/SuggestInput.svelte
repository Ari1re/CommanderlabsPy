<!--
A text box with a styled suggestion list, in place of <input list> +
<datalist>. The native datalist popup draws with a transparent background
and breaks with long lists in the Linux (WebKitGTK) and Android webviews,
so suggestions are drawn here instead. Typing filters them (names that
start with the text first); click, or arrow keys + Enter, fills the box and
calls `onpick`. Enter without a highlighted suggestion submits the form as
usual, so whatever was typed is still accepted.
-->
<script lang="ts">
  let {
    value = $bindable(''),
    options,
    placeholder = '',
    label,
    class: klass = 'input',
    max = 60,
    onfocus,
    onpick,
  }: {
    value?: string;
    options: string[];
    placeholder?: string;
    label: string;
    class?: string;
    max?: number;
    onfocus?: () => void;
    onpick?: (name: string) => void;
  } = $props();

  let input = $state<HTMLInputElement>();
  let open = $state(false);
  let active = $state(-1);
  let rect = $state({ top: 0, left: 0, width: 0, up: false });

  let matches = $derived.by(() => {
    const q = value.trim().toLowerCase();
    if (!q) return options.slice(0, max);
    const starts: string[] = [];
    const contains: string[] = [];
    for (const o of options) {
      const l = o.toLowerCase();
      if (l === q) continue;
      if (l.startsWith(q)) starts.push(o);
      else if (l.includes(q)) contains.push(o);
    }
    return [...starts, ...contains].slice(0, max);
  });

  // Fixed to the viewport, so a parent with overflow: hidden (a card menu,
  // a scrolling panel) can't clip the list. Opens upward near the bottom.
  function place() {
    if (!input) return;
    const r = input.getBoundingClientRect();
    const up = window.innerHeight - r.bottom < 240 && r.top > window.innerHeight - r.bottom;
    rect = { top: up ? r.top - 4 : r.bottom + 4, left: r.left, width: Math.max(r.width, 180), up };
  }

  function show() {
    place();
    open = true;
    active = -1;
  }

  function pick(name: string) {
    value = name;
    open = false;
    active = -1;
    onpick?.(name);
  }

  function onkey(e: KeyboardEvent) {
    if (e.key === 'ArrowDown') {
      if (!open) show();
      if (matches.length) active = (active + 1) % matches.length;
      e.preventDefault();
    } else if (e.key === 'ArrowUp' && open && matches.length) {
      active = (active - 1 + matches.length) % matches.length;
      e.preventDefault();
    } else if (e.key === 'Enter' && open && active >= 0 && matches[active]) {
      pick(matches[active]);
      e.preventDefault();
    } else if (e.key === 'Escape' && open) {
      open = false;
      e.preventDefault();
      e.stopPropagation();
    } else if (e.key === 'Enter') {
      open = false;
    }
  }
</script>

<svelte:window onresize={() => open && place()} onscroll={() => open && place()} />

<input
  bind:this={input}
  class={klass}
  bind:value
  {placeholder}
  aria-label={label}
  autocomplete="off"
  role="combobox"
  aria-expanded={open && matches.length > 0}
  aria-autocomplete="list"
  onfocus={() => { onfocus?.(); show(); }}
  oninput={() => { if (!open) show(); active = -1; }}
  onkeydown={onkey}
  onblur={() => setTimeout(() => (open = false), 120)}
/>
{#if open && matches.length}
  <ul
    class="suggest"
    class:up={rect.up}
    role="listbox"
    aria-label="{label} suggestions"
    style="left:{rect.left}px; width:{rect.width}px; {rect.up ? `bottom:${window.innerHeight - rect.top}px` : `top:${rect.top}px`}"
  >
    {#each matches as name, i (name)}
      <li role="option" aria-selected={i === active}>
        <button type="button" class:active={i === active} tabindex="-1" onmousedown={(e) => { e.preventDefault(); pick(name); }}>
          {name}
        </button>
      </li>
    {/each}
  </ul>
{/if}

<style>
  .suggest {
    position: fixed;
    z-index: 1000;
    margin: 0;
    padding: 0.3rem;
    list-style: none;
    max-height: min(16rem, 45vh);
    overflow-y: auto;
    overscroll-behavior: contain;
    /* Solid: never let the page show through. */
    background-color: var(--panel, #241f2e);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    box-shadow: var(--shadow);
  }
  .suggest button {
    display: block;
    width: 100%;
    padding: 0.4rem 0.55rem;
    border: 0;
    background: none;
    border-radius: var(--r-sm);
    cursor: pointer;
    text-align: left;
    color: inherit;
    font: inherit;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .suggest button.active,
  .suggest button:hover {
    background: var(--panel-2);
  }
</style>
