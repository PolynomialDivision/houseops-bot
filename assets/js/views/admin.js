// Setting up (admins): devices, maintenance plans, responsibilities, the reminders' settings,
// and a print sheet of QR codes for the rooms and devices.
import { h, icon } from '../dom.js';
import { t, tn, kindLabel, priorityLabel, deviceStateLabel, relDay, fmtDay, deviceKindLabel } from '../i18n.js';
import * as api from '../api.js';
import * as store from '../store.js';
import { S, hasPlan, floorOf } from '../store.js';
import { ask, field, select, roomOptions, toast, fail, confirmDanger, emptyState, chips, chipValue, skeletonCards, deviceEmoji, segmented } from '../ui.js';

const SECTIONS = [['devices', 'device'], ['plans', 'wrench'], ['responsibilities', 'people'], ['settings', 'gear'], ['qr', 'qr']];

export function mount(main, ctx, params) {
  const root = h('section', { class: 'admin page' });
  main.append(root);
  let section = params.section;
  let P = params.params || {};

  function render() {
    const nav = h('nav', { class: 'subnav', aria: { label: t('admin.title') } }, SECTIONS.map(([key, ic]) => h('a', {
      href: '#/admin/' + key, aria: { current: key === section ? 'page' : null },
    }, icon(ic), h('span', { text: t('admin.' + short(key)) }))));
    const body = h('div', { class: 'admin-body' });
    root.replaceChildren(h('header', { class: 'page-head' }, h('a', { class: 'crumb', href: '#/me' }, icon('left'), t('nav.admin')), h('h1', { text: t('admin.' + short(section)) })), nav, body);
    const fn = { devices, plans, responsibilities, settings, qr }[section] || devices;
    fn(body, ctx, P);
  }
  render();
  return {
    update(p) { section = p.section; P = p.params || {}; render(); },
    onData() { if (section === 'devices' || section === 'plans') render(); },
    destroy() {},
  };
}
const short = (k) => ({ responsibilities: 'resp' }[k] || k);

// ── devices ─────────────────────────────────────────────────────────────────

function devices(body, ctx, P) {
  const add = h('button', { type: 'button', class: 'btn', on: { click: () => deviceForm(null) } }, icon('plus'), t('admin.addDevice'));
  body.append(h('div', { class: 'admin-actions' }, add));
  if (!S.devices.length) body.append(emptyState(t('maint.noDevices'), t('admin.devicesEmpty')));
  else body.append(h('ul', { class: 'admin-list' }, S.devices.map((d) => h('li', { class: 'admin-row' },
    h('span', { class: 'dev-emoji', aria: { hidden: 'true' }, text: deviceEmoji(d.kind) }),
    h('span', { class: 'ar-main' }, h('a', { href: '#/device/' + d.id }, h('strong', { text: d.name })), h('span', { class: 'muted small', text: [deviceKindLabel(d.kind), d.place_label || d.place_text].filter(Boolean).join(' · ') })),
    h('span', { class: 'badge dstate-' + d.state, text: deviceStateLabel(d.state) }),
    h('span', { class: 'ar-actions' },
      h('button', { type: 'button', class: 'btn quiet small', on: { click: () => deviceForm(d) } }, icon('edit'), t('edit')),
      h('button', { type: 'button', class: 'icon-btn danger', aria: { label: t('admin.retire') + ': ' + d.name }, on: { click: () => retire(d) } }, icon('trash')))))));
  if (P.edit) {
    const d = store.device(P.edit);
    if (d) setTimeout(() => deviceForm(d), 50);
    ctx.setHash('/admin/devices');
  }
}

