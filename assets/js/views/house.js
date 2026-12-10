// The start: the building as its floors stacked (pseudo-isometric), each floor with a quiet
// state, and what needs attention beside it.
import { h, icon, reducedMotion } from '../dom.js';
import { t, tn, greeting, fmtDayLong, listOf } from '../i18n.js';
import { S, itemsOnFloor, worstTone, isOverdue, isMine, byUrgency, plansOnFloor, planDue, planOverdue, isOpen, floorOf, tone } from '../store.js';
import { floorSVG, buildingBox } from '../plan.js';
import { itemCard, emptyState } from '../ui.js';

export function mount(main, ctx) {
  const root = h('section', { class: 'house' });
  main.append(root);
  let leaving = false;

  function render() {
    const open = S.items;
    const urgent = open.filter((i) => i.priority === 'urgent');
    const overdue = open.filter(isOverdue);
    const mine = open.filter(isMine);
    const dueMaint = S.plans.filter(planDue);
    const summary = [tn('count.open', open.length)];
    if (urgent.length) summary.push(tn('count.urgent', urgent.length));
    if (dueMaint.length) summary.push(tn('count.maintDue', dueMaint.length));

    const hero = h('header', { class: 'house-hero' },
      h('p', { class: 'eyebrow', text: fmtDayLong(S.today) }),
      h('h1', { text: greeting(S.me.name) }),
      h('p', { class: 'hero-summary', text: open.length ? listOf(summary) : t('house.calm') }));

    root.replaceChildren(hero, h('div', { class: 'house-grid' }, stack(), attention(urgent, overdue, dueMaint, mine)));
    layout();
  }

  // The stack's size: the plates as large as the column allows, the floors as close as they must
  // be for all of them to fit the window below the greeting (on a phone the page may scroll, so
  // there only the room the floor tags need decides).
  function layout() {
    const list = root.querySelector('.stack');
    if (!list) return;
    const n = list.children.length, ar = +list.dataset.ar || 1;
    const wide = window.innerWidth >= 900;
    const k = 0.336 + 0.429 / ar; // projected height of a plate per px of its width (57° / -38°)
    const tags = Array.from(list.querySelectorAll('.slab-tag'));
    const rowMin = Math.max(30, ...tags.map((t_) => t_.offsetHeight + 4));
    let plate = Math.min(list.parentElement.clientWidth * 0.42, wide ? 270 : 220);
    const top = list.getBoundingClientRect().top + window.scrollY;
    const avail = wide ? Math.max(320, window.innerHeight - top - 28) : Math.max(window.innerHeight * 0.9, 420);
    const height = (p, r) => p * k + (n - 1) * r + 16;
    // first the floors closer together (down to a third of a plate apart, so each still shows
    // a good strip), then smaller plates
    let row = Math.max(rowMin, plate * 0.42);
    if (height(plate, row) > avail) row = Math.max(rowMin, plate * 0.3, Math.min(row, (avail - plate * k - 16) / Math.max(1, n - 1)));
    if (height(plate, row) > avail) {
      plate = Math.max(110, (avail - 16) / (k + (n - 1) * 0.3));
      row = Math.max(rowMin, plate * 0.3);
      if (height(plate, row) > avail) plate = Math.max(110, (avail - 16 - (n - 1) * row) / k);
    }
    const half = plate * k / 2;
    list.style.setProperty('--plate', plate.toFixed(1) + 'px');
    list.style.setProperty('--row', row.toFixed(1) + 'px');
    list.style.setProperty('--pad-t', Math.max(0, half - row / 2 + 4).toFixed(1) + 'px');
    list.style.setProperty('--pad-b', Math.max(0, half * 0.8 - row / 2 + 10).toFixed(1) + 'px');
  }
  let resizeTimer = 0;
  const onResize = () => { clearTimeout(resizeTimer); resizeTimer = setTimeout(layout, 80); };
  window.addEventListener('resize', onResize);

  function stack() {
    // the building's footprint without its outdoor areas: a courtyard would make one floor's
    // slab larger than the others
    const outdoor = (r) => r.kind === 'outdoor';
    const box = buildingBox(outdoor);
    const bw = box.maxX - box.minX + 1.2, bh = box.maxY - box.minY + 1.2;
    const vb = [box.minX - 0.6, box.minY - 0.6, bw, bh];
    const floors = S.floors.slice().reverse();
    const list = h('ol', { class: 'stack', aria: { label: t('house.floors') }, data: { ar: (bw / bh).toFixed(3) }, style: { '--ar': (bw / bh).toFixed(3), '--n': floors.length } });
    floors.forEach((f, idx) => {
      const items = itemsOnFloor(f.id);
      const worst = worstTone(items);
      const urgent = items.filter((i) => i.priority === 'urgent').length;
      const overdue = items.filter(isOverdue).length;
      const plans = plansOnFloor(f.id).filter(planDue);
      const roomTone = new Map();
      items.forEach((i) => {
        if (!i.place || i.place === f.id) return;
        const cur = roomTone.get(i.place);
        const tn_ = tone(i);
        if (!cur || ['urgent', 'attention', 'neutral'].indexOf(tn_) < ['urgent', 'attention', 'neutral'].indexOf(cur)) roomTone.set(i.place, tn_);
      });
      const opts = { viewBox: vb, labels: false, scaleBar: false, background: false, className: 'slab-svg', skipRoom: outdoor,
        roomClass: (r) => (roomTone.has(r.id) ? 'ho-has tone-' + roomTone.get(r.id) : '') };
      const edge = floorSVG(f.id, Object.assign({}, opts, { className: 'slab-svg slab-edge' }));
      const top = floorSVG(f.id, opts);
      edge.setAttribute('aria-hidden', 'true');
      top.setAttribute('aria-hidden', 'true');
      const stats = [];
      if (items.length) stats.push(h('span', { class: 'stat' }, tn('count.open', items.length)));
      else stats.push(h('span', { class: 'stat calm' }, icon('check'), t('floor.calm')));
      if (urgent) stats.push(h('span', { class: 'stat tone-urgent' }, icon('alert'), tn('count.urgent', urgent)));
      else if (overdue) stats.push(h('span', { class: 'stat tone-attention' }, icon('clock'), tn('count.overdue', overdue)));
      if (plans.length) stats.push(h('span', { class: ['stat', 'maint', plans.some(planOverdue) && 'tone-attention'] }, icon('wrench'), h('span', { class: 'st-word', text: t('floor.maintDue') })));
      const label = [f.name, items.length ? tn('count.open', items.length) : t('floor.calm')];
      if (urgent) label.push(tn('count.urgent', urgent));
      if (overdue) label.push(tn('count.overdue', overdue));
      if (plans.length) label.push(t('floor.maintDue'));
      const link = h('a', {
        class: ['slab', worst && 'tone-' + worst, plans.length && 'has-maint'],
        href: '#/floor/' + encodeURIComponent(f.id),
        aria: { label: label.join(', ') },
        style: { '--i': idx, '--z': floors.length - idx },
        on: { click: (e) => open(e, link) },
      },
      h('span', { class: 'slab-scene', aria: { hidden: 'true' } },
        h('span', { class: 'slab-plane' }, edge, top)),
      h('span', { class: 'slab-tag' },
        h('span', { class: 'slab-level', text: shortName(f) }),
        h('span', { class: 'slab-text' },
          h('span', { class: 'slab-name', text: f.name }),
          h('span', { class: 'slab-stats' }, stats))));
      list.append(h('li', {}, link));
    });
    return h('div', { class: 'stack-wrap' }, list, h('p', { class: 'stack-hint muted', text: t('house.hint') }));
  }

  function open(e, link) {
    if (e.metaKey || e.ctrlKey || e.shiftKey || reducedMotion()) return;
    e.preventDefault();
    if (leaving) return;
    leaving = true;
    root.classList.add('leaving');
    link.classList.add('chosen');
    setTimeout(() => { leaving = false; location.hash = link.getAttribute('href'); }, 320);
  }

  function attention(urgent, overdue, dueMaint, mine) {
    const tile = (key, n, ic, href, tn_) => h('a', { class: ['tile', n ? 'tone-' + tn_ : 'zero'], href },
      h('span', { class: 'tile-icon', aria: { hidden: 'true' } }, icon(ic)),
      h('span', { class: 'tile-n', text: String(n) }),
      h('span', { class: 'tile-label', text: t('att.' + key) }));
    const tiles = h('div', { class: 'tiles' },
      tile('urgent', urgent.length, 'alert', '#/list?prio=urgent', 'urgent'),
      tile('overdue', overdue.length, 'clock', '#/list?due=overdue', 'attention'),
      tile('maint', dueMaint.length, 'wrench', '#/maintenance', 'attention'),
      tile('mine', mine.length, 'hand', '#/list?who=me', 'mine'));
    const pressing = S.items.slice().sort(byUrgency).slice(0, 4);
    const done = S.recent.slice().sort((a, b) => (b.closed_at || '').localeCompare(a.closed_at || '')).filter((i) => i.status === 'done').slice(0, 3);
    const elsewhere = S.items.filter((i) => !floorOf(i.place)).length;
    return h('aside', { class: 'attention', aria: { labelledby: 'att-title' } },
      h('h2', { id: 'att-title', text: t('att.title') }),
      tiles,
      pressing.length ? h('div', { class: 'att-block' },
        h('div', { class: 'section-head' }, h('h3', { text: t('att.pressing') }), h('a', { class: 'more-link', href: '#/list', text: t('att.all') })),
        h('div', { class: 'cards' }, pressing.map((i) => itemCard(i, { compact: true }))))
        : emptyState(t('house.calmTitle'), t('house.calm')),
      elsewhere ? h('p', { class: 'muted small' }, h('a', { href: '#/list?floor=none', text: tn('house.elsewhere', elsewhere) })) : null,
      done.length ? h('div', { class: 'att-block done-block' },
        h('h3', { text: t('att.thanks') }),
        h('ul', { class: 'thanks' }, done.map((i) => h('li', {},
          h('span', { class: 'thanks-check', aria: { hidden: 'true' } }, icon('check')),
          h('a', { href: '#/item/' + i.id, text: i.title }),
          i.closed_by_name ? h('span', { class: 'muted', text: ' · ' + i.closed_by_name }) : null)))) : null);
  }

  render();
  return {
    onData: render,
    update: render,
    destroy() { window.removeEventListener('resize', onResize); },
  };
}

/** A floor's short name for its badge: its level as the house would say it. */
export function shortName(f) {
  if (f.level < 0) return t('floor.short.below', { n: f.level === -1 ? '' : -f.level });
  if (f.level === 0) return t('floor.short.ground');
  return String(f.level);
}

export { isOpen };
