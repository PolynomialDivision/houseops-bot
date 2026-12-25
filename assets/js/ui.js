// Shared pieces: the sheet (bottom sheet on phones, side panel on wide screens), toasts,
// small modal pickers, item cards, badges, the timeline of events, skeletons, empty states.
import { h, icon, focusFirst, avatar, reducedMotion } from './dom.js';
import { t, tn, kindEmoji, kindLabel, statusLabel, priorityLabel, dueText, ago, fmtDay, deviceStateLabel, errorLabel, fmtTime } from './i18n.js';
import { S, tone, isOpen, isOverdue, isMine } from './store.js';

// ── toasts ──────────────────────────────────────────────────────────────────

export function toast(message, opts) {
  opts = opts || {};
  const host = document.getElementById('toasts');
  const node = h('div', { class: ['toast', opts.tone && 'tone-' + opts.tone], attrs: { role: opts.tone === 'bad' ? 'alert' : 'status' } },
    opts.tone === 'bad' ? icon('alert') : opts.tone === 'ok' ? icon('check') : null,
    h('span', { text: message }),
    opts.action ? h('button', { type: 'button', class: 'toast-action', text: opts.action.label, on: { click: () => { opts.action.fn(); dismiss(); } } }) : null);
  host.append(node);
  requestAnimationFrame(() => node.classList.add('in'));
  let gone = false;
  function dismiss() {
    if (gone) return;
    gone = true;
    node.classList.remove('in');
    setTimeout(() => node.remove(), reducedMotion() ? 0 : 220);
  }
  setTimeout(dismiss, opts.ms || (opts.tone === 'bad' ? 6000 : 3500));
  return dismiss;
}

/** An API error in the page's language: by its code, else what the server says (English). */
export function errorText(e) {
  if (!e) return t('err.generic');
  if (e.status === 0) return t('err.offline');
  if (e.status === 401) return t('err.signin');
  if (e.code && errorLabel(e.code)) return errorLabel(e.code);
  if (e.status === 403) return e.message && !/^Forbidden$/.test(e.message) ? e.message : t('err.forbidden');
  if (e.status === 413) return t('err.too_large');
  if (e.status >= 500) return t('err.generic');
  return e.message || t('err.generic');
}
export const fail = (e) => { console.error(e); toast(errorText(e), { tone: 'bad' }); };

// ── the sheet ───────────────────────────────────────────────────────────────

let sheet = null;
/**
 * Shows `build(body)` in the sheet under `key` (the same key again: rebuilt in place, keeping
 * the scroll). `onClose` is asked to close it (the router goes back to the view beneath).
 */
export function showSheet(key, label, build, onClose) {
  const root = document.getElementById('sheet-root');
  const fresh = !sheet || sheet.key !== key;
  if (!sheet) {
    const backdrop = h('div', { class: 'sheet-backdrop', on: { click: () => sheet && sheet.onClose() } });
    const title = h('h2', { class: 'sr-only', id: 'sheet-title' });
    const body = h('div', { class: 'sheet-body' });
    const closeBtn = h('button', { type: 'button', class: 'icon-btn sheet-close', aria: { label: t('close') }, on: { click: () => sheet && sheet.onClose() } }, icon('close'));
    const grip = h('div', { class: 'sheet-grip', aria: { hidden: 'true' } });
    const panel = h('section', { class: 'sheet', attrs: { role: 'dialog', 'aria-modal': 'false', 'aria-labelledby': 'sheet-title' } }, grip, closeBtn, title, body);
    panel.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !e.defaultPrevented) { e.preventDefault(); sheet && sheet.onClose(); } });
    dragToClose(panel, grip);
    root.replaceChildren(backdrop, panel);
    sheet = { panel, body, title, backdrop, opener: document.activeElement };
    document.body.classList.add('has-sheet');
    requestAnimationFrame(() => requestAnimationFrame(() => root.classList.add('open')));
  }
  sheet.key = key;
  sheet.onClose = onClose;
  sheet.title.textContent = label;
  const scroll = fresh ? 0 : sheet.body.scrollTop;
  const content = h('div', { class: 'sheet-content' });
  build(content);
  sheet.body.replaceChildren(content);
  sheet.body.scrollTop = scroll;
  sheet.panel.classList.remove('peek');
  if (fresh) focusFirst(content);
  return sheet;
}