async function deviceForm(d) {
  const kinds = Array.from(new Set(['heating', 'safety', 'appliance', 'water', 'electric', 'ventilation', 'door'].concat(S.devices.map((x) => x.kind).filter(Boolean))));
  const v = await ask({
    title: d ? t('admin.editDevice', { name: d.name }) : t('admin.addDevice'),
    submit: d ? t('save') : t('admin.add'),
    build: (f) => {
      f.append(field(t('admin.name'), h('input', { type: 'text', name: 'name', required: true, value: d ? d.name : '', maxLength: 120 })),
        field(t('admin.kind'), h('input', { type: 'text', name: 'kind', value: d ? d.kind || '' : '', attrs: { list: 'dev-kinds' }, placeholder: 'heating' })),
        h('datalist', { id: 'dev-kinds' }, kinds.map((k) => h('option', { value: k, label: deviceKindLabel(k) }))));
      if (hasPlan()) f.append(field(t('report.where'), select([{ value: '', label: t('report.noPlace') }].concat(roomOptions(true)), d ? d.place || '' : '', { name: 'place' })));
      else f.append(field(t('report.where'), h('input', { type: 'text', name: 'place_text', value: d ? d.place_text || '' : '' })));
      f.append(h('div', { class: 'field-row' },
        field(t('device.maker'), h('input', { type: 'text', name: 'maker', value: d ? d.maker || '' : '' })),
        field(t('device.model'), h('input', { type: 'text', name: 'model', value: d ? d.model || '' : '' }))),
      h('div', { class: 'field-row' },
        field(t('device.serial'), h('input', { type: 'text', name: 'serial', value: d ? d.serial || '' : '' })),
        field(t('device.installed'), h('input', { type: 'date', name: 'installed', value: d ? d.installed || '' : '' }))),
      field(t('admin.notes'), h('textarea', { name: 'notes', rows: 3, value: d ? d.notes || '' : '' })));
    },
    collect: (form) => {
      const val = (n) => { const el = form.querySelector('[name=' + n + ']'); return el ? el.value.trim() : undefined; };
      if (!val('name')) { form.querySelector('[name=name]').setAttribute('aria-invalid', 'true'); return undefined; }
      return { name: val('name'), kind: val('kind'), place: val('place'), place_text: val('place_text'), maker: val('maker'), model: val('model'), serial: val('serial'), installed: val('installed'), notes: val('notes') };
    },
  });
  if (!v) return;
  const body = {};
  ['name', 'kind', 'maker', 'model', 'serial', 'notes'].forEach((k) => { if (v[k] !== undefined && (!d || (d[k] || '') !== v[k])) body[k] = v[k]; });
  if (!d || (d.installed || '') !== v.installed) body.installed = v.installed || null;
  if (v.place !== undefined && (!d || (d.place || '') !== v.place)) body.place = v.place || null;
  if (v.place_text !== undefined && (!d || (d.place_text || '') !== v.place_text)) body.place_text = v.place_text || null;
  try {
    if (d) { if (Object.keys(body).length) await api.patch('/api/devices/' + d.id, body); }
    else await api.post('/api/devices', body);
    await store.refreshWork();
    toast(d ? t('admin.saved') : t('admin.deviceAdded', { name: v.name }), { tone: 'ok' });
  } catch (e) { fail(e); }
}

async function retire(d) {
  if (!await confirmDanger(t('admin.retireTitle', { name: d.name }), t('admin.retireText'), t('admin.retire'))) return;
  try { await api.del('/api/devices/' + d.id); await store.refreshWork(); toast(t('admin.retired', { name: d.name })); } catch (e) { fail(e); }
}

// ── plans ───────────────────────────────────────────────────────────────────

function plans(body) {
  body.append(h('div', { class: 'admin-actions' }, h('button', { type: 'button', class: 'btn', on: { click: () => planForm(null) } }, icon('plus'), t('admin.addPlan'))));
  const list = h('div', {}, skeletonCards(3));
  body.append(list);
  api.get('/api/plans?all=1').then(({ plans: all }) => {
    if (!all.length) { list.replaceChildren(emptyState(t('maint.noPlans'), t('maint.noPlansText'))); return; }
    list.replaceChildren(h('ul', { class: 'admin-list' }, all.map((p) => h('li', { class: ['admin-row', !p.active && 'stopped'] },
      h('span', { class: 'dev-emoji', aria: { hidden: 'true' } }, icon('wrench')),
      h('span', { class: 'ar-main' }, h('strong', { text: p.title }),
        h('span', { class: 'muted small', text: [p.device_name || p.place_label, tn('maint.every', p.interval_days), p.assignee_name || p.group, p.active ? (p.next_due ? t('admin.nextDue', { when: relDay(p.next_due) }) : null) : t('admin.stopped')].filter(Boolean).join(' · ') })),
      h('span', { class: 'ar-actions' },
        h('button', { type: 'button', class: 'btn quiet small', on: { click: () => planForm(p) } }, icon('edit'), t('edit')),
        p.active
          ? h('button', { type: 'button', class: 'btn quiet small', on: { click: () => stopPlan(p) } }, t('admin.stop'))
          : h('button', { type: 'button', class: 'btn quiet small', on: { click: () => startPlan(p) } }, t('admin.start')))))));
  }).catch(fail);
}

