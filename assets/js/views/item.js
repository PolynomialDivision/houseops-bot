// One item: status and who has it, where (a mini map of its room), photos, its history with
// the comments inline, and what can be done with it.
import { h, icon, avatar } from '../dom.js';
import { t, kindEmoji, kindLabel, priorityLabel, statusLabel, fmtDay, ago } from '../i18n.js';
import * as api from '../api.js';
import * as store from '../store.js';
import { S, isOpen, isMine, tone, floorOf, room as getRoom, hasPlan } from '../store.js';
import { PlanView } from '../plan.js';
import {
  statusBadge, priorityBadge, dueBadge, whoHasIt, timeline, emptyState, ask, confirmDanger, chips, chipValue,
  select, roomOptions, field, toast, fail, photoLightbox, peekSheet, sectionTitle, deviceEmoji,
} from '../ui.js';

const details = new Map();
let miniPlan = null;

export function render(body, ctx, id) {
  if (miniPlan) { miniPlan.destroy(); miniPlan = null; }
  const local = S.items.find((x) => x.id === id) || S.recent.find((x) => x.id === id);
  const cached = details.get(id);
  const item = local || (cached && cached.item);
  if (!item) {
    body.append(h('div', { class: 'sk-block tall' }, h('span', { class: 'sk-line w40' }), h('span', { class: 'sk-line w90 big' }), h('span', { class: 'sk-line w60' })));
  } else {
    draw(body, ctx, item, cached);
  }
  api.get('/api/items/' + id).then((d) => {
    const prev = details.get(id);
    details.set(id, d);
    if (!body.isConnected || body.closest('.sheet')?.querySelector('.is-dirty')) return;
    if (!prev || JSON.stringify(prev) !== JSON.stringify(d) || !item) {
      const scroller = body.closest('.sheet-body');
      const top = scroller ? scroller.scrollTop : 0;
      if (miniPlan) { miniPlan.destroy(); miniPlan = null; }
      body.replaceChildren();
      draw(body, ctx, local && !sameItem(local, d.item) ? Object.assign({}, d.item, pick(local)) : d.item, d);
      if (scroller) scroller.scrollTop = top;
    }
  }).catch((e) => {
    if (!body.isConnected) return;
    if (e.status === 404) { body.replaceChildren(emptyState(t('item.gone'), t('item.goneText'))); return; }
    fail(e);
  });
}

// the local copy may be ahead (an optimistic change in flight)
const pick = (i) => ({ status: i.status, assignee: i.assignee, assignee_name: i.assignee_name, priority: i.priority, due: i.due, group: i.group, title: i.title });
const sameItem = (a, b) => JSON.stringify(pick(a)) === JSON.stringify(pick(b));

