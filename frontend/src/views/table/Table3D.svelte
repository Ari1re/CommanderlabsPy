<!--
The 3D table (like Manafold's): every player's battlefield laid out on a
felt table around you, cards as real card faces that tap, lift on hover and
glide when they move. Forge (through table.rs) still decides everything;
this only draws the seat view and turns clicks into the same actions the 2D
table sends (a card, a player). Your hand, the stack, phases and prompts
stay as flat overlays from TableView.

Controls: drag to orbit a little, wheel / pinch to zoom, click a card to
play or target it, right-click (or long-press) to read it.
-->
<script lang="ts">
  import { onMount } from 'svelte';
  import * as THREE from 'three';
  import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
  import { table, type TCard, type TGame, type TPlayer } from '../../lib/table.svelte';

  let {
    game,
    selectable,
    chosen,
    actionable,
    targets,
    oncard,
    onplayer,
    oninspect,
    onzone,
  }: {
    game: TGame;
    selectable: Set<number>;
    chosen: Set<number>;
    actionable: Set<number>;
    targets: Set<number>;
    oncard: (c: TCard) => void;
    onplayer: (id: number) => void;
    oninspect: (c: TCard) => void;
    onzone: (title: string, cards: TCard[]) => void;
  } = $props();

  // Card size in table units (63 × 88 mm, scaled).
  const CW = 2.5;
  const CH = 3.5;
  const GAP = 0.3;
  const AREA_W = 19;
  const RADIUS = 16;

  let host: HTMLDivElement;
  let canvasBox: HTMLDivElement;
  let failed = $state<string | null>(null);

  /** Seat plates and card badges, positioned on the projected 3D points. */
  interface Plate {
    player: TPlayer;
    x: number;
    y: number;
    visible: boolean;
  }
  interface Badge {
    id: number;
    text: string;
    kind: 'pt' | 'counter' | 'dmg' | 'combat';
    x: number;
    y: number;
    visible: boolean;
  }
  let plates = $state<Plate[]>([]);
  let badges = $state<Badge[]>([]);
  let hoverName = $state<string | null>(null);

  /** Set when highlights or images change; the render loop then resyncs. */
  let needSync = true;

  let me = $derived(game.players.find((p) => p.id === game.me) ?? game.players[0]);

  /** Seat angle (radians, 0 = you at the near edge) for each player. */
  function seatAngles(players: TPlayer[]): Map<number, number> {
    const out = new Map<number, number>();
    const others = players.filter((p) => p.id !== me?.id);
    if (me) out.set(me.id, 0);
    const n = others.length;
    const deg =
      n === 1 ? [180] : n === 2 ? [125, 235] : n === 3 ? [90, 180, 270] : Array.from({ length: n }, (_, i) => 60 + (240 * i) / Math.max(1, n - 1));
    others.forEach((p, i) => out.set(p.id, (deg[i] * Math.PI) / 180));
    return out;
  }

  const isLand = (c: TCard) => /\bLand\b/.test(c.type ?? '') && !/\bCreature\b/.test(c.type ?? '');
  const isCreature = (c: TCard) => /\bCreature\b/.test(c.type ?? '');

  interface Slot {
    card: TCard;
    player: TPlayer;
    x: number;
    z: number;
    rot: number;
    lift: number;
  }

  /** Where every card sits, in table coordinates. */
  function layout(g: TGame): Slot[] {
    const angles = seatAngles(g.players);
    const slots: Slot[] = [];
    for (const p of g.players) {
      const a = angles.get(p.id) ?? 0;
      const cx = Math.sin(a) * RADIUS;
      const cz = Math.cos(a) * RADIUS;
      const put = (lx: number, lz: number, card: TCard, lift = 0) => {
        // Local frame: +z toward this player, +x to their right.
        const x = cx + lx * Math.cos(a) + lz * Math.sin(a);
        const z = cz - lx * Math.sin(a) + lz * Math.cos(a);
        slots.push({ card, player: p, x, z, rot: a + (card.tapped ? -Math.PI / 2 : 0), lift });
      };
      const top = p.battlefield.filter((c) => c.attachedTo === undefined || !p.battlefield.some((h) => h.id === c.attachedTo));
      const attached = new Map<number, TCard[]>();
      for (const c of p.battlefield) if (c.attachedTo !== undefined && top.every((t) => t.id !== c.id)) attached.set(c.attachedTo, [...(attached.get(c.attachedTo) ?? []), c]);
      const rows: [TCard[], number][] = [
        [top.filter(isCreature), -4.2],
        [top.filter((c) => !isCreature(c) && !isLand(c)), -0.3],
        [top.filter(isLand), 3.6],
      ];
      const width = AREA_W - CW - 4; // leave the right side for piles
      for (const [row, lz] of rows) {
        if (!row.length) continue;
        const step = Math.min(CW + GAP + 0.6, row.length > 1 ? width / (row.length - 1) : 0);
        const start = -AREA_W / 2 + CW / 2 + 0.3;
        row.forEach((c, i) => {
          const lx = start + i * step;
          put(lx, lz, c, i * 0.002);
          (attached.get(c.id) ?? []).forEach((att, j) => put(lx + 0.35 * (j + 1), lz - 0.55 * (j + 1), att, -0.01 * (j + 1)));
        });
      }
      // Command zone at the right end of the creature row.
      p.command.forEach((c, i) => put(AREA_W / 2 - CW / 2 - 0.2, -4.2 + i * 0.6, c, 0.01 * i));
    }
    return slots;
  }

  onMount(() => {
    let renderer: THREE.WebGLRenderer;
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true });
    } catch (err) {
      failed = 'This device can’t draw 3D (WebGL is off). Switch back to the 2D table.';
      return;
    }
    renderer.setPixelRatio(Math.min(2, window.devicePixelRatio));
    renderer.outputColorSpace = THREE.SRGBColorSpace;
    renderer.shadowMap.enabled = true;
    canvasBox.appendChild(renderer.domElement);

    const scene = new THREE.Scene();
    const camera = new THREE.PerspectiveCamera(42, 1, 0.1, 400);
    camera.position.set(0, 40, 36);
    const controls = new OrbitControls(camera, renderer.domElement);
    controls.target.set(0, 0, 4);
    controls.enableDamping = true;
    controls.minDistance = 14;
    controls.maxDistance = 85;
    controls.maxPolarAngle = Math.PI * 0.42;
    controls.minPolarAngle = 0.05;
    controls.enablePan = true;
    controls.screenSpacePanning = false;

    // Light and the table.
    scene.add(new THREE.HemisphereLight(0xfff4e0, 0x1a1410, 1.1));
    const sun = new THREE.DirectionalLight(0xffffff, 1.4);
    sun.position.set(8, 40, 18);
    sun.castShadow = true;
    sun.shadow.mapSize.set(2048, 2048);
    Object.assign(sun.shadow.camera, { left: -36, right: 36, top: 36, bottom: -36, near: 1, far: 120 });
    scene.add(sun);

    const style = getComputedStyle(host);
    const felt = new THREE.Color(style.getPropertyValue('--table-felt').trim() || '#1f3a2e');
    const rim = new THREE.Color(style.getPropertyValue('--brass').trim() || '#b08d57');
    const tableTop = new THREE.Mesh(
      new THREE.CylinderGeometry(34, 34, 0.8, 96),
      new THREE.MeshStandardMaterial({ color: felt, roughness: 0.95 }),
    );
    tableTop.position.y = -0.41;
    tableTop.receiveShadow = true;
    scene.add(tableTop);
    const ring = new THREE.Mesh(new THREE.TorusGeometry(34, 0.6, 16, 128), new THREE.MeshStandardMaterial({ color: rim, metalness: 0.6, roughness: 0.35 }));
    ring.rotation.x = Math.PI / 2;
    ring.position.y = -0.1;
    scene.add(ring);

    // Seat mats (a slightly lighter rectangle per player).
    const matGroup = new THREE.Group();
    scene.add(matGroup);
    const pileGroup = new THREE.Group();
    scene.add(pileGroup);

    // --- textures ---------------------------------------------------------
    const loader = new THREE.TextureLoader();
    loader.setCrossOrigin('anonymous');
    const texCache = new Map<string, THREE.Texture>();
    function textCard(c: TCard): THREE.Texture {
      const cv = document.createElement('canvas');
      cv.width = 250;
      cv.height = 350;
      const g = cv.getContext('2d')!;
      g.fillStyle = '#2a2420';
      g.fillRect(0, 0, 250, 350);
      g.strokeStyle = '#b08d57';
      g.lineWidth = 8;
      g.strokeRect(6, 6, 238, 338);
      g.fillStyle = '#f2e6cf';
      g.font = 'bold 20px sans-serif';
      wrap(g, c.name ?? '', 18, 38, 214, 24, 3);
      g.font = '15px sans-serif';
      g.fillStyle = '#cbbfa8';
      wrap(g, c.type ?? '', 18, 118, 214, 18, 2);
      g.font = '13px sans-serif';
      wrap(g, c.text ?? '', 18, 165, 214, 16, 10);
      const t = new THREE.CanvasTexture(cv);
      t.colorSpace = THREE.SRGBColorSpace;
      return t;
    }
    function wrap(g: CanvasRenderingContext2D, s: string, x: number, y: number, w: number, lh: number, max: number) {
      const words = s.split(/\s+/);
      let line = '';
      let n = 0;
      for (const word of words) {
        const test = line ? `${line} ${word}` : word;
        if (g.measureText(test).width > w && line) {
          g.fillText(line, x, y + n * lh);
          line = word;
          if (++n >= max) return;
        } else line = test;
      }
      if (line && n < max) g.fillText(line, x, y + n * lh);
    }
    const back = (() => {
      const cv = document.createElement('canvas');
      cv.width = 250;
      cv.height = 350;
      const g = cv.getContext('2d')!;
      const grad = g.createLinearGradient(0, 0, 250, 350);
      grad.addColorStop(0, '#3b2a1e');
      grad.addColorStop(1, '#1c140f');
      g.fillStyle = grad;
      g.fillRect(0, 0, 250, 350);
      g.strokeStyle = '#b08d57';
      g.lineWidth = 10;
      g.strokeRect(10, 10, 230, 330);
      g.beginPath();
      g.ellipse(125, 175, 70, 100, 0, 0, Math.PI * 2);
      g.stroke();
      g.fillStyle = '#d8b45c';
      g.font = 'bold 44px serif';
      g.textAlign = 'center';
      g.fillText('CL', 125, 190);
      const t = new THREE.CanvasTexture(cv);
      t.colorSpace = THREE.SRGBColorSpace;
      return t;
    })();
    function textureFor(c: TCard): THREE.Texture {
      if (c.hidden || c.faceDown || !c.name) return back;
      const url = table.images[c.name];
      const key = url ? `img:${url}` : `txt:${c.name}`;
      let t = texCache.get(key);
      if (!t) {
        // A text card shows until the image arrives (or if it never does).
        t = textCard(c);
        texCache.set(key, t);
        if (url) {
          loader.load(
            url,
            (img) => {
              img.colorSpace = THREE.SRGBColorSpace;
              img.anisotropy = renderer.capabilities.getMaxAnisotropy();
              texCache.set(key, img);
              needSync = true;
            },
            undefined,
            () => {},
          );
        }
      }
      return t;
    }

    // --- cards -------------------------------------------------------------
    const cardGeo = new THREE.BoxGeometry(CW, 0.03, CH);
    const glowGeo = new THREE.PlaneGeometry(CW + 0.45, CH + 0.45);
    const edgeMat = new THREE.MeshStandardMaterial({ color: 0x111111, roughness: 0.8 });
    interface Live {
      group: THREE.Group;
      face: THREE.MeshStandardMaterial;
      glow: THREE.Mesh;
      glowMat: THREE.MeshBasicMaterial;
      card: TCard;
      target: { x: number; z: number; rot: number; y: number };
      tex: THREE.Texture | null;
    }
    const live = new Map<number, Live>();
    const cardGroup = new THREE.Group();
    scene.add(cardGroup);
    let hovered: Live | null = null;
    let dirty = true;

    function glowColor(c: TCard): number | null {
      if (chosen.has(c.id)) return 0x5fd18a;
      if (targets.has(c.id)) return 0xe8836b;
      if (selectable.has(c.id)) return 0xd8b45c;
      if (actionable.has(c.id)) return 0x7fb3e8;
      if (c.attacking) return 0xe06c5b;
      if (c.blocking) return 0x7fb3e8;
      return null;
    }

    function sync(g: TGame) {
      const slots = layout(g);
      const seen = new Set<number>();
      for (const s of slots) {
        seen.add(s.card.id);
        let l = live.get(s.card.id);
        if (!l) {
          const face = new THREE.MeshStandardMaterial({ roughness: 0.55, metalness: 0.0 });
          const mesh = new THREE.Mesh(cardGeo, [edgeMat, edgeMat, face, edgeMat, edgeMat, edgeMat]);
          mesh.castShadow = true;
          mesh.receiveShadow = true;
          const glowMat = new THREE.MeshBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.0, depthWrite: false });
          const glow = new THREE.Mesh(glowGeo, glowMat);
          glow.rotation.x = -Math.PI / 2;
          glow.position.y = -0.02;
          const group = new THREE.Group();
          group.add(glow, mesh);
          mesh.userData.cardId = s.card.id;
          // New cards slide in from above their spot.
          group.position.set(s.x, 4, s.z);
          group.rotation.y = s.rot;
          cardGroup.add(group);
          l = { group, face, glow, glowMat, card: s.card, target: { x: s.x, z: s.z, rot: s.rot, y: 0.02 + s.lift }, tex: null };
          live.set(s.card.id, l);
        }
        l.card = s.card;
        l.target = { x: s.x, z: s.z, rot: s.rot, y: s.lift < 0 ? 0 : 0.02 + s.lift };
        const tex = textureFor(s.card);
        if (l.tex !== tex) {
          l.face.map = tex;
          l.face.needsUpdate = true;
          l.tex = tex;
        }
        const col = glowColor(s.card);
        if (col != null) {
          l.glowMat.color.setHex(col);
          l.glowMat.opacity = 0.85;
        } else l.glowMat.opacity = 0;
        l.face.color.setScalar(g.players.find((p) => p.id === s.player.id)?.lost ? 0.45 : 1);
      }
      for (const [id, l] of live) {
        if (!seen.has(id)) {
          cardGroup.remove(l.group);
          live.delete(id);
          if (hovered === l) hovered = null;
        }
      }

      // Mats and piles (library, graveyard) per player.
      matGroup.clear();
      pileGroup.clear();
      const angles = seatAngles(g.players);
      for (const p of g.players) {
        const a = angles.get(p.id) ?? 0;
        const mat = new THREE.Mesh(
          new THREE.PlaneGeometry(AREA_W, 12.4),
          new THREE.MeshStandardMaterial({
            color: p.id === g.active ? rim : 0xffffff,
            transparent: true,
            opacity: p.id === g.active ? 0.14 : 0.05,
            roughness: 1,
          }),
        );
        mat.rotation.x = -Math.PI / 2;
        mat.rotation.z = a;
        mat.position.set(Math.sin(a) * RADIUS, 0.003, Math.cos(a) * RADIUS);
        mat.receiveShadow = true;
        matGroup.add(mat);
        const local = (lx: number, lz: number) => [
          Math.sin(a) * RADIUS + lx * Math.cos(a) + lz * Math.sin(a),
          Math.cos(a) * RADIUS - lx * Math.sin(a) + lz * Math.cos(a),
        ];
        // Library: a stack of card backs, as tall as the library.
        const h = Math.max(0.05, Math.min(3, p.libraryCount * 0.025));
        const lib = new THREE.Mesh(new THREE.BoxGeometry(CW, h, CH), [edgeMat, edgeMat, new THREE.MeshStandardMaterial({ map: back }), edgeMat, edgeMat, edgeMat]);
        const [lx, lz] = local(AREA_W / 2 - CW / 2 - 0.2, 3.6);
        lib.position.set(lx, h / 2, lz);
        lib.rotation.y = a;
        lib.castShadow = true;
        lib.userData.pile = { player: p.id, zone: 'library' };
        pileGroup.add(lib);
        // Graveyard: its top card face up beside the library.
        const top = p.graveyard[p.graveyard.length - 1];
        const gh = Math.max(0.03, Math.min(1.5, p.graveyard.length * 0.02));
        const gy = new THREE.Mesh(
          new THREE.BoxGeometry(CW, gh, CH),
          [edgeMat, edgeMat, new THREE.MeshStandardMaterial({ map: top ? textureFor(top) : null, color: top ? 0xffffff : 0x3a3a3a, transparent: !top, opacity: top ? 1 : 0.4 }), edgeMat, edgeMat, edgeMat],
        );
        const [gx, gz] = local(AREA_W / 2 - CW / 2 - 0.2, -0.3);
        gy.position.set(gx, gh / 2, gz);
        gy.rotation.y = a;
        gy.userData.pile = { player: p.id, zone: 'graveyard' };
        pileGroup.add(gy);
      }
      dirty = true;
    }

    // --- picking -----------------------------------------------------------
    const ray = new THREE.Raycaster();
    const ptr = new THREE.Vector2();
    function pick(ev: PointerEvent | MouseEvent): THREE.Object3D | null {
      const r = renderer.domElement.getBoundingClientRect();
      ptr.set(((ev.clientX - r.left) / r.width) * 2 - 1, -((ev.clientY - r.top) / r.height) * 2 + 1);
      ray.setFromCamera(ptr, camera);
      const hits = ray.intersectObjects([...cardGroup.children, ...pileGroup.children], true);
      return hits.find((h) => h.object.userData.cardId !== undefined || h.object.userData.pile)?.object ?? null;
    }
    let downAt = { x: 0, y: 0, t: 0 };
    let press: ReturnType<typeof setTimeout> | null = null;
    let longPressed = false;
    function onDown(ev: PointerEvent) {
      downAt = { x: ev.clientX, y: ev.clientY, t: performance.now() };
      longPressed = false;
      if (ev.pointerType !== 'mouse') {
        press = setTimeout(() => {
          const o = pick(ev);
          const l = o ? live.get(o.userData.cardId) : null;
          if (l && !l.card.hidden) {
            longPressed = true;
            oninspect(l.card);
          }
        }, 500);
      }
    }
    function onUp(ev: PointerEvent) {
      if (press) clearTimeout(press);
      if (longPressed || ev.button !== 0) return;
      // A drag orbits the camera; only a short, still press is a click.
      if (Math.hypot(ev.clientX - downAt.x, ev.clientY - downAt.y) > 6) return;
      const o = pick(ev);
      if (!o) return;
      if (o.userData.pile) {
        const p = game.players.find((x) => x.id === o.userData.pile.player);
        if (p && o.userData.pile.zone === 'graveyard') onzone(`${p.name} · Graveyard`, p.graveyard);
        return;
      }
      const l = live.get(o.userData.cardId);
      if (l) oncard(l.card);
    }
    function onMove(ev: PointerEvent) {
      if (ev.buttons) return;
      const o = pick(ev);
      const l = o && o.userData.cardId !== undefined ? live.get(o.userData.cardId) ?? null : null;
      if (l !== hovered) {
        hovered = l;
        hoverName = l && !l.card.hidden ? (l.card.faceDown ? l.card.realName ?? 'Face-down card' : l.card.name ?? null) : null;
        renderer.domElement.style.cursor = l ? 'pointer' : 'grab';
        dirty = true;
      }
    }
    function onContext(ev: MouseEvent) {
      const o = pick(ev);
      const l = o ? live.get(o.userData.cardId) : null;
      if (l) {
        ev.preventDefault();
        oninspect(l.card);
      }
    }
    const el = renderer.domElement;
    el.addEventListener('pointerdown', onDown);
    el.addEventListener('pointerup', onUp);
    el.addEventListener('pointermove', onMove);
    el.addEventListener('contextmenu', onContext);
    el.style.cursor = 'grab';
    controls.addEventListener('change', () => (dirty = true));

    // --- size --------------------------------------------------------------
    const resize = () => {
      const w = canvasBox.clientWidth;
      const h = canvasBox.clientHeight;
      if (!w || !h) return;
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      // Narrow screens (phones held upright) need the camera further back.
      camera.fov = w / h < 0.9 ? 62 : 42;
      camera.updateProjectionMatrix();
      dirty = true;
    };
    const ro = new ResizeObserver(resize);
    ro.observe(canvasBox);
    resize();

    // --- overlays (plates and badges) ---------------------------------------
    const v = new THREE.Vector3();
    function project(x: number, y: number, z: number) {
      v.set(x, y, z).project(camera);
      const w = canvasBox.clientWidth;
      const h = canvasBox.clientHeight;
      return { x: (v.x * 0.5 + 0.5) * w, y: (-v.y * 0.5 + 0.5) * h, visible: v.z < 1 };
    }
    function overlays(g: TGame) {
      const angles = seatAngles(g.players);
      plates = g.players.map((p) => {
        const a = angles.get(p.id) ?? 0;
        // Opponents: the far edge of their area. You: beside your area, so
        // your plate isn't under the hand.
        const [lx, lz] = p.id === me?.id ? [-AREA_W / 2 - 2.6, -2] : [0, 7.4];
        const x = Math.sin(a) * RADIUS + lx * Math.cos(a) + lz * Math.sin(a);
        const z = Math.cos(a) * RADIUS - lx * Math.sin(a) + lz * Math.cos(a);
        const pt = project(x, 0, z);
        return { player: p, ...pt };
      });
      const out: Badge[] = [];
      for (const l of live.values()) {
        const c = l.card;
        const p = l.group.position;
        const at = (dx: number) => project(p.x + dx * Math.cos(l.group.rotation.y), p.y + 0.1, p.z - dx * Math.sin(l.group.rotation.y));
        if (c.power !== undefined && c.toughness !== undefined && isCreature(c)) {
          out.push({ id: c.id * 10, text: `${c.power}/${c.toughness}`, kind: 'pt', ...at(0) });
        }
        if (c.loyalty) out.push({ id: c.id * 10 + 1, text: `◈ ${c.loyalty}`, kind: 'pt', ...at(0) });
        const counters = Object.entries(c.counters ?? {}).filter(([k]) => k !== 'LOYALTY');
        if (counters.length) out.push({ id: c.id * 10 + 2, text: counters.map(([k, n]) => `${n} ${k.toLowerCase().replace(/_/g, ' ')}`).join(' · '), kind: 'counter', ...at(0) });
        if (c.damage) out.push({ id: c.id * 10 + 3, text: `−${c.damage}`, kind: 'dmg', ...at(0) });
      }
      badges = out;
    }

    // --- loop --------------------------------------------------------------
    let raf = 0;
    let lastGame: TGame | null = null;
    let overlayTick = 0;
    function frame() {
      raf = requestAnimationFrame(frame);
      controls.update();
      const g = game;
      if (g !== lastGame || needSync) {
        lastGame = g;
        needSync = false;
        sync(g);
      }
      let moving = false;
      for (const l of live.values()) {
        const lift = l === hovered ? 0.9 : 0;
        const t = l.target;
        const p = l.group.position;
        const k = 0.22;
        const nx = p.x + (t.x - p.x) * k;
        const ny = p.y + (t.y + lift - p.y) * k;
        const nz = p.z + (t.z - p.z) * k;
        let dr = t.rot - l.group.rotation.y;
        dr = Math.atan2(Math.sin(dr), Math.cos(dr));
        if (Math.abs(nx - p.x) + Math.abs(ny - p.y) + Math.abs(nz - p.z) + Math.abs(dr) > 0.0005) moving = true;
        p.set(nx, ny, nz);
        l.group.rotation.y += dr * k;
        const s = l === hovered ? 1.12 : 1;
        l.group.scale.setScalar(l.group.scale.x + (s - l.group.scale.x) * k);
      }
      if (moving || dirty) {
        renderer.render(scene, camera);
        // Overlays follow the camera; a few times a second is enough while
        // cards are still gliding.
        if (dirty || ++overlayTick % 3 === 0) overlays(g);
        dirty = false;
      }
    }
    frame();

    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
      controls.dispose();
      el.removeEventListener('pointerdown', onDown);
      el.removeEventListener('pointerup', onUp);
      el.removeEventListener('pointermove', onMove);
      el.removeEventListener('contextmenu', onContext);
      for (const t of texCache.values()) t.dispose();
      back.dispose();
      renderer.dispose();
      el.remove();
    };
  });

  // Highlights and images can change without the game object changing.
  $effect(() => {
    void selectable;
    void chosen;
    void actionable;
    void targets;
    void table.images;
    needSync = true;
  });
