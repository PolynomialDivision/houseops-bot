// A floor plan on screen: drawn by HousePlan (plan-core.js, the editor's renderer) without the
// editor's uncertainty styling, with focusable rooms, markers for items and devices, pan,
// wheel and pinch zoom, and a mode to point at a spot.
import { svgEl, reducedMotion } from './dom.js';
import { t, tn, kindEmoji, roomKindLabel, priorityLabel, deviceStateLabel } from './i18n.js';
import { S, tone, worstTone, isOverdue, isOpen, room as placeRoom } from './store.js';
import { roomName, deviceEmoji } from './ui.js';

const HP = () => window.HousePlan;
let seq = 0;

/** The SVG of a floor as an element (plain, no ids in labels). */
export function floorSVG(floorId, opts) {
  const H = HP();
  return H.renderFloorElement(S.model, floorId, Object.assign({
    plain: true, labelIds: false, hidePrivate: !S.me.admin, privateLabel: t('room.private'),
    kindLabel: roomKindLabel, idPrefix: 'pv' + (++seq) + '-',
  }, opts || {}));
}

/** The rooms of a floor with their outline points and label point. */
export function floorRooms(floorId) {
  const H = HP();
  const f = H.findFloor(S.model, floorId);
  if (!f) return [];
  return f.rooms.filter((r) => r.state !== 'removed').map((r) => {
    const p = H.roomPoints(f, r);
    if (!p || p.length < 3) return null;
    const lp = H.geom.labelPoint(p);
    return { id: r.id, r, p, label: lp.pt, radius: lp.r, box: H.geom.bbox(p) };
  }).filter(Boolean);
}

/**
 * The bounding box of every floor together (so stacked floors line up); with `skip(room)`, of
 * the rooms it keeps (the house view leaves a courtyard out).
 */
export function buildingBox(skip) {
  const H = HP();
  let b = null;
  (S.model.floors || []).forEach((f) => {
    f.rooms.forEach((r) => {
      if (r.state === 'removed' || (skip && skip(r))) return;
      const p = H.roomPoints(f, r);
      if (!p || p.length < 3) return;
      const fb = H.geom.bbox(p);
      b = b ? { minX: Math.min(b.minX, fb.minX), minY: Math.min(b.minY, fb.minY), maxX: Math.max(b.maxX, fb.maxX), maxY: Math.max(b.maxY, fb.maxY) } : Object.assign({}, fb);
    });
  });
  return b || { minX: 0, minY: 0, maxX: 10, maxY: 10 };
}

const PIN = 'M0 0C-3.6-7-12-11.5-12-20.5a12 12 0 1 1 24 0C12-11.5 3.6-7 0 0z';

export class PlanView {
  /**
   * opts: floorId, mini ({room, point, tone, emoji}: a still picture of one place),
   * onRoom(roomId), onItem(id), onDevice(id), insets() -> {right, bottom} (what covers the plan)
   */
  constructor(host, opts) {
    this.host = host;
    this.opts = opts || {};
    this.data = { items: [], devices: [], showDevices: true };
    this.view = { cx: 0, cy: 0, s: 40 };
    this.size = { w: 1, h: 1 };
    this.pointers = new Map();
    this.picking = null;
    this.stage = document.createElement('div');
    this.stage.className = 'plan-stage' + (this.opts.mini ? ' mini' : '');
    host.append(this.stage);
    if (!this.opts.mini) this.bindEvents();
    this.resizeObs = new ResizeObserver(() => this.measure());
    this.resizeObs.observe(this.stage);
    this.setFloor(this.opts.floorId);
  }

  destroy() {
    this.resizeObs.disconnect();
    if (this.picking) this.picking.resolve(null);
    this.stage.remove();
  }