function draw(body, ctx, item, d) {
  const can = S.me.can_write;
  const plan = d && d.plan;
  // header
  body.append(h('header', { class: 'sheet-head item-head tone-' + tone(item) },
    h('p', { class: 'eyebrow' }, h('span', { class: 'eyebrow-emoji', aria: { hidden: 'true' }, text: kindEmoji(item.kind) }), kindLabel(item.kind), ' · #' + item.id),
    h('h2', { class: 'item-title', data: { autofocus: '' }, attrs: { tabindex: '-1' }, text: item.title }),
    h('div', { class: 'badges' }, statusBadge(item), priorityBadge(item.priority), dueBadge(item))));

  // who
  const who = item.assignee_name || item.group || null;
  body.append(h('div', { class: ['who-row', isMine(item) && 'mine'] },
    who ? avatar(who) : h('span', { class: 'avatar avatar-none', aria: { hidden: 'true' } }, icon('hand')),
    h('div', {}, h('strong', { text: whoHasIt(item) }),
      h('span', { class: 'muted small', text: t('item.reportedBy', { name: item.reporter_name || item.reporter, when: ago(item.created_at) }) }))));

  // actions
  if (can) body.append(actions(ctx, item, plan));

  // place
  const r = item.place && getRoom(item.place);
  const f = floorOf(item.place);
  const place = h('section', { class: 'sheet-section place-card' });
  if (hasPlan() && r) {
    const host = h('a', { class: 'mini-map', href: '#/floor/' + encodeURIComponent(f) + '/room/' + encodeURIComponent(r.id), aria: { label: t('item.showOnPlan') + ': ' + item.place_label } });
    place.append(host);
    requestAnimationFrame(() => {
      if (!host.isConnected) return;
      miniPlan = new PlanView(host, { floorId: f, mini: { room: r.id, point: item.point, tone: tone(item), emoji: kindEmoji(item.kind), label: item.place_label } });
    });
  }
  place.append(h('div', { class: 'place-text' },
    h('p', {}, icon('pin'), ' ', h('strong', { text: item.place_label || item.place_text || t('item.noPlace') })),
    item.device_id != null ? h('p', {}, h('a', { href: '#/device/' + item.device_id }, h('span', { aria: { hidden: 'true' }, text: d && d.device ? deviceEmoji(d.device.kind) + ' ' : '⚙️ ' }), item.device_name || t('device.sheet'))) : null,
    plan ? h('p', { class: 'muted small' }, icon('wrench'), ' ', t('item.fromPlan', { title: plan.title })) : null,
    can && hasPlan() && r ? h('button', { type: 'button', class: 'link-btn', on: { click: () => setSpot(ctx, item, r) } }, item.point ? t('item.moveSpot') : t('item.setSpot')) : null));
  body.append(place);

  if (item.description) body.append(h('section', { class: 'sheet-section' }, h('p', { class: 'item-desc', text: item.description })));

  // photos
  const photos = (d && d.photos) || [];
  if (photos.length || can) {
    const grid = h('div', { class: 'photo-grid' }, photos.map((p) => h('button', { type: 'button', class: 'photo', aria: { label: t('photo.open', { name: p.file_name || '' }) },
      on: { click: () => photoLightbox(p, (p.added_by === S.me.account || S.me.admin) && can ? async () => {
        try { await api.del('/api/items/' + item.id + '/photos/' + p.id); toast(t('photo.removed')); refresh(ctx, item.id); } catch (e) { fail(e); }
      } : null) } }, h('img', { src: p.url, alt: '', loading: 'lazy' }))));
    if (can) {
      const input = h('input', { type: 'file', accept: 'image/*', multiple: true, class: 'sr-only', on: { change: async () => {
        const files = Array.from(input.files || []);
        input.value = '';
        for (const file of files) {
          try { await api.upload(item.id, file); } catch (e) { fail(e); }
        }
        if (files.length) { toast(t('photo.added')); refresh(ctx, item.id); }
      } } });
      grid.append(input, h('button', { type: 'button', class: 'photo add', on: { click: () => input.click() } }, icon('camera'), h('span', { text: t('photo.add') })));
    }
    body.append(h('section', { class: 'sheet-section' }, sectionTitle(t('item.photos')), grid));
  }

  // history and comments
  const events = (d && d.events) || [];
  const hist = h('section', { class: 'sheet-section' }, sectionTitle(t('item.history')));
  if (d) hist.append(timeline(events));
  else hist.append(h('div', { class: 'sk-block' }, h('span', { class: 'sk-line w70' }), h('span', { class: 'sk-line w50' })));
  body.append(hist);
  if (can) body.append(composer(ctx, item));
}

function actions(ctx, item, plan) {
  const bar = h('div', { class: 'action-bar' });
  const act = (action, label, ic, primary) => h('button', { type: 'button', class: ['btn', primary ? 'primary' : 'quiet'], on: { click: () => run(ctx, item, action) } }, icon(ic), label);
  const maint = item.plan_id != null;
  if (!isOpen(item)) bar.append(act('reopen', t('act.reopen'), 'undo', true));
  else {
    if (!item.assignee) bar.append(act('take', t('act.take'), 'hand', true), act('done', maint ? t('act.maintDone') : t('act.done'), 'check'));
    else if (isMine(item)) bar.append(act('done', maint ? t('act.maintDone') : t('act.done'), 'check', true), act('release', t('act.release'), 'undo'));
    else bar.append(act('done', maint ? t('act.maintDone') : t('act.done'), 'check', true), act('take', t('act.takeOver'), 'hand'));
  }
  // more
  const menu = h('div', { class: 'menu', attrs: { role: 'menu' }, hidden: true });
  const moreBtn = h('button', { type: 'button', class: 'btn quiet icon-only', aria: { label: t('act.more'), haspopup: 'menu', expanded: 'false' } }, icon('more'));
  const entry = (label, ic, fn, danger) => h('button', { type: 'button', class: ['menu-item', danger && 'danger'], attrs: { role: 'menuitem' }, on: { click: () => { closeMenu(); fn(); } } }, icon(ic), label);
  menu.append(...[
    entry(t('act.assign'), 'user', () => assign(ctx, item)),
    entry(t('act.group'), 'people', () => giveGroup(ctx, item)),
    entry(t('act.priority'), 'alert', () => setPriority(ctx, item)),
    entry(t('act.due'), 'calendar', () => setDue(ctx, item)),
    entry(t('act.move'), 'pin', () => move(ctx, item)),
    entry(t('act.edit'), 'edit', () => edit(ctx, item)),
    isOpen(item) ? entry(maint ? t('act.skip') : t('act.close'), 'close', () => run(ctx, item, 'close')) : null,
    S.me.admin ? entry(t('act.delete'), 'trash', () => remove(ctx, item), true) : null].filter(Boolean));
  function closeMenu() { menu.hidden = true; moreBtn.setAttribute('aria-expanded', 'false'); }
  moreBtn.addEventListener('click', () => {
    const open = menu.hidden;
    menu.hidden = !open;
    moreBtn.setAttribute('aria-expanded', String(open));
    if (open) menu.querySelector('button').focus();
  });
  menu.addEventListener('keydown', (e) => {
    const items = Array.from(menu.querySelectorAll('button'));
    const k = items.indexOf(document.activeElement);
    if (e.key === 'ArrowDown') { e.preventDefault(); items[(k + 1) % items.length].focus(); }
    if (e.key === 'ArrowUp') { e.preventDefault(); items[(k - 1 + items.length) % items.length].focus(); }
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeMenu(); moreBtn.focus(); }
  });
  menu.addEventListener('focusout', (e) => { if (!menu.contains(e.relatedTarget) && e.relatedTarget !== moreBtn) closeMenu(); });
  bar.append(h('div', { class: 'menu-wrap' }, moreBtn, menu));
  if (plan && isOpen(item)) bar.append(h('p', { class: 'muted small action-note', text: t('item.maintNote', { next: plan.interval_days }) }));
  return bar;
}