</script>

<div class="t3d" bind:this={host}>
  <div class="canvas" bind:this={canvasBox}></div>
  {#if failed}
    <p class="fail">{failed}</p>
  {/if}
  {#each plates as pl (pl.player.id)}
    {#if pl.visible}
      <div class="plate" class:active={game.active === pl.player.id} class:mine={pl.player.id === me?.id} class:lost={pl.player.lost} class:target={targets.has(pl.player.id)} class:priority={pl.player.priority} style:left="{pl.x}px" style:top="{pl.y}px">
        <button class="who" onclick={() => onplayer(pl.player.id)} title="Select {pl.player.name}">
          <span class="avatar">{pl.player.name.slice(0, 1).toUpperCase()}</span>
          <span class="nm">{pl.player.name}{#if pl.player.ai}<i>AI</i>{/if}</span>
          <span class="life">{pl.player.life}</span>
        </button>
        <span class="meta">
          {#if pl.player.poison}<span title="Poison">☠{pl.player.poison}</span>{/if}
          {#each pl.player.commanderDamage as d (d.from)}<span title="Commander damage from {d.name}">⚔{d.damage}</span>{/each}
          <span title="Hand">✋{pl.player.handCount}</span>
          <span title="Library">📚{pl.player.libraryCount}</span>
          <button class="z" onclick={() => onzone(`${pl.player.name} · Graveyard`, pl.player.graveyard)}>GY {pl.player.graveyard.length}</button>
          <button class="z" onclick={() => onzone(`${pl.player.name} · Exile`, pl.player.exile)}>Ex {pl.player.exile.length}</button>
        </span>
      </div>
    {/if}
  {/each}
  {#each badges as b (b.id)}
    {#if b.visible}
      <span class="badge3 {b.kind}" style:left="{b.x}px" style:top="{b.y}px">{b.text}</span>
    {/if}
  {/each}
  {#if hoverName}<div class="hover small">{hoverName} · right-click to read</div>{/if}
</div>

<style>
  .t3d {
    position: relative;
    width: 100%;
    height: 100%;
    min-height: 420px;
    overflow: hidden;
    border-radius: 14px;
    background: radial-gradient(ellipse at 50% 40%, #2a2420, #0e0b09 75%);
    --table-felt: #1f3a2e;
  }
  .canvas {
    position: absolute;
    inset: 0;
  }
  .canvas :global(canvas) {
    width: 100% !important;
    height: 100% !important;
    display: block;
    touch-action: none;
  }
  .fail {
    position: absolute;
    inset: 40% 10% auto;
    text-align: center;
  }
  .plate {
    position: absolute;
    transform: translate(-50%, -50%);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 2px;
    pointer-events: none;
    z-index: 2;
  }
  .plate > * {
    pointer-events: auto;
  }
  .who {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 10px 2px 2px;
    border-radius: 99px;
    border: 1px solid var(--line);
    background: color-mix(in srgb, var(--panel) 88%, black);
    color: inherit;
    cursor: pointer;
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.5);
  }
  .plate.active .who {
    border-color: var(--brass);
    box-shadow: 0 0 0 1px var(--brass), 0 4px 14px rgba(0, 0, 0, 0.5);
  }
  .plate.priority .avatar {
    box-shadow: 0 0 0 2px var(--ok);
  }
  .plate.target .who {
    border-color: #e8836b;
    box-shadow: 0 0 12px #e8836b;
  }
  .plate.lost {
    opacity: 0.45;
  }
  .avatar {
    width: 24px;
    height: 24px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--brass);
    color: var(--brass-ink);
    font-weight: 700;
    font-size: 0.8rem;
  }
  .nm {
    font-size: 0.82rem;
    max-width: 9rem;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .nm i {
    font-style: normal;
    font-size: 0.6rem;
    margin-left: 4px;
    padding: 0 4px;
    border-radius: 4px;
    background: var(--line);
  }
  .life {
    font-family: var(--display);
    font-size: 1.15rem;
    font-weight: 700;
    min-width: 1.6rem;
    text-align: center;
  }
  .meta {
    display: flex;
    gap: 6px;
    font-size: 0.7rem;
    padding: 1px 8px;
    border-radius: 99px;
    background: rgba(0, 0, 0, 0.55);
    color: #e9dfcf;
  }
  .z {
    background: none;
    border: 0;
    color: inherit;
    font: inherit;
    cursor: pointer;
    padding: 0;
    text-decoration: underline dotted;
  }
  .badge3 {
    position: absolute;
    transform: translate(-50%, -50%);
    pointer-events: none;
    font-size: 0.68rem;
    font-weight: 700;
    padding: 0 5px;
    border-radius: 6px;
    background: rgba(10, 8, 6, 0.82);
    color: #fff;
    white-space: nowrap;
    z-index: 1;
  }
  .badge3.pt {
    transform: translate(-50%, 70%);
  }
  .badge3.counter {
    transform: translate(-50%, -160%);
    background: rgba(40, 70, 120, 0.9);
  }
  .badge3.dmg {
    transform: translate(60%, 70%);
    background: rgba(160, 40, 30, 0.9);
  }
  .hover {
    position: absolute;
    left: 10px;
    bottom: 10px;
    padding: 3px 8px;
    border-radius: 6px;
    background: rgba(0, 0, 0, 0.6);
    color: #eee;
    pointer-events: none;
  }
</style>