export function hideSheet() {
  if (!sheet) return;
  const root = document.getElementById('sheet-root');
  const opener = sheet.opener;
  sheet = null;
  root.classList.remove('open');
  document.body.classList.remove('has-sheet');
  setTimeout(() => { if (!sheet) root.replaceChildren(); }, reducedMotion() ? 0 : 260);
  if (opener && document.contains(opener) && opener.focus) opener.focus({ preventScroll: true });
}
export const sheetKey = () => (sheet ? sheet.key : null);
/** Shrinks the sheet to a bar (while the plan is used to point at a spot). */
export function peekSheet(on) {
  if (!sheet) return;
  sheet.panel.classList.toggle('peek', !!on);
  document.getElementById('sheet-root').classList.toggle('peeking', !!on);
}

function dragToClose(panel, grip) {
  let start = null;
  grip.addEventListener('pointerdown', (e) => { start = { y: e.clientY, id: e.pointerId }; grip.setPointerCapture(e.pointerId); panel.classList.add('dragging'); });
  grip.addEventListener('pointermove', (e) => {
    if (!start) return;
    panel.style.setProperty('--drag', Math.max(0, e.clientY - start.y) + 'px');
  });
  const end = (e) => {
    if (!start) return;
    const dy = e.clientY - start.y;
    start = null;
    panel.classList.remove('dragging');
    panel.style.removeProperty('--drag');
    if (dy > 90 && sheet) sheet.onClose();
  };
  grip.addEventListener('pointerup', end);
  grip.addEventListener('pointercancel', end);
}

// ── modal pickers ───────────────────────────────────────────────────────────

/**
 * A small modal form. build(form) adds fields; returns a promise of collect(form) on submit,
 * null on cancel.
 */
export function ask({ title, build, collect, submit, danger }) {
  return new Promise((resolve) => {
    const form = h('form', { class: 'ask', method: 'dialog' });
    const dlg = h('dialog', { class: 'ask-dialog', aria: { labelledby: 'ask-title' } }, form);
    form.append(h('h2', { id: 'ask-title', text: title }));
    const fields = h('div', { class: 'ask-fields' });
    form.append(fields);
    build(fields, form);
    const cancel = h('button', { type: 'button', class: 'btn quiet', text: t('cancel'), on: { click: () => { dlg.close(); } } });
    const ok = h('button', { type: 'submit', class: ['btn', danger && 'danger'], text: submit || t('save') });
    form.append(h('div', { class: 'ask-actions' }, cancel, ok));
    let result = null;
    form.addEventListener('submit', (e) => {
      e.preventDefault();
      const v = collect ? collect(form) : true;
      if (v === undefined) return;
      result = v;
      dlg.close();
    });
    dlg.addEventListener('close', () => { dlg.remove(); resolve(result); });
    document.body.append(dlg);
    dlg.showModal();
    focusFirst(fields);
  });
}

export const confirmDanger = (title, text, label) => ask({
  title, danger: true, submit: label,
  build: (f) => f.append(h('p', { class: 'muted', text })),
  collect: () => true,
});

export function field(label, input, help) {
  const id = input.id || ('f' + Math.random().toString(36).slice(2, 8));
  input.id = id;
  return h('div', { class: 'field' }, h('label', { attrs: { for: id }, text: label }), input, help ? h('small', { text: help }) : null);
}

/** Choice chips as a radio group: options [{value, label, emoji?}] */
export function chips(name, options, value, onChange, opts) {
  opts = opts || {};
  const group = h('div', { class: ['chips', opts.class], attrs: { role: 'radiogroup', 'aria-label': opts.label || name } });
  options.forEach((o) => {
    const id = name + '-' + o.value;
    const input = h('input', { type: 'radio', name, id, value: o.value, checked: o.value === value, class: 'sr-only' });
    input.addEventListener('change', () => onChange && onChange(o.value));
    group.append(input, h('label', { attrs: { for: id }, class: ['chip', o.tone && 'tone-' + o.tone] }, o.emoji ? h('span', { class: 'chip-emoji', aria: { hidden: 'true' }, text: o.emoji }) : null, o.label));
  });
  return group;
}
export const chipValue = (root, name) => { const c = root.querySelector('input[name="' + name + '"]:checked'); return c ? c.value : null; };

