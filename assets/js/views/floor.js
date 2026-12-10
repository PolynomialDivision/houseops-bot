// One floor: the plan with its rooms, items and devices; the floor switcher (an elevator
// panel), zoom, layers. Rooms open their sheet (views/room.js).
import { h, icon, reducedMotion } from '../dom.js';
import { t, tn, kindEmoji, kindLabel } from '../i18n.js';
import { S, itemsOnFloor, devicesOnFloor, isOpen, floor as getFloor, plansOnFloor, planDue, room as getRoom, floorOf } from '../store.js';
import { PlanView } from '../plan.js';
import { shortName } from './house.js';

// what is shown, kept while the page is open (never stored)
const layers = { open: true, done: false, devices: true, kinds: null };

export function mount(main, ctx, params) {
  let floorId = params.id;
  let highlight = { room: params.room || null, item: params.item || null };
  const root = h('section', { class: 'floor-view' });
  const planHost = h('div', { class: 'floor-plan' });
  const title = h('h1', { class: 'floor-name' });
  const sub = h('p', { class: 'floor-sub' });
  const floorItems = h('div', { class: 'floor-chips' });
  const elevator = h('nav', { class: 'elevator', aria: { label: t('floor.switch') } });
  const layersBtn = h('button', { type: 'button', class: 'tool-btn', aria: { expanded: 'false', controls: 'layers-pop' } }, icon('layers'), h('span', { text: t('layers') }));
  const layersPop = h('div', { class: 'layers-pop', id: 'layers-pop', hidden: true });
  const banner = h('div', { class: 'pick-banner', hidden: true, attrs: { role: 'status' } });
  const zoom = h('div', { class: 'zoom-ctl', attrs: { role: 'group', 'aria-label': t('zoom') } },
    h('button', { type: 'button', class: 'icon-btn', aria: { label: t('zoom.in') }, on: { click: () => plan.zoomBy(1.4) } }, icon('plus')),
    h('button', { type: 'button', class: 'icon-btn', aria: { label: t('zoom.out') }, on: { click: () => plan.zoomBy(1 / 1.4) } }, icon('minus')),
    h('button', { type: 'button', class: 'icon-btn', aria: { label: t('zoom.fit') }, on: { click: () => plan.fit(true) } }, icon('fit')));
  root.append(planHost,
    h('div', { class: 'floor-top' },
      h('a', { class: 'tool-btn back', href: '#/', aria: { label: t('floor.back') } }, icon('left'), h('span', { class: 'wide-only', text: t('nav.house') })),
      h('div', { class: 'floor-title' }, title, sub),
      h('div', { class: 'floor-tools' }, layersBtn, layersPop)),
    elevator, zoom, floorItems, banner);
  main.append(root);

  // what covers the plan: the title bar, the elevator, the sheet
  const insets = () => {
    const wide = window.innerWidth >= 900;
    const r = { top: wide ? 76 : 66, left: wide ? 74 : 60 };
    const sheet = document.body.classList.contains('has-sheet') && document.querySelector('#sheet-root .sheet:not(.peek)');
    if (sheet) {
      if (wide) r.right = sheet.offsetWidth + 28;
      else { r.bottom = Math.min(sheet.offsetHeight, planHost.clientHeight * 0.62); r.left = 0; }
    }
    return r;
  };
  const itemRoom = (id) => {
    const it = S.items.find((x) => x.id === id) || S.recent.find((x) => x.id === id);
    return it && it.place && getRoom(it.place) ? it.place : null;
  };
  const plan = new PlanView(planHost, {
    floorId,
    insets,
    onRoom: (id) => ctx.go('/floor/' + encodeURIComponent(floorId) + '/room/' + encodeURIComponent(id)),
    onItem: (id) => ctx.go('/item/' + id),
    onDevice: (id) => ctx.go('/device/' + id),
  });

  layersBtn.addEventListener('click', () => {
    const show = layersPop.hidden;
    layersPop.hidden = !show;
    layersBtn.setAttribute('aria-expanded', String(show));
    if (show) renderLayers();
  });
  document.addEventListener('click', closeLayers, true);
  function closeLayers(e) {
    if (!layersPop.hidden && !layersPop.contains(e.target) && !layersBtn.contains(e.target)) {
      layersPop.hidden = true;
      layersBtn.setAttribute('aria-expanded', 'false');
    }
  }
  layersPop.addEventListener('keydown', (e) => { if (e.key === 'Escape') { layersPop.hidden = true; layersBtn.setAttribute('aria-expanded', 'false'); layersBtn.focus(); } });

  function renderLayers() {
    const check = (key, label, ic) => {
      const input = h('input', { type: 'checkbox', checked: layers[key], on: { change: () => { layers[key] = input.checked; draw(); } } });
      return h('label', { class: 'check' }, input, ic ? h('span', { class: 'check-ic', aria: { hidden: 'true' } }, ic) : null, h('span', { text: label }));
    };
    const kinds = (S.me.house.kinds || []);
    const kindChecks = kinds.map((k) => {
      const on = !layers.kinds || layers.kinds.has(k.key);
      const input = h('input', { type: 'checkbox', checked: on, on: { change: () => {
        if (!layers.kinds) layers.kinds = new Set(kinds.map((x) => x.key));
        if (input.checked) layers.kinds.add(k.key); else layers.kinds.delete(k.key);
        if (layers.kinds.size === kinds.length) layers.kinds = null;
        draw();
      } } });
      return h('label', { class: 'check' }, input, h('span', { class: 'check-ic', aria: { hidden: 'true' }, text: k.emoji }), h('span', { text: kindLabel(k.key) }));
    });
    layersPop.replaceChildren(
      h('fieldset', {}, h('legend', { text: t('layers.show') }),
        check('open', t('layers.open'), '●'), check('done', t('layers.done'), '✓'), check('devices', t('layers.devices'), '⚙️')),
      h('fieldset', {}, h('legend', { text: t('layers.kinds') }), kindChecks));
  }

  function visibleItems() {
    let list = [];
    if (layers.open) list = list.concat(S.items);
    if (layers.done) list = list.concat(S.recent);
    if (layers.kinds) list = list.filter((i) => layers.kinds.has(i.kind));
    return itemsOnFloor(floorId, list);
  }

  function draw() {
    const f = getFloor(floorId);
    title.textContent = f.name;
    const open = itemsOnFloor(floorId).filter(isOpen);
    const urgent = open.filter((i) => i.priority === 'urgent').length;
    const maint = plansOnFloor(floorId).filter(planDue).length;
    sub.textContent = [open.length ? tn('count.open', open.length) : t('floor.calm'), urgent ? tn('count.urgent', urgent) : null, maint ? t('floor.maintDue') : null].filter(Boolean).join(' · ');
    plan.setData({
      items: visibleItems(),
      devices: devicesOnFloor(floorId),
      showDevices: layers.devices,
      highlightRoom: highlight.room,
      highlightItem: highlight.item,
    });
    // items for the whole floor (no room): a chip above the plan
    const whole = visibleItems().filter((i) => i.place === floorId && isOpen(i));
    floorItems.replaceChildren(...whole.slice(0, 3).map((i) => h('a', { class: 'floor-chip tone-' + (i.priority === 'urgent' ? 'urgent' : 'neutral'), href: '#/item/' + i.id },
      h('span', { aria: { hidden: 'true' }, text: kindEmoji(i.kind) }), h('span', { text: i.title }), h('span', { class: 'muted', text: t('floor.whole') }))));
    renderElevator();
  }

  function renderElevator() {
    const floors = S.floors.slice().reverse();
    const idx = floors.findIndex((f) => f.id === floorId);
    const go = (f) => f && ctx.go('/floor/' + encodeURIComponent(f.id));
    elevator.replaceChildren(
      h('button', { type: 'button', class: 'elev-step', aria: { label: t('floor.up') }, disabled: idx <= 0, on: { click: () => go(floors[idx - 1]) } }, icon('up')),
      h('ol', {}, floors.map((f) => {
        const n = itemsOnFloor(f.id).length;
        const urgent = itemsOnFloor(f.id).some((i) => i.priority === 'urgent');
        return h('li', {}, h('a', {
          class: ['elev-floor', urgent && 'tone-urgent'], href: '#/floor/' + encodeURIComponent(f.id),
          aria: { current: f.id === floorId ? 'page' : null, label: f.name + (n ? ', ' + tn('count.open', n) : '') },
          title: f.name,
        }, h('span', { text: shortName(f) }), n ? h('span', { class: 'elev-dot', aria: { hidden: 'true' } }) : null));
      })),
      h('button', { type: 'button', class: 'elev-step', aria: { label: t('floor.down') }, disabled: idx >= floors.length - 1, on: { click: () => go(floors[idx + 1]) } }, icon('down')));
  }

  function onKey(e) {
    if (e.target.closest && e.target.closest('input, textarea, select, .sheet, dialog')) return;
    const floors = S.floors.slice().reverse();
    const idx = floors.findIndex((f) => f.id === floorId);
    if (e.key === 'PageUp' && idx > 0) { e.preventDefault(); ctx.go('/floor/' + encodeURIComponent(floors[idx - 1].id)); }
    if (e.key === 'PageDown' && idx < floors.length - 1) { e.preventDefault(); ctx.go('/floor/' + encodeURIComponent(floors[idx + 1].id)); }
  }
  document.addEventListener('keydown', onKey);

  function switchTo(id) {
    if (id === floorId) return;
    const floors = S.floors;
    const dir = floors.findIndex((f) => f.id === id) > floors.findIndex((f) => f.id === floorId) ? 'up' : 'down';
    floorId = id;
    if (!reducedMotion()) {
      root.classList.remove('slide-up', 'slide-down');
      void root.offsetWidth;
      root.classList.add('slide-' + dir);
    }
    plan.setFloor(id);
    draw();
  }

  draw();
  root.classList.add('arrive');
  const first = highlight.room || (highlight.item && itemRoom(highlight.item));
  if (first) requestAnimationFrame(() => plan.reveal(first, false));

  return {
    plan,
    floorId: () => floorId,
    update(p) {
      if (p.id && p.id !== floorId) switchTo(p.id);
      const room = p.room || null;
      if (room !== highlight.room || p.item) {
        highlight = { room, item: p.item || null };
        draw();
        if (room) setTimeout(() => plan.reveal(room, true), 40);
      }
    },
    highlight(hl) {
      highlight = { room: hl.room || null, item: hl.item || null };
      const room = hl.room || (hl.item && itemRoom(hl.item));
      const f = room && floorOf(room);
      if (f && f !== floorId) switchTo(f);
      draw();
      if (room) setTimeout(() => plan.reveal(room, true), 40);
      else if (!hl.item) setTimeout(() => plan.fit(true), 30);
    },
    onData: draw,
    /** Point at a spot in `roomId` (or anywhere): resolves {point, room} or null. */
    async pick(roomId) {
      banner.hidden = false;
      banner.replaceChildren(h('span', {}, icon('pin'), ' ', t('pick.hint')),
        h('button', { type: 'button', class: 'btn quiet small', text: t('cancel'), on: { click: () => plan.cancelPick() } }));
      if (roomId) plan.reveal(roomId, true);
      plan.stage.focus({ preventScroll: true });
      const r = await plan.pick(roomId);
      banner.hidden = true;
      if (r && r.point) plan.showPoint(r.point);
      return r;
    },
    clearPoint() { plan.showPoint(null); },
    destroy() {
      document.removeEventListener('keydown', onKey);
      document.removeEventListener('click', closeLayers, true);
      plan.destroy();
    },
  };
}
