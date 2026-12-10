// Devices and maintenance: what is coming up, as a timeline; the devices as cards; a device's
// sheet with its state, open items, plans and journal.
import { h, icon } from '../dom.js';
import { t, tn, relDay, dayNumber, monthShort, deviceStateLabel, fmtDay, daysFrom, deviceKindLabel } from '../i18n.js';
import * as api from '../api.js';
import * as store from '../store.js';
import { S, planDue, planOverdue, planPlace, hasPlan, floorOf, device as getDevice } from '../store.js';
import { itemCard, emptyState, timeline, sectionTitle, segmented, ask, field, toast, fail, deviceEmoji } from '../ui.js';

export function mount(main, ctx) {
  const root = h('section', { class: 'maint page' });
  main.append(root);

  function render() {
    const plans = S.plans.filter((p) => p.active).sort((a, b) => (a.next_due || '9999').localeCompare(b.next_due || '9999'));
    const due = plans.filter(planDue).length;
    const faulty = S.devices.filter((d) => d.state !== 'ok').length;
    root.replaceChildren(
      h('header', { class: 'page-head' }, h('h1', { text: t('maint.title') }),
        h('p', { class: 'muted', text: [due ? tn('count.maintDue', due) : t('maint.noneDue'), faulty ? tn('count.faulty', faulty) : null].filter(Boolean).join(' · ') }),
        S.me.admin ? h('a', { class: 'btn quiet small head-action', href: '#/admin/plans' }, icon('gear'), t('maint.manage')) : null),
      h('div', { class: 'maint-grid' },
        h('section', { class: 'upcoming-wrap', aria: { labelledby: 'up-title' } },
          h('h2', { id: 'up-title', class: 'group-title', text: t('maint.upcoming') }),
          plans.length ? h('ol', { class: 'upcoming' }, plans.map((p) => planRow(ctx, p))) : emptyState(t('maint.noPlans'), t('maint.noPlansText'))),
        h('section', { aria: { labelledby: 'dev-title' } },
          h('h2', { id: 'dev-title', class: 'group-title' }, t('maint.devices'), h('span', { class: 'count', text: String(S.devices.length) })),
          S.devices.length ? h('div', { class: 'device-cards' }, S.devices.slice().sort((a, b) => (a.state === 'ok') - (b.state === 'ok') || a.name.localeCompare(b.name)).map(deviceCard))
            : emptyState(t('maint.noDevices'), S.me.admin ? t('maint.noDevicesAdmin') : ''))));
  }

  render();
  return { onData: render, update: render, destroy() {} };
}

export function planRow(ctx, p) {
  const overdue = planOverdue(p), due = planDue(p);
  const where = p.device_name || p.place_label || '';
  const state = overdue ? 'overdue' : due ? 'due' : 'later';
  const n = p.next_due ? daysFrom(p.next_due) : null;
  return h('li', { class: 'up-row state-' + state },
    h('div', { class: 'up-date', aria: { hidden: 'true' } },
      p.next_due ? [h('span', { class: 'up-day', text: dayNumber(p.next_due) }), h('span', { class: 'up-month', text: monthShort(p.next_due) })] : h('span', { text: '—' })),
    h('div', { class: 'up-body' },
      h('p', { class: 'up-title' }, h('strong', { text: p.title })),
      h('p', { class: 'up-meta muted' }, [where, tn('maint.every', p.interval_days), p.assignee_name || p.group].filter(Boolean).join(' · ')),
      h('p', { class: 'up-when' },
        h('span', { class: 'badge state-' + state }, icon(overdue ? 'alert' : due ? 'clock' : 'calendar'),
          p.next_due ? (overdue ? tn('due.overdue', -n) : relDay(p.next_due)) : t('maint.noDate')),
        p.last_done ? h('span', { class: 'muted small', text: t('maint.lastDone', { day: fmtDay(p.last_done) }) }) : null),
      p.open_item != null && S.me.can_write ? h('div', { class: 'up-actions' },
        h('button', { type: 'button', class: 'btn small', on: { click: () => finish(p, 'done') } }, icon('check'), t('act.maintDone')),
        h('button', { type: 'button', class: 'btn quiet small', on: { click: () => finish(p, 'close') } }, t('act.skip')),
        h('a', { class: 'link-btn', href: '#/item/' + p.open_item, text: '#' + p.open_item })) : null));
}

async function finish(p, action) {
  try {
    await store.itemAction(p.open_item, action);
    await store.refreshWork();
    toast(action === 'done' ? t('maint.doneToast', { title: p.title }) : t('maint.skippedToast', { title: p.title }), { tone: action === 'done' ? 'ok' : null });
  } catch (e) { fail(e); }
}

function deviceCard(d) {
  const plans = S.plans.filter((p) => p.active && p.device_id === d.id).sort((a, b) => (a.next_due || '').localeCompare(b.next_due || ''));
  const next = plans[0];
  return h('a', { class: 'device-card state-' + d.state, href: '#/device/' + d.id },
    h('span', { class: 'dev-emoji', aria: { hidden: 'true' }, text: deviceEmoji(d.kind) }),
    h('span', { class: 'dev-main' },
      h('strong', { class: 'dev-name', text: d.name }),
      h('span', { class: 'dev-place muted' }, icon('pin'), d.place_label || d.place_text || t('item.noPlace')),
      next ? h('span', { class: ['dev-next', planDue(next) && 'due'] }, icon('wrench'), next.title + ' · ' + (next.next_due ? relDay(next.next_due) : '')) : null),
    h('span', { class: 'badge dstate-' + d.state }, d.state === 'ok' ? icon('check') : icon('alert'), deviceStateLabel(d.state)));
}

