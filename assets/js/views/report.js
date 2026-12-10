// Reporting something: a short form, prefilled from a room, a device or a QR link. Tapping the
// plan while reporting sets the exact spot.
import { h, icon } from '../dom.js';
import { t, kindLabel, priorityLabel, fmtDay } from '../i18n.js';
import * as api from '../api.js';
import { S, hasPlan, floorOf, room as getRoom, device as getDevice, devicesIn, createItem, addDays } from '../store.js';
import { chips, select, roomOptions, roomName, toast, fail, errorText, peekSheet, deviceEmoji } from '../ui.js';

let draft = null;

function fresh(params) {
  const d = params.device ? getDevice(params.device) : null;
  const kinds = S.me.house.kinds || [];
  const place = params.place || (d && d.place) || null;
  const point = params.point ? params.point.split(',').map(Number) : null;
  return {
    key: JSON.stringify(params),
    kind: params.kind || (d && kinds.some((k) => k.key === 'fault') ? 'fault' : S.me.house.default_kind),
    title: params.title || '',
    description: '',
    priority: 'normal',
    due: null,
    place: place && (getRoom(place) || floorOf(place)) ? place : null,
    place_text: place && !getRoom(place) && !floorOf(place) ? place : '',
    point: point && point.length === 2 && point.every(isFinite) ? point : null,
    device_id: d ? d.id : null,
    photos: [],
    busy: false,
  };
}