const DONE_TOAST = { take: 'toast.taken', release: 'toast.released', done: 'toast.done', close: 'toast.closed', reopen: 'toast.reopened', start: 'toast.started' };

async function run(ctx, item, action) {
  try {
    await store.itemAction(item.id, action);
    toast(t(DONE_TOAST[action], { id: item.id }), {
      tone: action === 'done' ? 'ok' : null,
      action: ['done', 'close', 'take', 'release'].includes(action) ? { label: t('undo'), fn: () => undo(ctx, item, action) } : null,
    });
    if (action === 'done' || action === 'close') { if (item.plan_id != null) store.refreshWork().catch(() => {}); }
    refresh(ctx, item.id);
  } catch (e) { fail(e); }
}

async function undo(ctx, item, action) {
  try {
    if (action === 'done' || action === 'close') {
      await store.itemAction(item.id, 'reopen');
      if (item.assignee) await store.editItem(item.id, { assignee: item.assignee });
    } else if (action === 'take') {
      await store.editItem(item.id, { assignee: item.assignee || null });
    } else if (action === 'release') {
      await store.editItem(item.id, { assignee: item.assignee });
    }
    refresh(ctx, item.id);
  } catch (e) { fail(e); }
}

async function change(ctx, item, fields, message) {
  try {
    await store.editItem(item.id, fields);
    if (message) toast(message);
    refresh(ctx, item.id);
  } catch (e) { fail(e); }
}

function refresh(ctx) {
  ctx.refreshSheet();
}

async function assign(ctx, item) {
  const people = await store.people().catch((e) => { fail(e); return null; });
  if (!people) return;
  const value = await ask({
    title: t('act.assign'),
    build: (f) => f.append(field(t('item.person'), select([{ value: '', label: t('item.nobody') }].concat(people.map((p) => ({ value: p.id, label: p.name + (p.id === S.me.account ? ' (' + t('who.youShort') + ')' : '') }))), item.assignee || '', { name: 'who' }))),
    collect: (form) => form.querySelector('[name=who]').value,
    submit: t('act.assignShort'),
  });
  if (value === null) return;
  change(ctx, item, { assignee: value || null });
}

async function giveGroup(ctx, item) {
  const groups = await store.groups().catch((e) => { fail(e); return null; });
  if (!groups) return;
  if (!groups.length) { toast(t('item.noGroups')); return; }
  const value = await ask({
    title: t('act.group'),
    build: (f) => f.append(field(t('item.group'), select([{ value: '', label: t('item.noGroup') }].concat(groups.map((g) => ({ value: g, label: g }))), item.group || '', { name: 'group' }))),
    collect: (form) => form.querySelector('[name=group]').value,
  });
  if (value === null) return;
  change(ctx, item, { group: value || null });
}

async function setPriority(ctx, item) {
  const value = await ask({
    title: t('act.priority'),
    build: (f) => f.append(chips('ask-prio', ['low', 'normal', 'high', 'urgent'].map((p) => ({ value: p, label: priorityLabel(p), tone: p === 'urgent' ? 'urgent' : p === 'high' ? 'attention' : null })), item.priority, null, { class: 'prio-chips' })),
    collect: (form) => chipValue(form, 'ask-prio'),
  });
  if (value && value !== item.priority) change(ctx, item, { priority: value });
}