  setFloor(floorId) {
    this.floorId = floorId;
    this.rooms = floorRooms(floorId);
    this.roomById = new Map(this.rooms.map((x) => [x.id, x]));
    const svg = floorSVG(floorId, { scaleBar: !this.opts.mini, background: false, className: 'plan-svg' });
    svg.setAttribute('preserveAspectRatio', 'xMidYMid meet');
    this.svg = svg;
    if (this.opts.mini) {
      svg.setAttribute('role', 'img');
      svg.setAttribute('aria-label', this.opts.mini.label || '');
      if (this.opts.mini.room) svg.querySelector('text.hp-label[data-room-id="' + CSS.escape(this.opts.mini.room) + '"]')?.classList.add('ho-hl-label');
    } else {
      svg.setAttribute('role', 'group');
      svg.setAttribute('aria-label', t('plan.label'));
      svg.querySelectorAll('g.hp-room').forEach((g) => {
        const id = g.getAttribute('data-room-id');
        const pr = placeRoom(id);
        if (!pr) { g.classList.add('ho-inert'); return; }
        g.setAttribute('tabindex', '0');
        g.setAttribute('role', 'button');
      });
    }
    this.layer = svgEl('g', { class: 'ho-layer' });
    svg.append(this.layer);
    this.stage.replaceChildren(svg);
    this.measure(true);
    this.fit(false);
    this.draw();
  }

  /** items: the items to show; devices: devices of the floor. */
  setData(data) {
    Object.assign(this.data, data);
    this.draw();
  }

  measure(silent) {
    const r = this.stage.getBoundingClientRect();
    const w = Math.max(1, r.width), h = Math.max(1, r.height);
    const changed = w !== this.size.w || h !== this.size.h;
    this.size = { w, h };
    if (changed && !silent) {
      if (this.opts.mini || !this.touched) this.fit(false); else this.apply();
    }
  }

  /** The box to show: the floor, or (mini) the room with some air. */
  targetBox() {
    if (this.opts.mini && this.opts.mini.room && this.roomById.get(this.opts.mini.room)) {
      const b = this.roomById.get(this.opts.mini.room).box;
      const pad = Math.max(1.6, Math.max(b.maxX - b.minX, b.maxY - b.minY) * 0.35);
      return { minX: b.minX - pad, minY: b.minY - pad, maxX: b.maxX + pad, maxY: b.maxY + pad };
    }
    const f = HP().findFloor(S.model, this.floorId);
    const b = (f && HP().floorBBox(f)) || { minX: 0, minY: 0, maxX: 10, maxY: 10 };
    return { minX: b.minX - 0.8, minY: b.minY - 0.8, maxX: b.maxX + 0.8, maxY: b.maxY + (this.opts.mini ? 0.8 : 1.6) };
  }

  fitScale() {
    const b = this.targetBox(), ins = this.insets();
    const w = Math.max(80, this.size.w - ins.right - ins.left), h = Math.max(80, this.size.h - ins.bottom - ins.top);
    return Math.min(w / (b.maxX - b.minX), h / (b.maxY - b.minY));
  }

  insets() {
    const i = (this.opts.insets && this.opts.insets()) || {};
    return { right: i.right || 0, bottom: i.bottom || 0, top: i.top || 0, left: i.left || 0 };
  }

  fit(animate) {
    const b = this.targetBox(), s = this.fitScale(), ins = this.insets();
    // the centre of the box at the centre of what is not covered
    const cx = (b.minX + b.maxX) / 2 + (ins.right - ins.left) / 2 / s;
    const cy = (b.minY + b.maxY) / 2 + (ins.bottom - ins.top) / 2 / s;
    this.touched = false;
    this.go({ cx, cy, s }, animate);
  }

  /** Brings a room into the uncovered part of the plan. */
  reveal(roomId, animate) {
    const x = this.roomById.get(roomId);
    if (!x) return;
    const ins = this.insets();
    let s = this.view.s;
    const bw = (x.box.maxX - x.box.minX) * s, bh = (x.box.maxY - x.box.minY) * s;
    const aw = this.size.w - ins.right - ins.left, ah = this.size.h - ins.bottom - ins.top;
    if (bw > aw * 0.9 || bh > ah * 0.9) s = Math.min(aw * 0.8 / (x.box.maxX - x.box.minX), ah * 0.8 / (x.box.maxY - x.box.minY));
    const mx = (x.box.minX + x.box.maxX) / 2, my = (x.box.minY + x.box.maxY) / 2;
    const cx = mx + (ins.right - ins.left) / 2 / s, cy = my + (ins.bottom - ins.top) / 2 / s;
    this.go({ cx, cy, s }, animate);
  }

