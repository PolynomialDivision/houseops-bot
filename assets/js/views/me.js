// The visitor: who they are, what they have, the language, and (admins) the way to set up.
import { h, icon, avatar, fill } from '../dom.js';
import { t, tn, lang } from '../i18n.js';
import { S, isMine, byUrgency } from '../store.js';
import { itemCard, emptyState } from '../ui.js';

export function mount(main) {
  const root = h('section', { class: 'me page' });
  main.append(root);

  function render() {
    const mine = S.items.filter(isMine).sort(byUrgency);
    const reported = S.items.filter((i) => i.reporter === S.me.account && !isMine(i));
    const done = S.recent.filter((i) => i.closed_by === S.me.account && i.status === 'done').length;
    const switchTo = (code) => { location.href = '?lang=' + code + '#/me'; };
    fill(root,
      h('header', { class: 'me-card' },
        avatar(S.me.name, 'big'),
        h('div', {},
          h('h1', { text: S.me.name }),
          h('p', { class: 'muted mono', text: S.me.account || S.me.login }),
          h('p', { class: 'badges' }, S.me.admin ? h('span', { class: 'badge admin' }, icon('shield'), t('me.admin')) : null,
            (S.me.groups || []).map((g) => h('span', { class: 'badge', text: g }))))),
      S.me.preview ? h('p', { class: 'note' }, icon('sparkle'), ' ', t('me.preview')) : null,
      !S.me.can_write ? h('p', { class: 'note warn', text: t('me.readOnly') }) : null,
      h('div', { class: 'me-stats' },
        h('a', { class: 'tile', href: '#/list?who=me' }, h('span', { class: 'tile-n', text: String(mine.length) }), h('span', { class: 'tile-label', text: t('me.yours') })),
        h('div', { class: 'tile' }, h('span', { class: 'tile-n', text: String(reported.length) }), h('span', { class: 'tile-label', text: t('me.reported') })),
        h('div', { class: 'tile tone-done' }, h('span', { class: 'tile-n', text: String(done) }), h('span', { class: 'tile-label', text: t('me.done') }))),
      h('section', { class: 'me-section' },
        h('h2', { text: t('me.yoursTitle') }),
        mine.length ? h('div', { class: 'cards grid' }, mine.map((i) => itemCard(i))) : emptyState(t('me.nothing'), t('me.nothingText'))),
      reported.length ? h('section', { class: 'me-section' }, h('h2', { text: t('me.reportedTitle') }), h('div', { class: 'cards grid' }, reported.slice(0, 6).map((i) => itemCard(i)))) : null,
      S.me.admin ? h('section', { class: 'me-section' },
        h('h2', { text: t('me.setup') }),
        h('div', { class: 'admin-tiles' },
          adminTile('devices', 'device', t('admin.devices'), tn('count.devices', S.devices.length)),
          adminTile('plans', 'wrench', t('admin.plans'), tn('count.plans', S.plans.length)),
          adminTile('responsibilities', 'people', t('admin.resp'), t('admin.respHint')),
          adminTile('settings', 'gear', t('admin.settings'), t('admin.settingsHint')),
          adminTile('qr', 'qr', t('admin.qr'), t('admin.qrHint')))) : null,
      h('section', { class: 'me-section' },
        h('h2', { text: t('me.language') }),
        h('div', { class: 'segmented', attrs: { role: 'group', 'aria-label': t('me.language') } },
          [['de', 'Deutsch'], ['en', 'English'], ['uk', 'Українська']].map(([code, label]) => h('button', { type: 'button', class: 'seg', lang: code, aria: { pressed: String(code === lang) }, text: label, on: { click: () => switchTo(code) } })))));
  }
  function adminTile(section, ic, title, hint) {
    return h('a', { class: 'admin-tile', href: '#/admin/' + section },
      h('span', { class: 'admin-ic', aria: { hidden: 'true' } }, icon(ic)),
      h('span', {}, h('strong', { text: title }), h('span', { class: 'muted small', text: hint })),
      icon('right', 'chev'));
  }
  render();
  return { onData: render, update: render, destroy() {} };
}