export function render(body, ctx, params) {
  const key = JSON.stringify(params);
  if (!draft || draft.key !== key) {
    if (draft) draft.photos.forEach((p) => URL.revokeObjectURL(p.url));
    draft = fresh(params);
  }
  if (!S.me.can_write) {
    body.append(h('header', { class: 'sheet-head' }, h('h2', { text: t('report.title') })),
      h('p', { class: 'note' }, t('report.cannot')));
    return;
  }
  const D = draft;
  const form = h('form', { class: 'report-form', novalidate: true });
  const markDirty = () => form.classList.add('is-dirty');
  form.addEventListener('input', markDirty);

  const d = D.device_id != null ? getDevice(D.device_id) : null;
  form.append(h('header', { class: 'sheet-head' },
    h('p', { class: 'eyebrow', text: t('report.eyebrow') }),
    h('h2', { text: d ? t('report.aboutDevice', { name: d.name }) : t('report.title') })));

  // what is it
  const kinds = (S.me.house.kinds || []).map((k) => ({ value: k.key, label: kindLabel(k.key), emoji: k.emoji }));
  form.append(h('fieldset', { class: 'fs' }, h('legend', { text: t('report.what') }),
    chips('kind', kinds, D.kind, (v) => { D.kind = v; markDirty(); }, { label: t('report.what'), class: 'kind-chips' })));

  const title = h('input', { type: 'text', name: 'title', value: D.title, required: true, maxLength: 200, autocomplete: 'off',
    placeholder: d ? t('report.titleDevice', { name: d.name }) : t('report.titlePh'), data: { autofocus: '' },
    on: { input: () => { D.title = title.value; title.removeAttribute('aria-invalid'); } } });
  form.append(h('div', { class: 'field' }, h('label', { attrs: { for: 'r-title' }, text: t('report.titleLabel') }), Object.assign(title, { id: 'r-title' })));

  const note = h('textarea', { id: 'r-note', rows: 2, value: D.description, placeholder: t('report.notePh'), on: { input: () => { D.description = note.value; } } });
  form.append(h('div', { class: 'field' }, h('label', { attrs: { for: 'r-note' } }, t('report.note'), h('span', { class: 'optional', text: t('optional') })), note));

  // where
  form.append(placeBlock(ctx, D, markDirty, () => rerender()));

  // urgency
  const prios = ['low', 'normal', 'high', 'urgent'].map((p) => ({ value: p, label: priorityLabel(p), tone: p === 'urgent' ? 'urgent' : p === 'high' ? 'attention' : null, emoji: p === 'urgent' ? '❗' : null }));
  form.append(h('fieldset', { class: 'fs' }, h('legend', { text: t('report.urgency') }),
    chips('prio', prios, D.priority, (v) => { D.priority = v; markDirty(); rerenderHint(); }, { label: t('report.urgency'), class: 'prio-chips' }),
    h('p', { class: 'hint', id: 'prio-hint', text: D.priority === 'urgent' ? t('report.urgentHint') : '' })));
  function rerenderHint() { const p = form.querySelector('#prio-hint'); if (p) p.textContent = D.priority === 'urgent' ? t('report.urgentHint') : ''; }

  // due
  const dueInput = h('input', { type: 'date', id: 'r-due', value: D.due || '', min: S.today, on: { change: () => { D.due = dueInput.value || null; syncDue(); markDirty(); } } });
  const dueOpts = [{ value: '', label: t('due.none') }, { value: S.today, label: t('due.todayShort') }, { value: addDays(S.today, 1), label: t('due.tomorrowShort') }, { value: addDays(S.today, 7), label: t('due.week') }];
  const dueChips = chips('due', dueOpts, D.due && dueOpts.some((o) => o.value === D.due) ? D.due : D.due ? null : '', (v) => { D.due = v || null; dueInput.value = v; markDirty(); }, { label: t('report.due'), class: 'due-chips' });
  function syncDue() { dueChips.querySelectorAll('input').forEach((i) => { i.checked = i.value === (D.due || ''); }); }
  form.append(h('fieldset', { class: 'fs' }, h('legend', {}, t('report.due'), h('span', { class: 'optional', text: t('optional') })),
    h('div', { class: 'due-row' }, dueChips, h('label', { class: 'sr-only', attrs: { for: 'r-due' }, text: t('report.dueDate') }), dueInput)));

  // photos
  form.append(photoBlock(D, markDirty));

  // send
  const submit = h('button', { type: 'submit', class: 'btn primary block', disabled: D.busy }, icon('send'), t('report.send'));
  form.append(h('div', { class: 'form-foot' },
    h('button', { type: 'button', class: 'btn quiet', text: t('cancel'), on: { click: () => { draft = null; ctx.closeSheet(); } } }), submit));

  form.addEventListener('submit', async (e) => {
    e.preventDefault();
    if (!D.title.trim()) {
      title.setAttribute('aria-invalid', 'true');
      title.focus();
      toast(t('report.needTitle'), { tone: 'bad' });
      return;
    }
    D.busy = true;
    submit.disabled = true;
    submit.classList.add('busy');
    const fields = {
      title: D.title.trim(), kind: D.kind, priority: D.priority, description: D.description.trim(),
      place: D.place, point: D.place && getRoom(D.place) ? D.point : null,
      place_text: D.place ? null : (D.place_text.trim() || null), device_id: D.device_id, due: D.due,
    };
    try {
      const item = await createItem(fields);
      const photos = D.photos.slice();
      let failed = 0;
      for (const p of photos) {
        try { await api.upload(item.id, p.file); } catch (err) { failed += 1; console.error(err); }
      }
      photos.forEach((p) => URL.revokeObjectURL(p.url));
      draft = null;
      toast(failed ? t('report.donePhotosFailed', { id: item.id, n: failed }) : t('report.done', { id: item.id }), { tone: failed ? 'bad' : 'ok' });
      if (ctx.floor()) ctx.floor().clearPoint();
      ctx.go('/item/' + item.id, { replace: true });
    } catch (err) {
      D.busy = false;
      submit.disabled = false;
      submit.classList.remove('busy');
      toast(errorText(err), { tone: 'bad' });
    }
  });

  body.append(form);
  function rerender() { body.replaceChildren(); render(body, ctx, params); }
}

