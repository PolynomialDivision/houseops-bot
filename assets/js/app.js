// The page: shell, navigation, the router (URL state in the hash, so links from Matrix cards
// and QR codes land in the right place), polling for changes.
import { h, icon, $, avatar, focusFirst } from './dom.js';
import { t, lang } from './i18n.js';
import * as store from './store.js';
import { S, hasPlan, floorOf } from './store.js';
import { showSheet, hideSheet, sheetKey, toast, errorText, emptyState } from './ui.js';
import * as house from './views/house.js';
import * as floorView from './views/floor.js';
import * as listView from './views/list.js';
import * as maintenance from './views/maintenance.js';
import * as meView from './views/me.js';
import * as admin from './views/admin.js';
import * as roomSheet from './views/room.js';
import * as itemSheet from './views/item.js';
import * as reportSheet from './views/report.js';

const main = document.getElementById('main');
let base = null;          // {key, view, hash}
let sheetSpec = null;     // the sheet's route: {key, label, build}

/** The router's context for views. */
export const ctx = {
  go(hash, opts) {
    if (opts && opts.replace) history.replaceState(null, '', '#' + hash.replace(/^#/, ''));
    else location.hash = hash.replace(/^#?/, '#');
    if (opts && opts.replace) route();
  },
  baseHash: () => (base ? base.hash : '/'),
  /** The view's own state changed (filters): the address follows, nothing is re-rendered. */
  setHash(hash) {
    history.replaceState(null, '', '#' + hash);
    if (base) base.hash = hash;
  },
  closeSheet() { ctx.go(ctx.baseHash()); },
  /** The floor view, when it is the view beneath. */
  floor: () => (base && base.key === 'floor' ? base.view : null),
  /** Shows the floor `id` beneath the sheet (for pointing at a spot), keeping the sheet. */
  showFloor(id) {
    const hash = '/floor/' + encodeURIComponent(id);
    if (base && base.key === 'floor') { base.hash = hash; base.view.update({ id }); return base.view; }
    mountBase('floor', floorView, { id }, hash);
    return base.view;
  },
  refreshSheet() { if (sheetSpec) showSheet(sheetSpec.key, sheetSpec.label, sheetSpec.build, () => ctx.closeSheet()); },
};

function parse() {
  const raw = location.hash.replace(/^#/, '') || '/';
  const [path, query] = raw.split('?');
  const parts = path.split('/').filter(Boolean).map(decodeURIComponent);
  const params = Object.fromEntries(new URLSearchParams(query || ''));
  return { raw, parts, params };
}

function mountBase(key, module, params, hash) {
  if (base && base.key === key) {
    base.hash = hash;
    if (base.view.update) base.view.update(params);
    return false;
  }
  if (base && base.view.destroy) base.view.destroy();
  main.replaceChildren();
  main.className = 'view-' + key.split(':')[0];
  base = { key, hash, view: module.mount(main, ctx, params) || {} };
  setNav(key.split(':')[0]);
  window.scrollTo(0, 0);
  return true;
}

function setNav(section) {
  const map = { house: 'house', floor: 'house', list: 'list', maintenance: 'maintenance', me: 'me', admin: 'me' };
  document.querySelectorAll('#tabs a').forEach((a) => {
    if (a.dataset.tab === map[section]) a.setAttribute('aria-current', 'page'); else a.removeAttribute('aria-current');
  });
}

function defaultBase() {
  if (hasPlan()) return ['house', house, {}, '/'];
  return ['list', listView, {}, '/list'];
}

function route() {
  const { parts, params } = parse();
  const [head, a, b, c] = parts;
  let wantSheet = null;
  const keepBase = () => { if (!base) mountBase(...defaultBase()); };

  switch (head) {
    case undefined:
      if (hasPlan()) mountBase('house', house, {}, '/');
      else mountBase('list', listView, params, '/list');
      break;
    case 'floor':
      if (!hasPlan() || !store.floor(a)) { ctx.go('/', { replace: true }); return; }
      mountBase('floor', floorView, { id: a, room: b === 'room' ? c : null, params }, '/floor/' + encodeURIComponent(a) + (params.layers ? '?layers=' + params.layers : ''));
      if (b === 'room' && c) wantSheet = { key: 'room:' + c, build: (body) => roomSheet.render(body, ctx, c), label: t('room.sheet') };
      break;
    case 'room': {
      const f = floorOf(a);
      if (hasPlan() && f) { ctx.go('/floor/' + encodeURIComponent(f) + '/room/' + encodeURIComponent(a), { replace: true }); return; }
      ctx.go('/list?room=' + encodeURIComponent(a), { replace: true });
      return;
    }
    case 'item': {
      const id = Number(a);
      if (!base) {
        const it = S.items.find((x) => x.id === id) || S.recent.find((x) => x.id === id);
        const f = it && hasPlan() && floorOf(it.place);
        if (f) mountBase('floor', floorView, { id: f, item: id }, '/floor/' + encodeURIComponent(f));
        else keepBase();
      } else if (base.view.highlight) base.view.highlight({ item: id });
      wantSheet = { key: 'item:' + id, build: (body) => itemSheet.render(body, ctx, id), label: t('item.sheet') };
      break;
    }
    case 'report': {
      if (!base) {
        const d = params.device && store.device(params.device);
        const f = hasPlan() && floorOf(params.place || (d && d.place));
        if (f) mountBase('floor', floorView, { id: f, room: store.room(params.place) ? params.place : (d && d.place) }, '/floor/' + encodeURIComponent(f));
        else keepBase();
      }
      wantSheet = { key: 'report:' + JSON.stringify(params), build: (body) => reportSheet.render(body, ctx, params), label: t('report.sheet') };
      break;
    }
    case 'list':
      mountBase('list', listView, params, '/list' + (Object.keys(params).length ? '?' + new URLSearchParams(params) : ''));
      break;
    case 'maintenance':
      mountBase('maintenance', maintenance, params, '/maintenance');
      break;
    case 'device':
      if (!base) mountBase('maintenance', maintenance, {}, '/maintenance');
      wantSheet = { key: 'device:' + a, build: (body) => maintenance.renderDevice(body, ctx, Number(a)), label: t('device.sheet') };
      break;
    case 'me':
      mountBase('me', meView, params, '/me');
      break;
    case 'admin':
      if (!S.me.admin) { ctx.go('/me', { replace: true }); return; }
      mountBase('admin:' + (a || 'devices'), admin, { section: a || 'devices', params }, '/admin/' + (a || 'devices'));
      break;
    default:
      ctx.go('/', { replace: true });
      return;
  }
  if (wantSheet) {
    if (!sheetSpec || sheetSpec.key !== wantSheet.key) {
      sheetSpec = wantSheet;
      showSheet(wantSheet.key, wantSheet.label, wantSheet.build, () => ctx.closeSheet());
    }
  } else if (sheetKey()) {
    sheetSpec = null;
    hideSheet();
    if (base && base.view.highlight) base.view.highlight({});
  }
  document.body.classList.toggle('sheet-open', !!wantSheet);
}

// ── shell ─────────────────────────────────────────────────────────────────

function shell() {
  const body = document.body;
  const homeUrl = body.dataset.homeUrl, homeName = body.dataset.homeName;
  const bar = $('#bar');
  const brand = h('a', { class: 'brand', href: '#/' },
    h('span', { class: 'brand-mark', aria: { hidden: 'true' } }, icon('layers')),
    h('span', { class: 'brand-name', text: S.me.house.name || t('app.name') }));
  bar.replaceChildren(...[
    homeUrl ? h('a', { class: 'h-home', href: homeUrl, title: t('home.title') }, h('span', { aria: { hidden: 'true' }, text: '⌂' }), ' ', homeName) : null,
    brand,
    h('nav', { class: 'h-lang', aria: { label: t('lang.label') } },
      ...[['de', 'DE'], ['en', 'EN'], ['uk', 'УКР']].map(([code, label]) => h('a', {
        href: '?lang=' + code + location.hash, hreflang: code, lang: code, text: label,
        aria: { current: code === lang ? 'true' : null },
        on: { click: (e) => { e.preventDefault(); location.href = '?lang=' + code + location.hash; } },
      })))].filter(Boolean));
  const skip = $('.skip');
  skip.textContent = t('skip');
  skip.addEventListener('click', (e) => { e.preventDefault(); main.focus(); });
  const tabs = $('#tabs');
  const tab = (key, href, ic, label, extra) => h('a', { href, data: { tab: key } }, extra || icon(ic), h('span', { text: label }));
  tabs.replaceChildren(...[
    hasPlan() ? tab('house', '#/', 'house', t('nav.house')) : null,
    tab('list', '#/list', 'list', t('nav.list')),
    tab('maintenance', '#/maintenance', 'wrench', t('nav.maintenance')),
    tab('me', '#/me', 'user', S.me.admin ? t('nav.admin') : t('nav.me'), avatar(S.me.name, 'tab-avatar'))].filter(Boolean));
  tabs.setAttribute('aria-label', t('nav.label'));
  document.title = (S.me.house.name || t('app.name'));
  if (S.me.can_write) {
    const fab = h('a', { class: 'fab', href: '#/report', aria: { label: t('report.new') } }, icon('plus'), h('span', { class: 'fab-label', text: t('report.short') }));
    document.body.append(fab);
  }
  if (S.me.preview) document.body.classList.add('is-preview');
}

// ── polling ───────────────────────────────────────────────────────────────

let pollTimer = null;
function schedulePoll(ms) {
  clearTimeout(pollTimer);
  pollTimer = setTimeout(poll, ms);
}
async function poll() {
  if (document.hidden) { schedulePoll(15000); return; }
  try {
    if (await store.pollVersion()) onData();
    schedulePoll(8000);
  } catch (e) {
    schedulePoll(30000);
  }
}
function onData() {
  if (base && base.view.onData) base.view.onData();
  if (sheetSpec && !document.querySelector('.sheet .is-dirty')) ctx.refreshSheet();
}

async function start() {
  try {
    await store.boot();
  } catch (e) {
    main.replaceChildren(h('div', { class: 'boot-error' }, emptyState(t('boot.failed'), errorText(e),
      h('button', { type: 'button', class: 'btn', text: t('retry'), on: { click: () => location.reload() } }))));
    return;
  }
  document.body.classList.remove('booting');
  shell();
  store.subscribe((what) => { if (what === 'items' || what === 'data') onData(); });
  window.addEventListener('hashchange', () => route());
  document.addEventListener('visibilitychange', () => { if (!document.hidden) schedulePoll(200); });
  route();
  schedulePoll(8000);
}

window.addEventListener('error', (e) => console.error(e.error || e.message));
start();

export { toast, focusFirst };
