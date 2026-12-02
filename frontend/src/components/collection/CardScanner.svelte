<!--
Card scanner for the Collection: the camera (or a photo) is read on the
device with Tesseract OCR (bundled in public/ocr, works offline). The
card's title strip and its bottom-left collector line are read; the engine
matches the title to a card name (forgiving OCR mistakes) and, when online,
uses the set code and number to find the exact printing.

A card is "found" once the same name is read twice in a row. With
"Add automatically" on it's added straight away; the next card has to be
a different one (or the same card held away and back) before it's added
again.
-->
<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { api } from '../../lib/api';
  import Icon from '../Icon.svelte';
  import type { ScanHit } from '../../lib/collection';

  let { onadd, auto = $bindable(true) }: { onadd: (hit: ScanHit) => void; auto?: boolean } = $props();

  let video: HTMLVideoElement | undefined = $state();
  let stream: MediaStream | null = null;
  let cameraError = $state<string | null>(null);
  let status = $state('Loading the card reader…');
  let ready = $state(false);
  let hit = $state<ScanHit | null>(null);
  let others = $state<string[]>([]);
  let worker: any = null;
  let running = true;
  let busy = false;
  let lastName = '';
  let lastAdded = $state('');
  let missesSinceAdd = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function loadOcr() {
    const { createWorker, PSM } = await import('tesseract.js');
    worker = await createWorker('eng', 1, {
      workerPath: '/ocr/worker.min.js',
      corePath: '/ocr/',
      langPath: '/ocr',
      gzip: true,
      workerBlobURL: false,
      cacheMethod: 'none',
    });
    await worker.setParameters({ tessedit_pageseg_mode: PSM.SINGLE_BLOCK });
  }

  onMount(async () => {
    try {
      await loadOcr();
      ready = true;
    } catch (err) {
      status = `The card reader didn't load: ${(err as Error).message}`;
      return;
    }
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: { ideal: 'environment' }, width: { ideal: 1920 }, height: { ideal: 1080 } },
        audio: false,
      });
      if (video) {
        video.srcObject = stream;
        await video.play();
      }
      status = 'Hold a card inside the frame';
      loop();
    } catch {
      cameraError = 'No camera here (or it was blocked). You can scan a photo of a card instead.';
      status = '';
    }
  });

  onDestroy(() => {
    running = false;
    clearTimeout(timer);
    stream?.getTracks().forEach((t) => t.stop());
    worker?.terminate?.();
  });

  /** Where the card sits in the frame: the guide box, as fractions of the
   *  source image (card ratio 63:88, 84% of the height or 92% of the width). */
  function cardBox(w: number, h: number) {
    let ch = h * 0.84;
    let cw = (ch * 63) / 88;
    if (cw > w * 0.92) {
      cw = w * 0.92;
      ch = (cw * 88) / 63;
    }
    return { x: (w - cw) / 2, y: (h - ch) / 2, w: cw, h: ch };
  }

  /** Crop part of the card, scale it up, grey it and stretch the contrast:
   *  Tesseract reads that much better. */
  function crop(src: CanvasImageSource, sw: number, sh: number, fx: number, fy: number, fw: number, fh: number) {
    const box = cardBox(sw, sh);
    const sx = box.x + box.w * fx;
    const sy = box.y + box.h * fy;
    const w = box.w * fw;
    const h = box.h * fh;
    const scale = Math.max(1, 900 / w);
    const c = document.createElement('canvas');
    c.width = Math.round(w * scale);
    c.height = Math.round(h * scale);
    const ctx = c.getContext('2d', { willReadFrequently: true })!;
    ctx.drawImage(src, sx, sy, w, h, 0, 0, c.width, c.height);
    const img = ctx.getImageData(0, 0, c.width, c.height);
    const d = img.data;
    let lo = 255;
    let hi = 0;
    for (let i = 0; i < d.length; i += 4) {
      const g = d[i] * 0.3 + d[i + 1] * 0.59 + d[i + 2] * 0.11;
      d[i] = g;
      if (g < lo) lo = g;
      if (g > hi) hi = g;
    }
    const span = Math.max(1, hi - lo);
    for (let i = 0; i < d.length; i += 4) {
      const v = ((d[i] - lo) / span) * 255;
      d[i] = d[i + 1] = d[i + 2] = v;
    }
    ctx.putImageData(img, 0, 0);
    return c;
  }

  async function read(src: CanvasImageSource, w: number, h: number) {
    // Title strip (name and mana cost) and the collector line bottom left.
    const title = crop(src, w, h, 0.04, 0.035, 0.8, 0.075);
    const bottom = crop(src, w, h, 0.03, 0.925, 0.5, 0.06);
    const t = await worker.recognize(title);
    const b = await worker.recognize(bottom);
    return api<{ matches: { name: string; confidence: number }[]; printing: any }>('collection_identify', {
      text: t.data.text,
      bottom: b.data.text,
    });
  }

  async function loop() {
    if (!running) return;
    if (!busy && video && video.readyState >= 2) {
      busy = true;
      try {
        const r = await read(video, video.videoWidth, video.videoHeight);
        consider(r);
      } catch {
        /* one bad frame */
      } finally {
        busy = false;
      }
    }
    timer = setTimeout(loop, 450);
  }

  function consider(r: { matches: { name: string; confidence: number }[]; printing: any }) {
    const top = r.printing?.name ? { name: r.printing.name, confidence: 1 } : r.matches[0];
    if (!top || top.confidence < 0.72) {
      missesSinceAdd++;
      if (missesSinceAdd > 3) lastAdded = ''; // card taken away: the same one may be added again
      lastName = '';
      status = 'Hold a card inside the frame';
      return;
    }
    others = r.matches.filter((m) => m.name !== top.name).slice(0, 3).map((m) => m.name);
    // Seen twice in a row (or read exactly from its set and number).
    const stable = top.name === lastName || !!r.printing?.name;
    lastName = top.name;
    if (!stable) {
      status = `Reading… ${top.name}?`;
      return;
    }
    hit = {
      name: top.name,
      set_code: r.printing?.set_code ?? null,
      collector_number: r.printing?.collector_number ?? null,
      set_name: r.printing?.set_name ?? null,
      image: r.printing?.image ?? null,
      confidence: top.confidence,
    };
    status = `Found ${top.name}`;
    if (auto && top.name !== lastAdded) {
      add(hit);
    }
  }

  function add(h: ScanHit) {
    lastAdded = h.name;
    missesSinceAdd = 0;
    navigator.vibrate?.(30);
    onadd(h);
  }

  /** Scan a photo (desktop without a camera, or a picture you took). */
  async function fromFile(e: Event) {
    const file = (e.target as HTMLInputElement).files?.[0];
    if (!file || !ready) return;
    status = 'Reading the photo…';
    const bmp = await createImageBitmap(file);
    try {
      const r = await read(bmp, bmp.width, bmp.height);
      lastName = '';
      const top = r.printing?.name ? { name: r.printing.name, confidence: 1 } : r.matches[0];
      if (!top || top.confidence < 0.6) {
        status = "Couldn't read a card name. Crop the photo to the card, title at the top.";
        hit = null;
        return;
      }
      others = r.matches.filter((m) => m.name !== top.name).slice(0, 3).map((m) => m.name);
      hit = { name: top.name, set_code: r.printing?.set_code, collector_number: r.printing?.collector_number, set_name: r.printing?.set_name, image: r.printing?.image, confidence: top.confidence };
      status = `Found ${top.name}`;
    } finally {
      (e.target as HTMLInputElement).value = '';
    }
  }