function placeBlock(ctx, D, markDirty, rerender) {
  const box = h('fieldset', { class: 'fs place-fs' }, h('legend', { text: t('report.where') }));
  if (hasPlan()) {
    const sel = select([{ value: '', label: t('report.noPlace') }].concat(roomOptions(true)), D.place || '', { id: 'r-place' });
    sel.addEventListener('change', () => {
      D.place = sel.value || null;
      D.point = null;
      if (D.device_id != null) { const d = getDevice(D.device_id); if (d && d.place !== D.place) D.device_id = null; }
      if (ctx.floor()) ctx.floor().clearPoint();
      markDirty();
      rerender();
    });
    box.append(h('label', { class: 'sr-only', attrs: { for: 'r-place' }, text: t('report.where') }), sel);
    const r = D.place && getRoom(D.place);
    if (r) {
      const spot = h('div', { class: 'spot-row' },
        h('button', { type: 'button', class: ['btn', 'quiet', 'small', D.point && 'is-set'], on: { click: async () => {
          const fv = ctx.showFloor(r.floor);
          peekSheet(true);
          const res = await fv.pick(r.id);
          peekSheet(false);
          if (res) {
            D.place = res.room;
            D.point = res.point;
            markDirty();
          }
          rerender();
        } } }, icon('pin'), D.point ? t('report.spotSet') : t('report.spot')),
        D.point ? h('button', { type: 'button', class: 'link-btn', text: t('report.spotClear'), on: { click: () => { D.point = null; if (ctx.floor()) ctx.floor().clearPoint(); rerender(); } } }) : null);
      box.append(spot);
      if (D.point && ctx.floor()) ctx.floor().plan.showPoint(D.point);
    }
  } else {
    const input = h('input', { type: 'text', id: 'r-where', value: D.place_text, attrs: { list: 'r-locations' }, placeholder: t('report.wherePh'), on: { input: () => { D.place_text = input.value; } } });
    box.append(h('label', { class: 'sr-only', attrs: { for: 'r-where' }, text: t('report.where') }), input,
      h('datalist', { id: 'r-locations' }, (S.me.house.locations || []).map((l) => h('option', { value: l }))));
  }
  // a device there
  const devices = D.place && getRoom(D.place) ? devicesIn(D.place) : (!hasPlan() || !D.place ? S.devices : []);
  if (devices.length) {
    const opts = [{ value: '', label: t('report.noDevice') }].concat(devices.map((d) => ({ value: String(d.id), label: deviceEmoji(d.kind) + ' ' + d.name })));
    const dsel = select(opts, D.device_id != null ? String(D.device_id) : '', { id: 'r-device' });
    dsel.addEventListener('change', () => { D.device_id = dsel.value ? Number(dsel.value) : null; markDirty(); });
    box.append(h('div', { class: 'field compact' }, h('label', { attrs: { for: 'r-device' } }, t('report.device'), h('span', { class: 'optional', text: t('optional') })), dsel));
  }
  return box;
}

function photoBlock(D, markDirty) {
  const box = h('fieldset', { class: 'fs' }, h('legend', {}, t('report.photos'), h('span', { class: 'optional', text: t('optional') })));
  const thumbs = h('div', { class: 'photo-thumbs' });
  const add = (files) => {
    Array.from(files || []).forEach((file) => {
      if (!/^image\//.test(file.type) && !/\.(heic|heif)$/i.test(file.name)) return;
      D.photos.push({ file, url: URL.createObjectURL(file) });
    });
    markDirty();
    draw();
  };
  const camera = h('input', { type: 'file', accept: 'image/*', class: 'sr-only', id: 'r-camera', attrs: { capture: 'environment' }, on: { change: () => { add(camera.files); camera.value = ''; } } });
  const files = h('input', { type: 'file', accept: 'image/*', multiple: true, class: 'sr-only', id: 'r-files', on: { change: () => { add(files.files); files.value = ''; } } });
  function draw() {
    thumbs.replaceChildren(...D.photos.map((p, k) => h('figure', { class: 'thumb' },
      h('img', { src: p.url, alt: p.file.name }),
      h('button', { type: 'button', class: 'thumb-x', aria: { label: t('photo.remove') + ': ' + p.file.name }, on: { click: () => { URL.revokeObjectURL(p.url); D.photos.splice(k, 1); draw(); } } }, icon('close')))));
  }
  draw();
  box.append(thumbs, h('div', { class: 'photo-btns' },
    camera, h('button', { type: 'button', class: 'btn quiet small', on: { click: () => camera.click() } }, icon('camera'), t('report.camera')),
    files, h('button', { type: 'button', class: 'btn quiet small', on: { click: () => files.click() } }, icon('image'), t('report.files'))));
  return box;
}

export { fmtDay, roomName };
