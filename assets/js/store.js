// What the page knows, in memory only (never in localStorage): the visitor, the building,
// the open and recently finished items, devices and maintenance plans. Views read it and
// subscribe to changes; writes go through the API and update it (optimistically where it is
// safe, rolled back on an error).
import * as api from './api.js';

export const S = {
  me: null,
  today: null,
  model: null,          // the building model (house-plan/1) or null
  floors: [],           // [{id, name, level}] sorted bottom to top
  rooms: [],            // from /api/places
  items: [],            // open and in progress
  recent: [],           // done or closed in the last weeks
  devices: [],
  plans: [],
  people: null,
  groups: null,
  version: 0,
  ready: false,
};

const listeners = new Set();
export function subscribe(fn) { listeners.add(fn); return () => listeners.delete(fn); }
function emit(what) { listeners.forEach((fn) => { try { fn(what); } catch (e) { console.error(e); } }); }

const RECENT_DAYS = 21;

export async function boot() {
  S.me = await api.get('/api/me');
  S.today = S.me.today || isoDay(new Date());
  S.version = S.me.version;
  const jobs = [api.get('/api/places'), loadWork()];
  if (S.me.house.building) jobs.push(api.get('/api/building').catch(() => null));
  const [places, , building] = await Promise.all(jobs);
  S.floors = (places.floors || []).slice().sort((a, b) => a.level - b.level);
  S.rooms = places.rooms || [];
  S.model = building ? building.model : null;
  index();
  S.ready = true;
}

async function loadWork() {
  const [open, closed, devices, plans] = await Promise.all([
    api.get('/api/items'),
    api.get('/api/items?status=closed&limit=200'),
    api.get('/api/devices'),
    api.get('/api/plans'),
  ]);
  S.items = open.items;
  const since = Date.now() - RECENT_DAYS * 86400e3;
  S.recent = closed.items.filter((i) => i.closed_at && Date.parse(i.closed_at) >= since);
  S.devices = devices.devices;
  S.plans = plans.plans;
  S.version = Math.max(S.version, open.version || 0);
}

/** Everything again (after the version moved). */
export async function reload() {
  const me = await api.get('/api/me');
  S.me = me;
  S.today = me.today || S.today;
  await loadWork();
  S.version = Math.max(S.version, me.version);
  emit('data');
}

export async function pollVersion() {
  const { version } = await api.get('/api/version');
  if (version !== S.version) {
    S.version = version;
    await reload();
    return true;
  }
  return false;
}

let roomIndex = new Map(), floorIndex = new Map();
function index() {
  roomIndex = new Map(S.rooms.map((r) => [r.id, r]));
  floorIndex = new Map(S.floors.map((f) => [f.id, f]));
}
export const room = (id) => roomIndex.get(id) || null;
export const floor = (id) => floorIndex.get(id) || null;
/** The floor a place is on (a floor's id, or a room's). */
export function floorOf(place) {
  if (!place) return null;
  if (floorIndex.has(place)) return place;
  const r = roomIndex.get(place);
  return r ? r.floor : null;
}
export const hasPlan = () => !!(S.model && S.floors.length);
export const roomsOn = (floorId) => S.rooms.filter((r) => r.floor === floorId);

export const isOpen = (i) => i.status === 'open' || i.status === 'in_progress';
export const isOverdue = (i) => isOpen(i) && !!i.due && i.due < S.today;
export const isMine = (i) => !!S.me.account && i.assignee === S.me.account;
/** The item's tone: urgent (red), attention (amber), done (green), neutral. */
export function tone(i) {
  if (!isOpen(i)) return 'done';
  if (i.priority === 'urgent') return 'urgent';
  if (isOverdue(i) || i.priority === 'high') return 'attention';
  return 'neutral';
}
const RANK = { urgent: 0, attention: 1, neutral: 2, done: 3 };
export const toneRank = (t) => RANK[t];
/** Most pressing first: urgent, overdue, high, due soon, newest. */
export function byUrgency(a, b) {
  return (RANK[tone(a)] - RANK[tone(b)]) ||
    ((isOverdue(b) ? 1 : 0) - (isOverdue(a) ? 1 : 0)) ||
    ((a.due || '9999') < (b.due || '9999') ? -1 : (a.due || '9999') > (b.due || '9999') ? 1 : 0) ||
    (b.id - a.id);
}
export function worstTone(items) {
  let best = null;
  for (const i of items) { const t = tone(i); if (best === null || RANK[t] < RANK[best]) best = t; }
  return best;
}

