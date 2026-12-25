// The page's words, German, English and Ukrainian: one table per language (strings.js keeps them
// apart from the mechanics here). The language is the page's <html lang>, which the server chose
// by the house's convention (?lang=, the house_lang cookie, the browser).
import { S } from './store.js';
import { de, en, uk } from './strings.js';

const TABLES = { de, en, uk };
export const lang = TABLES[document.documentElement.lang] ? document.documentElement.lang : 'en';
const table = TABLES[lang];
const locale = { de: 'de-DE', en: 'en-GB', uk: 'uk-UA' }[lang];
const plural = new Intl.PluralRules(locale);

export function t(key, params) {
  let s = table[key];
  if (s == null) s = en[key];
  if (s == null) { console.warn('i18n: missing', key); return key; }
  if (params) s = s.replace(/\{(\w+)\}/g, (m, k) => (params[k] != null ? String(params[k]) : m));
  return s;
}

/** A count with the right form: key.one / key.few / key.other, {n} in it. */
export function tn(key, n, params) {
  const form = key + '.' + plural.select(n);
  return t(table[form] != null ? form : key + '.other', Object.assign({ n: fmtNum(n) }, params || {}));
}

export const fmtNum = (n) => new Intl.NumberFormat(locale).format(n);

export function kind(key) {
  const k = ((S.me && S.me.house.kinds) || []).find((x) => x.key === key);
  return k || { key, label: key || '—', emoji: '•' };
}
export const kindLabel = (key) => { const k = kind(key); return k['label_' + lang] || k.label; };
export const kindEmoji = (key) => kind(key).emoji || '•';
export const statusLabel = (s) => t('status.' + s);
export const priorityLabel = (p) => t('prio.' + p);
export const deviceStateLabel = (s) => t('dstate.' + s);
/** A device's kind in words for the common ones ("heating" → "Heizung"); any other kind as typed. */
export const deviceKindLabel = (k) => {
  const key = 'dkind.' + String(k || '').trim().toLowerCase();
  return table[key] || en[key] || k || '';
};
/** An API error's code in words; '' for one the page does not know. */
export const errorLabel = (code) => table['err.' + code] || en['err.' + code] || '';
export const roomKindLabel = (k) => t('rkind.' + (k || 'room'));

const dayFmt = new Intl.DateTimeFormat(locale, { weekday: 'short', day: 'numeric', month: 'short' });
const dayYearFmt = new Intl.DateTimeFormat(locale, { day: 'numeric', month: 'short', year: 'numeric' });
const longFmt = new Intl.DateTimeFormat(locale, { weekday: 'long', day: 'numeric', month: 'long' });
const timeFmt = new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit' });
const monthFmt = new Intl.DateTimeFormat(locale, { month: 'short' });
const rel = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' });

const asDate = (day) => new Date(day + 'T12:00:00');
/** Days from today to `day` (negative: past). */
export function daysFrom(day) {
  return Math.round((asDate(day) - asDate(S.today)) / 86400e3);
}
export function fmtDay(day) {
  if (!day) return '';
  const d = asDate(day);
  return d.getFullYear() === asDate(S.today).getFullYear() ? dayFmt.format(d) : dayYearFmt.format(d);
}
export const fmtDayLong = (day) => longFmt.format(asDate(day));
export const dayNumber = (day) => String(asDate(day).getDate());
export const monthShort = (day) => monthFmt.format(asDate(day));
/** today, tomorrow, in 3 days, 2 days ago; further away: the date. */
export function relDay(day) {
  const n = daysFrom(day);
  if (Math.abs(n) <= 6) return rel.format(n, 'day');
  return fmtDay(day);
}
/** What a due day says for an open item. */
export function dueText(day) {
  const n = daysFrom(day);
  if (n < 0) return tn('due.overdue', -n);
  if (n === 0) return t('due.today');
  if (n === 1) return t('due.tomorrow');
  if (n <= 6) return t('due.in', { when: rel.format(n, 'day') });
  return t('due.on', { day: fmtDay(day) });
}
/** A moment, said relatively: just now, 5 minutes ago, yesterday 14:02, Tue 3 Dec. */
export function ago(at) {
  if (!at) return '';
  const d = new Date(at), s = (Date.now() - d) / 1000;
  if (s < 50) return t('time.now');
  if (s < 3600) return rel.format(-Math.round(s / 60), 'minute');
  const today = asDate(S.today);
  const days = Math.round((new Date(d.getFullYear(), d.getMonth(), d.getDate(), 12) - today) / 86400e3);
  if (days === 0) return rel.format(-Math.round(s / 3600), 'hour');
  if (days === -1) return t('time.yesterday', { time: timeFmt.format(d) });
  return fmtDay(isoLocal(d));
}
export const fmtTime = (at) => timeFmt.format(new Date(at));
function isoLocal(d) {
  const z = (n) => String(n).padStart(2, '0');
  return d.getFullYear() + '-' + z(d.getMonth() + 1) + '-' + z(d.getDate());
}

/** Greeting by the hour. */
export function greeting(name) {
  const hr = new Date().getHours();
  const key = hr < 5 ? 'hello.night' : hr < 11 ? 'hello.morning' : hr < 17 ? 'hello.day' : hr < 22 ? 'hello.evening' : 'hello.night';
  return t(key, { name });
}

/** A list in words: a, b and c. */
export function listOf(parts) {
  try { return new Intl.ListFormat(locale, { style: 'long', type: 'conjunction' }).format(parts); } catch (e) { return parts.join(', '); }
}
