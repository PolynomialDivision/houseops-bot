/* plan-core.js: model logic and SVG rendering for the house-plan/1 format.
   Classic script (works from file://), defines one global: HousePlan.
   Pure logic: no DOM access apart from the optional renderFloorElement helper. */
(function (root) {
  'use strict';

  const SCHEMA = 'house-plan/1';
  const ENUMS = {
    kind: ['room', 'kitchen', 'bath', 'hall', 'stairs', 'shop', 'storage', 'shaft', 'passage', 'outdoor', 'unknown'],
    state: ['existing', 'removed', 'disputed'],
    confidence: ['confirmed', 'probable', 'unknown'],
    source: ['historic', 'inferred', 'survey', 'user'],
    edgeType: ['outer', 'bearing', 'partition', 'open'],
    openingType: ['door', 'window', 'passage'],
    floorStatus: ['draft', 'reviewed', 'confirmed'],
    variant: ['historic', 'current']
  };
  const ID_RE = /^[A-Za-z0-9][A-Za-z0-9_.]*$/;          // section, stack, vertex
  const FLOOR_ID_RE = /^[a-z0-9]+$/;                     // no '-': room ids split at the first '-'
  const OPENING_MAX_DIST = 0.4;
  const WALL_WIDTHS = { outer: 0.30, bearing: 0.20, partition: 0.10, open: 0.04, removed: 0.05 };
  const DEFAULT_OPENING_WIDTH = { door: 0.9, window: 1.2, passage: 1.0 };

  /* ---------- errors and small helpers ---------- */

  function PlanError(code, params) {
    this.name = 'PlanError';
    this.code = code;
    this.params = params || {};
    this.message = code + (params ? ' ' + JSON.stringify(params) : '');
  }
  PlanError.prototype = Object.create(Error.prototype);
  PlanError.prototype.constructor = PlanError;

  const clone = (o) => (o === undefined ? undefined : JSON.parse(JSON.stringify(o)));
  const r3 = (n) => { const v = Math.round(n * 1000) / 1000; return v === 0 ? 0 : v; };
  const has = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
  const uniq = (a) => a.filter((x, i) => a.indexOf(x) === i);
  const isNum = (n) => typeof n === 'number' && isFinite(n);
  const isPoint = (p) => Array.isArray(p) && p.length === 2 && isNum(p[0]) && isNum(p[1]);

  function edgeKey(a, b) { return a < b ? a + '|' + b : b + '|' + a; }
  function splitEdgeKey(k) { const i = k.indexOf('|'); return [k.slice(0, i), k.slice(i + 1)]; }

  function natCmp(a, b) {
    const ax = String(a).split(/(\d+)/), bx = String(b).split(/(\d+)/);
    for (let i = 0; i < Math.min(ax.length, bx.length); i++) {
      if (ax[i] === bx[i]) continue;
      if (i % 2 === 1) { const d = Number(ax[i]) - Number(bx[i]); if (d) return d; }
      return ax[i] < bx[i] ? -1 : 1;
    }
    return ax.length - bx.length;
  }

  /* ---------- geometry ---------- */

  const dist = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);

  function area(p) {
    let s = 0;
    for (let i = 0; i < p.length; i++) {
      const a = p[i], b = p[(i + 1) % p.length];
      s += a[0] * b[1] - b[0] * a[1];
    }
    return s / 2;
  }

  function centroid(p) {
    const A = area(p);
    if (Math.abs(A) < 1e-12) {
      return [p.reduce((s, q) => s + q[0], 0) / p.length, p.reduce((s, q) => s + q[1], 0) / p.length];
    }
    let cx = 0, cy = 0;
    for (let i = 0; i < p.length; i++) {
      const a = p[i], b = p[(i + 1) % p.length], c = a[0] * b[1] - b[0] * a[1];
      cx += (a[0] + b[0]) * c; cy += (a[1] + b[1]) * c;
    }
    return [cx / (6 * A), cy / (6 * A)];
  }

  function bbox(p) {
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    p.forEach((q) => {
      minX = Math.min(minX, q[0]); minY = Math.min(minY, q[1]);
      maxX = Math.max(maxX, q[0]); maxY = Math.max(maxY, q[1]);
    });
    return { minX, minY, maxX, maxY };
  }

  function orient(a, b, c) {
    const v = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    return Math.abs(v) < 1e-9 ? 0 : (v > 0 ? 1 : -1);
  }
  function inBox(a, b, p) {
    return Math.min(a[0], b[0]) - 1e-9 <= p[0] && p[0] <= Math.max(a[0], b[0]) + 1e-9 &&
      Math.min(a[1], b[1]) - 1e-9 <= p[1] && p[1] <= Math.max(a[1], b[1]) + 1e-9;
  }
  /** True if the closed segments a-b and c-d have any point in common. */
  function segmentsTouch(a, b, c, d) {
    const o1 = orient(a, b, c), o2 = orient(a, b, d), o3 = orient(c, d, a), o4 = orient(c, d, b);
    if (o1 !== o2 && o3 !== o4) return true;
    return (o1 === 0 && inBox(a, b, c)) || (o2 === 0 && inBox(a, b, d)) ||
      (o3 === 0 && inBox(c, d, a)) || (o4 === 0 && inBox(c, d, b));
  }
  /** True if the segments cross at a single interior point of both. */
  function segmentsCross(a, b, c, d) {
    return orient(a, b, c) * orient(a, b, d) < 0 && orient(c, d, a) * orient(c, d, b) < 0;
  }

  function project(p, a, b) {
    const dx = b[0] - a[0], dy = b[1] - a[1], l2 = dx * dx + dy * dy;
    const t = l2 ? ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2 : 0;
    const tc = Math.max(0, Math.min(1, t));
    const q = [a[0] + dx * tc, a[1] + dy * tc];
    return { t, tc, pt: q, d: dist(p, q) };
  }

  function pointInPolygon(pt, p) {
    const x = pt[0], y = pt[1];
    let inside = false;
    for (let i = 0, j = p.length - 1; i < p.length; j = i++) {
      const xi = p[i][0], yi = p[i][1], xj = p[j][0], yj = p[j][1];
      if ((yi > y) !== (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi) inside = !inside;
    }
    return inside;
  }

  function distToBoundary(pt, p) {
    let d = Infinity;
    for (let i = 0; i < p.length; i++) d = Math.min(d, project(pt, p[i], p[(i + 1) % p.length]).d);
    return d;
  }

  const strictlyInside = (pt, p) => pointInPolygon(pt, p) && distToBoundary(pt, p) > 1e-4;

  /** Simple polygon: >= 3 distinct points, no touching non-adjacent edges, no spikes, non-zero area. */
  function isSimple(p) {
    const n = p.length;
    if (n < 3 || p.some((q) => !isPoint(q))) return false;
    for (let i = 0; i < n; i++) for (let j = i + 1; j < n; j++) if (dist(p[i], p[j]) < 1e-6) return false;
    for (let i = 0; i < n; i++) {
      const a = p[i], b = p[(i + 1) % n], c = p[(i + 2) % n];
      if (orient(a, b, c) === 0 && (b[0] - a[0]) * (c[0] - b[0]) + (b[1] - a[1]) * (c[1] - b[1]) < 0) return false;
      for (let j = i + 2; j < n; j++) {
        if (i === 0 && j === n - 1) continue;
        if (segmentsTouch(a, b, p[j], p[(j + 1) % n])) return false;
      }
    }
    return Math.abs(area(p)) > 1e-9;
  }

  /** Interior points of two polygons overlap (shared edges and touching corners are fine). */
  function polygonsOverlap(P, Q) {
    const A = bbox(P), B = bbox(Q);
    if (A.maxX <= B.minX + 1e-6 || B.maxX <= A.minX + 1e-6 || A.maxY <= B.minY + 1e-6 || B.maxY <= A.minY + 1e-6) return false;
    for (let i = 0; i < P.length; i++) {
      for (let j = 0; j < Q.length; j++) {
        if (segmentsCross(P[i], P[(i + 1) % P.length], Q[j], Q[(j + 1) % Q.length])) return true;
      }
    }
    const probes = (X) => X.map((q, i) => [q, [(q[0] + X[(i + 1) % X.length][0]) / 2, (q[1] + X[(i + 1) % X.length][1]) / 2]])
      .reduce((a, b) => a.concat(b), []).concat([labelPoint(X).pt]);
    return probes(P).some((q) => strictlyInside(q, Q)) || probes(Q).some((q) => strictlyInside(q, P));
  }

  /**
   * A good label position: a point well inside the outline (near the largest inscribed circle;
   * along a long or bent corridor, the middle of it rather than an end). Returns {pt, r}.
   */
  function labelPoint(p) {
    const bb = bbox(p), w = bb.maxX - bb.minX, h = bb.maxY - bb.minY;
    const step0 = Math.max(Math.max(w, h) / 30, Math.min(w, h) / 12) || 1;
    const nx = Math.max(1, Math.round(w / step0)), ny = Math.max(1, Math.round(h / step0));
    const found = [];
    let bestD = -1;
    for (let i = 0; i < nx; i++) {
      for (let j = 0; j < ny; j++) {
        const q = [bb.minX + (i + 0.5) * w / nx, bb.minY + (j + 0.5) * h / ny];
        if (!pointInPolygon(q, p)) continue;
        const d = distToBoundary(q, p);
        found.push([q, d]);
        if (d > bestD) bestD = d;
      }
    }
    if (!found.length) return { pt: centroid(p), r: 0 };
    // of the points about as deep as the deepest, the one nearest their middle
    const near = found.filter((x) => x[1] >= 0.85 * bestD);
    const mx = near.reduce((a, x) => a + x[0][0], 0) / near.length, my = near.reduce((a, x) => a + x[0][1], 0) / near.length;
    let best = near[0][0];
    bestD = near[0][1];
    near.forEach((x) => {
      if (Math.hypot(x[0][0] - mx, x[0][1] - my) < Math.hypot(best[0] - mx, best[1] - my)) { best = x[0]; bestD = x[1]; }
    });
    let step = Math.max(w / nx, h / ny);
    for (let k = 0; k < 6; k++) {
      step /= 2;
      const c = best;
      for (let dx = -1; dx <= 1; dx++) {
        for (let dy = -1; dy <= 1; dy++) {
          const q = [c[0] + dx * step, c[1] + dy * step];
          if (!pointInPolygon(q, p)) continue;
          const d = distToBoundary(q, p);
          if (d > bestD + 1e-9) { bestD = d; best = q; }
        }
      }
    }
    const c = centroid(p);
    if (pointInPolygon(c, p)) {
      const dc = distToBoundary(c, p);
      if (dc >= 0.8 * bestD) return { pt: c, r: dc };
    }
    return { pt: best, r: bestD };
  }

  /** Offsets each edge i inwards by ds[i] (mitred). Returns null if the result is unusable. */
  function inset(p, ds) {
    const n = p.length, s = area(p) > 0 ? 1 : -1, lines = [];
    for (let i = 0; i < n; i++) {
      const a = p[i], b = p[(i + 1) % n], dx = b[0] - a[0], dy = b[1] - a[1], l = Math.hypot(dx, dy) || 1;
      const nx = -dy / l * s, ny = dx / l * s;
      lines.push({ p: [a[0] + nx * ds[i], a[1] + ny * ds[i]], d: [dx / l, dy / l], n: [nx, ny], ds: ds[i] });
    }
    const out = [];
    for (let i = 0; i < n; i++) {
      const L1 = lines[(i + n - 1) % n], L2 = lines[i];
      const den = L1.d[0] * L2.d[1] - L1.d[1] * L2.d[0];
      let pt;
      if (Math.abs(den) < 1e-6) {
        pt = [p[i][0] + L2.n[0] * L2.ds, p[i][1] + L2.n[1] * L2.ds];
      } else {
        const t = ((L2.p[0] - L1.p[0]) * L2.d[1] - (L2.p[1] - L1.p[1]) * L2.d[0]) / den;
        pt = [L1.p[0] + L1.d[0] * t, L1.p[1] + L1.d[1] * t];
        const lim = 4 * Math.max(L1.ds, L2.ds), d = dist(pt, p[i]);
        if (d > lim) pt = [p[i][0] + (pt[0] - p[i][0]) * lim / d, p[i][1] + (pt[1] - p[i][1]) * lim / d];
      }
      out.push(pt);
    }
    const a0 = area(p), a1 = area(out);
    if (a0 * a1 <= 0 || Math.abs(a1) >= Math.abs(a0) || !isSimple(out)) return null;
    return out;
  }

  /** Width of the horizontal chord through pt inside polygon p. */
  function chordWidth(pt, p) {
    const xs = [];
    for (let i = 0; i < p.length; i++) {
      const a = p[i], b = p[(i + 1) % p.length];
      if ((a[1] > pt[1]) !== (b[1] > pt[1])) xs.push(a[0] + (pt[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]));
    }
    xs.sort((x, y) => x - y);
    for (let i = 0; i + 1 < xs.length; i += 2) if (xs[i] <= pt[0] && pt[0] <= xs[i + 1]) return xs[i + 1] - xs[i];
    return 0;
  }

  const snapGrid = (p, g) => [r3(Math.round(p[0] / g) * g), r3(Math.round(p[1] / g) * g)];

  const geom = {
    dist, area, centroid, bbox, orient, segmentsTouch, segmentsCross, project, pointInPolygon,
    distToBoundary, isSimple, polygonsOverlap, labelPoint, inset, chordWidth, snapGrid
  };

  /* ---------- model access ---------- */

  function findFloor(m, id) { return (m.floors || []).find((f) => f.id === id) || null; }
  function getFloor(m, id) {
    const f = findFloor(m, id);
    if (!f) throw new PlanError('floor-not-found', { floor: id });
    return f;
  }
  function roomByStack(f, stack) {
    const r = f.rooms.find((x) => x.stack === stack);
    if (!r) throw new PlanError('room-not-found', { stack, floor: f.id });
    return r;
  }
  function vtx(f, id) {
    const p = f.vertices[id];
    if (!p) throw new PlanError('vertex-not-found', { vertex: id, floor: f.id });
    return p;
  }
  const pts = (f, outline) => outline.map((id) => f.vertices[id]);
  function roomPoints(f, r) {
    const p = pts(f, r.outline || []);
    return p.every(isPoint) ? p : null;
  }
  const sortedFloors = (m) => (m.floors || []).slice().sort((a, b) => (a.level - b.level) || natCmp(a.id, b.id));

  /** All edges of a floor: [{key, a, b, rooms: [ids of non-removed rooms], removedRooms: [ids]}]. */
  function floorEdges(f, includeRemoved) {
    const map = Object.create(null), list = [];
    f.rooms.forEach((r) => {
      const removed = r.state === 'removed';
      if (removed && !includeRemoved) return;
      const o = r.outline || [];
      for (let i = 0; i < o.length; i++) {
        const a = o[i], b = o[(i + 1) % o.length];
        if (a === b) continue;
        const k = edgeKey(a, b);
        let e = map[k];
        if (!e) {
          const ab = splitEdgeKey(k);
          e = map[k] = { key: k, a: ab[0], b: ab[1], rooms: [], removedRooms: [] };
          list.push(e);
        }
        (removed ? e.removedRooms : e.rooms).push(r.id);
      }
    });
    return list;
  }

  /** Effective type and confidence of an edge (overrides or defaults). */
  function edgeStyle(f, e) {
    const o = (f.edges && f.edges[e.key]) || {};
    const type = e.rooms.length === 0 ? 'removed' : (ENUMS.edgeType.indexOf(o.type) >= 0 ? o.type : (e.rooms.length === 1 ? 'outer' : 'partition'));
    const confidence = ENUMS.confidence.indexOf(o.confidence) >= 0 ? o.confidence : 'probable';
    return { type, confidence, override: !!(f.edges && f.edges[e.key]) };
  }

  function nearestEdge(f, p, includeRemoved) {
    let best = null;
    floorEdges(f, includeRemoved).forEach((e) => {
      const pa = f.vertices[e.a], pb = f.vertices[e.b];
      if (!pa || !pb) return;
      const pr = project(p, pa, pb);
      if (!best || pr.d < best.d) best = { key: e.key, a: e.a, b: e.b, d: pr.d, t: pr.tc, pt: pr.pt, edge: e };
    });
    return best;
  }

  function findVertexNear(f, p, tol, except) {
    let best = null, bd = tol;
    Object.keys(f.vertices).forEach((id) => {
      if (id === except) return;
      const d = dist(f.vertices[id], p);
      if (d <= bd) { bd = d; best = id; }
    });
    return best;
  }

  function floorBBox(f) {
    const all = Object.keys(f.vertices).map((k) => f.vertices[k]).filter(isPoint);
    return all.length ? bbox(all) : null;
  }

  const usedVertices = (f) => {
    const u = Object.create(null);
    f.rooms.forEach((r) => (r.outline || []).forEach((v) => { u[v] = true; }));
    return u;
  };

  /* ---------- id allocation: never hand out an id that is in use or in m.retired ---------- */

  const retiredList = (m) => (Array.isArray(m.retired) ? m.retired : []);
  /** Adds given-up ids to m.retired (once). */
  function retire(m, ids) {
    if (!Array.isArray(m.retired)) m.retired = [];
    ids.forEach((id) => { if (id && m.retired.indexOf(id) < 0) m.retired.push(id); });
  }
  /** Retires vertex ids that no floor uses any more (a vertex id is shared between floors). */
  function retireVerticesIfGone(m, ids) {
    retire(m, uniq(ids).filter((v) => !m.floors.some((f) => has(f.vertices, v))));
  }
  /** Room ids split at the first '-' into floor id and stack. */
  const stackOf = (roomId) => { const i = String(roomId).indexOf('-'); return i >= 0 ? roomId.slice(i + 1) : roomId; };
  const escRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  function nextFree(candidates, re, prefix, width, taken) {
    let max = 0;
    candidates.forEach((s) => {
      const mm = re.exec(s);
      if (mm) { max = Math.max(max, Number(mm[1])); width = Math.max(width, mm[1].length); }
    });
    let id;
    do { max += 1; id = prefix + String(max).padStart(width, '0'); } while (taken && taken(id));
    return id;
  }
  function nextVertexId(m) {
    const c = retiredList(m).slice();
    m.floors.forEach((f) => { c.push.apply(c, Object.keys(f.vertices)); });
    return nextFree(c, /^v(\d+)$/, 'v', 3, (id) => retiredList(m).indexOf(id) >= 0 || m.floors.some((f) => has(f.vertices, id)));
  }
  function nextStack(m, section) {
    const prefix = section || 's';
    const c = retiredList(m).map(stackOf);
    m.floors.forEach((f) => f.rooms.forEach((r) => c.push(r.stack)));
    return nextFree(c, new RegExp('^' + escRe(prefix) + '(\\d+)$'), prefix, 2,
      (s) => m.floors.some((f) => f.rooms.some((r) => r.stack === s) || retiredList(m).indexOf(f.id + '-' + s) >= 0));
  }
  function nextOpeningId(m, floorId) {
    const c = retiredList(m).slice();
    m.floors.forEach((f) => (f.openings || []).forEach((o) => c.push(o.id)));
    const prefix = floorId + '-o';
    return nextFree(c, new RegExp('^' + escRe(prefix) + '(\\d+)$'), prefix, 2,
      (id) => retiredList(m).indexOf(id) >= 0 || m.floors.some((f) => (f.openings || []).some((o) => o.id === id)));
  }


  /* ---------- low-level edits used by operations ---------- */

  /** Insert vertex `id` between a and b in every outline that has the edge a-b. */
  function insertOnEdge(f, a, b, id) {
    let count = 0;
    f.rooms.forEach((r) => {
      const o = r.outline, n = o.length;
      for (let i = 0; i < n; i++) {
        const u = o[i], w = o[(i + 1) % n];
        if ((u === a && w === b) || (u === b && w === a)) { o.splice(i + 1, 0, id); count++; break; }
      }
    });
    const k = edgeKey(a, b);
    if (f.edges && f.edges[k]) {
      f.edges[edgeKey(a, id)] = clone(f.edges[k]);
      f.edges[edgeKey(id, b)] = clone(f.edges[k]);
      delete f.edges[k];
    }
    return count;
  }

  /** Outline with candidate vertices that lie on its edges inserted (T-junctions). */
  function withInserted(f, o, cands) {
    const out = [];
    for (let i = 0; i < o.length; i++) {
      const a = o[i], b = o[(i + 1) % o.length], pa = f.vertices[a], pb = f.vertices[b];
      out.push(a);
      const mids = [];
      cands.forEach((v) => {
        if (o.indexOf(v) >= 0 || out.indexOf(v) >= 0 || !f.vertices[v]) return;
        const pr = project(f.vertices[v], pa, pb);
        if (pr.d < 1e-3 && pr.t > 1e-6 && pr.t < 1 - 1e-6) mids.push([pr.t, v]);
      });
      mids.sort((x, y) => x[0] - y[0]).forEach((mm) => out.push(mm[1]));
    }
    return out;
  }

  function gcVertices(f, cands) {
    const used = usedVertices(f);
    const gone = uniq(cands).filter((v) => !used[v] && has(f.vertices, v));
    gone.forEach((v) => { delete f.vertices[v]; });
    return gone;
  }
  function gcEdges(f) {
    if (!f.edges) return;
    const live = Object.create(null);
    floorEdges(f, true).forEach((e) => { live[e.key] = true; });
    Object.keys(f.edges).forEach((k) => { if (!live[k]) delete f.edges[k]; });
  }
  /** Nearest live edge key of each opening, to find openings whose wall an operation takes away. */
  function openingEdges(f) {
    return (f.openings || []).map((o) => {
      const ne = isPoint(o.at) ? nearestEdge(f, o.at, false) : null;
      return ne && ne.d <= OPENING_MAX_DIST ? ne.key : null;
    });
  }
  function dropOrphanOpenings(f, before) {
    const live = Object.create(null);
    floorEdges(f, false).forEach((e) => { live[e.key] = true; });
    const gone = [];
    f.openings = (f.openings || []).filter((o, i) => {
      if (!before[i] || live[before[i]]) return true;
      const ne = nearestEdge(f, o.at, false);
      if (ne && ne.d < 0.01) return true;
      gone.push(o.id);
      return false;
    });
    return gone;
  }
  function checkRoomGeometry(f, r) {
    const p = roomPoints(f, r);
    if (!p || !isSimple(p)) throw new PlanError('room-invalid', { room: r.id });
    return p;
  }
  function checkEnum(field, enumName, value) {
    if (ENUMS[enumName].indexOf(value) < 0) throw new PlanError('bad-value', { field, value });
  }
  function rotateTo(o, first) {
    const i = o.indexOf(first);
    return i > 0 ? o.slice(i).concat(o.slice(0, i)) : o;
  }

  /* ---------- operations: op(model, args) mutates model, returns {args, portable?, ...} ---------- */

  const ROOM_PROPS = { number: 'number', name: 'string', kind: 'kind', section: 'section', private: 'boolean', state: 'state', confidence: 'confidence', source: 'source', note: 'string' };

  function opSetRoomProps(m, a) {
    const f = getFloor(m, a.floor);
    const stacks = uniq(a.stacks || []);
    if (!stacks.length) throw new PlanError('no-rooms');
    const rooms = stacks.map((s) => roomByStack(f, s));
    const props = {};
    Object.keys(a.props || {}).forEach((k) => {
      const t = ROOM_PROPS[k], v = a.props[k];
      if (!t) throw new PlanError('bad-value', { field: k, value: v });
      if (t === 'string') props[k] = String(v == null ? '' : v);
      // a room number is free text; an empty one is no number
      else if (t === 'number') props[k] = String(v == null ? '' : v).trim() || null;
      else if (t === 'boolean') props[k] = !!v;
      else if (t === 'section') {
        if (v && !(m.sections || []).some((s) => s.id === v)) throw new PlanError('bad-value', { field: k, value: v });
        props[k] = v || null;
      } else { checkEnum(k, t, v); props[k] = v; }
    });
    rooms.forEach((r) => Object.keys(props).forEach((k) => {
      if (props[k] === null) delete r[k]; else r[k] = props[k];
    }));
    const args = { floor: f.id, stacks, props: a.props };
    return { args, portable: args };
  }

  function opMerge(m, a) {
    const f = getFloor(m, a.floor);
    const stacks = uniq(a.stacks || []);
    if (stacks.length < 2) throw new PlanError('merge-needs-two');
    const rooms = stacks.map((s) => roomByStack(f, s));
    const group = uniq([].concat.apply([], rooms.map((r) => r.outline)));
    const firstPts = checkRoomGeometry(f, rooms[0]);
    const outlines = rooms.map((r) => {
      checkRoomGeometry(f, r);
      let o = withInserted(f, r.outline, group);
      if (area(pts(f, o)) < 0) o = o.slice().reverse();
      return o;
    });
    const SEP = '\n', dir = new Map();
    outlines.forEach((o, ri) => {
      for (let i = 0; i < o.length; i++) {
        const k = o[i] + SEP + o[(i + 1) % o.length];
        if (dir.has(k)) throw new PlanError('merge-overlap', { room: rooms[ri].id });
        dir.set(k, ri);
      }
    });
    const parent = rooms.map((_, i) => i);
    const find = (i) => { while (parent[i] !== i) i = parent[i] = parent[parent[i]]; return i; };
    const boundary = [];
    dir.forEach((ri, k) => {
      const ab = k.split(SEP), rk = ab[1] + SEP + ab[0];
      if (dir.has(rk)) parent[find(ri)] = find(dir.get(rk));
      else boundary.push(ab);
    });
    for (let i = 1; i < rooms.length; i++) {
      if (find(i) !== find(0)) throw new PlanError('merge-not-adjacent', { room: rooms[i].id });
    }
    const next = new Map();
    boundary.forEach((e) => {
      if (next.has(e[0])) throw new PlanError('merge-pinch', { vertex: e[0] });
      next.set(e[0], e[1]);
    });
    if (!boundary.length) throw new PlanError('merge-hole');
    const start = boundary[0][0], cyc = [start];
    let cur = next.get(start);
    while (cur !== start) {
      if (cur === undefined || cyc.length > boundary.length) throw new PlanError('merge-hole');
      cyc.push(cur);
      cur = next.get(cur);
    }
    if (cyc.length !== boundary.length) throw new PlanError('merge-hole');
    if (area(firstPts) < 0) cyc.reverse();
    // drop straight-line vertices that no other room on this floor uses
    const others = Object.create(null);
    f.rooms.forEach((r) => { if (rooms.indexOf(r) < 0) r.outline.forEach((v) => { others[v] = true; }); });
    let changed = true;
    while (changed && cyc.length > 3) {
      changed = false;
      for (let i = 0; i < cyc.length; i++) {
        const v = cyc[i];
        if (others[v]) continue;
        const pa = f.vertices[cyc[(i + cyc.length - 1) % cyc.length]], pc = f.vertices[cyc[(i + 1) % cyc.length]];
        const pr = project(f.vertices[v], pa, pc);
        if (pr.d < 2e-3 && pr.t > 0 && pr.t < 1) { cyc.splice(i, 1); changed = true; break; }
      }
    }
    let outline = cyc;
    const firstKept = rooms[0].outline.find((v) => cyc.indexOf(v) >= 0);
    if (firstKept) outline = rotateTo(cyc, firstKept);
    if (!isSimple(pts(f, outline))) throw new PlanError('merge-hole');
    const before = openingEdges(f);
    rooms[0].outline = outline;
    const retired = rooms.slice(1).map((r) => r.id);
    f.rooms = f.rooms.filter((r) => rooms.indexOf(r) <= 0);
    const goneV = gcVertices(f, group);
    gcEdges(f);
    const removedOpenings = dropOrphanOpenings(f, before);
    retire(m, retired.concat(removedOpenings));
    retireVerticesIfGone(m, goneV);
    return {
      roomId: rooms[0].id,
      args: { floor: f.id, stacks, retired, removedOpenings },
      portable: { floor: f.id, stacks }
    };
  }

  function resolveOutlinePoint(m, f, room, spec) {
    spec = spec || {};
    const o = room.outline;
    if (spec.vertex && o.indexOf(spec.vertex) >= 0) {
      return { vertex: spec.vertex, at: f.vertices[spec.vertex].slice() };
    }
    if (spec.edge && isPoint(spec.at)) {
      const a = spec.edge[0], b = spec.edge[1], n = o.length;
      let found = false;
      for (let i = 0; i < n; i++) {
        if ((o[i] === a && o[(i + 1) % n] === b) || (o[i] === b && o[(i + 1) % n] === a)) found = true;
      }
      if (!found) throw new PlanError('split-point-missing', { edge: edgeKey(a, b), room: room.id });
      const pa = f.vertices[a], pb = f.vertices[b];
      const pr = project(spec.at, pa, pb);
      let pt = [r3(pr.pt[0]), r3(pr.pt[1])];
      if (dist(pt, pa) < 0.01) return { vertex: a, at: pa.slice() };
      if (dist(pt, pb) < 0.01) return { vertex: b, at: pb.slice() };
      let id = spec.vertex;
      if (id && f.vertices[id]) {
        if (dist(f.vertices[id], pt) > 0.05) throw new PlanError('split-vertex-conflict', { vertex: id, floor: f.id });
        pt = f.vertices[id];
      } else {
        if (!id) id = nextVertexId(m);
        f.vertices[id] = pt;
      }
      insertOnEdge(f, a, b, id);
      return { vertex: id, edge: [a, b], at: pt.slice() };
    }
    throw new PlanError('split-point-missing', { vertex: spec.vertex, room: room.id });
  }

  function opSplit(m, a) {
    const f = getFloor(m, a.floor), room = roomByStack(f, a.stack);
    checkRoomGeometry(f, room);
    const p = resolveOutlinePoint(m, f, room, a.p);
    const q = resolveOutlinePoint(m, f, room, a.q);
    const o = room.outline, n = o.length, i = o.indexOf(p.vertex), j = o.indexOf(q.vertex);
    if (i === j) throw new PlanError('split-same-point');
    if ((i + 1) % n === j || (j + 1) % n === i) throw new PlanError('split-along-edge');
    const P = f.vertices[p.vertex], Q = f.vertices[q.vertex];
    for (let k = 0; k < n; k++) {
      const u = o[k], w = o[(k + 1) % n];
      if (u === p.vertex || w === p.vertex || u === q.vertex || w === q.vertex) continue;
      if (segmentsTouch(P, Q, f.vertices[u], f.vertices[w])) throw new PlanError('split-outside', { room: room.id });
    }
    const poly = pts(f, o), mid = [(P[0] + Q[0]) / 2, (P[1] + Q[1]) / 2];
    if (!strictlyInside(mid, poly)) throw new PlanError('split-outside', { room: room.id });
    const slice = (s, e) => { const r = []; for (let k = s; ; k = (k + 1) % n) { r.push(o[k]); if (k === e) break; } return r; };
    const A = slice(i, j), B = slice(j, i);
    const aA = Math.abs(area(pts(f, A))), aB = Math.abs(area(pts(f, B)));
    if (aA < 1e-4 || aB < 1e-4) throw new PlanError('split-degenerate');
    const L = dist(P, Q), probe = [mid[0] - (Q[1] - P[1]) / L * 1e-3, mid[1] + (Q[0] - P[0]) / L * 1e-3];
    const leftIsA = pointInPolygon(probe, pts(f, A));
    let side = a.newSide;
    if (side !== 'left' && side !== 'right') {
      const newIsA = aA < aB || (aA === aB && leftIsA);
      side = newIsA === leftIsA ? 'left' : 'right';
    }
    const newIsA = (side === 'left') === leftIsA;
    const newPart = newIsA ? A : B, keepPart = newIsA ? B : A;
    const newStack = a.newStack || nextStack(m, room.section);
    const newId = f.id + '-' + newStack;
    if (f.rooms.some((r) => r.id === newId || r.stack === newStack)) throw new PlanError('stack-taken', { stack: newStack, floor: f.id });
    const firstKept = o.find((v) => keepPart.indexOf(v) >= 0 && newPart.indexOf(v) < 0) || keepPart[0];
    room.outline = rotateTo(keepPart, firstKept);
    const nr = { id: newId, stack: newStack };
    if (room.section) nr.section = room.section;
    Object.assign(nr, {
      name: '', kind: room.kind, outline: newPart, private: !!room.private, state: room.state,
      confidence: room.confidence, source: room.source, note: ''
    });
    Object.keys(nr).forEach((k) => { if (nr[k] === undefined) delete nr[k]; });
    f.rooms.splice(f.rooms.indexOf(room) + 1, 0, nr);
    const portable = { floor: f.id, stack: room.stack, p, q, newStack, newSide: side };
    return { roomId: newId, args: clone(portable), portable };
  }

  function setState(m, a, state) {
    const f = getFloor(m, a.floor);
    const stacks = uniq(a.stacks || []);
    if (!stacks.length) throw new PlanError('no-rooms');
    stacks.map((s) => roomByStack(f, s)).forEach((r) => { r.state = state; });
    const args = { floor: f.id, stacks };
    return { args, portable: args };
  }
  const opRemoveRoom = (m, a) => setState(m, a, 'removed');
  const opRestoreRoom = (m, a) => setState(m, a, 'existing');

  function opDeleteRoom(m, a) {
    const f = getFloor(m, a.floor);
    const stacks = uniq(a.stacks || []);
    if (!stacks.length) throw new PlanError('no-rooms');
    const rooms = stacks.map((s) => roomByStack(f, s));
    const verts = [].concat.apply([], rooms.map((r) => r.outline));
    const before = openingEdges(f);
    f.rooms = f.rooms.filter((r) => rooms.indexOf(r) < 0);
    const goneV = gcVertices(f, verts);
    gcEdges(f);
    const removedOpenings = dropOrphanOpenings(f, before);
    retire(m, rooms.map((r) => r.id).concat(removedOpenings));
    retireVerticesIfGone(m, goneV);
    return { args: { floor: f.id, stacks, retired: rooms.map((r) => r.id), removedOpenings } };
  }

  function opAddRoom(m, a) {
    const f = getFloor(m, a.floor);
    let ids = [];
    const created = [];
    (a.points || []).forEach((sp) => {
      let id = null;
      if (sp.vertex && f.vertices[sp.vertex]) id = sp.vertex;
      else {
        if (!isPoint(sp.at)) throw new PlanError('bad-value', { field: 'points', value: sp.at });
        let at = [r3(sp.at[0]), r3(sp.at[1])];
        id = findVertexNear(f, at, 1e-3);
        if (!id) {
          let hit = sp.edge && f.vertices[sp.edge[0]] && f.vertices[sp.edge[1]] ? { a: sp.edge[0], b: sp.edge[1] } : null;
          if (!hit) { const ne = nearestEdge(f, at, true); if (ne && ne.d < 1e-3) hit = ne; }
          if (hit) {
            const pr = project(at, f.vertices[hit.a], f.vertices[hit.b]);
            if (pr.t > 0 && pr.t < 1) at = [r3(pr.pt[0]), r3(pr.pt[1])]; else hit = null;
          }
          id = findVertexNear(f, at, 1e-3) || nextVertexId(m);
          if (!f.vertices[id]) { f.vertices[id] = at; created.push(id); if (hit) insertOnEdge(f, hit.a, hit.b, id); }
        }
      }
      if (ids[ids.length - 1] !== id) ids.push(id);
    });
    while (ids.length > 1 && ids[0] === ids[ids.length - 1]) ids.pop();
    if (uniq(ids).length !== ids.length) throw new PlanError('self-intersect', {});
    if (ids.length < 3) throw new PlanError('too-few-points');
    ids = withInserted(f, ids, Object.keys(usedVertices(f)));
    if (!isSimple(pts(f, ids))) throw new PlanError('self-intersect', {});
    if (a.section && !(m.sections || []).some((s) => s.id === a.section)) throw new PlanError('bad-value', { field: 'section', value: a.section });
    const stack = a.stack || nextStack(m, a.section);
    if (!ID_RE.test(stack)) throw new PlanError('bad-id', { id: stack });
    const id = f.id + '-' + stack;
    if (f.rooms.some((r) => r.stack === stack || r.id === id)) throw new PlanError('stack-taken', { stack, floor: f.id });
    const kind = a.kind || 'room';
    checkEnum('kind', 'kind', kind);
    const room = { id, stack };
    if (a.section) room.section = a.section;
    Object.assign(room, {
      name: a.name || '', kind, outline: ids, private: false, state: 'existing',
      confidence: a.confidence || 'probable', source: a.source || 'user', note: ''
    });
    f.rooms.push(room);
    return { roomId: id, args: { floor: f.id, stack, outline: ids, created } };
  }

  function opMoveVertex(m, a) {
    const f = getFloor(m, a.floor);
    vtx(f, a.vertex);
    if (!isPoint(a.to)) throw new PlanError('bad-value', { field: 'to', value: a.to });
    const to = [r3(a.to[0]), r3(a.to[1])];
    const other = findVertexNear(f, to, 1e-4, a.vertex);
    if (other) throw new PlanError('vertex-occupied', { vertex: other, floor: f.id });
    const rooms = f.rooms.filter((r) => r.outline.indexOf(a.vertex) >= 0);
    const before = rooms.map((r) => { const p = roomPoints(f, r); return !!p && isSimple(p); });
    f.vertices[a.vertex] = to;
    rooms.forEach((r, i) => {
      const p = roomPoints(f, r);
      if (before[i] && !(p && isSimple(p))) throw new PlanError('self-intersect', { room: r.id });
    });
    const args = { floor: f.id, vertex: a.vertex, to };
    return { args, portable: args };
  }

  function opWeldVertex(m, a) {
    const f = getFloor(m, a.floor);
    vtx(f, a.from); vtx(f, a.into);
    if (a.from === a.into) throw new PlanError('weld-same');
    const touched = [];
    f.rooms.forEach((r) => {
      if (r.outline.indexOf(a.from) < 0) return;
      const c = [];
      r.outline.map((v) => (v === a.from ? a.into : v)).forEach((v) => { if (c[c.length - 1] !== v) c.push(v); });
      while (c.length > 1 && c[0] === c[c.length - 1]) c.pop();
      if (c.length < 3) throw new PlanError('weld-collapses', { room: r.id });
      if (c.indexOf(a.into) !== c.lastIndexOf(a.into)) throw new PlanError('weld-pinch', { room: r.id });
      r.outline = c;
      touched.push(r);
    });
    delete f.vertices[a.from];
    retireVerticesIfGone(m, [a.from]);
    touched.forEach((r) => { if (!isSimple(pts(f, r.outline))) throw new PlanError('self-intersect', { room: r.id }); });
    if (f.edges) {
      Object.keys(f.edges).forEach((k) => {
        const ab = splitEdgeKey(k);
        if (ab.indexOf(a.from) < 0) return;
        const u = ab[0] === a.from ? a.into : ab[0], w = ab[1] === a.from ? a.into : ab[1];
        if (u !== w && !f.edges[edgeKey(u, w)]) f.edges[edgeKey(u, w)] = f.edges[k];
        delete f.edges[k];
      });
      gcEdges(f);
    }
    const args = { floor: f.id, from: a.from, into: a.into };
    return { args, portable: args };
  }

  function opInsertVertex(m, a) {
    const f = getFloor(m, a.floor);
    const e = a.edge || [];
    const pa = vtx(f, e[0]), pb = vtx(f, e[1]);
    const at = isPoint(a.at) ? a.at : [(pa[0] + pb[0]) / 2, (pa[1] + pb[1]) / 2];
    const pr = project(at, pa, pb);
    const pt = [r3(pr.pt[0]), r3(pr.pt[1])];
    if (dist(pt, pa) < 0.01 || dist(pt, pb) < 0.01) throw new PlanError('too-close');
    const id = a.id && !f.vertices[a.id] ? a.id : nextVertexId(m);
    f.vertices[id] = pt;
    if (!insertOnEdge(f, e[0], e[1], id)) throw new PlanError('edge-not-found', { edge: edgeKey(e[0], e[1]) });
    return { vertexId: id, args: { floor: f.id, edge: [e[0], e[1]], at: pt, id } };
  }

  function opDeleteVertex(m, a) {
    const f = getFloor(m, a.floor);
    vtx(f, a.vertex);
    f.rooms.forEach((r) => {
      if (r.outline.indexOf(a.vertex) < 0) return;
      r.outline = r.outline.filter((v) => v !== a.vertex);
      if (r.outline.length < 3) throw new PlanError('vertex-needed', { room: r.id });
      if (!isSimple(pts(f, r.outline))) throw new PlanError('self-intersect', { room: r.id });
    });
    delete f.vertices[a.vertex];
    retireVerticesIfGone(m, [a.vertex]);
    if (f.edges) Object.keys(f.edges).forEach((k) => { if (splitEdgeKey(k).indexOf(a.vertex) >= 0) delete f.edges[k]; });
    gcEdges(f);
    return { args: { floor: f.id, vertex: a.vertex } };
  }

  function opSetEdge(m, a) {
    const f = getFloor(m, a.floor);
    const ab = a.edge || [];
    const k = edgeKey(ab[0], ab[1]);
    if (!floorEdges(f, true).some((e) => e.key === k)) throw new PlanError('edge-not-found', { edge: k });
    const entry = Object.assign({}, (f.edges && f.edges[k]) || {});
    ['type', 'confidence'].forEach((field) => {
      if (!has(a, field)) return;
      if (a[field]) { checkEnum(field, field === 'type' ? 'edgeType' : 'confidence', a[field]); entry[field] = a[field]; }
      else delete entry[field];
    });
    if (!f.edges) f.edges = {};
    if (Object.keys(entry).length) f.edges[k] = entry; else delete f.edges[k];
    return { args: { floor: f.id, edge: [ab[0], ab[1]], type: a.type, confidence: a.confidence } };
  }

  function snapOpening(f, at) {
    if (!isPoint(at)) throw new PlanError('bad-value', { field: 'at', value: at });
    const ne = nearestEdge(f, at, false);
    if (!ne || ne.d > OPENING_MAX_DIST) throw new PlanError('opening-far');
    return [r3(ne.pt[0]), r3(ne.pt[1])];
  }
  function findOpening(f, id) {
    const o = (f.openings || []).find((x) => x.id === id);
    if (!o) throw new PlanError('opening-not-found', { opening: id });
    return o;
  }
  function opAddOpening(m, a) {
    const f = getFloor(m, a.floor);
    checkEnum('type', 'openingType', a.type);
    const at = snapOpening(f, a.at);
    const id = a.id || nextOpeningId(m, f.id);
    const width = isNum(a.width) && a.width > 0 ? r3(a.width) : DEFAULT_OPENING_WIDTH[a.type];
    const conf = a.confidence || 'probable';
    checkEnum('confidence', 'confidence', conf);
    if (!f.openings) f.openings = [];
    f.openings.push({ id, type: a.type, at, width, confidence: conf, note: a.note || '' });
    return { openingId: id, args: { floor: f.id, id, type: a.type, at, width } };
  }
  function opMoveOpening(m, a) {
    const f = getFloor(m, a.floor), o = findOpening(f, a.id);
    o.at = snapOpening(f, a.at);
    return { args: { floor: f.id, id: a.id, at: o.at } };
  }
  function opSetOpening(m, a) {
    const f = getFloor(m, a.floor), o = findOpening(f, a.id), p = a.props || {};
    if (has(p, 'type')) { checkEnum('type', 'openingType', p.type); o.type = p.type; }
    if (has(p, 'confidence')) { checkEnum('confidence', 'confidence', p.confidence); o.confidence = p.confidence; }
    if (has(p, 'width')) {
      if (!isNum(p.width) || p.width <= 0) throw new PlanError('bad-value', { field: 'width', value: p.width });
      o.width = r3(p.width);
    }
    if (has(p, 'note')) o.note = String(p.note || '');
    return { args: { floor: f.id, id: a.id, props: p } };
  }
  function opDeleteOpening(m, a) {
    const f = getFloor(m, a.floor);
    findOpening(f, a.id);
    f.openings = f.openings.filter((o) => o.id !== a.id);
    retire(m, [a.id]);
    return { args: { floor: f.id, id: a.id } };
  }

  function opSetFloorProps(m, a) {
    const f = getFloor(m, a.floor), p = a.props || {};
    if (has(p, 'name')) f.name = String(p.name || '');
    if (has(p, 'note')) f.note = String(p.note || '');
    if (has(p, 'status')) { checkEnum('status', 'floorStatus', p.status); f.status = p.status; }
    if (has(p, 'level')) {
      if (!Number.isInteger(p.level)) throw new PlanError('bad-value', { field: 'level', value: p.level });
      f.level = p.level;
    }
    return { args: { floor: f.id, props: p } };
  }
  function opSetBuildingProps(m, a) {
    const p = a.props || {};
    m.building = m.building || {};
    if (has(p, 'name')) m.building.name = String(p.name || '');
    if (has(p, 'note')) m.building.note = String(p.note || '');
    if (has(p, 'variant')) { checkEnum('variant', 'variant', p.variant); m.building.variant = p.variant; }
    return { args: { props: p }, floors: [] };
  }

  function opCopyFloor(m, a) {
    const src = getFloor(m, a.from);
    if (!FLOOR_ID_RE.test(a.id || '')) throw new PlanError('bad-floor-id', { id: a.id });
    if (findFloor(m, a.id)) throw new PlanError('floor-exists', { floor: a.id });
    const level = Number.isInteger(a.level) ? a.level : Math.max.apply(null, m.floors.map((f) => f.level || 0)) + 1;
    const nf = {
      id: a.id, name: a.name || a.id, level, status: 'draft', note: '', underlays: [],
      vertices: clone(src.vertices),
      rooms: src.rooms.map((r) => Object.assign(clone(r), { id: a.id + '-' + r.stack })),
      openings: []
    };
    if (src.edges) nf.edges = clone(src.edges);
    const reused = nf.rooms.find((r) => retiredList(m).indexOf(r.id) >= 0);
    if (reused) throw new PlanError('id-retired', { id: reused.id });
    m.floors.push(nf);
    const used = retiredList(m);
    (src.openings || []).forEach((o) => {
      const mm = /-o(\d+)$/.exec(o.id);
      let id = mm ? a.id + '-o' + mm[1] : null;
      if (!id || used.indexOf(id) >= 0 || nf.openings.some((x) => x.id === id)) id = nextOpeningId(m, a.id);
      nf.openings.push(Object.assign(clone(o), { id }));
    });
    return { args: { from: src.id, id: a.id, name: nf.name, level }, floors: [a.id] };
  }

  const OPS = {
    setRoomProps: opSetRoomProps, merge: opMerge, split: opSplit,
    removeRoom: opRemoveRoom, restoreRoom: opRestoreRoom, deleteRoom: opDeleteRoom, addRoom: opAddRoom,
    moveVertex: opMoveVertex, weldVertex: opWeldVertex, insertVertex: opInsertVertex, deleteVertex: opDeleteVertex,
    setEdge: opSetEdge, addOpening: opAddOpening, moveOpening: opMoveOpening, setOpening: opSetOpening,
    deleteOpening: opDeleteOpening, setFloorProps: opSetFloorProps, setBuildingProps: opSetBuildingProps,
    copyFloor: opCopyFloor
  };
  /** Operations that can be repeated on other floors, and the ids they rely on. */
  const CROSS_FLOOR = {
    setRoomProps: (a) => ({ stacks: a.stacks }), merge: (a) => ({ stacks: a.stacks }),
    split: (a) => ({ stacks: [a.stack] }), removeRoom: (a) => ({ stacks: a.stacks }),
    restoreRoom: (a) => ({ stacks: a.stacks }), moveVertex: (a) => ({ vertices: [a.vertex] }),
    weldVertex: (a) => ({ vertices: [a.from, a.into] })
  };

  function nowIso(opts) {
    return (opts && opts.now) || new Date().toISOString().replace(/\.\d{3}Z$/, 'Z');
  }
  function appendHistory(m, op, floors, args, opts) {
    if (!Array.isArray(m.history)) m.history = [];
    m.history.push({ at: nowIso(opts), op, floors, args: clone(args), note: (opts && opts.note) || '' });
  }

  /** Runs one operation on a copy of the model. Returns {model, result}; throws PlanError. */
  function execute(model, op, args, opts) {
    const fn = OPS[op];
    if (!fn) throw new PlanError('unknown-op', { op });
    const m = clone(model);
    const res = fn(m, clone(args || {})) || {};
    const floors = res.floors || (args && args.floor != null ? [args.floor] : []);
    appendHistory(m, op, floors, res.args || args, opts);
    return { model: m, result: res };
  }

  function presentOn(f, need) {
    if (need.stacks) return need.stacks.some((s) => f.rooms.some((r) => r.stack === s));
    if (need.vertices) return has(f.vertices, need.vertices[0]);
    return false;
  }

  /** For a portable operation: which other floors could take it, and why not. */
  function crossFloorCandidates(model, op, portable) {
    const needFn = CROSS_FLOOR[op];
    if (!needFn) return [];
    const need = needFn(portable);
    return sortedFloors(model).filter((f) => f.id !== portable.floor).map((f) => {
      if (!presentOn(f, need)) return { floor: f.id, ok: false, code: 'not-present', params: need };
      try {
        OPS[op](clone(model), Object.assign(clone(portable), { floor: f.id }));
        return { floor: f.id, ok: true };
      } catch (e) {
        if (!(e instanceof PlanError)) throw e;
        return { floor: f.id, ok: false, code: e.code, params: e.params };
      }
    });
  }

  /** Repeats a portable operation on the given floors. One history entry for all floors it worked on. */
  function applyToFloors(model, op, portable, floorIds, opts) {
    if (!CROSS_FLOOR[op]) throw new PlanError('not-cross-floor', { op });
    let work = clone(model);
    const applied = [], failed = [];
    floorIds.forEach((fid) => {
      try {
        const m2 = clone(work);
        OPS[op](m2, Object.assign(clone(portable), { floor: fid }));
        work = m2;
        applied.push(fid);
      } catch (e) {
        if (!(e instanceof PlanError)) throw e;
        failed.push({ floor: fid, code: e.code, params: e.params });
      }
    });
    if (applied.length) {
      const args = Object.assign(clone(portable), { from: portable.floor });
      delete args.floor;
      appendHistory(work, op, applied, args, opts);
    }
    return { model: work, applied, failed };
  }

  /* ---------- validation ---------- */

  function validate(m) {
    const issues = [];
    const add = (severity, code, floor, refs, params) => issues.push({ severity, code, floor: floor || null, refs: refs || {}, params: params || {} });
    if (!m || m.schema !== SCHEMA) add('error', 'schema', null, {}, { value: m && m.schema });
    if (!m || !Array.isArray(m.floors)) return issues;
    const sectionIds = {};
    (m.sections || []).forEach((s) => {
      if (!ID_RE.test(s.id || '')) add('error', 'bad-id', null, {}, { what: 'section', id: s.id });
      if (sectionIds[s.id]) add('error', 'dup-id', null, {}, { what: 'section', id: s.id });
      sectionIds[s.id] = true;
    });
    const floorIds = {}, roomIds = {}, openingIds = {};
    m.floors.forEach((f) => {
      if (!FLOOR_ID_RE.test(f.id || '')) add('error', 'bad-id', f.id, {}, { what: 'floor', id: f.id });
      if (floorIds[f.id]) add('error', 'dup-id', f.id, {}, { what: 'floor', id: f.id });
      floorIds[f.id] = true;
      if (!Number.isInteger(f.level)) add('error', 'bad-value', f.id, {}, { field: 'level', value: f.level });
      if (f.status !== undefined && ENUMS.floorStatus.indexOf(f.status) < 0) add('error', 'bad-value', f.id, {}, { field: 'status', value: f.status });
      const V = f.vertices || {};
      Object.keys(V).forEach((v) => {
        if (!ID_RE.test(v)) add('error', 'bad-id', f.id, { vertex: v }, { what: 'vertex', id: v });
        if (!isPoint(V[v])) add('error', 'bad-coords', f.id, { vertex: v }, { vertex: v });
      });
      const stacks = {}, numbers = {}, polys = [];
      (f.rooms || []).forEach((r) => {
        const refs = { room: r.id };
        if (typeof r.id !== 'string' || !r.id || /[\s|]/.test(r.id)) add('error', 'bad-id', f.id, refs, { what: 'room', id: r.id });
        if (roomIds[r.id]) add('error', 'dup-id', f.id, refs, { what: 'room', id: r.id });
        roomIds[r.id] = true;
        if (!ID_RE.test(r.stack || '')) add('error', 'bad-id', f.id, refs, { what: 'stack', id: r.stack });
        else if (r.id !== f.id + '-' + r.stack) add('error', 'room-id-mismatch', f.id, refs, { room: r.id, expected: f.id + '-' + r.stack });
        if (r.state !== 'removed' && r.stack) {
          if (stacks[r.stack]) add('error', 'dup-stack', f.id, refs, { stack: r.stack, room: r.id });
          stacks[r.stack] = true;
        }
        [['kind', 'kind'], ['state', 'state'], ['confidence', 'confidence'], ['source', 'source']].forEach((x) => {
          if (r[x[0]] !== undefined && ENUMS[x[1]].indexOf(r[x[0]]) < 0) add('error', 'bad-value', f.id, refs, { field: x[0], value: r[x[0]], room: r.id });
        });
        if (r.section && !sectionIds[r.section]) add('warning', 'unknown-section', f.id, refs, { room: r.id, section: r.section });
        if (r.number !== undefined) {
          const num = typeof r.number === 'string' ? r.number.trim() : '';
          if (!num) add('warning', 'empty-number', f.id, refs, { room: r.id });
          // two rooms with one number: a mistake as a rule, but a house may count so
          else if (r.state !== 'removed' && numbers[num]) add('warning', 'dup-number', f.id, refs, { room: r.id, number: num, other: numbers[num] });
          else if (r.state !== 'removed') numbers[num] = r.id;
        }
        const o = Array.isArray(r.outline) ? r.outline : [];
        const missing = o.filter((v) => !isPoint(V[v]));
        if (missing.length) { add('error', 'missing-vertex', f.id, refs, { room: r.id, vertex: missing[0] }); return; }
        if (o.length < 3 || uniq(o).length !== o.length) { add('error', 'outline-open', f.id, refs, { room: r.id }); return; }
        const p = pts(f, o);
        if (!isSimple(p)) { add('error', 'self-intersect', f.id, refs, { room: r.id }); return; }
        if (r.state !== 'removed') polys.push({ r, p });
      });
      for (let i = 0; i < polys.length; i++) {
        for (let j = i + 1; j < polys.length; j++) {
          if (polygonsOverlap(polys[i].p, polys[j].p)) {
            add('error', 'overlap', f.id, { room: polys[i].r.id, other: polys[j].r.id }, { room: polys[i].r.id, other: polys[j].r.id });
          }
        }
      }
      const used = usedVertices(f);
      Object.keys(V).forEach((v) => { if (!used[v]) add('warning', 'unused-vertex', f.id, { vertex: v }, { vertex: v }); });
      if (f.edges) {
        const live = {};
        floorEdges(f, true).forEach((e) => { live[e.key] = true; });
        Object.keys(f.edges).forEach((k) => {
          const e = f.edges[k] || {};
          if (!live[k]) add('warning', 'edge-unused', f.id, { edge: k }, { edge: k });
          if (e.type !== undefined && ENUMS.edgeType.indexOf(e.type) < 0) add('error', 'bad-value', f.id, { edge: k }, { field: 'type', value: e.type });
          if (e.confidence !== undefined && ENUMS.confidence.indexOf(e.confidence) < 0) add('error', 'bad-value', f.id, { edge: k }, { field: 'confidence', value: e.confidence });
        });
      }
      (f.openings || []).forEach((o) => {
        const refs = { opening: o.id };
        if (typeof o.id !== 'string' || !/^\S+$/.test(o.id)) add('error', 'bad-id', f.id, refs, { what: 'opening', id: o.id });
        if (openingIds[o.id]) add('error', 'dup-id', f.id, refs, { what: 'opening', id: o.id });
        openingIds[o.id] = true;
        if (ENUMS.openingType.indexOf(o.type) < 0) add('error', 'bad-value', f.id, refs, { field: 'type', value: o.type });
        if (!isNum(o.width) || o.width <= 0) add('error', 'bad-value', f.id, refs, { field: 'width', value: o.width });
        if (!isPoint(o.at)) { add('error', 'bad-value', f.id, refs, { field: 'at', value: o.at }); return; }
        const ne = nearestEdge(f, o.at, false);
        if (!ne || ne.d > OPENING_MAX_DIST) add('error', 'opening-far', f.id, refs, { opening: o.id, dist: ne ? r3(ne.d) : null });
      });
    });
    if (m.retired !== undefined && (!Array.isArray(m.retired) || m.retired.some((x) => typeof x !== 'string'))) {
      add('error', 'bad-value', null, {}, { field: 'retired', value: JSON.stringify(m.retired) });
    }
    retiredList(m).forEach((id) => {
      m.floors.forEach((f) => {
        const room = (f.rooms || []).some((r) => r.id === id), opening = (f.openings || []).some((o) => o.id === id);
        const vertex = f.vertices && has(f.vertices, id);
        if (room || opening || vertex) {
          add('error', 'retired-in-use', f.id, room ? { room: id } : opening ? { opening: id } : { vertex: id }, { id });
        }
      });
    });
    return issues;
  }

  /* ---------- JSON: parse and stable serialisation ---------- */

  function parse(text) {
    let m;
    try { m = typeof text === 'string' ? JSON.parse(text) : clone(text); }
    catch (e) { throw new PlanError('not-json', { message: String(e.message || e) }); }
    if (!m || typeof m !== 'object' || Array.isArray(m)) throw new PlanError('not-a-model');
    if (m.schema !== SCHEMA) throw new PlanError('schema', { value: m.schema });
    if (!Array.isArray(m.floors)) m.floors = [];
    if (!Array.isArray(m.retired)) m.retired = [];
    if (!Array.isArray(m.history)) m.history = [];
    m.floors.forEach((f) => {
      if (!f.vertices || typeof f.vertices !== 'object') f.vertices = {};
      if (!Array.isArray(f.rooms)) f.rooms = [];
      if (!Array.isArray(f.openings)) f.openings = [];
      f.rooms.forEach((r) => { if (!Array.isArray(r.outline)) r.outline = []; });
    });
    return m;
  }

  const KEY_ORDER = {
    doc: ['schema', 'building', 'sections', 'floors', 'retired', 'history'],
    building: ['id', 'name', 'variant', 'note'],
    section: ['id', 'name'],
    floor: ['id', 'name', 'level', 'status', 'note', 'underlays', 'vertices', 'rooms', 'edges', 'openings'],
    underlay: ['id', 'image', 'size', 'transform', 'opacity'],
    room: ['id', 'stack', 'section', 'number', 'name', 'kind', 'outline', 'private', 'state', 'confidence', 'source', 'note'],
    edge: ['type', 'confidence'],
    opening: ['id', 'type', 'at', 'width', 'into', 'confidence', 'note'],
    history: ['at', 'op', 'floors', 'args', 'note']
  };
  const CHILD = {
    doc: { building: 'building', sections: 'section', floors: 'floor', history: 'history' },
    floor: { underlays: 'underlay', vertices: 'vertices', rooms: 'room', edges: 'edges', openings: 'opening' },
    underlay: { transform: 'raw' },
    edges: { '*': 'edge' }
  };
  const childCtx = (ctx, k) => (CHILD[ctx] && (CHILD[ctx][k] || CHILD[ctx]['*'])) || null;
  const isPrim = (v) => v === null || typeof v !== 'object';

  /* Numbers: rounded to 3 decimals, integers without a fraction, -0 as 0 (underlay transforms: unrounded). */
  function fmt(v) {
    if (typeof v === 'number') {
      if (!isFinite(v)) return 'null';
      const r = Math.round(v * 1000) / 1000;
      return String(r === 0 ? 0 : r);
    }
    return JSON.stringify(v === undefined ? null : v);
  }
  /* Known keys in schema order, then the rest sorted by code unit (vertices and edges: all sorted). */
  function orderedKeys(o, ctx) {
    const known = KEY_ORDER[ctx] || [];
    const keys = Object.keys(o).filter((k) => o[k] !== undefined);
    const rest = keys.filter((k) => known.indexOf(k) < 0).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    return known.filter((k) => keys.indexOf(k) >= 0).concat(rest);
  }
  /* Same layout as JSON.stringify(value, null, 2), but with a fixed key order and rounding. */
  function write(v, ctx, ind) {
    if (isPrim(v)) return ctx === 'raw' && typeof v === 'number' && isFinite(v) ? JSON.stringify(v) : fmt(v);
    const i2 = ind + '  ';
    if (Array.isArray(v)) {
      if (!v.length) return '[]';
      return '[\n' + v.map((x) => i2 + write(x === undefined ? null : x, ctx, i2)).join(',\n') + '\n' + ind + ']';
    }
    const keys = orderedKeys(v, ctx);
    if (!keys.length) return '{}';
    return '{\n' + keys.map((k) => i2 + JSON.stringify(k) + ': ' + write(v[k], childCtx(ctx, k), i2)).join(',\n') + '\n' + ind + '}';
  }
  function serialize(m) { return write(m, 'doc', '') + '\n'; }

  /* ---------- SVG rendering ---------- */

  const esc = (s) => String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const n4 = (v) => String(Math.round(v * 1e4) / 1e4);
  const ptsAttr = (p) => p.map((q) => n4(q[0]) + ',' + n4(q[1])).join(' ');
  const pick = (v, list, dflt) => (list.indexOf(v) >= 0 ? v : dflt);
  const toSet = (a) => { const s = Object.create(null); (a || []).forEach((x) => { s[x] = true; }); return s; };

  const STYLE = [
    '.hp-plan{font-family:var(--hp-font,system-ui,sans-serif)}',
    '.hp-bg{fill:var(--hp-bg,#fbfaf7)}',
    '.hp-room-fill{fill:var(--hp-kind-room,#ece7dc);stroke:none}',
    '.hp-kind-kitchen .hp-room-fill{fill:var(--hp-kind-kitchen,#f3e2c2)}',
    '.hp-kind-bath .hp-room-fill{fill:var(--hp-kind-bath,#d4e7ee)}',
    '.hp-kind-hall .hp-room-fill{fill:var(--hp-kind-hall,#e4e4e1)}',
    '.hp-kind-stairs .hp-room-fill{fill:var(--hp-kind-stairs,#d6d0c6)}',
    '.hp-kind-shop .hp-room-fill{fill:var(--hp-kind-shop,#e8dcee)}',
    '.hp-kind-storage .hp-room-fill{fill:var(--hp-kind-storage,#e2dfcf)}',
    '.hp-kind-shaft .hp-room-fill{fill:var(--hp-kind-shaft,#c9c9c9)}',
    '.hp-kind-passage .hp-room-fill{fill:var(--hp-kind-passage,#eaeae6)}',
    '.hp-kind-outdoor .hp-room-fill{fill:var(--hp-kind-outdoor,#dce9d3)}',
    '.hp-kind-unknown .hp-room-fill{fill:var(--hp-kind-unknown,#efefef)}',
    '.hp-state-removed .hp-room-fill{fill:var(--hp-removed-fill,rgba(160,60,50,.06))}',
    '.hp-room-outline{fill:none;stroke:none}',
    '.hp-conf-unknown>.hp-room-outline{stroke:var(--hp-uncertain,#7d6b4c);stroke-width:.04;stroke-dasharray:.2 .12}',
    '.hp-conf-confirmed>.hp-room-outline{stroke:var(--hp-confirmed,#2f6b52);stroke-width:.05}',
    '.hp-state-removed>.hp-room-outline{stroke:var(--hp-removed,#b0463a);stroke-width:.04;stroke-dasharray:.1 .1}',
    '.hp-hatch{stroke:var(--hp-hatch,rgba(90,75,50,.38));stroke-width:.025}',
    '.hp-hatch-disputed{stroke:var(--hp-warn,#d18a12);stroke-width:.06}',
    '.hp-hatch-removed{stroke:var(--hp-removed,#b0463a);stroke-width:.02}',
    '.hp-cross{stroke:var(--hp-removed,#b0463a);stroke-width:.05}',
    '.hp-wall{stroke:var(--hp-wall,#2a2a2a);stroke-linecap:square;fill:none}',
    '.hp-wall-bearing{stroke:var(--hp-wall-bearing,var(--hp-wall,#2a2a2a))}',
    '.hp-wall-partition{stroke:var(--hp-wall-partition,var(--hp-wall,#2a2a2a))}',
    '.hp-wall.hp-conf-unknown{stroke-dasharray:.3 .16;stroke-linecap:butt;opacity:.85}',
    '.hp-wall.hp-conf-confirmed{stroke:var(--hp-wall-confirmed,var(--hp-wall,#2a2a2a))}',
    '.hp-wall.hp-wall-open{stroke:var(--hp-wall-open,#7a7a7a);stroke-linecap:round;stroke-dasharray:.01 .11;opacity:1}',
    '.hp-wall.hp-wall-removed{stroke:var(--hp-removed,#b0463a);stroke-dasharray:.12 .1;stroke-linecap:butt}',
    '.hp-opening .hp-sym{stroke:var(--hp-opening,#2a2a2a);stroke-width:.03;fill:none}',
    '.hp-opening .hp-glass{stroke:var(--hp-glass,#3b7ea8)}',
    '.hp-opening.hp-conf-unknown .hp-sym{stroke-dasharray:.05 .04}',
    '.hp-opening-far .hp-far{fill:var(--hp-error,#c0392b)}',
    '.hp-label{fill:var(--hp-text,#222);text-anchor:middle;pointer-events:none;paint-order:stroke;stroke:var(--hp-label-halo,rgba(251,250,247,.7));stroke-width:.05;stroke-linejoin:round}',
    '.hp-label-id{fill:var(--hp-text-muted,#6a6a6a);font-family:var(--hp-mono,ui-monospace,monospace)}',
    '.hp-label-removed{text-decoration:line-through;opacity:.7}',
    '.hp-labels,.hp-scalebar{pointer-events:none}',
    '.hp-scale-dark{fill:var(--hp-text,#222)}',
    '.hp-scale-light{fill:var(--hp-bg,#fbfaf7);stroke:var(--hp-text,#222);stroke-width:.02}',
    '.hp-scale-text{fill:var(--hp-text,#222)}',
    '.hp-selected>.hp-room-fill{fill:var(--hp-select-fill,#cfe2f5)}',
    '.hp-selected>.hp-room-outline{stroke:var(--hp-select,#1f6fb2);stroke-width:.07;stroke-dasharray:none}',
    '.hp-wall.hp-selected{stroke:var(--hp-select,#1f6fb2)}',
    '.hp-opening.hp-selected .hp-sym{stroke:var(--hp-select,#1f6fb2);stroke-width:.06}',
    '.hp-marker circle{fill:var(--hp-marker,#c0392b);stroke:var(--hp-bg,#fbfaf7);stroke-width:.05}',
    '.hp-marker text{fill:var(--hp-marker-text,#fff);text-anchor:middle;font-weight:600}'
  ].join('\n');

  /**
   * Renders one floor as an SVG string. Units are metres.
   * opts: showRemoved, showUnderlays (default true), underlayOpacity (factor), resolveImage(path, underlay) -> href|null,
   *       kindLabel(kind), hidePrivate, privateLabel, idPrefix, viewBox [x,y,w,h], wallWidths, scaleBar (default true),
   *       selection {rooms, edges, openings}, markers [{id, room|at, kind, label}], embedStyle, background, title, className,
   *       plain (no uncertainty styling: no hatches, every room, wall and opening drawn as certain), labelIds (default true),
   *       roomClass(room) -> extra CSS classes for a room's group,
   *       skipRoom(room) -> true leaves a room out (its fill, label and the walls only it has)
   */
  function renderFloorSVG(model, floorId, opts) {
    opts = opts || {};
    let f = findFloor(model, floorId);
    if (!f) return '';
    if (opts.skipRoom) f = Object.assign({}, f, { rooms: f.rooms.filter((r) => !opts.skipRoom(r)) });
    const P = opts.idPrefix || '';
    const ww = Object.assign({}, WALL_WIDTHS, opts.wallWidths || {});
    const sel = opts.selection || {};
    const selRooms = toSet(sel.rooms), selEdges = toSet(sel.edges), selOpenings = toSet(sel.openings);
    const showRemoved = !!opts.showRemoved;
    const kindLabel = opts.kindLabel || ((k) => k);
    const plain = !!opts.plain;
    const bb = floorBBox(f) || { minX: 0, minY: 0, maxX: 10, maxY: 10 };
    const vb = opts.viewBox || [bb.minX - 1, bb.minY - 1, bb.maxX - bb.minX + 2, bb.maxY - bb.minY + 2.6];
    const V = f.vertices;

    // edges and their styles
    const edges = floorEdges(f, true).filter((e) => isPoint(V[e.a]) && isPoint(V[e.b]) && (e.rooms.length || showRemoved));
    const styleOf = Object.create(null);
    edges.forEach((e) => { styleOf[e.key] = edgeStyle(f, e); });
    const visibleEdges = edges.filter((e) => e.rooms.length);

    // openings
    const openings = (f.openings || []).filter((o) => isPoint(o.at)).map((o) => {
      let best = null;
      visibleEdges.forEach((e) => {
        const pr = project(o.at, V[e.a], V[e.b]);
        if (!best || pr.d < best.pr.d) best = { e, pr };
      });
      const w = isNum(o.width) && o.width > 0 ? o.width : 0.9;
      if (!best || best.pr.d > OPENING_MAX_DIST) return { o, far: true, w };
      const a = V[best.e.a], b = V[best.e.b];
      const ang = Math.atan2(b[1] - a[1], b[0] - a[0]);
      return { o, far: false, w, at: best.pr.pt, ang, t: ww[styleOf[best.e.key].type] || ww.partition };
    });

    // rooms
    const rooms = f.rooms.filter((r) => r.state !== 'removed' || showRemoved).map((r) => ({ r, p: roomPoints(f, r) })).filter((x) => x.p && x.p.length >= 3);
    rooms.sort((x, y) => (x.r.state === 'removed' ? 0 : 1) - (y.r.state === 'removed' ? 0 : 1));
    const activePolys = rooms.filter((x) => x.r.state !== 'removed');
    const roomAt = (pt) => activePolys.find((x) => pointInPolygon(pt, x.p));

    const out = [];
    out.push('<svg xmlns="http://www.w3.org/2000/svg" class="hp-plan' + (opts.className ? ' ' + esc(opts.className) : '') +
      '" viewBox="' + vb.map(n4).join(' ') + '" data-floor-id="' + esc(f.id) + '">');
    if (opts.title) out.push('<title>' + esc(opts.title) + '</title>');
    if (opts.embedStyle) out.push('<style>' + STYLE + '</style>');

    // defs: hatches, wall mask, clip paths of removed rooms
    out.push('<defs>');
    out.push('<pattern id="' + P + 'hatch-unknown" patternUnits="userSpaceOnUse" width="0.22" height="0.22" patternTransform="rotate(45)"><line class="hp-hatch" x1="0" y1="0" x2="0" y2="0.22"/></pattern>');
    out.push('<pattern id="' + P + 'hatch-disputed" patternUnits="userSpaceOnUse" width="0.5" height="0.5" patternTransform="rotate(-45)"><line class="hp-hatch hp-hatch-disputed" x1="0" y1="0" x2="0" y2="0.5"/></pattern>');
    out.push('<pattern id="' + P + 'hatch-removed" patternUnits="userSpaceOnUse" width="0.3" height="0.3" patternTransform="rotate(45)"><line class="hp-hatch hp-hatch-removed" x1="0" y1="0" x2="0" y2="0.3"/><line class="hp-hatch hp-hatch-removed" x1="0" y1="0" x2="0.3" y2="0"/></pattern>');
    const mx = vb[0] - 50, my = vb[1] - 50, mw = vb[2] + 100, mh = vb[3] + 100;
    out.push('<mask id="' + P + 'wallmask" maskUnits="userSpaceOnUse" x="' + n4(mx) + '" y="' + n4(my) + '" width="' + n4(mw) + '" height="' + n4(mh) + '">');
    out.push('<rect x="' + n4(mx) + '" y="' + n4(my) + '" width="' + n4(mw) + '" height="' + n4(mh) + '" fill="white"/>');
    openings.forEach((x) => {
      if (x.far) return;
      out.push('<line x1="' + n4(-x.w / 2) + '" y1="0" x2="' + n4(x.w / 2) + '" y2="0" stroke="black" stroke-width="' + n4(x.t + 0.06) +
        '" transform="translate(' + n4(x.at[0]) + ' ' + n4(x.at[1]) + ') rotate(' + n4(x.ang * 180 / Math.PI) + ')"/>');
    });
    out.push('</mask>');
    rooms.forEach((x, i) => {
      if (x.r.state === 'removed') out.push('<clipPath id="' + P + 'clip-' + i + '"><polygon points="' + ptsAttr(x.p) + '"/></clipPath>');
    });
    out.push('</defs>');

    if (opts.background !== false) out.push('<rect class="hp-bg" x="' + n4(mx) + '" y="' + n4(my) + '" width="' + n4(mw) + '" height="' + n4(mh) + '"/>');

    // underlays
    if (opts.showUnderlays !== false && (f.underlays || []).length) {
      out.push('<g class="hp-underlays">');
      f.underlays.forEach((u) => {
        const href = opts.resolveImage ? opts.resolveImage(u.image, u) : u.image;
        if (!href || !Array.isArray(u.transform) || u.transform.length !== 6) return;
        const op = (isNum(u.opacity) ? u.opacity : 1) * (isNum(opts.underlayOpacity) ? opts.underlayOpacity : 1);
        const size = Array.isArray(u.size) && u.size.length === 2 && u.size.every((v) => isNum(v) && v > 0)
          ? ' width="' + u.size[0] + '" height="' + u.size[1] + '"' : '';
        out.push('<image class="hp-underlay" data-underlay-id="' + esc(u.id) + '" href="' + esc(href) + '"' + size + ' preserveAspectRatio="none" transform="matrix(' +
          u.transform.map((v) => String(+v)).join(' ') + ')" opacity="' + n4(op) + '"/>');
      });
      out.push('</g>');
    }

    // room fills
    out.push('<g class="hp-rooms">');
    rooms.forEach((x, i) => {
      const r = x.r;
      const kind = pick(r.kind, ENUMS.kind, 'unknown'), conf = plain ? 'probable' : pick(r.confidence, ENUMS.confidence, 'probable');
      const state = plain && r.state === 'disputed' ? 'existing' : pick(r.state, ENUMS.state, 'existing');
      const cls = ['hp-room', 'hp-kind-' + kind, 'hp-conf-' + conf, 'hp-state-' + state];
      if (r.private) cls.push('hp-private');
      if (opts.roomClass) { const extra = opts.roomClass(r); if (extra) cls.push(esc(extra)); }
      if (selRooms[r.id]) cls.push('hp-selected');
      out.push('<g class="' + cls.join(' ') + '" id="' + P + 'room-' + esc(r.id) + '" data-room-id="' + esc(r.id) + '" data-stack="' + esc(r.stack) + '"' +
        (r.section ? ' data-section="' + esc(r.section) + '"' : '') + '>');
      const pa = ptsAttr(x.p);
      out.push('<polygon class="hp-room-fill" points="' + pa + '"/>');
      if (conf === 'unknown') out.push('<polygon class="hp-room-hatch" fill="url(#' + P + 'hatch-unknown)" points="' + pa + '"/>');
      if (state === 'disputed') out.push('<polygon class="hp-room-hatch" fill="url(#' + P + 'hatch-disputed)" points="' + pa + '"/>');
      if (state === 'removed') {
        out.push('<polygon class="hp-room-hatch" fill="url(#' + P + 'hatch-removed)" points="' + pa + '"/>');
        const b = bbox(x.p);
        out.push('<g clip-path="url(#' + P + 'clip-' + i + ')"><line class="hp-cross" x1="' + n4(b.minX) + '" y1="' + n4(b.minY) + '" x2="' + n4(b.maxX) + '" y2="' + n4(b.maxY) +
          '"/><line class="hp-cross" x1="' + n4(b.maxX) + '" y1="' + n4(b.minY) + '" x2="' + n4(b.minX) + '" y2="' + n4(b.maxY) + '"/></g>');
      }
      const o = r.outline;
      const ds = o.map((v, k) => {
        const st = styleOf[edgeKey(v, o[(k + 1) % o.length])];
        return (st ? (ww[st.type] || ww.partition) : ww.partition) / 2 + 0.04;
      });
      const ins = isSimple(x.p) ? inset(x.p, ds) : null;
      if (ins) out.push('<polygon class="hp-room-outline" points="' + ptsAttr(ins) + '"/>');
      out.push('</g>');
    });
    out.push('</g>');

    // walls (thin first, thick on top)
    out.push('<g class="hp-walls" mask="url(#' + P + 'wallmask)">');
    ['removed', 'open', 'partition', 'bearing', 'outer'].forEach((type) => {
      edges.forEach((e) => {
        const st = styleOf[e.key];
        if (st.type !== type) return;
        const a = V[e.a], b = V[e.b];
        const cls = ['hp-wall', 'hp-wall-' + type, 'hp-conf-' + (plain ? 'probable' : st.confidence)];
        if (selEdges[e.key]) cls.push('hp-selected');
        out.push('<line class="' + cls.join(' ') + '" data-edge="' + esc(e.key) + '" x1="' + n4(a[0]) + '" y1="' + n4(a[1]) + '" x2="' + n4(b[0]) + '" y2="' + n4(b[1]) +
          '" stroke-width="' + n4(ww[type]) + '"/>');
      });
    });
    out.push('</g>');

    // openings
    out.push('<g class="hp-openings">');
    openings.forEach((x) => {
      const o = x.o, type = pick(o.type, ENUMS.openingType, 'door'), conf = plain ? 'probable' : pick(o.confidence, ENUMS.confidence, 'probable');
      const cls = ['hp-opening', 'hp-opening-' + type, 'hp-conf-' + conf];
      if (x.far) cls.push('hp-opening-far');
      if (selOpenings[o.id]) cls.push('hp-selected');
      const head = '<g class="' + cls.join(' ') + '" id="' + P + 'opening-' + esc(o.id) + '" data-opening-id="' + esc(o.id) + '"';
      if (x.far) {
        out.push(head + ' transform="translate(' + n4(o.at[0]) + ' ' + n4(o.at[1]) + ')"><circle class="hp-far" r="0.15"/></g>');
        return;
      }
      const w = x.w, h = w / 2, t = x.t;
      const s = [];
      const line = (x1, y1, x2, y2, extra) => s.push('<line class="hp-sym' + (extra ? ' ' + extra : '') + '" x1="' + n4(x1) + '" y1="' + n4(y1) + '" x2="' + n4(x2) + '" y2="' + n4(y2) + '"/>');
      line(-h, -t / 2, -h, t / 2); line(h, -t / 2, h, t / 2);
      if (type === 'door') {
        const nx = -Math.sin(x.ang), ny = Math.cos(x.ang);
        const plus = roomAt([x.at[0] + nx * 0.3, x.at[1] + ny * 0.3]), minus = roomAt([x.at[0] - nx * 0.3, x.at[1] - ny * 0.3]);
        const circ = (rm) => rm && ['hall', 'stairs', 'passage', 'outdoor'].indexOf(rm.r.kind) >= 0;
        let sg = 1;
        if (!plus && minus) sg = -1;
        else if (plus && minus && circ(plus) && !circ(minus)) sg = -1;
        // an explicit `into` (a room ID or 'outside') decides the side the leaf swings to
        if (typeof o.into === 'string' && o.into) {
          const is = (rm) => (o.into === 'outside' ? !rm : !!rm && rm.r.id === o.into);
          if (is(plus) && !is(minus)) sg = 1;
          else if (is(minus) && !is(plus)) sg = -1;
        }
        line(-h, sg * t / 2, -h, sg * (t / 2 + w));
        s.push('<path class="hp-sym" d="M ' + n4(-h) + ' ' + n4(sg * (t / 2 + w)) + ' A ' + n4(w) + ' ' + n4(w) + ' 0 0 ' + (sg > 0 ? 0 : 1) + ' ' + n4(h) + ' ' + n4(sg * t / 2) + '"/>');
      } else if (type === 'window') {
        line(-h, -t / 2, h, -t / 2); line(-h, t / 2, h, t / 2); line(-h, 0, h, 0, 'hp-glass');
      }
      // A passage is the gap between its two jambs: a dashed line across it would read as uncertain.
      s.push('<rect class="hp-opening-hit" x="' + n4(-h) + '" y="' + n4(-Math.max(t, 0.3) / 2) + '" width="' + n4(w) + '" height="' + n4(Math.max(t, 0.3)) + '" fill="none" pointer-events="all"/>');
      out.push(head + ' transform="translate(' + n4(x.at[0]) + ' ' + n4(x.at[1]) + ') rotate(' + n4(x.ang * 180 / Math.PI) + ')">' + s.join('') + '</g>');
    });
    out.push('</g>');

    // labels
    if (opts.labels !== false) {
      out.push('<g class="hp-labels">');
      rooms.forEach((x) => {
        const r = x.r;
        const lp = labelPoint(x.p);
        const neutral = opts.hidePrivate && r.private;
        // the room's number (what the house calls it) comes first, also on a private room; a
        // numbered room without a name is just its number, the kind only stands in for both
        const num = typeof r.number === 'string' ? r.number.trim() : '';
        const base = neutral ? (opts.privateLabel || kindLabel(r.kind)) : (r.name || (num ? '' : kindLabel(r.kind)));
        const name = [num, base].filter(Boolean).join(' ');
        let fs = Math.min(0.34, Math.max(0.13, lp.r * 0.42));
        const avail = chordWidth(lp.pt, x.p) * 0.9;
        const showId = opts.labelIds !== false;
        const longest = Math.max(String(name).length, showId ? String(r.id).length * 0.75 : 0);
        if (avail > 0 && longest * 0.56 * fs > avail) fs = Math.max(0.1, avail / (longest * 0.56));
        const fsId = Math.max(0.09, fs * 0.7);
        const cx = n4(lp.pt[0]);
        out.push('<text class="hp-label' + (r.state === 'removed' ? ' hp-label-removed' : '') + '" data-room-id="' + esc(r.id) + '" font-size="' + n4(fs) + '">' +
          '<tspan class="hp-label-name" x="' + cx + '" y="' + n4(showId ? lp.pt[1] - fsId * 0.15 : lp.pt[1] + fs * 0.35) + '">' + esc(name) + '</tspan>' +
          (showId ? '<tspan class="hp-label-id" x="' + cx + '" y="' + n4(lp.pt[1] + fs * 0.85) + '" font-size="' + n4(fsId) + '">' + esc(r.id) + '</tspan>' : '') + '</text>');
      });
      out.push('</g>');
    }

    // markers (for apps that show repairs etc.)
    if ((opts.markers || []).length) {
      out.push('<g class="hp-markers">');
      opts.markers.forEach((mk) => {
        let at = isPoint(mk.at) ? mk.at : null;
        if (!at && mk.room) {
          const x = rooms.find((y) => y.r.id === mk.room);
          if (x) { const lp = labelPoint(x.p); at = [lp.pt[0] + Math.min(lp.r, 0.8) * 0.7, lp.pt[1] - Math.min(lp.r, 0.8) * 0.7]; }
        }
        if (!at) return;
        out.push('<g class="hp-marker hp-marker-' + esc(mk.kind || 'default') + '" data-marker-id="' + esc(mk.id) + '" transform="translate(' + n4(at[0]) + ' ' + n4(at[1]) + ')">' +
          '<circle r="0.22"/>' + (mk.label ? '<text y="0.09" font-size="0.24">' + esc(mk.label) + '</text>' : '') + '</g>');
      });
      out.push('</g>');
    }

    // scale bar
    if (opts.scaleBar !== false) {
      const W = bb.maxX - bb.minX;
      const L = [0.5, 1, 2, 5, 10, 20, 50].filter((c) => c <= Math.max(0.5, W / 3)).pop();
      const segs = { 0.5: 1, 1: 2, 2: 2, 5: 5, 10: 5, 20: 4, 50: 5 }[L];
      const x0 = bb.minX, y0 = bb.maxY + 0.75, sw = L / segs;
      out.push('<g class="hp-scalebar">');
      for (let i = 0; i < segs; i++) {
        out.push('<rect class="' + (i % 2 ? 'hp-scale-light' : 'hp-scale-dark') + '" x="' + n4(x0 + i * sw) + '" y="' + n4(y0) + '" width="' + n4(sw) + '" height="0.12"/>');
      }
      out.push('<text class="hp-scale-text" x="' + n4(x0) + '" y="' + n4(y0 - 0.1) + '" font-size="0.26">0</text>');
      out.push('<text class="hp-scale-text" x="' + n4(x0 + L) + '" y="' + n4(y0 - 0.1) + '" font-size="0.26" text-anchor="middle">' + L + ' m</text>');
      out.push('</g>');
    }
    out.push('</svg>');
    return out.join('');
  }

  /** Same as renderFloorSVG but returns an SVG element for the given document. */
  function renderFloorElement(model, floorId, opts, doc) {
    doc = doc || root.document;
    const parsed = new root.DOMParser().parseFromString(renderFloorSVG(model, floorId, opts), 'image/svg+xml');
    return doc.importNode(parsed.documentElement, true);
  }

  root.HousePlan = {
    SCHEMA, ENUMS, WALL_WIDTHS, OPENING_MAX_DIST, DEFAULT_OPENING_WIDTH, STYLE, ID_RE, FLOOR_ID_RE,
    PlanError, clone, edgeKey, splitEdgeKey, natCmp, geom,
    findFloor, sortedFloors, roomPoints, floorEdges, edgeStyle, nearestEdge, findVertexNear, floorBBox,
    nextVertexId, nextStack, nextOpeningId,
    ops: OPS, CROSS_FLOOR, execute, crossFloorCandidates, applyToFloors,
    validate, parse, serialize, renderFloorSVG, renderFloorElement
  };
})(typeof window !== 'undefined' ? window : globalThis);
