<!--
A theme's emblem: the official guild symbol for the ten guild themes (from
the Mana icon font by Andrew Gioia, mana-font on npm; the symbols are
© Wizards of the Coast, used as fan content), and a striped sunset for
Vaporwave. Used in the theme gallery, under the app's mark in the side
rail, and as the large watermark behind the page. Coloured with
currentColor (the symbol is a mask), so it takes the theme's colours.
-->
<script lang="ts">
  const GUILDS = import.meta.glob('/node_modules/mana-font/svg/guild-*.svg', { query: '?url', import: 'default', eager: true }) as Record<string, string>;

  let { theme, size = 24, title }: { theme: string; size?: number; title?: string } = $props();

  let guild = $derived(Object.entries(GUILDS).find(([path]) => path.endsWith(`/guild-${theme}.svg`))?.[1]);
</script>

{#if guild}
  <span
    class="guild"
    style:width="{size}px"
    style:height="{size}px"
    style:--symbol={`url("${guild}")`}
    role={title ? 'img' : undefined}
    aria-label={title}
    aria-hidden={title ? undefined : 'true'}
  ></span>
{:else if theme === 'jesus'}
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" role={title ? 'img' : undefined} aria-label={title} aria-hidden={title ? undefined : 'true'}>
    <circle cx="12" cy="9" r="6.5" opacity="0.55" />
    <path d="M12 3.5v17M7.5 9h9" stroke-width="2" />
  </svg>
{:else if theme === 'vaporwave'}
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" role={title ? 'img' : undefined} aria-label={title} aria-hidden={title ? undefined : 'true'}>
    <path d="M3 14.5a9 9 0 0 1 18 0zM2 17h20M4 19.5h16M6.5 22h11" />
    <path d="M5.5 11h13M4 13h16" stroke-width="1.2" />
  </svg>
{/if}

<style>
  .guild {
    display: inline-block;
    flex-shrink: 0;
    background: currentColor;
    -webkit-mask: var(--symbol) center / contain no-repeat;
    mask: var(--symbol) center / contain no-repeat;
  }
</style>