async function planForm(p) {
  const [people, groups] = await Promise.all([store.people().catch(() => []), store.groups().catch(() => [])]);
  const whoOpts = [{ value: '', label: t('item.nobody') }]
    .concat(groups.length ? [{ group: t('list.groups'), options: groups.map((g) => ({ value: 'group:' + g, label: g })) }] : [])
    .concat([{ group: t('list.people'), options: people.map((x) => ({ value: x.id, label: x.name })) }]);
  const whoVal = p ? (p.group ? 'group:' + p.group : p.assignee || '') : '';
  const v = await ask({
    title: p ? t('admin.editPlan') : t('admin.addPlan'),
    submit: p ? t('save') : t('admin.add'),
    build: (f) => {
      f.append(field(t('admin.planTitle'), h('input', { type: 'text', name: 'title', required: true, value: p ? p.title : '', placeholder: t('admin.planTitlePh') })),
        h('div', { class: 'field-row' },
          field(t('admin.interval'), h('input', { type: 'number', name: 'interval', min: 1, required: true, value: p ? p.interval_days : 365 }), t('admin.intervalHelp')),
          field(t('admin.nextDue2'), h('input', { type: 'date', name: 'next_due', value: p ? p.next_due || '' : '' }))),
        h('div', { class: 'field-row' },
          field(t('admin.lead'), h('input', { type: 'number', name: 'lead', min: 0, value: p ? p.lead_days : 7 }), t('admin.leadHelp')),
          field(t('list.prio'), select(['low', 'normal', 'high', 'urgent'].map((x) => ({ value: x, label: priorityLabel(x) })), p ? p.priority : 'normal', { name: 'priority' }))),
        field(t('admin.device'), select([{ value: '', label: t('report.noDevice') }].concat(S.devices.map((d) => ({ value: String(d.id), label: d.name }))), p && p.device_id != null ? String(p.device_id) : '', { name: 'device' })));
      if (hasPlan()) f.append(field(t('admin.orPlace'), select([{ value: '', label: t('report.noPlace') }].concat(roomOptions(true)), p ? p.place || '' : '', { name: 'place' })));
      f.append(field(t('admin.who'), select(whoOpts, whoVal, { name: 'who' })),
        field(t('admin.notes'), h('textarea', { name: 'notes', rows: 3, value: p ? p.notes || '' : '' })));
    },
    collect: (form) => {
      const val = (n) => { const el = form.querySelector('[name=' + n + ']'); return el ? el.value.trim() : ''; };
      const interval = parseInt(val('interval'), 10);
      if (!val('title') || !(interval >= 1)) return undefined;
      return { title: val('title'), interval, next_due: val('next_due'), lead: parseInt(val('lead'), 10), priority: val('priority'), device: val('device'), place: val('place'), who: val('who'), notes: val('notes') };
    },
  });
  if (!v) return;
  const body = {
    title: v.title, interval_days: v.interval, priority: v.priority, notes: v.notes,
    device_id: v.device ? Number(v.device) : null, place: v.place || null,
    assignee: v.who && !v.who.startsWith('group:') ? v.who : null, group: v.who.startsWith('group:') ? v.who.slice(6) : null,
  };
  if (v.next_due) body.next_due = v.next_due;
  if (isFinite(v.lead)) body.lead_days = v.lead;
  try {
    if (p) await api.patch('/api/plans/' + p.id, body);
    else await api.post('/api/plans', body);
    await store.refreshWork();
    toast(t('admin.saved'), { tone: 'ok' });
  } catch (e) { fail(e); }
}
async function stopPlan(p) {
  if (!await confirmDanger(t('admin.stopTitle', { title: p.title }), t('admin.stopText'), t('admin.stop'))) return;
  try { await api.del('/api/plans/' + p.id); await store.refreshWork(); toast(t('admin.stoppedToast')); } catch (e) { fail(e); }
}
async function startPlan(p) {
  try { await api.patch('/api/plans/' + p.id, { active: true }); await store.refreshWork(); toast(t('admin.startedToast')); } catch (e) { fail(e); }
}

// ── responsibilities ────────────────────────────────────────────────────────