  go(target, animate) {
    cancelAnimationFrame(this.anim);
    if (!animate || reducedMotion()) { this.view = target; this.apply(); return; }
    const from = Object.assign({}, this.view), t0 = performance.now(), dur = 260;
    const step = (now) => {
      const k = Math.min(1, (now - t0) / dur), e = 1 - Math.pow(1 - k, 3);
      this.view = { cx: from.cx + (target.cx - from.cx) * e, cy: from.cy + (target.cy - from.cy) * e, s: from.s * Math.pow(target.s / from.s, e) };
      this.apply();
      if (k < 1) this.anim = requestAnimationFrame(step);
    };
    this.anim = requestAnimationFrame(step);
  }

  apply() {
    const { cx, cy, s } = this.view, { w, h } = this.size;
    this.svg.setAttribute('viewBox', [cx - w / 2 / s, cy - h / 2 / s, w / s, h / s].map((n) => Math.round(n * 1e4) / 1e4).join(' '));
    this.stage.style.setProperty('--zoom', String(s));
    this.placeMarkers();
    clearTimeout(this.reclusterTimer);
    this.reclusterTimer = setTimeout(() => { if (this.clusterKey() !== this.lastClusterKey) this.draw(); }, 120);
  }

  zoomBy(f, at) {
    const { w, h } = this.size;
    const p = at || [w / 2, h / 2];
    const before = this.toModel(p);
    const min = this.fitScale() * 0.6, max = Math.max(this.fitScale() * 10, 160);
    const s = Math.min(max, Math.max(min, this.view.s * f));
    this.view = { s, cx: before[0] - (p[0] - w / 2) / s, cy: before[1] - (p[1] - h / 2) / s };
    this.touched = true;
    this.apply();
  }

  panBy(dx, dy) {
    this.view = { s: this.view.s, cx: this.view.cx - dx / this.view.s, cy: this.view.cy - dy / this.view.s };
    this.touched = true;
    this.apply();
  }

  toModel(p) {
    const { cx, cy, s } = this.view, { w, h } = this.size;
    return [cx + (p[0] - w / 2) / s, cy + (p[1] - h / 2) / s];
  }

  roomAt(pt) {
    const H = HP();
    const x = this.rooms.find((r) => H.geom.pointInPolygon(pt, r.p));
    return x ? x.id : null;
  }

  // ── markers ───────────────────────────────────────────────────────────────

  /** Which rooms show a cluster at this zoom (re-drawn when it changes). */
  clusterKey() {
    const s = this.view.s;
    return Array.from(this.countByRoom || []).filter(([id, n]) => {
      const x = this.roomById.get(id);
      return x && n >= 3 && (x.box.maxX - x.box.minX) * s < 260;
    }).map(([id]) => id).join(',');
  }