</script>

<div class="scanner">
  <div class="view">
    {#if !cameraError}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video bind:this={video} playsinline muted></video>
      <div class="guide" aria-hidden="true"><span class="title-band"></span><span class="corner-band"></span></div>
    {:else}
      <div class="no-cam small">{cameraError}</div>
    {/if}
  </div>
  <p class="status small" aria-live="polite">{status}</p>

  {#if hit}
    <div class="hit">
      {#if hit.image}<img src={hit.image} alt="" />{/if}
      <div class="hit-text">
        <b>{hit.name}</b>
        <span class="small muted">{hit.set_code ? `${hit.set_name ?? hit.set_code} #${hit.collector_number}` : 'Printing not read: the default one'}</span>
        {#if others.length}
          <span class="small">Not it? {#each others as o, i (o)}{#if i}, {/if}<button class="link" onclick={() => (hit = { name: o, confidence: 0.7 })}>{o}</button>{/each}</span>
        {/if}
      </div>
      {#if !auto || hit.name !== lastAdded}
        <button class="btn primary" onclick={() => hit && add(hit)}><Icon name="plus" size={16} /> Add</button>
      {:else}
        <span class="small added"><Icon name="check" size={14} /> Added</span>
      {/if}
    </div>
  {/if}

  <div class="row controls">
    <label class="check"><input type="checkbox" bind:checked={auto} /> Add automatically</label>
    <label class="btn small ghost photo">
      <Icon name="download" size={14} /> Scan a photo
      <input type="file" accept="image/*" onchange={fromFile} hidden />
    </label>
  </div>
</div>

<style>
  .scanner {
    display: grid;
    gap: 0.6rem;
  }
  .view {
    position: relative;
    aspect-ratio: 3 / 4;
    max-height: 58dvh;
    border-radius: var(--r-md);
    overflow: hidden;
    background: #000;
  }
  video {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  /* The guide matches cardBox(): 84% of the height at the card's ratio. */
  .guide {
    position: absolute;
    left: 50%;
    top: 50%;
    height: 84%;
    aspect-ratio: 63 / 88;
    max-width: 92%;
    transform: translate(-50%, -50%);
    border: 2px solid rgba(242, 213, 138, 0.9);
    border-radius: 4.75% / 3.5%;
    box-shadow: 0 0 0 100vmax rgba(0, 0, 0, 0.35);
  }
  .title-band,
  .corner-band {
    position: absolute;
    border: 1px dashed rgba(242, 213, 138, 0.8);
    border-radius: 4px;
  }
  .title-band {
    left: 4%;
    top: 3.5%;
    width: 80%;
    height: 7.5%;
  }
  .corner-band {
    left: 3%;
    top: 92.5%;
    width: 50%;
    height: 6%;
  }
  .no-cam {
    display: grid;
    place-items: center;
    height: 100%;
    padding: 1.5rem;
    color: #ddd;
    text-align: center;
  }
  .status {
    margin: 0;
    min-height: 1.4em;
    text-align: center;
  }
  .hit {
    display: flex;
    align-items: center;
    gap: 0.7rem;
    padding: 0.6rem;
    border: 1px solid var(--brass);
    border-radius: var(--r-md);
    background: var(--panel);
  }
  .hit img {
    width: 52px;
    border-radius: 4px;
  }
  .hit-text {
    flex: 1;
    min-width: 0;
    display: grid;
    gap: 0.1rem;
  }
  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--brass-strong);
    text-decoration: underline;
    cursor: pointer;
  }
  .added {
    display: inline-flex;
    align-items: center;
    gap: 0.25rem;
    color: var(--ok);
  }
  .controls {
    justify-content: space-between;
    align-items: center;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 0.45rem;
    cursor: pointer;
  }
  .check input {
    accent-color: var(--brass);
    width: 18px;
    height: 18px;
  }
  .photo {
    cursor: pointer;
  }
</style>