export function select(options, value, attrs) {
  const s = h('select', attrs || {});
  options.forEach((o) => {
    if (o.group) {
      const g = h('optgroup', { label: o.group });
      o.options.forEach((x) => g.append(h('option', { value: x.value, text: x.label, selected: x.value === value })));
      s.append(g);
    } else s.append(h('option', { value: o.value, text: o.label, selected: o.value === value }));
  });
  return s;
}

/** Room choices grouped by floor, for selects. */
export function roomOptions(includeFloors) {
  return S.floors.slice().reverse().map((f) => ({
    group: f.name,
    options: (includeFloors ? [{ value: f.id, label: t('place.wholeFloor', { floor: f.name }) }] : [])
      .concat(S.rooms.filter((r) => r.floor === f.id).map((r) => ({ value: r.id, label: roomName(r) }))),
  }));
}
/** "1.03 Kitchen", "2.04" (a number without a name), "Hall" (neither: the kind), "1.02 Private room". */
export const roomName = (r) => [r.number, r.name || (r.private ? t('room.private') : r.number ? '' : t('rkind.' + (r.kind || 'room')))].filter(Boolean).join(' ');

// ── badges, cards ───────────────────────────────────────────────────────────

const STATUS_ICON = { open: 'clock', in_progress: 'hand', done: 'check', closed: 'close' };
export function statusBadge(item) {
  return h('span', { class: 'badge status-' + item.status }, icon(STATUS_ICON[item.status] || 'clock'), statusLabel(item.status));
}
export function priorityBadge(p) {
  if (p === 'normal') return null;
  return h('span', { class: 'badge prio-' + p }, p === 'urgent' ? icon('alert') : null, priorityLabel(p));
}
export function dueBadge(item) {
  if (!item.due || !isOpen(item)) return null;
  return h('span', { class: ['badge', 'due', isOverdue(item) && 'overdue'] }, icon('calendar'), dueText(item.due));
}

export function kindTile(item, cls) {
  return h('span', { class: ['kind-tile', 'tone-' + tone(item), cls], aria: { hidden: 'true' }, text: kindEmoji(item.kind) });
}

export function whoHasIt(item) {
  if (!isOpen(item)) {
    return item.closed_by_name ? t(item.status === 'done' ? 'who.doneBy' : 'who.closedBy', { name: item.closed_by_name }) : statusLabel(item.status);
  }
  if (item.assignee) return isMine(item) ? t('who.you') : t('who.has', { name: item.assignee_name || item.assignee });
  if (item.group) return t('who.group', { group: item.group });
  return t('who.nobody');
}

/** An item as a card (a link to it). */
export function itemCard(item, opts) {
  opts = opts || {};
  const meta = [];
  if (!opts.noPlace && (item.place_label || item.place_text)) meta.push(h('span', { class: 'meta-place' }, icon('pin'), item.place_label || item.place_text));
  if (item.device_name) meta.push(h('span', {}, icon('device'), item.device_name));
  meta.push(h('span', { class: ['meta-who', isMine(item) && 'mine'] }, whoHasIt(item)));
  if (!isOpen(item) && item.closed_at) meta.push(h('span', { text: ago(item.closed_at) }));
  const side = h('span', { class: 'ic-side' }, priorityBadge(item.priority), dueBadge(item), opts.status || !isOpen(item) || item.status === 'in_progress' ? statusBadge(item) : null);
  return h('a', { class: ['item-card', 'tone-' + tone(item), opts.compact && 'compact'], href: '#/item/' + item.id, data: { item: item.id } },
    kindTile(item),
    h('span', { class: 'ic-main' },
      h('span', { class: 'ic-title' }, h('span', { class: 'ic-id', text: '#' + item.id }), ' ', item.title),
      h('span', { class: 'ic-meta' }, meta)),
    side);
}

export function skeletonCards(n) {
  return h('div', { class: 'cards', aria: { busy: 'true' } }, Array.from({ length: n || 4 }, () =>
    h('div', { class: 'item-card skeleton' }, h('span', { class: 'kind-tile' }), h('span', { class: 'ic-main' }, h('span', { class: 'sk-line w70' }), h('span', { class: 'sk-line w40' })))));
}