  draw() {
    if (!this.layer) return;
    const layer = this.layer;
    layer.replaceChildren();
    this.markers = [];
    const mini = this.opts.mini;
    if (mini) {
      const x = mini.room && this.roomById.get(mini.room);
      const at = mini.point || (x && x.label);
      if (x) this.svg.querySelector('[data-room-id="' + CSS.escape(mini.room) + '"]')?.classList.add('ho-hl');
      // without an exact point the pin stands just above the room's label, not on it
      if (at) this.addPin(at, mini.point ? [0, 0] : [0, -14], { tone: mini.tone || 'neutral', emoji: mini.emoji || '📍', label: '' });
      this.placeMarkers();
      return;
    }
    const items = this.data.items.filter((i) => i.place && (this.roomById.has(i.place)));
    // room states
    const byRoom = new Map();
    items.forEach((i) => { if (!byRoom.has(i.place)) byRoom.set(i.place, []); byRoom.get(i.place).push(i); });
    this.countByRoom = new Map(Array.from(byRoom, ([k, v]) => [k, v.length]));
    this.svg.querySelectorAll('g.hp-room').forEach((g) => {
      const id = g.getAttribute('data-room-id');
      const list = (byRoom.get(id) || []).filter(isOpen);
      g.classList.remove('ho-has', 'tone-urgent', 'tone-attention', 'tone-neutral', 'ho-hl');
      if (list.length) g.classList.add('ho-has', 'tone-' + worstTone(list));
      if (this.data.highlightRoom === id) g.classList.add('ho-hl');
      const pr = placeRoom(id);
      if (pr && g.getAttribute('tabindex') === '0') {
        const parts = [roomName(pr)];
        if (list.length) parts.push(tn('count.open', list.length));
        const urgent = list.filter((i) => i.priority === 'urgent').length;
        if (urgent) parts.push(tn('count.urgent', urgent));
        g.setAttribute('aria-label', parts.join(', '));
      }
    });
    const clustered = new Set(this.clusterKey().split(',').filter(Boolean));
    this.lastClusterKey = this.clusterKey();
    // items
    const loose = new Map();
    byRoom.forEach((list, roomId) => {
      const x = this.roomById.get(roomId);
      if (clustered.has(roomId)) {
        this.addCluster(x.label, roomId, list);
        return;
      }
      list.slice().sort((a, b) => (tone(b) === 'urgent') - (tone(a) === 'urgent')).forEach((i) => {
        if (i.point) this.addItemPin(i.point, [0, 0], i);
        else {
          if (!loose.has(roomId)) loose.set(roomId, []);
          loose.get(roomId).push(i);
        }
      });
    });
    loose.forEach((list, roomId) => {
      const x = this.roomById.get(roomId);
      const n = list.length;
      list.forEach((i, k) => this.addItemPin(x.label, [(k - (n - 1) / 2) * 27, -14], i));
    });
    // devices
    if (this.data.showDevices) {
      const perRoom = new Map(), total = new Map();
      this.data.devices.forEach((d) => { if (!d.point) total.set(d.place, (total.get(d.place) || 0) + 1); });
      this.data.devices.forEach((d) => {
        const x = d.place && this.roomById.get(d.place);
        if (!x && !d.point) return;
        const k = perRoom.get(d.place) || 0;
        if (!d.point) perRoom.set(d.place, k + 1);
        const n = total.get(d.place) || 1;
        this.addDevice(d.point || x.label, d.point ? [0, 0] : [(k - (n - 1) / 2) * 24, 22], d);
      });
    }
    if (this.pickedPoint) this.addPin(this.pickedPoint, [0, 0], { tone: 'pick', emoji: '📍', label: '' });
    this.placeMarkers();
  }

  addPin(at, offset, o) {
    const g = svgEl('g', { class: 'ho-pin tone-' + o.tone + (o.overdue ? ' overdue' : '') + (o.done ? ' done' : '') });
    if (o.tone === 'urgent' && !o.done) g.append(svgEl('circle', { class: 'ho-pulse', cx: 0, cy: -20.5, r: 12 }));
    g.append(svgEl('path', { class: 'ho-pin-shape', d: PIN }));
    const txt = svgEl('text', { class: 'ho-pin-emoji', x: 0, y: -15.6, 'font-size': 13 });
    txt.textContent = o.emoji;
    g.append(txt);
    if (o.badge) {
      g.append(svgEl('circle', { class: 'ho-badge', cx: 10, cy: -30, r: 6.5 }));
      const b = svgEl('text', { class: 'ho-badge-text', x: 10, y: -26.6, 'font-size': 9.5 });
      b.textContent = o.badge;
      g.append(b);
    }
    return this.addMarker(g, at, offset, o);
  }

  addItemPin(at, offset, i) {
    const tn_ = tone(i);
    const label = '#' + i.id + ' ' + i.title + ' · ' + [tn_ === 'done' ? t('status.' + i.status) : null, i.priority !== 'normal' ? priorityLabel(i.priority) : null, isOverdue(i) ? t('due.overdueShort') : null].filter(Boolean).join(', ');
    const g = this.addPin(at, offset, {
      tone: tn_, emoji: kindEmoji(i.kind), done: !isOpen(i), overdue: isOverdue(i), label,
      badge: !isOpen(i) ? '✓' : i.priority === 'urgent' ? '!' : isOverdue(i) ? '⏱' : null,
      mk: { item: i.id },
    });
    if (this.data.highlightItem === i.id) g.classList.add('ho-hl');
  }

