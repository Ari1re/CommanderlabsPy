<!--
Each themed look's emblem: original drawings in each guild's spirit (not
Wizards' guild watermarks), used in the theme gallery, under the app's
mark in the side rail, and as a faint watermark behind the page.
-->
<script lang="ts">
  let { theme, size = 24, title }: { theme: string; size?: number; title?: string } = $props();

  /** Stroke-drawn on a 24px grid; `fill` parts are solid. */
  const EMBLEMS: Record<string, { d: string; fill?: string }> = {
    // Balance scales: law and order.
    azorius: { d: 'M12 3v17M8 20.5h8M4.5 6.5h15M12 3.5l-1.2 3M12 3.5l1.2 3M4.5 6.5 2 12.5h5zM19.5 6.5 17 12.5h5z' },
    // A keyhole: secrets.
    dimir: { d: 'M12 2.8a9.2 9.2 0 1 0 0 18.4 9.2 9.2 0 1 0 0-18.4z', fill: 'M12 7.6a2.6 2.6 0 0 0-1.3 4.85L9.9 16.8h4.2l-.8-4.35A2.6 2.6 0 0 0 12 7.6z' },
    // A flame: the show.
    rakdos: { d: 'M12 2.5c.8 3.2 5.5 5.4 5.5 10.6a5.5 5.5 0 0 1-11 0c0-2.3 1.1-3.8 2.2-4.8.1 2.1 1 3.1 2.1 3.3-.9-3.3.1-6.3 1.2-9.1zM12 20.4a2.4 2.4 0 0 1-2.4-2.4c0-1.6 1.4-2.4 2.4-4 1 1.6 2.4 2.4 2.4 4a2.4 2.4 0 0 1-2.4 2.4z' },
    // Claw marks: untamed.
    gruul: { d: 'M4.5 4.5c2.2 4.6 3.6 9.6 4 15M10.5 3c1.6 5.3 2.2 11 2 17M16.5 4c.7 4.7.6 10-.5 15M20 7.5c-.1 3.2-.6 6.2-1.6 9' },
    // A leaf: growth together.
    selesnya: { d: 'M4.5 19.5C4.5 10 10 4.5 19.5 4.5c0 9.5-5.5 15-15 15zM4.5 19.5 15 9M9 15h4.5M12 12V8' },
    // A coin with a gem: wealth and debt.
    orzhov: { d: 'M12 2.8a9.2 9.2 0 1 0 0 18.4 9.2 9.2 0 1 0 0-18.4zM12 5.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 1 0 0-13z', fill: 'M12 8.2l3 3.8-3 3.8-3-3.8z' },
    // A spark in a ring: experiments.
    izzet: { d: 'M12 2.8a9.2 9.2 0 1 0 0 18.4 9.2 9.2 0 1 0 0-18.4z', fill: 'M13.2 4.8 7.6 12.9h4l-.8 6.3 5.6-8.1h-4z' },
    // A mushroom: rot and regrowth.
    golgari: { d: 'M3.5 11.5a8.5 6.5 0 0 1 17 0zM9.8 11.5v7a2.2 2.2 0 0 0 4.4 0v-7M8 8.2h.01M12 6.4h.01M16 8.4h.01M3 21h18' },
    // A raised sword: the legion.
    boros: { d: 'M12 2.2l2 3v10.3h-4V5.2zM6.8 15.5h10.4M12 15.5v4.3M9.6 21h4.8M12 5.5v8' },
    // Two dividing cells: adaptation.
    simic: { d: 'M14.6 12a5.2 5.2 0 1 1-10.4 0 5.2 5.2 0 1 1 10.4 0zM19.8 12a5.2 5.2 0 1 1-10.4 0 5.2 5.2 0 1 1 10.4 0z', fill: 'M8 10.7a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 1 0 0-2.8zM16 10.5a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 1 0 0-2.8z' },
    // A striped sunset: vaporwave.
    vaporwave: { d: 'M3 14.5a9 9 0 0 1 18 0zM2 17h20M4 19.5h16M6.5 22h11', fill: 'M5.5 11h13M4 13h16' },
  };

  let e = $derived(EMBLEMS[theme]);
</script>

{#if e}
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" role={title ? 'img' : undefined} aria-label={title} aria-hidden={title ? undefined : 'true'}>
    <path d={e.d} />
    {#if e.fill}<path d={e.fill} fill="currentColor" stroke-width="0.8" />{/if}
  </svg>
{/if}
