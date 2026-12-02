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
  /** The on-screen card guide: what's inside it is what gets read. */
  let guide: HTMLDivElement | undefined = $state();
  /** What the reader saw last (shown small, to help line cards up). */
  let seen = $state('');
  let torch = $state(false);
  let canTorch = $state(false);
  let frame = 0;
  let readErrors = 0;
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
  /** Back cameras, once labelled (after permission), to switch lenses. */
  let cams = $state<MediaDeviceInfo[]>([]);
  let camId = $state('');
  let zoom = $state(1);
  let zoomRange = $state<{ min: number; max: number; step: number } | null>(null);
  /** Where the user tapped to focus (% of the view), shown briefly. */
  let focusRing = $state<{ x: number; y: number } | null>(null);
  let focusTimer: ReturnType<typeof setTimeout> | undefined;
  const CAM_KEY = 'cl.scanCamera';
  const ZOOM_KEY = 'cl.scanZoom';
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
      await startCamera();
      status = 'Hold a card inside the frame. Tap to focus.';
      loop();
    } catch {
      cameraError = 'No camera here (or it was blocked). You can scan a photo of a card instead.';
      status = '';
    }
  });

  const track = () => stream?.getVideoTracks()[0];
  const caps = (t?: MediaStreamTrack): any => (t?.getCapabilities ? t.getCapabilities() : {}) ?? {};
  const canAutofocus = (t?: MediaStreamTrack) => (caps(t).focusMode ?? []).includes('continuous');

  async function open(deviceId?: string) {
    stream?.getTracks().forEach((t) => t.stop());
    stream = await navigator.mediaDevices.getUserMedia({
      video: {
        ...(deviceId ? { deviceId: { exact: deviceId } } : { facingMode: { ideal: 'environment' } }),
        width: { ideal: 1920 },
        height: { ideal: 1080 },
      },
      audio: false,
    });
    return stream.getVideoTracks()[0];
  }

  /** Open the back camera that can focus on a card. Phones often hand out
   *  the ultra-wide lens for "back camera", and that one usually has fixed
   *  focus, so close-up cards stay blurry: check what each lens can do and
   *  keep the first that autofocuses (the main lens, "camera2 0" on
   *  Android, is tried first). The choice is remembered. */
  async function startCamera() {
    let saved = '';
    try {
      saved = localStorage.getItem(CAM_KEY) ?? '';
    } catch {}
    let t: MediaStreamTrack | undefined;
    try {
      t = await open(saved || undefined);
    } catch {
      t = await open();
    }
    const devices = (await navigator.mediaDevices.enumerateDevices()).filter((d) => d.kind === 'videoinput');
    const backs = devices.filter((d) => /back|rear|environment/i.test(d.label));
    cams = backs.length ? backs : devices;
    if (!saved && !canAutofocus(t) && cams.length > 1) {
      const main = (d: MediaDeviceInfo) => (/camera2? 0\b/.test(d.label) ? 0 : 1);
      const current = t?.getSettings().deviceId;
      for (const d of [...cams].sort((a, b) => main(a) - main(b))) {
        if (d.deviceId === current) continue;
        try {
          const other = await open(d.deviceId);
          if (canAutofocus(other)) {
            t = other;
            break;
          }
        } catch {}
      }
      if (!canAutofocus(t) && current) t = await open(current).catch(() => t);
    }
    await setup(t);
  }

  async function setup(t?: MediaStreamTrack) {
    if (!t || !stream) return;
    camId = t.getSettings().deviceId ?? '';
    if (video) {
      video.srcObject = stream;
      await video.play().catch(() => undefined);
    }
    const c = caps(t);
    canTorch = !!c.torch;
    torch = false;
    if (canAutofocus(t)) await t.applyConstraints({ advanced: [{ focusMode: 'continuous' } as any] }).catch(() => undefined);
    // Zoom lets the card sit farther from the lens, where it can focus
    // (most phone lenses can't focus closer than about 10 cm).
    if (c.zoom && c.zoom.max > c.zoom.min) {
      zoomRange = { min: c.zoom.min, max: Math.min(c.zoom.max, 4), step: c.zoom.step || 0.1 };
      let want = 1.6;
      try {
        want = Number(localStorage.getItem(ZOOM_KEY)) || want;
      } catch {}
      await setZoom(Math.min(Math.max(want, zoomRange.min), zoomRange.max));
    } else {
      zoomRange = null;
      zoom = 1;
    }
  }

  async function setZoom(z: number) {
    zoom = z;
    await track()?.applyConstraints({ advanced: [{ zoom: z } as any] }).catch(() => undefined);
    try {
      localStorage.setItem(ZOOM_KEY, String(z));
    } catch {}
  }

  async function switchCamera() {
    if (cams.length < 2) return;
    const i = cams.findIndex((d) => d.deviceId === camId);
    const next = cams[(i + 1) % cams.length];
    try {
      await setup(await open(next.deviceId));
      localStorage.setItem(CAM_KEY, next.deviceId);
      status = canAutofocus(track()) ? 'Switched lens. Tap to focus.' : "Switched lens (this one can't autofocus).";
    } catch {
      status = "That lens didn't open.";
    }
  }

  /** Tap to focus: focus on the tapped spot where the phone supports it,
   *  otherwise make the camera focus again. */
  async function tapFocus(e: PointerEvent) {
    const t = track();
    if (!t || !video || (e.target as HTMLElement).closest('button, input')) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    focusRing = { x: ((e.clientX - r.left) / r.width) * 100, y: ((e.clientY - r.top) / r.height) * 100 };
    clearTimeout(focusTimer);
    focusTimer = setTimeout(() => (focusRing = null), 900);
    // The tap in video coordinates (the video is cropped to fill the view).
    const vr = video.getBoundingClientRect();
    const vw = video.videoWidth, vh = video.videoHeight;
    const scale = Math.max(vr.width / vw, vr.height / vh);
    const x = Math.min(1, Math.max(0, ((e.clientX - vr.left) + (vw * scale - vr.width) / 2) / (vw * scale)));
    const y = Math.min(1, Math.max(0, ((e.clientY - vr.top) + (vh * scale - vr.height) / 2) / (vh * scale)));
    const modes: string[] = caps(t).focusMode ?? [];
    const point = (navigator.mediaDevices.getSupportedConstraints() as any).pointsOfInterest ? { pointsOfInterest: [{ x, y }] } : {};
    try {
      if (modes.includes('single-shot')) {
        await t.applyConstraints({ advanced: [{ ...point, focusMode: 'single-shot' } as any] });
        if (modes.includes('continuous')) setTimeout(() => t.applyConstraints({ advanced: [{ focusMode: 'continuous' } as any] }).catch(() => undefined), 2500);
      } else if (modes.includes('continuous')) {
        // Nudge it: leaving and re-entering continuous focus refocuses.
        if (modes.includes('manual')) await t.applyConstraints({ advanced: [{ focusMode: 'manual' } as any] });
        await t.applyConstraints({ advanced: [{ ...point, focusMode: 'continuous' } as any] });
      } else if (Object.keys(point).length) {
        await t.applyConstraints({ advanced: [point as any] });
      }
    } catch {}
  }

  onDestroy(() => {
    running = false;
    clearTimeout(timer);
    clearTimeout(focusTimer);
    stream?.getTracks().forEach((t) => t.stop());
    worker?.terminate?.();
  });

  /** Where the card sits in a photo: centred, 84% of the height (or 92%
   *  of the width) at the card's 63:88 ratio. */
  function cardBox(w: number, h: number) {
    let ch = h * 0.84;
    let cw = (ch * 63) / 88;
    if (cw > w * 0.92) {
      cw = w * 0.92;
      ch = (cw * 88) / 63;
    }
    return { x: (w - cw) / 2, y: (h - ch) / 2, w: cw, h: ch };
  }

  /** The on-screen guide in the camera's own pixels. The preview fills its
   *  box (object-fit: cover), so part of the camera frame is cut off: a
   *  tall phone stream shows only its middle. Map the guide through that. */
  function guideBox() {
    if (!video || !guide) return null;
    const vr = video.getBoundingClientRect();
    const gr = guide.getBoundingClientRect();
    const vw = video.videoWidth;
    const vh = video.videoHeight;
    if (!vw || !vh || !vr.width) return null;
    const scale = Math.max(vr.width / vw, vr.height / vh);
    const ox = (vw * scale - vr.width) / 2;
    const oy = (vh * scale - vr.height) / 2;
    return {
      x: (gr.left - vr.left + ox) / scale,
      y: (gr.top - vr.top + oy) / scale,
      w: gr.width / scale,
      h: gr.height / scale,
    };
  }

  type Box = { x: number; y: number; w: number; h: number };

  /** Crop part of the card (fractions of `box`), scale it up, make it
   *  greyscale with dark text on light (title bars can be either), then
   *  black and white at the best threshold (Otsu): Tesseract reads that
   *  far better than a raw camera frame. `binary` false keeps the grey. */
  function crop(src: CanvasImageSource, box: Box, fx: number, fy: number, fw: number, fh: number, binary = true) {
    const sx = box.x + box.w * fx;
    const sy = box.y + box.h * fy;
    const w = box.w * fw;
    const h = box.h * fh;
    const scale = Math.min(3, Math.max(1, 1000 / w));
    const c = document.createElement('canvas');
    c.width = Math.max(1, Math.round(w * scale));
    c.height = Math.max(1, Math.round(h * scale));
    const ctx = c.getContext('2d', { willReadFrequently: true })!;
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(src, sx, sy, w, h, 0, 0, c.width, c.height);
    const img = ctx.getImageData(0, 0, c.width, c.height);
    const d = img.data;
    const n = d.length / 4;
    const grey = new Uint8ClampedArray(n);
    const hist = new Array(256).fill(0);
    let sum = 0;
    for (let i = 0; i < n; i++) {
      const g = Math.round(d[i * 4] * 0.3 + d[i * 4 + 1] * 0.59 + d[i * 4 + 2] * 0.11);
      grey[i] = g;
      hist[g]++;
      sum += g;
    }
    // Otsu's threshold.
    let wB = 0;
    let sumB = 0;
    let best = 0;
    let threshold = 128;
    for (let t = 0; t < 256; t++) {
      wB += hist[t];
      if (!wB) continue;
      const wF = n - wB;
      if (!wF) break;
      sumB += t * hist[t];
      const mB = sumB / wB;
      const mF = (sum - sumB) / wF;
      const between = wB * wF * (mB - mF) * (mB - mF);
      if (between > best) {
        best = between;
        threshold = t;
      }
    }
    // Text is the minority: if most of the strip is dark, the text is light.
    let dark = 0;
    for (let i = 0; i < n; i++) if (grey[i] < threshold) dark++;
    const invert = dark > n / 2;
    for (let i = 0; i < n; i++) {
      let g = invert ? 255 - grey[i] : grey[i];
      if (binary) g = (invert ? grey[i] < threshold : grey[i] >= threshold) ? 255 : 0;
      d[i * 4] = d[i * 4 + 1] = d[i * 4 + 2] = g;
    }
    ctx.putImageData(img, 0, 0);
    return c;
  }

  /** Read the title strip (name and mana cost) and the collector line
   *  bottom left. Alternate frames try black-and-white and plain grey. */
  async function read(src: CanvasImageSource, box: Box, binary = true) {
    const title = crop(src, box, 0.03, 0.025, 0.82, 0.1, binary);
    const bottom = crop(src, box, 0.02, 0.915, 0.55, 0.075, binary);
    const t = await worker.recognize(title);
    const b = await worker.recognize(bottom);
    seen = t.data.text.replace(/\s+/g, ' ').trim();
    return api<{ matches: { name: string; confidence: number }[]; printing: any }>('collection_identify', {
      text: t.data.text,
      bottom: b.data.text,
    });
  }

  async function loop() {
    if (!running) return;
    const box = guideBox();
    if (!busy && video && video.readyState >= 2 && box) {
      busy = true;
      try {
        const r = await read(video, box, frame++ % 2 === 0);
        consider(r);
        readErrors = 0;
      } catch (err) {
        // One bad frame is normal; keep failing and say why.
        console.warn('card scan', err);
        if (++readErrors >= 3) status = `The card reader hit a problem: ${(err as Error)?.message ?? err}`;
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

  async function toggleTorch() {
    const track = stream?.getVideoTracks()[0];
    if (!track) return;
    try {
      await track.applyConstraints({ advanced: [{ torch: !torch } as any] });
      torch = !torch;
    } catch {
      canTorch = false;
    }
  }

  /** Scan a photo (desktop without a camera, or a picture you took). */
  async function fromFile(e: Event) {
    const file = (e.target as HTMLInputElement).files?.[0];
    if (!file || !ready) return;
    status = 'Reading the photo…';
    const bmp = await createImageBitmap(file);
    try {
      // The card centred in the photo; if that finds nothing, the card
      // filling the whole photo (a cropped picture).
      let r = await read(bmp, cardBox(bmp.width, bmp.height));
      if (!r.printing?.name && (r.matches[0]?.confidence ?? 0) < 0.72) {
        const whole = await read(bmp, { x: 0, y: 0, w: bmp.width, h: bmp.height });
        if ((whole.matches[0]?.confidence ?? 0) > (r.matches[0]?.confidence ?? 0) || whole.printing?.name) r = whole;
      }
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
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="view" onpointerup={tapFocus}>
    {#if !cameraError}
      <!-- svelte-ignore a11y_media_has_caption -->
      <video bind:this={video} playsinline muted></video>
      <div class="guide" bind:this={guide} aria-hidden="true"><span class="title-band"></span><span class="corner-band"></span></div>
      {#if canTorch}
        <button class="torch" class:on={torch} onclick={toggleTorch} aria-label={torch ? 'Light off' : 'Light on'} title="Flashlight">💡</button>
      {/if}
      {#if cams.length > 1}
        <button class="lens" onclick={switchCamera} aria-label="Switch camera lens" title="Switch lens">⟳</button>
      {/if}
      {#if focusRing}
        <span class="focus-ring" style:left="{focusRing.x}%" style:top="{focusRing.y}%" aria-hidden="true"></span>
      {/if}
    {:else}
      <div class="no-cam small">{cameraError}</div>
    {/if}
  </div>
  {#if zoomRange}
    <label class="zoom small">
      <span>{zoom.toFixed(1)}×</span>
      <input type="range" min={zoomRange.min} max={zoomRange.max} step={zoomRange.step} value={zoom} oninput={(e) => setZoom(Number((e.target as HTMLInputElement).value))} aria-label="Zoom" />
    </label>
  {/if}
  <p class="status small" aria-live="polite">{status}</p>
  {#if seen && !hit}
    <p class="seen small muted">Reading: “{seen.slice(0, 60)}”. Line the card's name up with the top dashed box.</p>
  {/if}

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
    left: 3%;
    top: 2.5%;
    width: 82%;
    height: 10%;
  }
  .corner-band {
    left: 2%;
    top: 91.5%;
    width: 55%;
    height: 7.5%;
  }
  .torch {
    position: absolute;
    right: 10px;
    top: 10px;
    width: 42px;
    height: 42px;
    border-radius: 50%;
    border: 1px solid rgba(255, 255, 255, 0.4);
    background: rgba(0, 0, 0, 0.5);
    font-size: 1.1rem;
    cursor: pointer;
  }
  .lens {
    position: absolute;
    right: 10px;
    top: 60px;
    width: 42px;
    height: 42px;
    border-radius: 50%;
    border: 1px solid rgba(255, 255, 255, 0.4);
    background: rgba(0, 0, 0, 0.5);
    color: #fff;
    font-size: 1.2rem;
    cursor: pointer;
  }
  .focus-ring {
    position: absolute;
    width: 64px;
    height: 64px;
    margin: -32px 0 0 -32px;
    border: 2px solid #f2d58a;
    border-radius: 50%;
    pointer-events: none;
    animation: focus-pulse 0.9s ease-out forwards;
  }
  @keyframes focus-pulse {
    from { transform: scale(1.4); opacity: 1; }
    to { transform: scale(0.9); opacity: 0; }
  }
  .zoom {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.25rem 0.6rem;
    border-radius: 999px;
    background: var(--panel-2);
  }
  .zoom input {
    flex: 1;
    min-width: 0;
    accent-color: #f2d58a;
  }
  .torch.on {
    background: #f2d58a;
  }
  .seen {
    margin: -0.3rem 0 0;
    text-align: center;
    overflow-wrap: anywhere;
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