  addCluster(at, roomId, list) {
    const g = svgEl('g', { class: 'ho-cluster tone-' + worstTone(list) });
    g.append(svgEl('circle', { class: 'ho-cluster-back', cx: 4, cy: -14, r: 15 }));
    g.append(svgEl('circle', { class: 'ho-cluster-shape', cx: 0, cy: -18, r: 15 }));
    const txt = svgEl('text', { class: 'ho-cluster-text', x: 0, y: -13.5, 'font-size': 13 });
    txt.textContent = String(list.length);
    g.append(txt);
    const pr = placeRoom(roomId);
    this.addMarker(g, at, [0, -10], { label: (pr ? roomName(pr) + ': ' : '') + tn('count.items', list.length), mk: { room: roomId } });
  }

  addDevice(at, offset, d) {
    const g = svgEl('g', { class: 'ho-device state-' + d.state });
    g.append(svgEl('rect', { class: 'ho-device-shape', x: -10, y: -10, width: 20, height: 20, rx: 5 }));
    const txt = svgEl('text', { class: 'ho-device-emoji', x: 0, y: 4.3, 'font-size': 11.5 });
    txt.textContent = deviceEmoji(d.kind);
    g.append(txt);
    if (d.state !== 'ok') {
      g.append(svgEl('circle', { class: 'ho-badge', cx: 9, cy: -9, r: 5.5 }));
      const b = svgEl('text', { class: 'ho-badge-text', x: 9, y: -6, 'font-size': 8.5 });
      b.textContent = '!';
      g.append(b);
    }
    this.addMarker(g, at, offset, { label: d.name + ' · ' + deviceStateLabel(d.state), mk: { device: d.id } });
  }

  addMarker(g, at, offset, o) {
    const wrap = svgEl('g', { class: 'ho-mk' });
    wrap.append(g);
    if (o.mk && !this.opts.mini) {
      wrap.setAttribute('tabindex', '0');
      wrap.setAttribute('role', 'button');
      wrap.setAttribute('aria-label', o.label);
      const tip = svgEl('title');
      tip.textContent = o.label;
      wrap.append(tip);
      Object.entries(o.mk).forEach(([k, v]) => wrap.setAttribute('data-mk-' + k, String(v)));
    }
    this.layer.append(wrap);
    this.markers.push({ el: wrap, at, offset });
    return g;
  }

  placeMarkers() {
    const k = 1 / this.view.s;
    const r = (n) => Math.round(n * 1e4) / 1e4;
    (this.markers || []).forEach((m) => {
      m.el.setAttribute('transform', 'translate(' + r(m.at[0]) + ' ' + r(m.at[1]) + ') scale(' + r(k) + ') translate(' + m.offset[0] + ' ' + m.offset[1] + ')');
    });
  }

  // ── pointing at a spot ────────────────────────────────────────────────────

  /** Resolves with {point, room} on the next tap on a room, null when cancelled. */
  pick(roomId) {
    if (this.picking) this.picking.resolve(null);
    this.stage.classList.add('picking');
    return new Promise((resolve) => {
      this.picking = {
        room: roomId,
        resolve: (v) => {
          this.picking = null;
          this.stage.classList.remove('picking');
          resolve(v);
        },
      };
    });
  }
  cancelPick() { if (this.picking) this.picking.resolve(null); }
  showPoint(pt) { this.pickedPoint = pt; this.draw(); }

  // ── input ─────────────────────────────────────────────────────────────────

