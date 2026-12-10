// Everything as cards, with filters and search: for people who prefer lists, and the house
// without a building model.
import { h, icon, fill } from '../dom.js';
import { t, tn, kindLabel } from '../i18n.js';
import * as api from '../api.js';
import { S, isOpen, isOverdue, isMine, byUrgency, floorOf, hasPlan, tone, room as getRoom } from '../store.js';
import { itemCard, emptyState, skeletonCards, segmented, select, roomOptions, fail } from '../ui.js';

let all = null; // every item (status=all), fetched when asked for, per version

export function mount(main, ctx, params) {
  let P = Object.assign({}, params);
  const root = h('section', { class: 'list-view page' });
  main.append(root);
  const results = h('div', { class: 'results', attrs: { 'aria-live': 'polite' } });
  const head = h('header', { class: 'page-head' });
  const filters = h('div', { class: 'filters' });
  root.append(head, filters, results);
  let people = null;

  function setParams(next) {
    P = Object.fromEntries(Object.entries(Object.assign({}, P, next)).filter(([, v]) => v != null && v !== ''));
    ctx.setHash('/list' + (Object.keys(P).length ? '?' + new URLSearchParams(P) : ''));
    drawFilters();
    drawResults();
  }

  function drawFilters() {
    const search = h('input', { type: 'search', value: P.q || '', placeholder: t('list.search'), aria: { label: t('list.search') } });
    let timer;
    search.addEventListener('input', () => { clearTimeout(timer); timer = setTimeout(() => { P.q = search.value; ctx.setHash('/list?' + new URLSearchParams(Object.fromEntries(Object.entries(P).filter(([, v]) => v)))); drawResults(); }, 150); });
    const status = segmented([
      { value: 'open', label: t('list.open') }, { value: 'done', label: t('list.done') }, { value: 'all', label: t('list.all') },
    ], P.status || 'open', (v) => setParams({ status: v === 'open' ? null : v }), t('list.status'));
    const toggle = (key, value, label, ic) => h('button', {
      type: 'button', class: ['fchip', P[key] === value && 'on'], aria: { pressed: String(P[key] === value) },
      on: { click: () => setParams({ [key]: P[key] === value ? null : value }) },
    }, ic ? icon(ic) : null, label);
    const kinds = (S.me.house.kinds || []).map((k) => h('button', {
      type: 'button', class: ['fchip', P.kind === k.key && 'on'], aria: { pressed: String(P.kind === k.key) },
      on: { click: () => setParams({ kind: P.kind === k.key ? null : k.key }) },
    }, h('span', { aria: { hidden: 'true' }, text: k.emoji }), kindLabel(k.key)));
    const more = [];
    if (hasPlan()) {
      const floors = select([{ value: '', label: t('list.anyFloor') }].concat(S.floors.slice().reverse().map((f) => ({ value: f.id, label: f.name }))).concat([{ value: 'none', label: t('list.noFloor') }]), P.floor || '', { aria: { label: t('list.floor') } });
      floors.addEventListener('change', () => setParams({ floor: floors.value, room: null }));
      const roomSel = select([{ value: '', label: t('list.anyRoom') }].concat(roomOptions(false).filter((g) => !P.floor || S.floors.find((f) => f.id === P.floor && f.name === g.group))), P.room || '', { aria: { label: t('list.room') } });
      roomSel.addEventListener('change', () => setParams({ room: roomSel.value }));
      more.push(h('label', { class: 'fsel' }, h('span', { text: t('list.floor') }), floors), h('label', { class: 'fsel' }, h('span', { text: t('list.room') }), roomSel));
    }
    const whoOpts = [{ value: '', label: t('list.anyone') }, { value: 'me', label: t('list.mine') }, { value: 'nobody', label: t('list.nobody') }];
    if (people) whoOpts.push({ group: t('list.people'), options: people.filter((p) => p.id !== S.me.account).map((p) => ({ value: p.id, label: p.name })) });
    const groups = Array.from(new Set(S.items.concat(S.recent).map((i) => i.group).filter(Boolean)));
    if (groups.length) whoOpts.push({ group: t('list.groups'), options: groups.map((g) => ({ value: 'group:' + g, label: g })) });
    const who = select(whoOpts, P.who || '', { aria: { label: t('list.who') } });
    who.addEventListener('change', () => setParams({ who: who.value }));
    more.push(h('label', { class: 'fsel' }, h('span', { text: t('list.who') }), who));
    const prio = select([{ value: '', label: t('list.anyPrio') }].concat(['urgent', 'high', 'normal', 'low'].map((p) => ({ value: p, label: t('prio.' + p) }))), P.prio || '', { aria: { label: t('list.prio') } });
    prio.addEventListener('change', () => setParams({ prio: prio.value }));
    more.push(h('label', { class: 'fsel' }, h('span', { text: t('list.prio') }), prio));
    const active = ['floor', 'room', 'who', 'prio', 'kind', 'due', 'q'].filter((k) => P[k]).length;
    fill(filters, 
      h('div', { class: 'filter-row' }, h('div', { class: 'search' }, icon('search'), search), status),
      h('div', { class: 'chip-row', attrs: { role: 'group', 'aria-label': t('list.quick') } },
        toggle('who', 'me', t('list.mine'), 'hand'), toggle('prio', 'urgent', t('prio.urgent'), 'alert'), toggle('due', 'overdue', t('list.overdue'), 'clock'), kinds),
      h('details', { class: 'more-filters', open: !!(P.floor || P.room || (P.who && P.who !== 'me') || (P.prio && P.prio !== 'urgent')) },
        h('summary', {}, icon('filter'), t('list.filters')),
        h('div', { class: 'fsel-row' }, more)),
      active ? h('button', { type: 'button', class: 'link-btn', text: t('list.reset'), on: { click: () => { P = {}; setParams({}); } } }) : null);
  }

  function source() {
    const st = P.status || 'open';
    if (st === 'open') return S.items;
    if (!all || all.version !== S.version) return null;
    return st === 'done' ? all.items.filter((i) => !isOpen(i)) : all.items;
  }

  function filter(list) {
    const q = (P.q || '').trim().toLowerCase();
    return list.filter((i) => {
      if (P.kind && i.kind !== P.kind) return false;
      if (P.prio && i.priority !== P.prio) return false;
      if (P.due === 'overdue' && !isOverdue(i)) return false;
      if (P.floor === 'none' && floorOf(i.place)) return false;
      if (P.floor && P.floor !== 'none' && floorOf(i.place) !== P.floor) return false;
      if (P.room && i.place !== P.room) return false;
      if (P.who === 'me' && !isMine(i)) return false;
      if (P.who === 'nobody' && (i.assignee || i.group)) return false;
      if (P.who && P.who.startsWith('group:') && i.group !== P.who.slice(6)) return false;
      if (P.who && P.who.startsWith('@') && i.assignee !== P.who) return false;
      if (q && ![i.title, i.description, i.place_label, i.place_text, i.assignee_name, i.device_name, '#' + i.id].some((s) => s && String(s).toLowerCase().includes(q))) return false;
      return true;
    });
  }

  function drawResults() {
    const src = source();
    if (!src) {
      results.replaceChildren(skeletonCards(5));
      api.get('/api/items?status=all&limit=1000').then((r) => { all = { version: S.version, items: r.items }; drawResults(); }).catch(fail);
      return;
    }
    const list = filter(src);
    const openN = S.items.length;
    head.replaceChildren(h('h1', { text: t('list.title') }), h('p', { class: 'muted', text: tn('count.open', openN) }));
    if (!list.length) {
      const filtered = Object.keys(P).some((k) => k !== 'status' && P[k]);
      results.replaceChildren(filtered
        ? emptyState(t('list.noneFiltered'), t('list.noneFilteredText'), h('button', { type: 'button', class: 'btn quiet', text: t('list.reset'), on: { click: () => { P = { status: P.status }; setParams({}); } } }))
        : (P.status || 'open') === 'open'
          ? emptyState(t('list.emptyOpen'), t('list.emptyOpenText'), S.me.can_write ? h('a', { class: 'btn', href: '#/report' }, icon('plus'), t('report.new')) : null)
          : emptyState(t('list.emptyDone'), ''));
      return;
    }
    const groups = [];
    if ((P.status || 'open') === 'open') {
      const sorted = list.slice().sort(byUrgency);
      const pressing = sorted.filter((i) => tone(i) === 'urgent' || tone(i) === 'attention');
      const doing = sorted.filter((i) => !pressing.includes(i) && i.status === 'in_progress');
      const rest = sorted.filter((i) => !pressing.includes(i) && !doing.includes(i));
      if (pressing.length) groups.push([t('list.g.pressing'), pressing]);
      if (rest.length) groups.push([t('list.g.open'), rest]);
      if (doing.length) groups.push([t('list.g.doing'), doing]);
    } else {
      const open = list.filter(isOpen).sort(byUrgency);
      const closed = list.filter((i) => !isOpen(i)).sort((a, b) => (b.closed_at || '').localeCompare(a.closed_at || ''));
      if (open.length) groups.push([t('list.g.open'), open]);
      if (closed.length) groups.push([t('list.g.closed'), closed]);
    }
    results.replaceChildren(...groups.map(([title, items]) => h('section', { class: 'group' },
      h('h2', { class: 'group-title' }, title, h('span', { class: 'count', text: String(items.length) })),
      h('div', { class: 'cards grid' }, items.map((i) => itemCard(i, { status: (P.status || 'open') !== 'open' }))))));
  }

  drawFilters();
  drawResults();
  if (!people) import('../store.js').then((st) => st.people()).then((p) => { people = p; drawFilters(); }).catch(() => {});

  return {
    update(p) { P = Object.assign({}, p); drawFilters(); drawResults(); },
    onData() { drawResults(); },
    destroy() {},
  };
}

export { getRoom };