export function emptyState(title, text, action) {
  return h('div', { class: 'empty' },
    h('div', { class: 'empty-art', aria: { hidden: 'true' } }, emptyArt()),
    h('p', { class: 'empty-title', text: title }),
    text ? h('p', { class: 'empty-text', text }) : null,
    action || null);
}
function emptyArt() {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  s.setAttribute('viewBox', '0 0 120 80');
  s.innerHTML = '<path class="ea-ground" d="M8 70h104"/><path class="ea-house" d="M30 70V38l30-22 30 22v32M48 70V52h24v18"/>' +
    '<path class="ea-leaf" d="M96 70c0-12 6-18 12-20-1 9-5 16-12 20zM96 70c-2-9-7-13-12-14 1 7 5 12 12 14"/><circle class="ea-sun" cx="22" cy="20" r="6"/>';
  return s;
}

export function sectionTitle(text, extra) {
  return h('div', { class: 'section-head' }, h('h3', { text }), extra || null);
}

// ── timeline ────────────────────────────────────────────────────────────────

const EVENT_ICON = {
  created: 'sparkle', comment: 'send', status: 'check', priority: 'alert', kind: 'list', due: 'calendar', group: 'people',
  title: 'edit', description: 'edit', place: 'pin', device: 'device', assigned: 'hand', unassigned: 'undo', photo: 'image',
  photo_removed: 'image', deleted: 'trash', device_added: 'device', device_edited: 'device', device_retired: 'device',
  device_state: 'device', plan_added: 'wrench', plan_edited: 'wrench', plan_removed: 'wrench', maintenance_done: 'check',
  maintenance_skipped: 'right',
};

/** What happened, as a sentence. */
export function eventText(e) {
  const who = e.actor_name || e.actor;
  const v = e.value, label = e.value_label || v;
  switch (e.type) {
    case 'created': return t('ev.created', { who, title: e.text || '' });
    case 'status': return t('ev.status.' + v, { who });
    case 'priority': return t('ev.priority', { who, value: priorityLabel(v) });
    case 'kind': return t('ev.kind', { who, value: kindLabel(v) });
    case 'due': return v ? t('ev.due', { who, value: fmtDay(v) }) : t('ev.dueCleared', { who });
    case 'group': return v ? t('ev.group', { who, value: v }) : t('ev.groupCleared', { who });
    case 'title': return t('ev.title', { who, value: e.text || '' });
    case 'description': return t('ev.description', { who });
    case 'place': return v || e.text ? t('ev.place', { who, value: e.place_label || e.text || v }) : t('ev.placeCleared', { who });
    case 'device': return v ? t('ev.device', { who, value: label }) : t('ev.deviceCleared', { who });
    case 'assigned': return v === e.actor ? t('ev.took', { who }) : t('ev.assigned', { who, value: label });
    case 'unassigned': return v === e.actor ? t('ev.released', { who }) : t('ev.unassigned', { who, value: label });
    case 'photo': return t('ev.photo', { who });
    case 'photo_removed': return t('ev.photoRemoved', { who });
    case 'deleted': return t('ev.deleted', { who });
    case 'device_added': case 'device_edited': case 'device_retired':
    case 'plan_added': case 'plan_edited': case 'plan_removed':
      return t('ev.' + e.type, { who, value: e.text || '' });
    case 'device_state': return t('ev.device_state', { who, value: deviceStateLabel(v) });
    case 'maintenance_done': return t('ev.maintenance_done', { who, value: e.text || '', next: v ? fmtDay(v) : '—' });
    case 'maintenance_skipped': return t('ev.maintenance_skipped', { who, value: e.text || '', next: v ? fmtDay(v) : '—' });
    default: return who + ': ' + e.type;
  }
}

/**
 * Events as a timeline. opts.journal: events of many items (each names its item);
 * opts.titles: {itemId: title} for those names.
 */