/** Items whose place is this floor or one of its rooms. */
export const itemsOnFloor = (floorId, list) => (list || S.items).filter((i) => floorOf(i.place) === floorId);
export const itemsIn = (roomId, list) => (list || S.items).filter((i) => i.place === roomId);
export const devicesIn = (roomId) => S.devices.filter((d) => d.place === roomId);
export const devicesOnFloor = (floorId) => S.devices.filter((d) => floorOf(d.place) === floorId);
export const device = (id) => S.devices.find((d) => d.id === Number(id)) || null;

/** Where a plan is: its own place, else its device's. */
export function planPlace(p) {
  if (p.place) return p.place;
  const d = p.device_id != null ? device(p.device_id) : null;
  return d ? d.place : null;
}
/** A plan is due when its item is raised or its day has come. */
export const planDue = (p) => p.active && (p.open_item != null || (p.next_due && p.next_due <= S.today));
export const planOverdue = (p) => p.active && !!p.next_due && p.next_due < S.today;
export const plansIn = (place) => S.plans.filter((p) => planPlace(p) === place);
export const plansOnFloor = (floorId) => S.plans.filter((p) => floorOf(planPlace(p)) === floorId);

export function isoDay(d) {
  const z = (n) => String(n).padStart(2, '0');
  return d.getFullYear() + '-' + z(d.getMonth() + 1) + '-' + z(d.getDate());
}
export function addDays(day, n) {
  const d = new Date(day + 'T12:00:00');
  d.setDate(d.getDate() + n);
  return isoDay(d);
}

// ── writes ──────────────────────────────────────────────────────────────────

function putItem(item) {
  const lists = [S.items, S.recent];
  lists.forEach((l) => { const k = l.findIndex((x) => x.id === item.id); if (k >= 0) l.splice(k, 1); });
  (isOpen(item) ? S.items : S.recent).unshift(item);
}

/** Runs `request`, showing `guess` (a changed copy of the item) at once; rolls back on error. */
async function optimistic(id, guess, request) {
  const before = S.items.find((x) => x.id === id) || S.recent.find((x) => x.id === id);
  if (before && guess) { putItem(Object.assign({}, before, guess)); emit('items'); }
  try {
    const item = await request();
    putItem(item);
    emit('items');
    return item;
  } catch (e) {
    if (before) { putItem(before); emit('items'); }
    throw e;
  }
}

const ACTION_GUESS = {
  take: () => ({ assignee: S.me.account, assignee_name: S.me.name, status: 'in_progress' }),
  release: () => ({ assignee: null, assignee_name: null, status: 'open' }),
  start: () => ({ status: 'in_progress' }),
  done: () => ({ status: 'done', closed_at: new Date().toISOString() }),
  close: () => ({ status: 'closed', closed_at: new Date().toISOString() }),
  reopen: () => ({ status: 'open', closed_at: null }),
};

export function itemAction(id, action) {
  return optimistic(id, ACTION_GUESS[action] && ACTION_GUESS[action](), () => api.post('/api/items/' + id + '/action', { action }));
}

export function editItem(id, fields) {
  return optimistic(id, fields, () => api.patch('/api/items/' + id, fields));
}

export async function createItem(fields) {
  const item = await api.post('/api/items', fields);
  putItem(item);
  emit('items');
  return item;
}

export async function deleteItem(id) {
  await api.del('/api/items/' + id);
  S.items = S.items.filter((x) => x.id !== id);
  S.recent = S.recent.filter((x) => x.id !== id);
  emit('items');
}

/** Items and plans again (after a maintenance round or a device change). */
export async function refreshWork() {
  await loadWork();
  emit('data');
}

export async function people() {
  if (!S.people) S.people = (await api.get('/api/people')).people;
  return S.people;
}
export async function groups() {
  if (!S.groups) S.groups = (await api.get('/api/groups')).groups;
  return S.groups;
}
