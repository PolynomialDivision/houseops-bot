// A room's sheet: what is open there, its devices, maintenance, and the room's journal.
import { h, icon } from '../dom.js';
import { t, tn, roomKindLabel, deviceStateLabel, relDay } from '../i18n.js';
import * as api from '../api.js';
import { S, room as getRoom, floor as getFloor, itemsIn, devicesIn, plansIn, planDue, planOverdue, byUrgency, isOpen } from '../store.js';
import { itemCard, timeline, emptyState, sectionTitle, fail, deviceEmoji } from '../ui.js';

const journals = new Map(); // room → last journal answer (shown at once on a rebuild)

export function render(body, ctx, roomId) {
  const r = getRoom(roomId);
  if (!r) { body.append(emptyState(t('room.gone'), t('room.goneText'))); return; }
  const f = getFloor(r.floor);
  const open = itemsIn(roomId).filter(isOpen).sort(byUrgency);
  const done = itemsIn(roomId, S.recent);
  const devices = devicesIn(roomId);
  const plans = plansIn(roomId).filter((p) => p.active);
  plans.push(...S.plans.filter((p) => p.active && p.device_id != null && devices.some((d) => d.id === p.device_id) && !plans.includes(p)));
  const name = r.name || (r.private ? t('room.private') : r.number ? '' : roomKindLabel(r.kind));

  body.append(h('header', { class: 'sheet-head room-head' },
    h('p', { class: 'eyebrow' }, f ? f.name : '', ' · ', roomKindLabel(r.kind)),
    h('h2', { class: 'room-title', data: { autofocus: '' }, attrs: { tabindex: '-1' } },
      r.number ? h('span', { class: 'room-number', text: r.number }) : null, h('span', { text: name })),
    r.private && !S.me.admin ? h('p', { class: 'muted small' }, icon('shield'), ' ', t('room.privateNote')) : null,
    h('p', { class: 'room-summary' }, open.length ? tn('count.open', open.length) : t('room.calm'))));

  if (S.me.can_write) {
    body.append(h('div', { class: 'sheet-actions' },
      h('a', { class: 'btn primary block', href: '#/report?place=' + encodeURIComponent(roomId) }, icon('plus'), t('room.report'))));
  }

  body.append(h('section', { class: 'sheet-section' },
    sectionTitle(t('room.open')),
    open.length ? h('div', { class: 'cards' }, open.map((i) => itemCard(i, { noPlace: true, compact: true })))
      : h('p', { class: 'calm-line' }, icon('check'), t('room.nothingOpen'))));

  if (devices.length) {
    body.append(h('section', { class: 'sheet-section' },
      sectionTitle(t('room.devices')),
      h('div', { class: 'mini-cards' }, devices.map((d) => h('a', { class: 'mini-card state-' + d.state, href: '#/device/' + d.id },
        h('span', { class: 'mini-emoji', aria: { hidden: 'true' }, text: deviceEmoji(d.kind) }),
        h('span', { class: 'mini-main' }, h('strong', { text: d.name }), h('span', { class: 'badge dstate-' + d.state, text: deviceStateLabel(d.state) })))))));
  }

  if (plans.length) {
    body.append(h('section', { class: 'sheet-section' },
      sectionTitle(t('room.maint')),
      h('ul', { class: 'plan-lines' }, plans.map((p) => h('li', { class: [planOverdue(p) ? 'tone-attention' : planDue(p) ? 'tone-due' : ''] },
        icon('wrench'),
        h('span', { class: 'pl-title', text: p.title }),
        h('span', { class: 'pl-when', text: p.next_due ? relDay(p.next_due) : '' }),
        p.open_item ? h('a', { href: '#/item/' + p.open_item, class: 'more-link', text: '#' + p.open_item }) : null)))));
  }

  const journalBox = h('div', { class: 'journal' });
  body.append(h('section', { class: 'sheet-section' }, sectionTitle(t('room.journal')), journalBox));
  const titles = {};
  S.items.concat(S.recent).forEach((i) => { titles[i.id] = i.title; });
  const show = (events, more) => {
    journalBox.replaceChildren(events.length ? timeline(events, { journal: true, titles }) : h('p', { class: 'muted', text: t('room.noJournal') }));
    if (more) {
      const btn = h('button', { type: 'button', class: 'btn quiet small', text: t('more'), on: { click: async () => {
        btn.disabled = true;
        try {
          const next = await api.get('/api/journal' + api.qs({ place: roomId, before: events[events.length - 1].id, limit: 30 }));
          const all = events.concat(next.events);
          journals.set(roomId, { events: all, more: next.more });
          show(all, next.more);
        } catch (e) { fail(e); btn.disabled = false; }
      } } });
      journalBox.append(btn);
    }
  };
  const cached = journals.get(roomId);
  if (cached) show(cached.events, cached.more);
  else journalBox.append(h('div', { class: 'sk-block' }, h('span', { class: 'sk-line w70' }), h('span', { class: 'sk-line w40' }), h('span', { class: 'sk-line w60' })));
  api.get('/api/journal' + api.qs({ place: roomId, limit: 30 })).then((j) => {
    journals.set(roomId, j);
    if (journalBox.isConnected) show(j.events, j.more);
  }).catch((e) => { if (journalBox.isConnected) journalBox.replaceChildren(h('p', { class: 'muted', text: t('err.generic') })); console.error(e); });
  if (done.length) {
    body.append(h('p', { class: 'muted small done-note' }, icon('check'), ' ', tn('room.recentDone', done.length)));
  }
}