export function timeline(events, opts) {
  opts = opts || {};
  const list = h('ol', { class: 'timeline' });
  let lastDay = null;
  events.forEach((e) => {
    const day = new Date(e.at).toDateString();
    if (opts.journal && day !== lastDay) {
      list.append(h('li', { class: 'tl-day', text: dayHeading(e.at) }));
      lastDay = day;
    }
    const itemRef = opts.journal && e.item_id ? h('a', { class: 'tl-ref', href: '#/item/' + e.item_id, text: '#' + e.item_id + (opts.titles && opts.titles[e.item_id] ? ' ' + opts.titles[e.item_id] : '') }) : null;
    const when = h('time', { class: 'tl-when', attrs: { datetime: e.at, title: new Date(e.at).toLocaleString() }, text: opts.journal ? fmtTime(e.at) : ago(e.at) });
    if (e.type === 'comment') {
      list.append(h('li', { class: ['tl-comment', e.actor === (S.me && S.me.account) && 'mine'] },
        avatar(e.actor_name || e.actor),
        h('div', { class: 'bubble' },
          h('div', { class: 'bubble-head' }, h('strong', { text: e.actor_name || e.actor }), when),
          itemRef,
          h('p', { class: 'bubble-text', text: e.text || '' }))));
      return;
    }
    const extra = [];
    if (e.type === 'photo' && e.photo_url) extra.push(h('img', { class: 'tl-photo', src: e.photo_url, alt: e.text || t('photo'), loading: 'lazy' }));
    if (e.type === 'device_state' && e.text) extra.push(h('p', { class: 'tl-note', text: e.text }));
    if (e.type === 'description' && e.text) extra.push(h('p', { class: 'tl-note', text: e.text }));
    list.append(h('li', { class: ['tl-event', 'ev-' + e.type, e.type === 'status' && 'ev-status-' + e.value] },
      h('span', { class: 'tl-dot', aria: { hidden: 'true' } }, icon(EVENT_ICON[e.type] || 'more')),
      h('div', { class: 'tl-body' }, itemRef, h('span', { class: 'tl-text', text: eventText(e) }), ' ', when, extra)));
  });
  return list;
}
const isoOf = (at) => { const d = new Date(at); const z = (n) => String(n).padStart(2, '0'); return d.getFullYear() + '-' + z(d.getMonth() + 1) + '-' + z(d.getDate()); };
function dayHeading(at) {
  const d = isoOf(at);
  if (d === S.today) return t('time.today');
  return fmtDay(d);
}

export function photoLightbox(photo, onRemove) {
  const img = h('img', { src: photo.url, alt: photo.file_name || t('photo') });
  const dlg = h('dialog', { class: 'lightbox', aria: { label: photo.file_name || t('photo') } },
    h('div', { class: 'lightbox-bar' },
      h('span', { class: 'muted', text: [photo.added_by_name, photo.added_at && ago(photo.added_at)].filter(Boolean).join(' · ') }),
      onRemove ? h('button', { type: 'button', class: 'btn quiet danger small', on: { click: async () => { dlg.close(); onRemove(); } } }, icon('trash'), t('photo.remove')) : null,
      h('button', { type: 'button', class: 'icon-btn', aria: { label: t('close') }, on: { click: () => dlg.close() } }, icon('close'))),
    img);
  dlg.addEventListener('close', () => dlg.remove());
  dlg.addEventListener('click', (e) => { if (e.target === dlg) dlg.close(); });
  document.body.append(dlg);
  dlg.showModal();
}

/** A row of segmented buttons that act at once (no form). */
export function segmented(options, value, onChange, label) {
  const g = h('div', { class: 'segmented', attrs: { role: 'group', 'aria-label': label || '' } });
  options.forEach((o) => g.append(h('button', {
    type: 'button', class: ['seg', o.tone && 'tone-' + o.tone], aria: { pressed: String(o.value === value) },
    on: { click: () => onChange(o.value) },
  }, o.icon ? icon(o.icon) : null, o.label)));
  return g;
}

export const deviceEmoji = (kind) => ({
  heating: '🔥', safety: '🚨', appliance: '🧺', water: '💧', electric: '⚡', electricity: '⚡', light: '💡', door: '🚪',
  garden: '🌿', ventilation: '🌀', lift: '🛗', network: '📶',
}[(kind || '').toLowerCase()] || '⚙️');