function responsibilities(body, ctx) {
  body.append(h('p', { class: 'lead muted', text: t('admin.respIntro') }));
  body.append(h('div', { class: 'admin-actions' }, h('button', { type: 'button', class: 'btn', on: { click: () => respForm(ctx) } }, icon('plus'), t('admin.addResp'))));
  const list = h('div', {}, skeletonCards(2));
  body.append(list);
  api.get('/api/responsibilities').then(({ responsibilities: all }) => {
    if (!all.length) { list.replaceChildren(emptyState(t('admin.respEmpty'), t('admin.respEmptyText'))); return; }
    const order = { device: 0, place: 1, kind: 2 };
    list.replaceChildren(h('ul', { class: 'admin-list' }, all.slice().sort((a, b) => order[a.scope] - order[b.scope]).map((r) => h('li', { class: 'admin-row' },
      h('span', { class: 'dev-emoji', aria: { hidden: 'true' } }, icon(r.scope === 'device' ? 'device' : r.scope === 'place' ? 'pin' : 'list')),
      h('span', { class: 'ar-main' },
        h('strong', { text: r.target_label || r.target }),
        h('span', { class: 'muted small', text: t('admin.scope.' + r.scope) })),
      h('span', { class: 'resp-who' }, icon(r.who.group ? 'people' : 'user'), r.who_name),
      h('span', { class: 'badge mode-' + r.mode, text: t('admin.mode.' + r.mode) }),
      h('span', { class: 'ar-actions' }, h('button', { type: 'button', class: 'icon-btn danger', aria: { label: t('admin.remove') }, on: { click: async () => {
        try { await api.del('/api/responsibilities/' + r.id); toast(t('admin.removed')); ctx.go('/admin/responsibilities', { replace: true }); } catch (e) { fail(e); }
      } } }, icon('trash')))))));
  }).catch(fail);
}

async function respForm(ctx) {
  const [people, groups] = await Promise.all([store.people().catch(() => []), store.groups().catch(() => [])]);
  const targets = {
    place: hasPlan() ? roomOptions(true) : [],
    device: S.devices.map((d) => ({ value: String(d.id), label: d.name })),
    kind: (S.me.house.kinds || []).map((k) => ({ value: k.key, label: k.emoji + ' ' + kindLabel(k.key) })),
  };
  const scopes = ['place', 'device', 'kind'].filter((s) => targets[s].length);
  const v = await ask({
    title: t('admin.addResp'),
    submit: t('admin.add'),
    build: (f) => {
      const holder = h('div');
      const drawTarget = (scope) => holder.replaceChildren(field(t('admin.target'), select(targets[scope], null, { name: 'target' })));
      f.append(h('fieldset', { class: 'fs' }, h('legend', { text: t('admin.scope') }),
        chips('scope', scopes.map((s) => ({ value: s, label: t('admin.scope.' + s) })), scopes[0], drawTarget)), holder);
      drawTarget(scopes[0]);
      f.append(field(t('admin.who'), select([].concat(
        groups.length ? [{ group: t('list.groups'), options: groups.map((g) => ({ value: 'group:' + g, label: g })) }] : [],
        [{ group: t('list.people'), options: people.map((p) => ({ value: p.id, label: p.name })) }]), null, { name: 'who' })),
      h('fieldset', { class: 'fs' }, h('legend', { text: t('admin.mode') }),
        chips('mode', [{ value: 'assign', label: t('admin.mode.assign') }, { value: 'notify', label: t('admin.mode.notify') }], 'assign', null),
        h('p', { class: 'hint', text: t('admin.modeHelp') })));
    },
    collect: (form) => ({ scope: chipValue(form, 'scope'), target: form.querySelector('[name=target]').value, who: form.querySelector('[name=who]').value, mode: chipValue(form, 'mode') }),
  });
  if (!v || !v.who) return;
  try {
    await api.post('/api/responsibilities', { scope: v.scope, target: v.target, who: v.who.startsWith('group:') ? { group: v.who.slice(6) } : { person: v.who }, mode: v.mode });
    toast(t('admin.saved'), { tone: 'ok' });
    ctx.go('/admin/responsibilities', { replace: true });
  } catch (e) { fail(e); }
}

// ── settings ────────────────────────────────────────────────────────────────

const DAYS = ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday'];