async function setDue(ctx, item) {
  const value = await ask({
    title: t('act.due'),
    build: (f) => {
      const input = h('input', { type: 'date', name: 'due', value: item.due || '' });
      f.append(field(t('report.dueDate'), input),
        h('button', { type: 'button', class: 'link-btn', text: t('due.clear'), on: { click: () => { input.value = ''; } } }));
    },
    collect: (form) => form.querySelector('[name=due]').value,
  });
  if (value === null) return;
  if ((value || null) !== (item.due || null)) change(ctx, item, { due: value || null });
}

async function move(ctx, item) {
  const value = await ask({
    title: t('act.move'),
    build: (f) => {
      if (hasPlan()) f.append(field(t('report.where'), select([{ value: '', label: t('report.noPlace') }].concat(roomOptions(true)), item.place || '', { name: 'place' })));
      f.append(field(hasPlan() ? t('item.placeText') : t('report.where'), h('input', { type: 'text', name: 'text', value: item.place_text || '', placeholder: t('report.wherePh') })));
    },
    collect: (form) => ({ place: form.querySelector('[name=place]')?.value || null, text: form.querySelector('[name=text]').value.trim() || null }),
  });
  if (!value) return;
  const fields = value.place ? { place: value.place } : { place_text: value.text };
  change(ctx, item, fields);
}

async function setSpot(ctx, item, r) {
  const fv = ctx.showFloor(r.floor);
  peekSheet(true);
  const res = await fv.pick(r.id);
  peekSheet(false);
  if (!res) return;
  await change(ctx, item, res.point ? { place: res.room, point: res.point } : { place: res.room }, t('item.spotSaved'));
  fv.clearPoint();
}

async function edit(ctx, item) {
  const kinds = (S.me.house.kinds || []).map((k) => ({ value: k.key, label: k.emoji + ' ' + kindLabel(k.key) }));
  const value = await ask({
    title: t('act.edit'),
    build: (f) => f.append(
      field(t('report.titleLabel'), h('input', { type: 'text', name: 'title', value: item.title, required: true, maxLength: 200 })),
      field(t('item.kind'), select(kinds, item.kind, { name: 'kind' })),
      field(t('report.note'), h('textarea', { name: 'desc', rows: 4, value: item.description || '' }))),
    collect: (form) => {
      const title = form.querySelector('[name=title]').value.trim();
      if (!title) return undefined;
      return { title, kind: form.querySelector('[name=kind]').value, description: form.querySelector('[name=desc]').value };
    },
  });
  if (!value) return;
  const fields = {};
  if (value.title !== item.title) fields.title = value.title;
  if (value.kind !== item.kind) fields.kind = value.kind;
  if (value.description !== (item.description || '')) fields.description = value.description;
  if (Object.keys(fields).length) change(ctx, item, fields);
}

async function remove(ctx, item) {
  const ok = await confirmDanger(t('item.deleteTitle', { id: item.id }), t('item.deleteText'), t('act.delete'));
  if (!ok) return;
  try {
    await store.deleteItem(item.id);
    details.delete(item.id);
    toast(t('toast.deleted', { id: item.id }));
    ctx.closeSheet();
  } catch (e) { fail(e); }
}

function composer(ctx, item) {
  const ta = h('textarea', { rows: 1, name: 'comment', placeholder: t('item.commentPh'), aria: { label: t('item.comment') }, maxLength: 10000 });
  const send = h('button', { type: 'submit', class: 'icon-btn send', aria: { label: t('item.send') }, disabled: true }, icon('send'));
  const form = h('form', { class: 'composer' }, avatar(S.me.name), ta, send);
  ta.addEventListener('input', () => {
    send.disabled = !ta.value.trim();
    form.classList.toggle('is-dirty', !!ta.value.trim());
    ta.style.setProperty('height', 'auto');
    ta.style.setProperty('height', Math.min(160, ta.scrollHeight) + 'px');
  });
  ta.addEventListener('keydown', (e) => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); form.requestSubmit(); } });
  form.addEventListener('submit', async (e) => {
    e.preventDefault();
    const text = ta.value.trim();
    if (!text) return;
    send.disabled = true;
    try {
      await api.post('/api/items/' + item.id + '/comments', { text });
      ta.value = '';
      form.classList.remove('is-dirty');
      ctx.refreshSheet();
    } catch (err) { fail(err); send.disabled = false; }
  });
  return form;
}

export { statusLabel, fmtDay };