// ── a device's sheet ────────────────────────────────────────────────────────

const cache = new Map();

export function renderDevice(body, ctx, id) {
  const local = getDevice(id);
  const show = (data) => {
    body.replaceChildren();
    drawDevice(body, ctx, data);
  };
  const cached = cache.get(id);
  if (cached) show(cached);
  else if (local) show({ device: local, items: S.items.filter((i) => i.device_id === id), plans: S.plans.filter((p) => p.device_id === id), journal: null });
  else body.append(h('div', { class: 'sk-block tall' }, h('span', { class: 'sk-line w60 big' }), h('span', { class: 'sk-line w40' })));
  api.get('/api/devices/' + id).then((d) => {
    cache.set(id, d);
    if (body.isConnected) show(d);
  }).catch((e) => {
    if (!body.isConnected) return;
    if (e.status === 404) body.replaceChildren(emptyState(t('device.gone'), ''));
    else fail(e);
  });
}

function drawDevice(body, ctx, data) {
  const d = data.device;
  const place = d.place && floorOf(d.place) && hasPlan() ? '#/floor/' + encodeURIComponent(floorOf(d.place)) + (store.room(d.place) ? '/room/' + encodeURIComponent(d.place) : '') : null;
  body.append(h('header', { class: 'sheet-head device-head' },
    h('span', { class: 'dev-emoji big', aria: { hidden: 'true' }, text: deviceEmoji(d.kind) }),
    h('div', {},
      h('p', { class: 'eyebrow', text: [deviceKindLabel(d.kind), d.retired_at ? t('device.retired') : null].filter(Boolean).join(' · ') || t('device.sheet') }),
      h('h2', { data: { autofocus: '' }, attrs: { tabindex: '-1' }, text: d.name }),
      h('p', { class: 'muted' }, icon('pin'), ' ', place ? h('a', { href: place, text: d.place_label }) : (d.place_label || d.place_text || t('item.noPlace'))))));

  // state: anyone may say it is faulty
  const states = (S.me.device_states || []).map((s) => ({ value: s.key, label: deviceStateLabel(s.key), tone: s.key === 'ok' ? null : s.key === 'faulty' ? 'attention' : 'urgent', icon: s.key === 'ok' ? 'check' : 'alert' }));
  body.append(h('section', { class: 'sheet-section' }, sectionTitle(t('device.state')),
    S.me.can_write && !d.retired_at ? segmented(states, d.state, async (v) => {
      if (v === d.state) return;
      const note = await ask({
        title: t('device.stateTo', { state: deviceStateLabel(v) }),
        build: (f) => f.append(field(t('device.note'), h('input', { type: 'text', name: 'note', placeholder: t('device.notePh') }))),
        collect: (form) => form.querySelector('[name=note]').value.trim(),
        submit: t('save'),
      });
      if (note === null) return;
      try {
        await api.patch('/api/devices/' + d.id, note ? { state: v, note } : { state: v });
        cache.delete(d.id);
        await store.refreshWork();
        toast(t('device.stateSaved', { state: deviceStateLabel(v) }));
        ctx.refreshSheet();
      } catch (e) { fail(e); }
    }, t('device.state')) : h('span', { class: 'badge dstate-' + d.state, text: deviceStateLabel(d.state) })));

  if (S.me.can_write && !d.retired_at) {
    body.append(h('div', { class: 'sheet-actions' },
      h('a', { class: 'btn primary block', href: '#/report?device=' + d.id }, icon('plus'), t('device.report')),
      S.me.admin ? h('a', { class: 'btn quiet', href: '#/admin/devices?edit=' + d.id }, icon('edit'), t('edit')) : null));
  }

  const facts = [['device.maker', d.maker], ['device.model', d.model], ['device.serial', d.serial], ['device.installed', d.installed && fmtDay(d.installed)]].filter(([, v]) => v);
  if (facts.length || d.notes) {
    body.append(h('section', { class: 'sheet-section' }, sectionTitle(t('device.facts')),
      facts.length ? h('dl', { class: 'facts' }, facts.map(([k, v]) => [h('dt', { text: t(k) }), h('dd', { text: v })])) : null,
      d.notes ? h('p', { class: 'item-desc', text: d.notes }) : null));
  }

  body.append(h('section', { class: 'sheet-section' }, sectionTitle(t('device.open')),
    data.items && data.items.length ? h('div', { class: 'cards' }, data.items.map((i) => itemCard(i, { compact: true, noPlace: true })))
      : h('p', { class: 'calm-line' }, icon('check'), t('device.nothingOpen'))));

  const plans = (data.plans || []).filter((p) => p.active);
  if (plans.length) body.append(h('section', { class: 'sheet-section' }, sectionTitle(t('device.plans')), h('ol', { class: 'upcoming compact' }, plans.map((p) => planRow(ctx, p)))));

  const jb = h('section', { class: 'sheet-section' }, sectionTitle(t('device.journal')));
  if (data.journal === null) jb.append(h('div', { class: 'sk-block' }, h('span', { class: 'sk-line w70' }), h('span', { class: 'sk-line w50' })));
  else if (data.journal.length) {
    const titles = {};
    S.items.concat(S.recent).forEach((i) => { titles[i.id] = i.title; });
    jb.append(timeline(data.journal, { journal: true, titles }));
  } else jb.append(h('p', { class: 'muted', text: t('room.noJournal') }));
  body.append(jb);
}

export { planPlace };