function settings(body) {
  const box = h('div', {}, skeletonCards(2));
  body.append(box);
  api.get('/api/settings').then((s) => {
    const form = h('form', { class: 'settings-form card' });
    const check = (name, label, help) => h('label', { class: 'switch-row' },
      h('input', { type: 'checkbox', name, checked: !!s[name], class: 'switch' }),
      h('span', {}, h('strong', { text: label }), help ? h('span', { class: 'muted small', text: help }) : null));
    form.append(
      h('fieldset', { class: 'fs' }, h('legend', { text: t('set.daily') }),
        check('digest_enabled', t('set.digest'), t('set.digestHelp')),
        h('div', { class: 'field-row' },
          field(t('set.time'), h('input', { type: 'time', name: 'digest_time', value: s.digest_time || '' })),
          field(t('set.stale'), h('input', { type: 'number', name: 'stale_days', min: 1, value: s.stale_days }), t('set.staleHelp')))),
      h('fieldset', { class: 'fs' }, h('legend', { text: t('set.weekly') }),
        check('weekly_enabled', t('set.weeklyOn'), t('set.weeklyHelp')),
        h('div', { class: 'field-row' },
          field(t('set.day'), select(DAYS.map((d) => ({ value: d, label: t('day.' + d) })), s.weekly_day, { name: 'weekly_day' })),
          field(t('set.time'), h('input', { type: 'time', name: 'weekly_time', value: s.weekly_time || '' })))),
      h('fieldset', { class: 'fs' }, h('legend', { text: t('set.urgent') }), check('urgent_pings_room', t('set.urgentPing'), t('set.urgentHelp'))),
      h('div', { class: 'form-foot' }, h('button', { type: 'submit', class: 'btn primary' }, icon('check'), t('save'))));
    form.addEventListener('submit', async (e) => {
      e.preventDefault();
      const next = {};
      Object.keys(s).forEach((k) => {
        const el = form.querySelector('[name=' + k + ']');
        if (!el) return;
        const v = el.type === 'checkbox' ? el.checked : el.type === 'number' ? Number(el.value) : el.value;
        if (v !== s[k]) next[k] = v;
      });
      if (!Object.keys(next).length) { toast(t('set.unchanged')); return; }
      try { Object.assign(s, await api.patch('/api/settings', next)); toast(t('admin.saved'), { tone: 'ok' }); } catch (err) { fail(err); }
    });
    box.replaceChildren(form);
  }).catch(fail);
}

// ── QR codes ────────────────────────────────────────────────────────────────

function qr(body, ctx, P) {
  const box = h('div', {}, skeletonCards(2));
  body.append(box);
  let kind = P.kind || 'all', floorId = P.floor || '';
  api.get('/api/qr').then(({ codes }) => {
    const draw = () => {
      const list = codes.filter((c) => (kind === 'all' || c.kind === kind) && (!floorId || floorOf(c.kind === 'room' ? c.id : (store.device(c.id) || {}).place) === floorId));
      const controls = h('div', { class: 'qr-controls no-print' },
        segmented([{ value: 'all', label: t('qr.all') }, { value: 'room', label: t('qr.rooms') }, { value: 'device', label: t('qr.devices') }], kind, (v) => { kind = v; draw(); }, t('qr.which')),
        hasPlan() ? (() => {
          const s = select([{ value: '', label: t('list.anyFloor') }].concat(S.floors.slice().reverse().map((f) => ({ value: f.id, label: f.name }))), floorId, { aria: { label: t('list.floor') } });
          s.addEventListener('change', () => { floorId = s.value; draw(); });
          return s;
        })() : null,
        h('span', { class: 'muted', text: tn('qr.count', list.length) }),
        h('button', { type: 'button', class: 'btn', on: { click: () => window.print() } }, icon('printer'), t('qr.print')));
      const sheet = h('div', { class: 'qr-sheet' }, list.map((c) => h('figure', { class: 'qr-card' },
        h('img', { src: c.svg, alt: t('qr.alt', { label: c.label }), loading: 'lazy' }),
        h('figcaption', { class: 'qr-label' }, h('strong', { text: c.kind === 'room' ? t('qr.ctaRoom') : t('qr.ctaDevice') }), h('span', { text: t('qr.scan') })))));
      box.replaceChildren(h('p', { class: 'lead muted no-print', text: t('qr.intro') }), controls, list.length ? sheet : emptyState(t('qr.none'), ''));
    };
    draw();
  }).catch(fail);
}

export { fmtDay };
