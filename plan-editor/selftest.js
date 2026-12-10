/* selftest.js: geometry and operation tests. Runs in the page with index.html?selftest
   (writes a pass/fail list into the DOM) or under node after plan-core.js (prints to console). */
(function () {
  'use strict';
  const isBrowser = typeof document !== 'undefined';
  if (isBrowser && !/[?&]selftest\b/.test(location.search)) return;
  const G = typeof window !== 'undefined' ? window : globalThis;
  const H = G.HousePlan;
  const results = [];
  const NOW = { now: '2026-01-01T00:00:00Z' };

  function test(name, fn) {
    try { const r = fn(); results.push({ name, ok: r !== 'skip', skip: r === 'skip' }); }
    catch (e) { results.push({ name, ok: false, msg: (e && (e.code ? 'PlanError ' + e.message : e.message)) || String(e) }); }
  }
  function assert(c, msg) { if (!c) throw new Error(msg || 'assertion failed'); }
  function eq(a, b, msg) {
    if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error((msg || 'not equal') + ': ' + JSON.stringify(a) + ' !== ' + JSON.stringify(b));
  }
  function near(a, b, msg) { if (Math.abs(a - b) > 1e-6) throw new Error((msg || 'not near') + ': ' + a + ' vs ' + b); }
  function throwsCode(fn, code) {
    try { fn(); } catch (e) {
      if (e.code === code) return;
      throw new Error('expected ' + code + ', got ' + (e.code || e.message));
    }
    throw new Error('expected error ' + code);
  }
  const run = (m, op, args) => H.execute(m, op, args, NOW);
  const floor = (m, id) => H.findFloor(m, id);
  const room = (m, f, stack) => floor(m, f).rooms.find((r) => r.stack === stack);
  const roomArea = (m, f, stack) => Math.abs(H.geom.area(H.roomPoints(floor(m, f), room(m, f, stack))));
  const noErrors = (m) => {
    const errs = H.validate(m).filter((i) => i.severity === 'error');
    if (errs.length) throw new Error('validation errors: ' + errs.map((e) => e.code + ' ' + JSON.stringify(e.params)).join('; '));
  };

  /* 2 x 2 grid of 2 m squares on floors 1 and 2; floor 3 has only the left column. */
  function grid() {
    const V = {
      v001: [0, 0], v002: [2, 0], v003: [4, 0], v004: [0, 2], v005: [2, 2],
      v006: [4, 2], v007: [0, 4], v008: [2, 4], v009: [4, 4]
    };
    const R = (fid, stack, outline) => ({
      id: fid + '-' + stack, stack, section: 'a', name: '', kind: 'room', outline,
      private: false, state: 'existing', confidence: 'probable', source: 'user', note: ''
    });
    const full = (fid, level) => ({
      id: fid, name: 'Floor ' + fid, level, status: 'draft', note: '', underlays: [],
      vertices: JSON.parse(JSON.stringify(V)),
      rooms: [
        R(fid, 'a01', ['v001', 'v002', 'v005', 'v004']), R(fid, 'a02', ['v002', 'v003', 'v006', 'v005']),
        R(fid, 'a03', ['v004', 'v005', 'v008', 'v007']), R(fid, 'a04', ['v005', 'v006', 'v009', 'v008'])
      ],
      edges: { 'v002|v005': { type: 'bearing' } },
      openings: [{ id: fid + '-o01', type: 'door', at: [2, 1], width: 0.9, confidence: 'probable', note: '' }]
    });
    const f3 = {
      id: '3', name: 'Floor 3', level: 3, status: 'draft', note: '', underlays: [],
      vertices: { v001: [0, 0], v002: [2, 0], v004: [0, 2], v005: [2, 2], v007: [0, 4], v008: [2, 4] },
      rooms: [R('3', 'a01', ['v001', 'v002', 'v005', 'v004']), R('3', 'a03', ['v004', 'v005', 'v008', 'v007'])],
      openings: []
    };
    return {
      schema: 'house-plan/1',
      building: { id: 'grid', name: 'Grid test', variant: 'current', note: '' },
      sections: [{ id: 'a', name: 'A' }],
      floors: [full('1', 1), full('2', 2), f3],
      retired: [],
      history: []
    };
  }

  test('fixture validates without errors', () => noErrors(grid()));

  test('merge two rooms', () => {
    const m = run(grid(), 'merge', { floor: '1', stacks: ['a01', 'a02'] }).model;
    const r = room(m, '1', 'a01');
    eq(r.id, '1-a01', 'keeps first id');
    assert(!room(m, '1', 'a02'), 'second room gone');
    near(roomArea(m, '1', 'a01'), 8, 'area');
    eq(r.outline.length, 5, 'outline keeps v005 (used by a03/a04), drops v002');
    assert(!floor(m, '1').vertices.v002, 'unused straight vertex deleted');
    assert(!floor(m, '1').edges['v002|v005'], 'override of the removed wall dropped');
    const h = m.history[m.history.length - 1];
    eq([h.op, h.floors, h.args.retired, h.args.removedOpenings], ['merge', ['1'], ['1-a02'], ['1-o01']], 'history; door in the removed wall dropped');
    noErrors(m);
  });

  test('merge three rooms into an L', () => {
    const m = run(grid(), 'merge', { floor: '1', stacks: ['a01', 'a02', 'a03'] }).model;
    const f = floor(m, '1'), r = room(m, '1', 'a01');
    near(roomArea(m, '1', 'a01'), 12, 'area');
    eq(r.outline.length, 6, 'six corners');
    assert(H.geom.isSimple(H.roomPoints(f, r)), 'simple');
    assert(r.outline.indexOf('v005') >= 0, 'reflex corner kept');
    eq(f.rooms.length, 2, 'L plus a04');
    noErrors(m);
  });

  test('merge refuses rooms that only touch at a corner', () => {
    throwsCode(() => run(grid(), 'merge', { floor: '1', stacks: ['a01', 'a04'] }), 'merge-not-adjacent');
  });

  test('retired ids are recorded and never reused', () => {
    let m = run(grid(), 'merge', { floor: '3', stacks: ['a01', 'a03'] }).model;
    eq(m.retired, ['3-a03'], 'merged-away room retired; v004 still used on floors 1, 2');
    m.floors = m.floors.filter((f) => f.id === '3');
    m.history = [];
    eq(H.nextStack(m, 'a'), 'a04', 'a03 retired -> a04, without looking at history');
    m = run(m, 'deleteRoom', { floor: '3', stacks: ['a01'] }).model;
    eq(m.retired.slice(0, 2), ['3-a03', '3-a01']);
    assert(m.retired.indexOf('v001') >= 0 && m.retired.indexOf('v008') >= 0, 'vertices gone from all floors retired');
    m.history = [];
    eq([H.nextStack(m, 'a'), H.nextVertexId(m)], ['a04', 'v009'], 'v008 retired -> v009');
    const o = run(grid(), 'deleteOpening', { floor: '1', id: '1-o01' }).model;
    eq([o.retired, H.nextOpeningId(o, '1')], [['1-o01'], '1-o02']);
    const bad = grid();
    bad.retired = ['1-a02', 'v005', '2-o01'];
    eq(H.validate(bad).filter((i) => i.code === 'retired-in-use').map((i) => i.params.id), ['1-a02', 'v005', 'v005', 'v005', '2-o01'], 'in use and retired, per floor');
    eq(H.parse(JSON.stringify(Object.assign(grid(), { retired: undefined }))).retired, [], 'missing list -> []');
  });

  test('floor ids: lower-case letters and digits only', () => {
    const g = grid();
    g.floors[2].id = 'Dg-1';
    g.floors[2].rooms.forEach((r) => { r.id = 'Dg-1-' + r.stack; });
    assert(H.validate(g).some((i) => i.code === 'bad-id' && i.params.what === 'floor'), 'bad floor id reported');
    throwsCode(() => run(grid(), 'copyFloor', { from: '1', id: 'OG-2' }), 'bad-floor-id');
    const m = run(grid(), 'copyFloor', { from: '1', id: 'dg' }).model;
    eq(H.findFloor(m, 'dg').rooms[0].id, 'dg-a01');
  });

  test('opening left more than 0.4 m from a wall by a vertex move is reported', () => {
    const m = run(grid(), 'moveVertex', { floor: '1', vertex: 'v002', to: [3, 0] }).model;
    assert(H.validate(m).some((i) => i.code === 'opening-far' && i.refs.opening === '1-o01'), 'opening-far for 1-o01');
  });

  test('split a room; neighbour gets the new vertex', () => {
    const g = grid();
    const res = run(g, 'split', { floor: '1', stack: 'a01', p: { edge: ['v001', 'v002'], at: [1, -0.1] }, q: { edge: ['v004', 'v005'], at: [1, 2.05] } });
    const m = res.model, f = floor(m, '1');
    eq(f.rooms.length, 5);
    const nr = f.rooms.find((r) => r.id === res.result.roomId);
    eq(nr.stack, 'a05', 'next free stack in section');
    near(roomArea(m, '1', 'a01') + roomArea(m, '1', 'a05'), 4, 'areas add up');
    near(roomArea(m, '1', 'a05'), 2, 'half');
    const q = res.result.portable.q.vertex;
    eq(f.vertices[q], [1, 2], 'projected onto the edge');
    assert(room(m, '1', 'a03').outline.indexOf(q) >= 0, 'neighbour a03 has the new vertex');
    noErrors(m);
  });

  test('split refuses a line leaving the room', () => {
    const m = run(grid(), 'merge', { floor: '1', stacks: ['a01', 'a02', 'a03'] }).model;
    throwsCode(() => run(m, 'split', { floor: '1', stack: 'a01', p: { vertex: 'v003' }, q: { vertex: 'v008' } }), 'split-outside');
    throwsCode(() => run(m, 'split', { floor: '1', stack: 'a01', p: { vertex: 'v003' }, q: { vertex: 'v006' } }), 'split-along-edge');
  });

  test('weld joins two rooms so that they can be merged', () => {
    const g = grid();
    const f = floor(g, '1');
    f.vertices.v010 = [2.02, 0];
    room(g, '1', 'a02').outline = ['v010', 'v003', 'v006', 'v005'];
    throwsCode(() => run(g, 'merge', { floor: '1', stacks: ['a01', 'a02'] }), 'merge-not-adjacent');
    const m = run(g, 'weldVertex', { floor: '1', from: 'v010', into: 'v002' }).model;
    assert(!floor(m, '1').vertices.v010, 'welded vertex removed');
    eq(m.retired, ['v010'], 'welded vertex retired (no other floor has it)');
    eq(room(m, '1', 'a02').outline, ['v002', 'v003', 'v006', 'v005']);
    const m2 = run(m, 'merge', { floor: '1', stacks: ['a01', 'a02'] }).model;
    near(roomArea(m2, '1', 'a01'), 8);
    const tri = run(grid(), 'deleteVertex', { floor: '1', vertex: 'v001' }).model;
    throwsCode(() => run(tri, 'weldVertex', { floor: '1', from: 'v004', into: 'v002' }), 'weld-collapses');
  });

  test('insert vertex on a shared edge, then delete it', () => {
    const res = run(grid(), 'insertVertex', { floor: '1', edge: ['v002', 'v005'], at: [2.3, 1.5] });
    const m = res.model, f = floor(m, '1'), id = res.result.vertexId;
    eq(f.vertices[id], [2, 1.5], 'projected');
    assert(room(m, '1', 'a01').outline.indexOf(id) >= 0 && room(m, '1', 'a02').outline.indexOf(id) >= 0, 'in both rooms');
    eq([f.edges[H.edgeKey('v002', id)], f.edges[H.edgeKey(id, 'v005')], f.edges['v002|v005']], [{ type: 'bearing' }, { type: 'bearing' }, undefined], 'override split');
    eq(id, 'v010', 'next free vertex id');
    const m2 = run(m, 'deleteVertex', { floor: '1', vertex: id }).model;
    eq(room(m2, '1', 'a01').outline, ['v001', 'v002', 'v005', 'v004']);
    noErrors(m2);
  });

  test('delete vertex refuses to break an outline', () => {
    const m = run(grid(), 'deleteVertex', { floor: '1', vertex: 'v001' }).model;
    eq(room(m, '1', 'a01').outline.length, 3, 'triangle left');
    throwsCode(() => run(m, 'deleteVertex', { floor: '1', vertex: 'v004' }), 'vertex-needed');
  });

  test('move vertex refuses self-intersection', () => {
    throwsCode(() => run(grid(), 'moveVertex', { floor: '1', vertex: 'v005', to: [5, 1] }), 'self-intersect');
    const m = run(grid(), 'moveVertex', { floor: '1', vertex: 'v005', to: [2.2, 2.1] }).model;
    eq(floor(m, '1').vertices.v005, [2.2, 2.1]);
    throwsCode(() => run(grid(), 'moveVertex', { floor: '1', vertex: 'v005', to: [2, 0] }), 'vertex-occupied');
  });

  test('apply merge to floors: one floor cannot take it', () => {
    const r = run(grid(), 'merge', { floor: '1', stacks: ['a01', 'a02'] });
    const cands = H.crossFloorCandidates(r.model, 'merge', r.result.portable);
    eq(cands.map((c) => [c.floor, c.ok, c.code]), [['2', true, undefined], ['3', false, 'room-not-found']]);
    const a = H.applyToFloors(r.model, 'merge', r.result.portable, ['2', '3'], NOW);
    eq(a.applied, ['2']);
    eq(a.failed.map((x) => [x.floor, x.code, x.params.stack]), [['3', 'room-not-found', 'a02']]);
    near(roomArea(a.model, '2', 'a01'), 8);
    eq(floor(a.model, '3').rooms.length, 2, 'floor 3 untouched');
    const h = a.model.history[a.model.history.length - 1];
    eq([h.op, h.floors, h.args.from], ['merge', ['2'], '1']);
  });

  test('apply split to floors: same new vertex ids and stack', () => {
    const r = run(grid(), 'split', { floor: '1', stack: 'a03', p: { edge: ['v004', 'v007'], at: [0, 3] }, q: { edge: ['v005', 'v008'], at: [2, 3] } });
    const a = H.applyToFloors(r.model, 'split', r.result.portable, ['2', '3'], NOW);
    eq(a.applied, ['2', '3']);
    const pv = r.result.portable.p.vertex, qv = r.result.portable.q.vertex;
    ['2', '3'].forEach((fid) => {
      eq([floor(a.model, fid).vertices[pv], floor(a.model, fid).vertices[qv]], [[0, 3], [2, 3]], 'floor ' + fid);
      assert(room(a.model, fid, r.result.portable.newStack), 'new stack on ' + fid);
    });
    eq(room(a.model, '2', 'a04').outline.indexOf(qv) >= 0, true, 'neighbour on floor 2 updated');
    noErrors(a.model);
  });

  test('apply vertex move to floors: floor without the vertex is reported', () => {
    const r = run(grid(), 'moveVertex', { floor: '1', vertex: 'v009', to: [4.5, 4.5] });
    const c = H.crossFloorCandidates(r.model, 'moveVertex', r.result.portable);
    eq(c.map((x) => [x.floor, x.ok, x.code || null]), [['2', true, null], ['3', false, 'not-present']]);
  });

  test('add room by polygon: snaps and inserts T-junctions', () => {
    const r = run(grid(), 'addRoom', { floor: '1', section: 'a', points: [{ vertex: 'v007' }, { at: [0, 5] }, { at: [4, 5] }, { vertex: 'v009' }] });
    const f = floor(r.model, '1'), nr = f.rooms.find((x) => x.id === r.result.roomId);
    assert(nr.outline.indexOf('v008') >= 0, 'v008 lies on the new edge and is inserted');
    noErrors(r.model);
    const m2 = run(r.model, 'merge', { floor: '1', stacks: ['a03', nr.stack] }).model;
    noErrors(m2);
    throwsCode(() => run(grid(), 'addRoom', { floor: '1', points: [{ at: [5, 0] }, { at: [6, 1] }, { at: [6, 0] }, { at: [5, 1] }] }), 'self-intersect');
  });

  test('openings snap to the nearest edge; far ones are refused', () => {
    const r = run(grid(), 'addOpening', { floor: '1', type: 'window', at: [1, 0.2] });
    const o = floor(r.model, '1').openings.find((x) => x.id === r.result.openingId);
    eq([o.id, o.at, o.width], ['1-o02', [1, 0], 1.2]);
    throwsCode(() => run(grid(), 'addOpening', { floor: '1', type: 'door', at: [7, 7] }), 'opening-far');
  });

  test('copy floor keeps vertex ids and stacks', () => {
    const m = run(grid(), 'copyFloor', { from: '1', id: '4', name: 'Attic', level: 4 }).model;
    const f = floor(m, '4');
    eq(f.rooms.map((r) => r.id), ['4-a01', '4-a02', '4-a03', '4-a04']);
    eq(Object.keys(f.vertices), Object.keys(floor(m, '1').vertices));
    eq(f.openings.map((o) => o.id), ['4-o01']);
    noErrors(m);
  });

  test('validation finds the usual mistakes', () => {
    const g = grid();
    const f = floor(g, '1');
    f.vertices.v020 = [9, 9];
    f.vertices.v021 = [10, 10]; f.vertices.v022 = [12, 10]; f.vertices.v023 = [10, 12]; f.vertices.v024 = [12, 12];
    f.rooms.push({ id: '1-b01', stack: 'b01', kind: 'room', outline: ['v021', 'v022', 'v023', 'v024'] });
    f.rooms.push({ id: '1-b02', stack: 'b02', kind: 'room', outline: ['v001', 'v003', 'v009', 'v007'] });
    f.rooms.push({ id: '1-xx', stack: 'b03', kind: 'room', outline: ['v001', 'v002'] });
    f.rooms.push({ id: '1-a01', stack: 'a01', kind: 'room', outline: ['v001', 'v002', 'v005'], state: 'removed' });
    f.openings.push({ id: '1-o09', type: 'door', at: [8, 8], width: 0.9 });
    const codes = H.validate(g).map((i) => i.code);
    ['self-intersect', 'overlap', 'unused-vertex', 'room-id-mismatch', 'outline-open', 'dup-id', 'opening-far'].forEach((c) => {
      assert(codes.indexOf(c) >= 0, 'missing ' + c + ' in ' + codes.join(','));
    });
  });

  test('export -> import gives the same JSON, key order is stable', () => {
    const m = run(grid(), 'merge', { floor: '1', stacks: ['a01', 'a02'] }).model;
    const s = H.serialize(m);
    eq(H.serialize(H.parse(s)), s, 'round trip');
    const shuffled = JSON.parse(JSON.stringify(m, (k, v) => {
      if (v && typeof v === 'object' && !Array.isArray(v)) {
        const o = {};
        Object.keys(v).reverse().forEach((kk) => { o[kk] = v[kk]; });
        return o;
      }
      return v;
    }));
    eq(H.serialize(shuffled), s, 'independent of key order');
    assert(s.indexOf('"floors"') < s.indexOf('"retired"') && s.indexOf('"retired"') < s.indexOf('"history"'), 'retired between floors and history');
    const u = grid();
    floor(u, '1').underlays = [{ opacity: 0.5, transform: [0.0042345678, 0, 0, 0.0042345678, -1.23456789, 2], size: [2400, 1700], image: 'u/scan.png', id: 'scan' }];
    const su = H.serialize(u);
    assert(su.indexOf('0.0042345678') > 0 && su.indexOf('-1.23456789') > 0, 'transform keeps full precision');
    assert(/"id": "scan",\s+"image": "u\/scan.png",\s+"size": \[\s+2400,\s+1700\s+\],\s+"transform"/.test(su), 'underlay key order');
    const svgU = H.renderFloorSVG(u, '1', { resolveImage: (p) => p });
    assert(svgU.indexOf('width="2400" height="1700"') > 0, 'size used for the image');
    eq(s, JSON.stringify(JSON.parse(s), null, 2) + '\n', 'plain 2-space layout');
    assert(s.indexOf('"id": "grid",\n    "name"') > 0 && /"floors": \[\n    \{\n      "id": "1",\n      "name"/.test(s), 'schema key order');
    const g = grid();
    floor(g, '1').vertices.v001 = [0.12345, -0.0001];
    floor(g, '1').vertices.v000x = [9, 9];
    floor(g, '1').zz = 1; floor(g, '1').aa = 2;
    const s2 = H.serialize(g);
    assert(s2.indexOf('0.123,\n') > 0 && s2.indexOf('-0') < 0, '3 decimals, no -0');
    assert(s2.indexOf('"v000x"') < s2.indexOf('"v001"'), 'vertices sorted by key');
    assert(s2.indexOf('"openings"') < s2.indexOf('"aa"') && s2.indexOf('"aa"') < s2.indexOf('"zz"'), 'unknown keys last, alphabetical');
  });

  test('render: ids, classes, no inline colours', () => {
    const g = grid();
    room(g, '1', 'a02').confidence = 'unknown';
    room(g, '1', 'a03').state = 'disputed';
    room(g, '1', 'a04').state = 'removed';
    const svg = H.renderFloorSVG(g, '1', { selection: { rooms: ['1-a01'] } });
    assert(svg.indexOf('id="room-1-a01"') > 0 && svg.indexOf('data-room-id="1-a01"') > 0, 'room ids');
    assert(/class="hp-room hp-kind-room hp-conf-probable hp-state-existing hp-selected"/.test(svg), 'classes');
    assert(svg.indexOf('hatch-unknown)') > 0 && svg.indexOf('hatch-disputed)') > 0, 'hatches');
    assert(svg.indexOf('room-1-a04') < 0, 'removed hidden');
    assert(H.renderFloorSVG(g, '1', { showRemoved: true }).indexOf('room-1-a04') > 0, 'removed shown on request');
    const colours = svg.replace(/<mask[\s\S]*?<\/mask>/, '').match(/(fill|stroke)="(?!none|url)[^"]*"|style="|#[0-9a-fA-F]{3,6}\b/g);
    assert(!colours, 'inline colours: ' + colours);
    if (G.DOMParser) {
      const doc = new G.DOMParser().parseFromString(svg, 'image/svg+xml');
      assert(!doc.querySelector('parsererror'), 'well-formed SVG');
    }
  });

  test('render: a room number comes before the name, also on a private room', () => {
    const g = grid();
    room(g, '1', 'a01').number = '1.01';
    room(g, '1', 'a01').name = 'Kitchen';
    room(g, '1', 'a02').number = '1.02';
    room(g, '1', 'a02').name = 'Kim';
    room(g, '1', 'a02').private = true;
    const svg = H.renderFloorSVG(g, '1', { hidePrivate: true, privateLabel: 'Private' });
    assert(svg.indexOf('>1.01 Kitchen<') > 0, 'number and name');
    assert(svg.indexOf('>1.02 Private<') > 0 && svg.indexOf('Kim') < 0, 'private: number, no name');
    const text = H.serialize(g);
    assert(text.indexOf('"section"') < 0 || text.indexOf('"number"') > text.indexOf('"section"'), 'number after section');
    assert(text.indexOf('"number": "1.01",\n          "name": "Kitchen"') > 0, 'number before name');
  });

  test('room number: set, cleared, a number twice is a warning', () => {
    let g = run(grid(), 'setRoomProps', { floor: '1', stacks: ['a01'], props: { number: ' 1.01 ' } }).model;
    eq(room(g, '1', 'a01').number, '1.01', 'trimmed');
    g = run(g, 'setRoomProps', { floor: '1', stacks: ['a02'], props: { number: '1.01' } }).model;
    const dup = H.validate(g).filter((i) => i.code === 'dup-number');
    eq(dup.map((i) => [i.severity, i.params.room, i.params.other]), [['warning', '1-a02', '1-a01']], 'one warning');
    g = run(g, 'setRoomProps', { floor: '1', stacks: ['a02'], props: { number: '' } }).model;
    assert(!('number' in room(g, '1', 'a02')), 'empty clears');
    noErrors(g);
    eq(H.validate(g).filter((i) => /number/.test(i.code)).length, 0, 'no number warnings');
  });

  test('label point: in the middle of a bent corridor, not at an end', () => {
    const L = [[5, 2], [6.4, 2], [6.4, 10.6], [11, 10.6], [11, 12], [5, 12]];
    const lp = H.geom.labelPoint(L);
    assert(H.geom.pointInPolygon(lp.pt, L), 'inside');
    assert(lp.r > 0.6, 'well inside: ' + lp.r);
    assert(lp.pt[1] > 4 && lp.pt[0] < 9, 'away from both ends: ' + lp.pt);
  });

  test('render: plain drawing without ids and uncertainty, extra room classes', () => {
    const g = grid();
    room(g, '1', 'a02').confidence = 'unknown';
    room(g, '1', 'a03').state = 'disputed';
    const svg = H.renderFloorSVG(g, '1', { plain: true, labelIds: false, roomClass: (r) => (r.stack === 'a01' ? 'has-open' : '') });
    assert(svg.indexOf('hatch-unknown)') < 0 && svg.indexOf('hatch-disputed)') < 0, 'no hatches');
    assert(svg.indexOf('hp-conf-unknown') < 0 && svg.indexOf('hp-state-disputed') < 0, 'no uncertainty classes');
    assert(svg.indexOf('hp-label-id') < 0, 'no ids in labels');
    assert(/class="hp-room hp-kind-room hp-conf-probable hp-state-existing has-open"/.test(svg), 'extra class');
  });

  /* ---------- editor-level tests (browser only) ---------- */
  const E = G.PlanEditor;

  test('editor: the room panel edits the number', () => {
    if (!isBrowser || !E) return 'skip';
    const keep = E.model() ? { m: E.model(), f: E.floorId() } : null;
    E.load(grid(), { name: 'grid.json' });
    E.setFloor('1');
    E.select('room', ['1-a01']);
    const input = document.querySelector('#panel-props input.room-number');
    assert(input, 'number field');
    input.value = '1.07';
    input.dispatchEvent(new Event('change'));
    eq(room(E.model(), '1', 'a01').number, '1.07', 'set from the panel');
    assert(/1\.07/.test(H.renderFloorSVG(E.model(), '1')), 'drawn');
    if (keep) { E.load(keep.m, {}); E.setFloor(keep.f); }
  });

  test('embedded model is loaded and shown (bundle)', () => {
    if (!isBrowser) return 'skip';
    const el = document.getElementById('embedded-model');
    if (!el || !el.textContent.trim()) return 'skip';
    assert(E && E.model(), 'editor has a model');
    const shown = document.querySelectorAll('#canvas [data-room-id]').length;
    assert(shown > 0, 'rooms drawn: ' + shown);
    eq(E.model().building.id, JSON.parse(el.textContent).building.id, 'same building');
    noErrors(E.model());
  });

  test('undo/redo round trip in the editor', () => {
    if (!isBrowser || !E) return 'skip';
    const keep = E.model() ? { m: E.model(), f: E.floorId() } : null;
    const start = H.serialize(grid());
    E.load(grid(), { name: 'grid.json' });
    E.setFloor('1');
    E.commit('merge', { floor: '1', stacks: ['a01', 'a02'] });
    E.commit('split', { floor: '1', stack: 'a03', p: { vertex: 'v004' }, q: { edge: ['v005', 'v008'], at: [2, 3] } });
    E.commit('moveVertex', { floor: '1', vertex: 'v009', to: [4.2, 4.2] });
    E.commit('setRoomProps', { floor: '1', stacks: ['a01'], props: { name: 'Big', confidence: 'confirmed' } });
    const end = H.serialize(E.model());
    eq(E.model().history.length, 4, 'four history entries');
    for (let i = 0; i < 4; i++) E.undo();
    eq(H.serialize(E.model()), start, 'back to start');
    for (let i = 0; i < 4; i++) E.redo();
    eq(H.serialize(E.model()), end, 'redo reaches the end');
    E.load(grid(), { name: 'grid.json' });
    E.setFloor('1');
    E.commit('moveVertex', { floor: '1', vertex: 'v002', to: [3, 0] });
    assert(/1-o01/.test(document.getElementById('panel-checks').textContent), 'checks panel lists the stranded opening');
    if (keep) { E.load(keep.m, {}); E.setFloor(keep.f); }
  });

  test('pointer: select, shift-select, drag vertex, draw room', () => {
    if (!isBrowser || !E) return 'skip';
    const keep = E.model() ? { m: E.model(), f: E.floorId() } : null;
    E.load(grid(), { name: 'grid.json' });
    E.setFloor('1');
    E.fit();
    const c = document.getElementById('canvas');
    const fire = (type, p, extra) => {
      const s = E.toScreen(p);
      c.dispatchEvent(new PointerEvent(type, Object.assign({ bubbles: true, pointerId: 7, pointerType: 'mouse', button: 0, clientX: s[0], clientY: s[1] }, extra || {})));
    };
    const tap = (p, extra) => { fire('pointerdown', p, extra); fire('pointerup', p, extra); };
    tap([1, 1]);
    eq(E.selection(), { type: 'room', ids: ['1-a01'] }, 'click selects');
    tap([3, 1], { shiftKey: true });
    eq(E.selection().ids, ['1-a01', '1-a02'], 'shift-click adds');
    fire('pointerdown', [4, 4]);
    fire('pointermove', [4.3, 4.3]);
    fire('pointermove', [4.51, 4.52]);
    fire('pointerup', [4.51, 4.52]);
    eq(H.findFloor(E.model(), '1').vertices.v009, [4.5, 4.5], 'dragged and snapped to the grid');
    E.setTool('draw');
    [[4, 0], [6.01, 0.02], [6, 2], [4, 2], [4, 0]].forEach((p) => tap(p));
    const f = H.findFloor(E.model(), '1');
    const nr = f.rooms[f.rooms.length - 1];
    eq([nr.stack, nr.outline[0], nr.outline[3], f.vertices[nr.outline[1]]], ['a05', 'v003', 'v006', [6, 0]], 'drawn room snaps');
    noErrors(E.model());
    E.setTool('select');
    if (keep) { E.load(keep.m, {}); E.setFloor(keep.f); }
  });

  /* ---------- report ---------- */
  const fail = results.filter((r) => !r.ok && !r.skip).length;
  const pass = results.filter((r) => r.ok).length;
  const skip = results.filter((r) => r.skip).length;
  const summary = (fail ? 'FAIL' : 'PASS') + ' ' + pass + ' passed, ' + fail + ' failed, ' + skip + ' skipped';
  if (isBrowser) {
    const box = document.getElementById('selftest') || document.body.appendChild(document.createElement('section'));
    box.id = 'selftest';
    box.hidden = false;
    const h = document.createElement('h2');
    h.id = 'selftest-summary';
    h.textContent = summary;
    const ul = document.createElement('ul');
    results.forEach((r) => {
      const li = document.createElement('li');
      li.className = r.skip ? 'skip' : (r.ok ? 'pass' : 'fail');
      li.textContent = (r.skip ? 'SKIP ' : r.ok ? 'PASS ' : 'FAIL ') + r.name + (r.msg ? ' :: ' + r.msg : '');
      ul.appendChild(li);
    });
    box.replaceChildren(h, ul);
  } else {
    results.forEach((r) => console.log((r.skip ? 'SKIP ' : r.ok ? 'PASS ' : 'FAIL ') + r.name + (r.msg ? ' :: ' + r.msg : '')));
    console.log(summary);
  }
})();