  bindEvents() {
    const st = this.stage;
    st.tabIndex = 0;
    st.setAttribute('aria-roledescription', t('plan.role'));
    st.setAttribute('aria-label', t('plan.keys'));
    st.addEventListener('wheel', (e) => {
      e.preventDefault();
      const r = st.getBoundingClientRect();
      const d = e.deltaMode === 1 ? e.deltaY * 16 : e.deltaY;
      this.zoomBy(Math.exp(-d * (e.ctrlKey ? 0.01 : 0.0022)), [e.clientX - r.left, e.clientY - r.top]);
    }, { passive: false });
    st.addEventListener('pointerdown', (e) => {
      if (e.button !== 0 && e.pointerType === 'mouse') return;
      this.pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (this.pointers.size === 1) this.gesture = { x: e.clientX, y: e.clientY, moved: false };
      else this.gesture = Object.assign(this.gesture || {}, { moved: true, pinch: this.pinchState() });
    });
    st.addEventListener('pointermove', (e) => {
      if (!this.pointers.has(e.pointerId)) return;
      const prev = this.pointers.get(e.pointerId);
      this.pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });
      const g = this.gesture;
      if (!g) return;
      if (this.pointers.size >= 2) {
        const now = this.pinchState();
        if (g.pinch && now) {
          const r = st.getBoundingClientRect();
          this.zoomBy(now.d / g.pinch.d, [now.x - r.left, now.y - r.top]);
          this.panBy(now.x - g.pinch.x, now.y - g.pinch.y);
        }
        g.pinch = now;
        return;
      }
      if (!g.moved && Math.hypot(e.clientX - g.x, e.clientY - g.y) > 6) {
        g.moved = true;
        st.setPointerCapture(e.pointerId);
        st.classList.add('panning');
      }
      if (g.moved) this.panBy(e.clientX - prev.x, e.clientY - prev.y);
    });
    const up = (e) => {
      this.pointers.delete(e.pointerId);
      if (this.pointers.size === 0) {
        st.classList.remove('panning');
        if (this.gesture) this.lastMoved = this.gesture.moved;
        this.gesture = null;
      } else if (this.gesture) this.gesture.pinch = this.pinchState();
    };
    st.addEventListener('pointerup', up);
    st.addEventListener('pointercancel', up);
    st.addEventListener('click', (e) => {
      if (this.lastMoved) { this.lastMoved = false; return; }
      if (this.picking) {
        const r = st.getBoundingClientRect();
        const pt = this.toModel([e.clientX - r.left, e.clientY - r.top]);
        const roomId = this.roomAt(pt);
        if (roomId && placeRoom(roomId)) this.picking.resolve({ point: [Math.round(pt[0] * 100) / 100, Math.round(pt[1] * 100) / 100], room: roomId });
        return;
      }
      this.activate(e.target);
    });
    st.addEventListener('keydown', (e) => {
      if ((e.key === 'Enter' || e.key === ' ') && e.target !== st) {
        e.preventDefault();
        if (this.picking) {
          const id = e.target.closest && e.target.closest('g.hp-room')?.getAttribute('data-room-id');
          const x = id && this.roomById.get(id);
          if (x && placeRoom(id)) this.picking.resolve({ point: null, room: id });
          return;
        }
        this.activate(e.target);
        return;
      }
      if (e.key === 'Escape' && this.picking) { e.preventDefault(); e.stopPropagation(); this.picking.resolve(null); return; }
      if (e.target !== st) return;
      const step = 60;
      const keys = { ArrowLeft: [step, 0], ArrowRight: [-step, 0], ArrowUp: [0, step], ArrowDown: [0, -step] };
      if (keys[e.key]) { e.preventDefault(); this.panBy(keys[e.key][0], keys[e.key][1]); }
      else if (e.key === '+' || e.key === '=') { e.preventDefault(); this.zoomBy(1.3); }
      else if (e.key === '-' || e.key === '_') { e.preventDefault(); this.zoomBy(1 / 1.3); }
      else if (e.key === '0') { e.preventDefault(); this.fit(true); }
    });
  }

  activate(target) {
    const mk = target.closest && target.closest('.ho-mk');
    if (mk) {
      if (mk.hasAttribute('data-mk-item')) return this.opts.onItem && this.opts.onItem(Number(mk.getAttribute('data-mk-item')));
      if (mk.hasAttribute('data-mk-device')) return this.opts.onDevice && this.opts.onDevice(Number(mk.getAttribute('data-mk-device')));
      if (mk.hasAttribute('data-mk-room')) return this.opts.onRoom && this.opts.onRoom(mk.getAttribute('data-mk-room'));
    }
    const g = target.closest && target.closest('g.hp-room');
    if (g && g.getAttribute('tabindex') === '0') this.opts.onRoom && this.opts.onRoom(g.getAttribute('data-room-id'));
  }

  pinchState() {
    const ps = Array.from(this.pointers.values());
    if (ps.length < 2) return null;
    return { d: Math.max(1, Math.hypot(ps[0].x - ps[1].x, ps[0].y - ps[1].y)), x: (ps[0].x + ps[1].x) / 2, y: (ps[0].y + ps[1].y) / 2 };
  }
}
