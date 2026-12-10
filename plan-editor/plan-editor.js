/* plan-editor.js: browser editor for house-plan/1 files. Needs plan-core.js. No framework, no network. */
(function () {
  'use strict';
  const H = window.HousePlan;
  const $ = (id) => document.getElementById(id);
  const GRID = 0.05;
  const SNAP_PX = 10;
  const NS = 'http://www.w3.org/2000/svg';
  const MIXED = {};

  /* ---------- strings ---------- */

  const STR = {
    en: {
      'app.title': 'Plan editor', open: 'Open…', save: 'Save', exportSvg: 'Export SVG', undo: 'Undo (Ctrl+Z)', redo: 'Redo (Ctrl+Shift+Z)',
      'tool.select': 'Select', 'tool.draw': 'Draw room', 'tool.split': 'Split', 'tool.door': 'Door', 'tool.window': 'Window', 'tool.passage': 'Passage',
      'view.removed': 'Show removed', 'view.underlay': 'Underlay', 'view.underlayOpacity': 'Underlay opacity', 'view.fit': 'Fit',
      'theme.auto': '◐ Auto', 'theme.light': '☀ Light', 'theme.dark': '☾ Dark',
      'panel.props': 'Properties', 'panel.checks': 'Checks', 'panel.history': 'History',
      'note.placeholder': 'Note for the next change (optional)', drop: 'Drop the JSON file (and underlay images) here',
      'empty.title': 'No plan loaded', 'empty.text': 'Open a house-plan JSON file or drop it here. Select underlay images together with the JSON to see them.',
      'hint.select': 'Click a room, wall, vertex or opening. Shift-click adds rooms. Drag vertices and openings; drag elsewhere to pan, wheel or pinch to zoom.',
      'hint.draw': 'Click to set corners (snaps to vertices, walls and a 5 cm grid). Click the first corner or press Enter to finish, Backspace removes a corner, Esc cancels.',
      'hint.split': 'Click two points on the outline of the selected room. Esc cancels.', 'hint.splitNoRoom': 'Select exactly one room first, then click two points on its outline.',
      'hint.opening': 'Click on a wall to place it. Esc returns to Select.',
      mixed: '— mixed —', none: '—', auto: 'automatic', 'auto.is': 'automatic ({v})', yes: 'yes', ok: 'OK', cancel: 'Cancel', close: 'Close',
      'f.number': 'Number', 'f.numberHelp': 'What the house calls the room (e.g. 1.03); shown before the name.',
      'f.name': 'Name', 'f.kind': 'Kind', 'f.section': 'Section', 'f.private': 'Private', 'f.state': 'State', 'f.confidence': 'Confidence',
      'f.source': 'Source', 'f.note': 'Note', 'f.type': 'Type', 'f.width': 'Width (m)', 'f.status': 'Status', 'f.level': 'Level',
      'f.id': 'ID', 'f.x': 'x (m)', 'f.y': 'y (m)', 'f.variant': 'Variant', 'f.stack': 'Stack', 'f.rooms': 'Rooms', 'f.floors': 'On floors',
      'f.area': 'Area', 'f.building': 'Building', 'f.underlays': 'Underlays',
      'kind.room': 'Room', 'kind.kitchen': 'Kitchen', 'kind.bath': 'Bath', 'kind.hall': 'Hall', 'kind.stairs': 'Stairs', 'kind.shop': 'Shop',
      'kind.storage': 'Storage', 'kind.shaft': 'Shaft', 'kind.passage': 'Passage', 'kind.outdoor': 'Outdoor', 'kind.unknown': 'Unknown',
      'state.existing': 'existing', 'state.removed': 'removed', 'state.disputed': 'disputed',
      'confidence.confirmed': 'confirmed', 'confidence.probable': 'probable', 'confidence.unknown': 'unknown',
      'source.historic': 'historic drawing', 'source.inferred': 'inferred', 'source.survey': 'survey / on site', 'source.user': 'stated by someone',
      'edgeType.outer': 'outer wall', 'edgeType.bearing': 'bearing wall', 'edgeType.partition': 'partition', 'edgeType.open': 'open (no wall)',
      'openingType.door': 'door', 'openingType.window': 'window', 'openingType.passage': 'passage',
      'floorStatus.draft': 'draft', 'floorStatus.reviewed': 'reviewed', 'floorStatus.confirmed': 'confirmed',
      'variant.historic': 'historic', 'variant.current': 'current',
      'h.room': 'Room {id}', 'h.rooms': '{n} rooms selected', 'h.vertex': 'Vertex {id}', 'h.edge': 'Wall {id}', 'h.opening': 'Opening {id}', 'h.floor': 'Floor {id}',
      'a.merge': 'Merge rooms', 'a.split': 'Split room…', 'a.remove': 'Mark as removed', 'a.restore': 'Restore', 'a.deleteGeometry': 'Delete geometry…',
      'a.deleteVertex': 'Delete vertex', 'a.insertVertex': 'Insert vertex in the middle', 'a.deleteOpening': 'Delete opening', 'a.copyFloor': 'Copy floor…',
      'a.applyFloors': 'Apply “{op}” to other floors…',
      'd.deleteGeometry': 'Delete the geometry of {rooms}? Their ids are retired for good. To keep a room on record use “Mark as removed” instead.',
      'd.copyFloor': 'Copy floor {id}', 'd.copyHelp': 'The copy keeps vertex ids and stacks; rooms get new ids <floor>-<stack>.', 'd.newId': 'New floor id (a-z, 0-9)',
      'd.apply': 'Apply “{op}” to other floors', 'd.applyHelp': 'Floors where the same rooms (stacks) or vertex ids exist:', 'd.applyNone': 'No other floor has these rooms or vertices.',
      'd.applied': 'Applied on: {list}', 'd.notApplied': 'Not applied:', 'd.discard': 'Discard unsaved changes?',
      'm.saved': 'Saved {name}', 'm.exported': 'Exported {name}', 'm.loaded': 'Loaded {name}', 'm.undone': 'Undone', 'm.redone': 'Redone',
      'm.imagesMissing': '{n} underlay image(s) not loaded: open them together with the JSON file.', 'm.noRoomHere': 'Click on the outline of the selected room.',
      'm.noChecks': 'No problems found.', 'm.applyDone': 'Applied on {applied}; not applied on {failed}.',
      'op.setRoomProps': 'Room properties', 'op.merge': 'Merge', 'op.split': 'Split', 'op.removeRoom': 'Mark removed', 'op.restoreRoom': 'Restore',
      'op.deleteRoom': 'Delete geometry', 'op.addRoom': 'Add room', 'op.moveVertex': 'Move vertex', 'op.weldVertex': 'Weld vertices',
      'op.insertVertex': 'Insert vertex', 'op.deleteVertex': 'Delete vertex', 'op.setEdge': 'Wall type', 'op.addOpening': 'Add opening',
      'op.moveOpening': 'Move opening', 'op.setOpening': 'Opening properties', 'op.deleteOpening': 'Delete opening',
      'op.setFloorProps': 'Floor properties', 'op.setBuildingProps': 'Building', 'op.copyFloor': 'Copy floor', 'op.import': 'Import',
      'e.floor-not-found': 'Floor {floor} does not exist.', 'e.room-not-found': 'Room {stack} does not exist on floor {floor}.',
      'e.vertex-not-found': 'Vertex {vertex} does not exist on floor {floor}.', 'e.merge-needs-two': 'Select at least two rooms to merge.',
      'e.merge-overlap': 'The rooms overlap ({room}).', 'e.merge-not-adjacent': 'Room {room} shares no wall with the others.',
      'e.merge-pinch': 'The rooms only touch at vertex {vertex}.', 'e.merge-hole': 'The merged area would have a hole or is not one piece.',
      'e.split-point-missing': 'The split point is not on the outline of {room}.', 'e.split-vertex-conflict': 'Vertex {vertex} exists on floor {floor} but somewhere else.',
      'e.split-same-point': 'Both points are the same.', 'e.split-along-edge': 'The line runs along a wall.', 'e.split-outside': 'The line leaves the room {room}.',
      'e.split-degenerate': 'One part would have no area.', 'e.stack-taken': 'Stack {stack} is already used on floor {floor}.',
      'e.room-invalid': 'The outline of {room} is invalid; fix it first.', 'e.self-intersect': 'An outline would cross itself ({room}).',
      'e.too-few-points': 'A room needs at least three corners.', 'e.vertex-occupied': 'Vertex {vertex} is already at that spot.',
      'e.weld-same': 'Cannot weld a vertex with itself.', 'e.weld-collapses': 'Room {room} would collapse.', 'e.weld-pinch': 'Room {room} would touch itself.',
      'e.too-close': 'Too close to an existing vertex.', 'e.edge-not-found': 'Wall {edge} not found.', 'e.vertex-needed': 'Room {room} needs this vertex.',
      'e.opening-far': 'No wall within 0.4 m.', 'e.opening-not-found': 'Opening {opening} not found.', 'e.bad-value': 'Invalid value for {field}: {value}',
      'e.bad-id': 'Invalid id: {id}', 'e.bad-floor-id': 'Invalid floor id “{id}”: lower-case letters and digits only.', 'e.id-retired': 'Id {id} was retired and cannot be used again.', 'e.floor-exists': 'Floor {floor} already exists.', 'e.not-present': 'These rooms or vertices do not exist here.',
      'e.not-json': 'Not a JSON file: {message}', 'e.not-a-model': 'Not a building model.', 'e.schema': 'Not a house-plan/1 file (schema: {value}).',
      'e.no-rooms': 'No room selected.', 'e.unknown-op': 'Unknown operation {op}.', 'e.not-cross-floor': 'This change cannot be repeated on other floors.',
      'v.schema': 'Schema is not house-plan/1 ({value}).', 'v.bad-id': 'Malformed {what} id “{id}”.', 'v.dup-id': 'Duplicate {what} id {id}.',
      'v.bad-value': 'Invalid {field}: {value}', 'v.bad-coords': 'Vertex {vertex} has no valid coordinates.',
      'v.room-id-mismatch': 'Room id {room} should be {expected}.', 'v.dup-stack': 'Stack {stack} used twice ({room}).',
      'v.unknown-section': 'Room {room}: unknown section {section}.', 'v.missing-vertex': 'Room {room} uses unknown vertex {vertex}.',
      'v.outline-open': 'Outline of {room} is not closed (fewer than 3 or repeated vertices).', 'v.self-intersect': 'Outline of {room} crosses itself.',
      'v.overlap': 'Rooms {room} and {other} overlap.', 'v.retired-in-use': 'Id {id} is retired but still in use.', 'v.unused-vertex': 'Vertex {vertex} is not used by any room.',
      'v.edge-unused': 'Wall setting {edge} belongs to no outline.', 'v.opening-far': 'Opening {opening} is {dist} m from the nearest wall (max 0.4).',
      'v.empty-number': 'Room {room} has an empty number.', 'v.dup-number': 'Number {number} is used by {other} and {room}.'
    },
    de: {
      'app.title': 'Planeditor', open: 'Öffnen…', save: 'Speichern', exportSvg: 'SVG exportieren', undo: 'Rückgängig (Strg+Z)', redo: 'Wiederholen (Strg+Umschalt+Z)',
      'tool.select': 'Auswählen', 'tool.draw': 'Raum zeichnen', 'tool.split': 'Teilen', 'tool.door': 'Tür', 'tool.window': 'Fenster', 'tool.passage': 'Durchgang',
      'view.removed': 'Entfernte zeigen', 'view.underlay': 'Unterlage', 'view.underlayOpacity': 'Deckkraft der Unterlage', 'view.fit': 'Einpassen',
      'theme.auto': '◐ Auto', 'theme.light': '☀ Hell', 'theme.dark': '☾ Dunkel',
      'panel.props': 'Eigenschaften', 'panel.checks': 'Prüfung', 'panel.history': 'Verlauf',
      'note.placeholder': 'Notiz zur nächsten Änderung (optional)', drop: 'JSON-Datei (und Unterlagen-Bilder) hier ablegen',
      'empty.title': 'Kein Plan geladen', 'empty.text': 'Öffne eine house-plan-JSON-Datei oder zieh sie hierher. Unterlagen-Bilder zusammen mit der JSON-Datei auswählen, um sie zu sehen.',
      'hint.select': 'Raum, Wand, Punkt oder Öffnung anklicken. Umschalt-Klick fügt Räume hinzu. Punkte und Öffnungen ziehen; sonst ziehen zum Verschieben, Mausrad oder zwei Finger zum Zoomen.',
      'hint.draw': 'Ecken anklicken (rastet an Punkten, Wänden und 5-cm-Raster ein). Erste Ecke anklicken oder Enter beendet, Rücktaste entfernt eine Ecke, Esc bricht ab.',
      'hint.split': 'Zwei Punkte auf dem Umriss des gewählten Raums anklicken. Esc bricht ab.', 'hint.splitNoRoom': 'Erst genau einen Raum auswählen, dann zwei Punkte auf seinem Umriss anklicken.',
      'hint.opening': 'Auf eine Wand klicken, um sie zu setzen. Esc kehrt zu Auswählen zurück.',
      mixed: '— gemischt —', none: '—', auto: 'automatisch', 'auto.is': 'automatisch ({v})', yes: 'ja', ok: 'OK', cancel: 'Abbrechen', close: 'Schließen',
      'f.number': 'Nummer', 'f.numberHelp': 'Wie das Haus den Raum nennt (z. B. 1.03); steht vor dem Namen.',
      'f.name': 'Name', 'f.kind': 'Art', 'f.section': 'Gebäudeteil', 'f.private': 'Privat', 'f.state': 'Zustand', 'f.confidence': 'Sicherheit',
      'f.source': 'Quelle', 'f.note': 'Notiz', 'f.type': 'Typ', 'f.width': 'Breite (m)', 'f.status': 'Status', 'f.level': 'Ebene',
      'f.id': 'ID', 'f.x': 'x (m)', 'f.y': 'y (m)', 'f.variant': 'Variante', 'f.stack': 'Stapel', 'f.rooms': 'Räume', 'f.floors': 'In Geschossen',
      'f.area': 'Fläche', 'f.building': 'Gebäude', 'f.underlays': 'Unterlagen',
      'kind.room': 'Zimmer', 'kind.kitchen': 'Küche', 'kind.bath': 'Bad', 'kind.hall': 'Flur', 'kind.stairs': 'Treppe', 'kind.shop': 'Laden',
      'kind.storage': 'Lager', 'kind.shaft': 'Schacht', 'kind.passage': 'Durchgang', 'kind.outdoor': 'Außen', 'kind.unknown': 'Unbekannt',
      'state.existing': 'vorhanden', 'state.removed': 'entfernt', 'state.disputed': 'strittig',
      'confidence.confirmed': 'bestätigt', 'confidence.probable': 'wahrscheinlich', 'confidence.unknown': 'unbekannt',
      'source.historic': 'alter Plan', 'source.inferred': 'erschlossen', 'source.survey': 'Aufmaß / vor Ort', 'source.user': 'Angabe einer Person',
      'edgeType.outer': 'Außenwand', 'edgeType.bearing': 'tragende Wand', 'edgeType.partition': 'Trennwand', 'edgeType.open': 'offen (keine Wand)',
      'openingType.door': 'Tür', 'openingType.window': 'Fenster', 'openingType.passage': 'Durchgang',
      'floorStatus.draft': 'Entwurf', 'floorStatus.reviewed': 'geprüft', 'floorStatus.confirmed': 'bestätigt',
      'variant.historic': 'historisch', 'variant.current': 'aktuell',
      'h.room': 'Raum {id}', 'h.rooms': '{n} Räume ausgewählt', 'h.vertex': 'Punkt {id}', 'h.edge': 'Wand {id}', 'h.opening': 'Öffnung {id}', 'h.floor': 'Geschoss {id}',
      'a.merge': 'Räume zusammenlegen', 'a.split': 'Raum teilen…', 'a.remove': 'Als entfernt markieren', 'a.restore': 'Wiederherstellen', 'a.deleteGeometry': 'Geometrie löschen…',
      'a.deleteVertex': 'Punkt löschen', 'a.insertVertex': 'Punkt in der Mitte einfügen', 'a.deleteOpening': 'Öffnung löschen', 'a.copyFloor': 'Geschoss kopieren…',
      'a.applyFloors': '„{op}“ auf andere Geschosse übertragen…',
      'd.deleteGeometry': 'Geometrie von {rooms} löschen? Die IDs werden endgültig stillgelegt. Um einen Raum als Nachweis zu behalten, stattdessen „Als entfernt markieren“ nutzen.',
      'd.copyFloor': 'Geschoss {id} kopieren', 'd.copyHelp': 'Die Kopie behält Punkt-IDs und Stapel; Räume bekommen neue IDs <Geschoss>-<Stapel>.', 'd.newId': 'Neue Geschoss-ID (a-z, 0-9)',
      'd.apply': '„{op}“ auf andere Geschosse übertragen', 'd.applyHelp': 'Geschosse, in denen dieselben Räume (Stapel) oder Punkt-IDs vorkommen:', 'd.applyNone': 'Kein anderes Geschoss hat diese Räume oder Punkte.',
      'd.applied': 'Übertragen auf: {list}', 'd.notApplied': 'Nicht übertragen:', 'd.discard': 'Ungespeicherte Änderungen verwerfen?',
      'm.saved': '{name} gespeichert', 'm.exported': '{name} exportiert', 'm.loaded': '{name} geladen', 'm.undone': 'Rückgängig gemacht', 'm.redone': 'Wiederholt',
      'm.imagesMissing': '{n} Unterlagen-Bild(er) nicht geladen: zusammen mit der JSON-Datei öffnen.', 'm.noRoomHere': 'Auf den Umriss des gewählten Raums klicken.',
      'm.noChecks': 'Keine Probleme gefunden.', 'm.applyDone': 'Übertragen auf {applied}; nicht auf {failed}.',
      'op.setRoomProps': 'Raumeigenschaften', 'op.merge': 'Zusammenlegen', 'op.split': 'Teilen', 'op.removeRoom': 'Als entfernt markiert', 'op.restoreRoom': 'Wiederhergestellt',
      'op.deleteRoom': 'Geometrie gelöscht', 'op.addRoom': 'Raum hinzugefügt', 'op.moveVertex': 'Punkt verschoben', 'op.weldVertex': 'Punkte verschweißt',
      'op.insertVertex': 'Punkt eingefügt', 'op.deleteVertex': 'Punkt gelöscht', 'op.setEdge': 'Wandtyp', 'op.addOpening': 'Öffnung hinzugefügt',
      'op.moveOpening': 'Öffnung verschoben', 'op.setOpening': 'Öffnung geändert', 'op.deleteOpening': 'Öffnung gelöscht',
      'op.setFloorProps': 'Geschoss geändert', 'op.setBuildingProps': 'Gebäude geändert', 'op.copyFloor': 'Geschoss kopiert', 'op.import': 'Import',
      'e.floor-not-found': 'Geschoss {floor} gibt es nicht.', 'e.room-not-found': 'Raum {stack} gibt es in Geschoss {floor} nicht.',
      'e.vertex-not-found': 'Punkt {vertex} gibt es in Geschoss {floor} nicht.', 'e.merge-needs-two': 'Zum Zusammenlegen mindestens zwei Räume wählen.',
      'e.merge-overlap': 'Die Räume überlappen ({room}).', 'e.merge-not-adjacent': 'Raum {room} hat keine gemeinsame Wand mit den anderen.',
      'e.merge-pinch': 'Die Räume berühren sich nur in Punkt {vertex}.', 'e.merge-hole': 'Die zusammengelegte Fläche hätte ein Loch oder wäre nicht zusammenhängend.',
      'e.split-point-missing': 'Der Teilungspunkt liegt nicht auf dem Umriss von {room}.', 'e.split-vertex-conflict': 'Punkt {vertex} gibt es in Geschoss {floor}, aber an anderer Stelle.',
      'e.split-same-point': 'Beide Punkte sind gleich.', 'e.split-along-edge': 'Die Linie verläuft entlang einer Wand.', 'e.split-outside': 'Die Linie verlässt den Raum {room}.',
      'e.split-degenerate': 'Ein Teil hätte keine Fläche.', 'e.stack-taken': 'Stapel {stack} ist in Geschoss {floor} schon vergeben.',
      'e.room-invalid': 'Der Umriss von {room} ist ungültig; erst reparieren.', 'e.self-intersect': 'Ein Umriss würde sich selbst schneiden ({room}).',
      'e.too-few-points': 'Ein Raum braucht mindestens drei Ecken.', 'e.vertex-occupied': 'An der Stelle liegt schon Punkt {vertex}.',
      'e.weld-same': 'Ein Punkt kann nicht mit sich selbst verschweißt werden.', 'e.weld-collapses': 'Raum {room} würde zusammenfallen.', 'e.weld-pinch': 'Raum {room} würde sich selbst berühren.',
      'e.too-close': 'Zu nah an einem vorhandenen Punkt.', 'e.edge-not-found': 'Wand {edge} nicht gefunden.', 'e.vertex-needed': 'Raum {room} braucht diesen Punkt.',
      'e.opening-far': 'Keine Wand im Umkreis von 0,4 m.', 'e.opening-not-found': 'Öffnung {opening} nicht gefunden.', 'e.bad-value': 'Ungültiger Wert für {field}: {value}',
      'e.bad-id': 'Ungültige ID: {id}', 'e.bad-floor-id': 'Ungültige Geschoss-ID „{id}“: nur Kleinbuchstaben und Ziffern.', 'e.id-retired': 'ID {id} ist stillgelegt und darf nicht wieder verwendet werden.', 'e.floor-exists': 'Geschoss {floor} gibt es schon.', 'e.not-present': 'Diese Räume oder Punkte gibt es hier nicht.',
      'e.not-json': 'Keine JSON-Datei: {message}', 'e.not-a-model': 'Kein Gebäudemodell.', 'e.schema': 'Keine house-plan/1-Datei (schema: {value}).',
      'e.no-rooms': 'Kein Raum ausgewählt.', 'e.unknown-op': 'Unbekannte Operation {op}.', 'e.not-cross-floor': 'Diese Änderung lässt sich nicht auf andere Geschosse übertragen.',
      'v.schema': 'Schema ist nicht house-plan/1 ({value}).', 'v.bad-id': 'Fehlerhafte {what}-ID „{id}“.', 'v.dup-id': 'Doppelte {what}-ID {id}.',
      'v.bad-value': 'Ungültig: {field} = {value}', 'v.bad-coords': 'Punkt {vertex} hat keine gültigen Koordinaten.',
      'v.room-id-mismatch': 'Raum-ID {room} müsste {expected} lauten.', 'v.dup-stack': 'Stapel {stack} doppelt vergeben ({room}).',
      'v.unknown-section': 'Raum {room}: unbekannter Gebäudeteil {section}.', 'v.missing-vertex': 'Raum {room} nutzt unbekannten Punkt {vertex}.',
      'v.outline-open': 'Umriss von {room} ist nicht geschlossen (weniger als 3 oder doppelte Punkte).', 'v.self-intersect': 'Umriss von {room} schneidet sich selbst.',
      'v.overlap': 'Räume {room} und {other} überlappen.', 'v.retired-in-use': 'ID {id} ist stillgelegt, wird aber noch verwendet.', 'v.unused-vertex': 'Punkt {vertex} gehört zu keinem Raum.',
      'v.edge-unused': 'Wandeinstellung {edge} gehört zu keinem Umriss.', 'v.opening-far': 'Öffnung {opening} ist {dist} m von der nächsten Wand entfernt (max. 0,4).',
      'v.empty-number': 'Raum {room} hat eine leere Nummer.', 'v.dup-number': 'Nummer {number} haben {other} und {room}.'
    }
  };

  const pref = (k, d) => { try { return localStorage.getItem('planEditor.' + k) || d; } catch (e) { return d; } };
  const setPref = (k, v) => { try { localStorage.setItem('planEditor.' + k, v); } catch (e) { /* file:// without storage */ } };
  let lang = pref('lang', (navigator.language || 'en').toLowerCase().indexOf('de') === 0 ? 'de' : 'en');
  if (!STR[lang]) lang = 'en';

  function t(key, params) {
    let s = STR[lang][key];
    if (s === undefined) s = STR.en[key];
    if (s === undefined) return key;
    return s.replace(/\{(\w+)\}/g, (_, k) => (params && params[k] !== undefined && params[k] !== null ? String(params[k]) : ''));
  }
  const errText = (e) => (e && e.code ? t('e.' + e.code, e.params) : String((e && e.message) || e));
  const optLabel = (group, v) => t(group + '.' + v);

  /* ---------- state ---------- */

  const S = {
    model: null, floorId: null, fileName: null, dirty: false,
    undo: [], redo: [], sel: { type: null, ids: [] }, tool: 'select',
    view: [0, 0, 10, 10], showRemoved: false, showUnderlays: true, underlayOpacity: 1,
    images: Object.create(null), theme: pref('theme', 'auto'), tab: 'props',
    draw: [], splitP: null, cursor: null, lastCross: null, gesture: null, pointers: new Map(),
    preview: null, issues: [], svg: null
  };

  /* ---------- DOM helpers ---------- */

  function el(tag, attrs) {
    const n = document.createElement(tag);
    Object.keys(attrs || {}).forEach((k) => {
      const v = attrs[k];
      if (v === undefined || v === null || v === false) return;
      if (k === 'class') n.className = v;
      else if (k === 'text') n.textContent = v;
      else if (k.slice(0, 2) === 'on') n.addEventListener(k.slice(2), v);
      else if (k in n && typeof n[k] !== 'function' && k !== 'list') n[k] = v;
      else n.setAttribute(k, v === true ? '' : v);
    });
    for (let i = 2; i < arguments.length; i++) {
      const c = arguments[i];
      if (c === null || c === undefined || c === false) continue;
      [].concat(c).forEach((x) => { if (x !== null && x !== undefined && x !== false) n.appendChild(typeof x === 'string' ? document.createTextNode(x) : x); });
    }
    return n;
  }
  function svgEl(tag, attrs) {
    const n = document.createElementNS(NS, tag);
    Object.keys(attrs).forEach((k) => n.setAttribute(k, attrs[k]));
    return n;
  }
  let statusTimer = null;
  function status(msg, kind) {
    const s = $('status');
    s.textContent = msg || '';
    s.className = kind || '';
    s.title = msg || '';
    clearTimeout(statusTimer);
    if (msg) statusTimer = setTimeout(() => { s.textContent = ''; s.className = ''; }, kind === 'error' ? 12000 : 6000);
  }

  /* ---------- model helpers ---------- */

  const curFloor = (m) => (m || S.model) && H.findFloor(m || S.model, S.floorId);
  const fmtNum = (n, d) => (Math.round(n * Math.pow(10, d)) / Math.pow(10, d)).toLocaleString(lang, { maximumFractionDigits: d });
  const floorLabel = (f) => (f ? (f.name || f.id) : '');
  const selRooms = () => { const f = curFloor(); return S.sel.type === 'room' && f ? S.sel.ids.map((id) => f.rooms.find((r) => r.id === id)).filter(Boolean) : []; };
  function select(type, ids) { S.sel = { type: ids && ids.length ? type : null, ids: ids || [] }; S.splitP = null; }

  function pruneSelection() {
    const f = curFloor();
    if (!f) { select(null, []); return; }
    const ok = {
      room: (id) => f.rooms.some((r) => r.id === id),
      vertex: (id) => !!f.vertices[id],
      edge: (id) => H.floorEdges(f, true).some((e) => e.key === id),
      opening: (id) => (f.openings || []).some((o) => o.id === id)
    }[S.sel.type];
    select(S.sel.type, ok ? S.sel.ids.filter(ok) : []);
  }

  /* ---------- loading and saving ---------- */

  function loadModel(m, opts) {
    S.model = m;
    S.fileName = (opts && opts.name) || ((m.building && m.building.id) || 'building') + '.json';
    S.undo = []; S.redo = []; S.dirty = false; S.lastCross = null; S.draw = []; S.splitP = null;
    const floors = H.sortedFloors(m);
    const keep = floors.find((f) => f.id === S.floorId);
    const ground = floors.find((f) => f.level >= 0) || floors[0];
    S.floorId = keep ? keep.id : (ground ? ground.id : null);
    select(null, []);
    $('empty').hidden = true;
    fitView();
    render();
    const missing = [];
    m.floors.forEach((f) => (f.underlays || []).forEach((u) => { if (!resolveImage(u.image)) missing.push(u.image); }));
    status(missing.length ? t('m.imagesMissing', { n: missing.length }) : t('m.loaded', { name: S.fileName }), missing.length ? '' : 'good');
  }

  function readFiles(files) {
    files = Array.from(files || []);
    const json = files.find((f) => /\.json$/i.test(f.name) || f.type === 'application/json');
    files.filter((f) => f !== json && /^image\//.test(f.type)).forEach((f) => {
      S.images[f.name] = URL.createObjectURL(f);
    });
    if (!json) { if (S.model) render(); return; }
    if (S.dirty && !window.confirm(t('d.discard'))) return;
    json.text().then((text) => {
      try { loadModel(H.parse(text), { name: json.name }); }
      catch (e) { status(errText(e), 'error'); }
    });
  }

  function resolveImage(path) {
    if (!path) return null;
    const base = String(path).split('/').pop();
    if (S.images[path]) return S.images[path];
    if (S.images[base]) return S.images[base];
    if (/^(data|blob):/i.test(path)) return path;
    return null;
  }

  function download(name, text, type) {
    const a = el('a', { href: URL.createObjectURL(new Blob([text], { type })), download: name });
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 2000);
  }
  function save() {
    if (!S.model) return;
    download(S.fileName, H.serialize(S.model), 'application/json');
    S.dirty = false;
    status(t('m.saved', { name: S.fileName }), 'good');
  }
  function exportSvg() {
    if (!S.model) return;
    const f = curFloor();
    const svg = H.renderFloorSVG(S.model, f.id, {
      embedStyle: true, showRemoved: S.showRemoved, showUnderlays: S.showUnderlays, underlayOpacity: S.underlayOpacity,
      resolveImage: (p) => { const r = resolveImage(p); return r && /^data:/.test(r) ? r : null; },
      kindLabel: (k) => optLabel('kind', k), title: ((S.model.building && S.model.building.name) || '') + ' – ' + floorLabel(f)
    });
    const name = ((S.model.building && S.model.building.id) || 'plan') + '-' + f.id + '.svg';
    download(name, '<?xml version="1.0" encoding="UTF-8"?>\n' + svg + '\n', 'image/svg+xml');
    status(t('m.exported', { name }), 'good');
  }

  /* ---------- operations, undo, redo ---------- */

  function takeNote() {
    const n = $('change-note');
    const v = n.value.trim();
    return v;
  }
  function pushUndo() {
    S.undo.push({ model: S.model, floorId: S.floorId });
    if (S.undo.length > 300) S.undo.shift();
    S.redo = [];
  }
  function commit(op, args) {
    let r;
    try { r = H.execute(S.model, op, args, { note: takeNote() }); }
    catch (e) {
      if (!(e instanceof H.PlanError)) throw e;
      status(errText(e), 'error');
      S.preview = null;
      render();
      return null;
    }
    pushUndo();
    S.model = r.model;
    S.dirty = true;
    $('change-note').value = '';
    S.lastCross = H.CROSS_FLOOR[op] && r.result.portable ? { op, portable: r.result.portable } : null;
    S.preview = null;
    pruneSelection();
    render();
    status(t('op.' + op), 'good');
    return r.result;
  }
  function undo() {
    if (!S.undo.length) return;
    S.redo.push({ model: S.model, floorId: S.floorId });
    const u = S.undo.pop();
    S.model = u.model;
    if (H.findFloor(S.model, u.floorId)) S.floorId = u.floorId;
    else if (!H.findFloor(S.model, S.floorId)) S.floorId = H.sortedFloors(S.model)[0].id;
    S.lastCross = null; S.dirty = true;
    pruneSelection();
    render();
    status(t('m.undone'));
  }
  function redo() {
    if (!S.redo.length) return;
    S.undo.push({ model: S.model, floorId: S.floorId });
    const u = S.redo.pop();
    S.model = u.model;
    if (H.findFloor(S.model, u.floorId)) S.floorId = u.floorId;
    S.lastCross = null; S.dirty = true;
    pruneSelection();
    render();
    status(t('m.redone'));
  }

  function setFloor(id) {
    if (!S.model || !H.findFloor(S.model, id)) return;
    const from = curFloor();
    const to = H.findFloor(S.model, id);
    if (S.sel.type === 'room' && from) {
      const stacks = S.sel.ids.map((rid) => (from.rooms.find((r) => r.id === rid) || {}).stack);
      select('room', to.rooms.filter((r) => stacks.indexOf(r.stack) >= 0).map((r) => r.id));
    } else if (S.sel.type === 'vertex') {
      select('vertex', S.sel.ids.filter((v) => to.vertices[v]));
    } else select(null, []);
    S.floorId = id;
    S.draw = []; S.splitP = null;
    render();
  }

  function setTool(tool) {
    S.tool = tool; S.draw = []; S.splitP = null;
    if (tool === 'split' && selRooms().length !== 1) status(t('hint.splitNoRoom'));
    render();
  }

  /* ---------- view ---------- */

  function canvasRect() { return $('canvas').getBoundingClientRect(); }
  function modelBBox() {
    let bb = null;
    (S.model ? S.model.floors : []).forEach((f) => {
      const b = H.floorBBox(f);
      if (!b) return;
      bb = bb ? { minX: Math.min(bb.minX, b.minX), minY: Math.min(bb.minY, b.minY), maxX: Math.max(bb.maxX, b.maxX), maxY: Math.max(bb.maxY, b.maxY) } : b;
    });
    return bb;
  }
  function fitView() {
    const bb = modelBBox() || { minX: 0, minY: 0, maxX: 10, maxY: 10 };
    let x = bb.minX - 1.2, y = bb.minY - 1.2, w = bb.maxX - bb.minX + 2.4, h = bb.maxY - bb.minY + 3.2;
    const r = canvasRect();
    const aspect = r.width > 0 && r.height > 0 ? r.width / r.height : 1;
    if (w / h < aspect) { const nw = h * aspect; x -= (nw - w) / 2; w = nw; } else { const nh = w / aspect; y -= (nh - h) / 2; h = nh; }
    S.view = [x, y, w, h];
  }
  function keepAspect() {
    const r = canvasRect();
    if (!r.width || !r.height) return;
    const v = S.view, cy = v[1] + v[3] / 2, h = v[2] * r.height / r.width;
    S.view = [v[0], cy - h / 2, v[2], h];
  }
  const pxSize = () => { const r = canvasRect(); return r.width ? S.view[2] / r.width : 0.02; };
  function applyView() {
    if (S.svg) S.svg.setAttribute('viewBox', S.view.join(' '));
    drawOverlay();
  }
  function toModel(cx, cy) {
    const r = canvasRect();
    return [S.view[0] + (cx - r.left) * S.view[2] / r.width, S.view[1] + (cy - r.top) * S.view[3] / r.height];
  }
  function zoomAt(p, factor) {
    const v = S.view;
    const w = Math.min(600, Math.max(0.8, v[2] * factor));
    const f = w / v[2];
    S.view = [p[0] - (p[0] - v[0]) * f, p[1] - (p[1] - v[1]) * f, v[2] * f, v[3] * f];
    applyView();
  }

  /* ---------- rendering ---------- */

  function render() {
    if (S.model && S.issuesFor !== S.model) { S.issues = H.validate(S.model); S.issuesFor = S.model; }
    if (!S.model) S.issues = [];
    applyStaticTexts();
    renderTabs();
    renderPlan();
    renderPanel();
    renderChecks();
    renderHistory();
    updateToolbar();
  }

  function renderTabs() {
    const nav = $('floor-tabs');
    nav.replaceChildren();
    if (!S.model) return;
    const errs = {};
    S.issues.forEach((i) => { if (i.severity === 'error' && i.floor) errs[i.floor] = (errs[i.floor] || 0) + 1; });
    H.sortedFloors(S.model).forEach((f) => {
      nav.appendChild(el('button', {
        type: 'button', class: f.id === S.floorId ? 'active' : '', title: optLabel('floorStatus', f.status || 'draft'),
        onclick: () => setFloor(f.id)
      }, el('span', { class: 'dot ' + (f.status || 'draft') }), floorLabel(f), el('span', { class: 'fid', text: f.id }),
      errs[f.id] ? el('span', { class: 'err', text: '⚠ ' + errs[f.id] }) : null));
    });
  }

  function renderPlan() {
    const c = $('canvas');
    c.className = 'tool-' + S.tool;
    if (!S.model || !curFloor()) { c.replaceChildren(); S.svg = null; $('empty').hidden = !!S.model; return; }
    const m = S.preview || S.model;
    const svg = H.renderFloorSVG(m, S.floorId, {
      viewBox: S.view, showRemoved: S.showRemoved, showUnderlays: S.showUnderlays, underlayOpacity: S.underlayOpacity,
      resolveImage, kindLabel: (k) => optLabel('kind', k),
      selection: { rooms: S.sel.type === 'room' ? S.sel.ids : [], edges: S.sel.type === 'edge' ? S.sel.ids : [], openings: S.sel.type === 'opening' ? S.sel.ids : [] }
    });
    c.innerHTML = svg;
    S.svg = c.firstElementChild;
    drawOverlay();
  }

  function drawOverlay() {
    const svg = S.svg;
    if (!svg) return;
    const old = svg.querySelector('.ed-overlay');
    if (old) old.remove();
    const f = curFloor(S.preview || S.model);
    if (!f) return;
    const k = pxSize();
    const g = svgEl('g', { class: 'ed-overlay' });
    const editing = S.tool === 'select' || S.tool === 'draw' || S.tool === 'split';
    if (editing) {
      H.floorEdges(f, S.showRemoved).forEach((e) => {
        const a = f.vertices[e.a], b = f.vertices[e.b];
        if (!a || !b) return;
        g.appendChild(svgEl('line', { class: 'ed-edge-hit', 'data-edge': e.key, x1: a[0], y1: a[1], x2: b[0], y2: b[1], 'stroke-width': 9 * k }));
      });
      const used = {};
      f.rooms.forEach((r) => { if (r.state !== 'removed' || S.showRemoved) r.outline.forEach((v) => { used[v] = true; }); });
      const selV = S.sel.type === 'vertex' ? S.sel.ids : [];
      Object.keys(f.vertices).forEach((v) => {
        const p = f.vertices[v];
        if (!Array.isArray(p)) return;
        const isSel = selV.indexOf(v) >= 0, target = S.gesture && S.gesture.weld === v;
        if (!used[v] && !isSel) return;
        g.appendChild(svgEl('circle', {
          class: 'ed-vertex' + (isSel ? ' ed-selected' : '') + (target ? ' ed-target' : ''), 'data-vertex': v,
          cx: p[0], cy: p[1], r: (isSel || target ? 6 : 4) * k, 'stroke-width': 1.5 * k
        }));
      });
    }
    if (S.tool === 'draw' && S.draw.length) {
      const ptsList = S.draw.map((d) => d.at).concat(S.cursor ? [S.cursor.at] : []);
      g.appendChild(svgEl('polyline', { class: 'ed-preview', points: ptsList.map((p) => p.join(',')).join(' ') }));
      S.draw.forEach((d) => g.appendChild(svgEl('circle', { class: 'ed-point', cx: d.at[0], cy: d.at[1], r: 3.5 * k })));
    }
    if (S.tool === 'split' && S.splitP) {
      const a = S.splitP.at, b = S.cursor ? S.cursor.at : a;
      g.appendChild(svgEl('line', { class: 'ed-preview', x1: a[0], y1: a[1], x2: b[0], y2: b[1] }));
      g.appendChild(svgEl('circle', { class: 'ed-point', cx: a[0], cy: a[1], r: 4 * k }));
    }
    if (S.cursor && S.tool !== 'select') {
      g.appendChild(svgEl('circle', { class: 'ed-snap', cx: S.cursor.at[0], cy: S.cursor.at[1], r: (S.cursor.vertex ? 8 : 5) * k }));
    }
    svg.appendChild(g);
  }

  function updateToolbar() {
    const has = !!S.model;
    ['btn-save', 'btn-export', 'btn-fit'].forEach((id) => { $(id).disabled = !has; });
    $('btn-undo').disabled = !S.undo.length;
    $('btn-redo').disabled = !S.redo.length;
    document.querySelectorAll('#tools button').forEach((b) => {
      b.classList.toggle('active', b.dataset.tool === S.tool);
      b.disabled = !has;
    });
    const ap = $('btn-apply');
    ap.hidden = !S.lastCross;
    if (S.lastCross) ap.textContent = t('a.applyFloors', { op: t('op.' + S.lastCross.op) });
    $('hint').textContent = !has ? '' : S.tool === 'select' ? t('hint.select') : S.tool === 'draw' ? t('hint.draw')
      : S.tool === 'split' ? (selRooms().length === 1 ? t('hint.split') : t('hint.splitNoRoom')) : t('hint.opening');
    const b = S.model && S.model.building;
    $('building-name').textContent = b && b.name ? b.name : t('app.title');
    document.title = (b && b.name ? b.name + ' – ' : '') + t('app.title');
    const errors = S.issues.filter((i) => i.severity === 'error').length;
    const cc = $('checks-count');
    cc.textContent = has ? String(S.issues.length) : '';
    cc.className = 'badge' + (errors ? ' bad' : '');
  }

  /* ---------- side panel: properties ---------- */

  function field(label, input) { return el('div', { class: 'field' }, el('label', { text: label }), input); }
  function selectBox(options, value, onChange) {
    const s = el('select', { onchange: () => onChange(s.value) });
    if (value === MIXED) s.appendChild(el('option', { value: '', disabled: true, selected: true, text: t('mixed') }));
    options.forEach((o) => {
      const opt = el('option', { value: o[0], text: o[1] });
      if (o[0] === value) opt.selected = true;
      s.appendChild(opt);
    });
    return s;
  }
  function textBox(value, onCommit, multiline) {
    const n = el(multiline ? 'textarea' : 'input', { type: multiline ? undefined : 'text', value: value === MIXED ? '' : (value || ''), placeholder: value === MIXED ? t('mixed') : '' });
    n.addEventListener('change', () => onCommit(n.value));
    return n;
  }
  function numberBox(value, step, onCommit) {
    const n = el('input', { type: 'number', step: String(step), value: String(value) });
    n.addEventListener('change', () => { const v = parseFloat(n.value); if (isFinite(v)) onCommit(v); });
    return n;
  }
  const enumOptions = (name, group) => H.ENUMS[name].map((v) => [v, optLabel(group || name, v)]);
  const common = (list, k, dflt) => {
    const v = list[0][k] === undefined ? dflt : list[0][k];
    return list.every((x) => (x[k] === undefined ? dflt : x[k]) === v) ? v : MIXED;
  };
  const roomArea = (f, r) => { const p = H.roomPoints(f, r); return p ? Math.abs(H.geom.area(p)) : 0; };

  function renderPanel() {
    const box = $('panel-props');
    box.replaceChildren();
    if (!S.model) return;
    const f = curFloor();
    if (S.sel.type === 'room' && S.sel.ids.length) roomPanel(box, f);
    else if (S.sel.type === 'vertex') vertexPanel(box, f, S.sel.ids[0]);
    else if (S.sel.type === 'edge') edgePanel(box, f, S.sel.ids[0]);
    else if (S.sel.type === 'opening') openingPanel(box, f, S.sel.ids[0]);
    else floorPanel(box, f);
  }

  function roomPanel(box, f) {
    const rooms = selRooms();
    if (!rooms.length) { floorPanel(box, f); return; }
    const stacks = rooms.map((r) => r.stack);
    const set = (k, v) => commit('setRoomProps', { floor: f.id, stacks, props: { [k]: v } });
    box.appendChild(el('h3', { text: rooms.length === 1 ? t('h.room', { id: rooms[0].id }) : t('h.rooms', { n: rooms.length }) }));
    const sections = [['', t('none')]].concat((S.model.sections || []).map((s) => [s.id, s.name ? s.name + ' (' + s.id + ')' : s.id]));
    const num = textBox(common(rooms, 'number', ''), (v) => set('number', v));
    num.title = t('f.numberHelp');
    num.setAttribute('aria-label', t('f.number'));
    num.classList.add('room-number');
    box.appendChild(field(t('f.number'), num));
    box.appendChild(field(t('f.name'), textBox(common(rooms, 'name', ''), (v) => set('name', v))));
    box.appendChild(field(t('f.kind'), selectBox(enumOptions('kind'), common(rooms, 'kind', 'room'), (v) => set('kind', v))));
    box.appendChild(field(t('f.section'), selectBox(sections, common(rooms, 'section', ''), (v) => set('section', v))));
    const priv = common(rooms, 'private', false);
    const cb = el('input', { type: 'checkbox', checked: priv === true, onchange: () => set('private', cb.checked) });
    if (priv === MIXED) cb.indeterminate = true;
    box.appendChild(field(t('f.private'), el('span', {}, cb)));
    box.appendChild(field(t('f.state'), selectBox(enumOptions('state'), common(rooms, 'state', 'existing'), (v) => set('state', v))));
    box.appendChild(field(t('f.confidence'), selectBox(enumOptions('confidence'), common(rooms, 'confidence', 'probable'), (v) => set('confidence', v))));
    box.appendChild(field(t('f.source'), selectBox(enumOptions('source'), common(rooms, 'source', 'historic'), (v) => set('source', v))));
    box.appendChild(field(t('f.note'), textBox(common(rooms, 'note', ''), (v) => set('note', v), true)));
    const area = rooms.reduce((s, r) => s + roomArea(f, r), 0);
    box.appendChild(el('p', { class: 'info' }, t('f.stack') + ': ', el('span', { class: 'mono', text: stacks.join(', ') }),
      ' · ' + t('f.area') + ': ' + fmtNum(area, 2) + ' m²'));
    if (rooms.length === 1) {
      const where = H.sortedFloors(S.model).filter((x) => x.rooms.some((r) => r.stack === rooms[0].stack)).map((x) => x.id);
      box.appendChild(el('p', { class: 'info' }, t('f.floors') + ': ', el('span', { class: 'mono', text: where.join(', ') })));
    }
    const allRemoved = rooms.every((r) => r.state === 'removed');
    box.appendChild(el('div', { class: 'actions' },
      rooms.length >= 2 ? el('button', { type: 'button', class: 'primary', text: t('a.merge'), onclick: () => {
        const r = commit('merge', { floor: f.id, stacks });
        if (r) { select('room', [r.roomId]); render(); }
      } }) : null,
      rooms.length === 1 ? el('button', { type: 'button', text: t('a.split'), onclick: () => setTool('split') }) : null,
      allRemoved
        ? el('button', { type: 'button', text: t('a.restore'), onclick: () => commit('restoreRoom', { floor: f.id, stacks }) })
        : el('button', { type: 'button', text: t('a.remove'), onclick: () => commit('removeRoom', { floor: f.id, stacks }) }),
      el('button', { type: 'button', class: 'danger', text: t('a.deleteGeometry'), onclick: () => confirmDialog(
        t('d.deleteGeometry', { rooms: rooms.map((r) => r.id).join(', ') }),
        () => { if (commit('deleteRoom', { floor: f.id, stacks })) { select(null, []); render(); } }) })
    ));
  }

  function vertexPanel(box, f, v) {
    const p = f.vertices[v];
    if (!p) { floorPanel(box, f); return; }
    box.appendChild(el('h3', { text: t('h.vertex', { id: v }) }));
    box.appendChild(field(t('f.x'), numberBox(p[0], GRID, (x) => commit('moveVertex', { floor: f.id, vertex: v, to: [x, p[1]] }))));
    box.appendChild(field(t('f.y'), numberBox(p[1], GRID, (y) => commit('moveVertex', { floor: f.id, vertex: v, to: [p[0], y] }))));
    const rooms = f.rooms.filter((r) => r.outline.indexOf(v) >= 0);
    box.appendChild(field(t('f.rooms'), el('div', { class: 'chips' }, rooms.map((r) => el('button', {
      type: 'button', class: 'chip', text: r.id, onclick: () => { select('room', [r.id]); render(); }
    })))));
    const where = H.sortedFloors(S.model).filter((x) => x.vertices[v]).map((x) => x.id);
    box.appendChild(el('p', { class: 'info' }, t('f.floors') + ': ', el('span', { class: 'mono', text: where.join(', ') })));
    box.appendChild(el('div', { class: 'actions' }, el('button', {
      type: 'button', class: 'danger', text: t('a.deleteVertex'),
      onclick: () => { if (commit('deleteVertex', { floor: f.id, vertex: v })) { select(null, []); render(); } }
    })));
  }

  function edgePanel(box, f, key) {
    const e = H.floorEdges(f, true).find((x) => x.key === key);
    if (!e) { floorPanel(box, f); return; }
    const ov = (f.edges && f.edges[key]) || {};
    const autoType = e.rooms.length === 1 ? 'outer' : e.rooms.length ? 'partition' : 'outer';
    const ab = [e.a, e.b];
    box.appendChild(el('h3', { text: t('h.edge', { id: key }) }));
    box.appendChild(field(t('f.type'), selectBox([['', t('auto.is', { v: optLabel('edgeType', autoType) })]].concat(enumOptions('edgeType')), ov.type || '',
      (v) => commit('setEdge', { floor: f.id, edge: ab, type: v }))));
    box.appendChild(field(t('f.confidence'), selectBox([['', t('auto.is', { v: optLabel('confidence', 'probable') })]].concat(enumOptions('confidence')), ov.confidence || '',
      (v) => commit('setEdge', { floor: f.id, edge: ab, confidence: v }))));
    const len = H.geom.dist(f.vertices[e.a], f.vertices[e.b]);
    box.appendChild(el('p', { class: 'info', text: fmtNum(len, 2) + ' m' }));
    box.appendChild(field(t('f.rooms'), el('div', { class: 'chips' }, e.rooms.concat(e.removedRooms).map((id) => el('button', {
      type: 'button', class: 'chip', text: id, onclick: () => { select('room', [id]); render(); }
    })))));
    box.appendChild(el('div', { class: 'actions' }, el('button', {
      type: 'button', text: t('a.insertVertex'),
      onclick: () => { const r = commit('insertVertex', { floor: f.id, edge: ab }); if (r) { select('vertex', [r.vertexId]); render(); } }
    })));
  }

  function openingPanel(box, f, id) {
    const o = (f.openings || []).find((x) => x.id === id);
    if (!o) { floorPanel(box, f); return; }
    const set = (k, v) => commit('setOpening', { floor: f.id, id, props: { [k]: v } });
    box.appendChild(el('h3', { text: t('h.opening', { id }) }));
    box.appendChild(field(t('f.type'), selectBox(enumOptions('openingType'), o.type, (v) => set('type', v))));
    box.appendChild(field(t('f.width'), numberBox(o.width, 0.05, (v) => set('width', v))));
    box.appendChild(field(t('f.confidence'), selectBox(enumOptions('confidence'), o.confidence || 'probable', (v) => set('confidence', v))));
    box.appendChild(field(t('f.note'), textBox(o.note, (v) => set('note', v), true)));
    box.appendChild(el('p', { class: 'info mono', text: '[' + o.at.join(', ') + ']' }));
    box.appendChild(el('div', { class: 'actions' }, el('button', {
      type: 'button', class: 'danger', text: t('a.deleteOpening'),
      onclick: () => { if (commit('deleteOpening', { floor: f.id, id })) { select(null, []); render(); } }
    })));
  }

  function floorPanel(box, f) {
    if (!f) return;
    const set = (k, v) => commit('setFloorProps', { floor: f.id, props: { [k]: v } });
    box.appendChild(el('h3', { text: t('h.floor', { id: f.id }) }));
    box.appendChild(field(t('f.name'), textBox(f.name, (v) => set('name', v))));
    box.appendChild(field(t('f.level'), numberBox(f.level, 1, (v) => set('level', Math.round(v)))));
    box.appendChild(field(t('f.status'), selectBox(enumOptions('floorStatus'), f.status || 'draft', (v) => set('status', v))));
    box.appendChild(field(t('f.note'), textBox(f.note, (v) => set('note', v), true)));
    const live = f.rooms.filter((r) => r.state !== 'removed');
    box.appendChild(el('p', { class: 'info', text: t('f.rooms') + ': ' + live.length + ' (+' + (f.rooms.length - live.length) + ' ' + optLabel('state', 'removed') + ') · ' +
      t('f.area') + ': ' + fmtNum(live.reduce((s, r) => s + roomArea(f, r), 0), 1) + ' m²' }));
    if ((f.underlays || []).length) {
      box.appendChild(el('p', { class: 'info' }, t('f.underlays') + ': ', f.underlays.map((u) => el('span', {
        class: 'mono', text: (resolveImage(u.image) ? '✓ ' : '✗ ') + (/^data:/.test(u.image) ? (u.id || 'image') + ' (embedded)' : u.image) + ' '
      }))));
    }
    box.appendChild(el('div', { class: 'actions' }, el('button', { type: 'button', text: t('a.copyFloor'), onclick: () => copyFloorDialog(f) })));
    const b = S.model.building || {};
    const setB = (k, v) => commit('setBuildingProps', { props: { [k]: v } });
    box.appendChild(el('h4', { text: t('f.building') }));
    box.appendChild(field(t('f.name'), textBox(b.name, (v) => setB('name', v))));
    box.appendChild(field(t('f.variant'), selectBox(enumOptions('variant'), b.variant || 'current', (v) => setB('variant', v))));
    box.appendChild(field(t('f.note'), textBox(b.note, (v) => setB('note', v), true)));
  }

  /* ---------- side panel: checks and history ---------- */

  function renderChecks() {
    const box = $('panel-checks');
    box.replaceChildren();
    if (!S.model) return;
    if (!S.issues.length) { box.appendChild(el('p', { class: 'ok-text', text: t('m.noChecks') })); return; }
    const order = (i) => (i.floor === S.floorId ? 0 : 1) * 10 + (i.severity === 'error' ? 0 : 1);
    const ul = el('ul', { class: 'issues' });
    S.issues.slice().sort((a, b) => order(a) - order(b)).forEach((i) => {
      ul.appendChild(el('li', { class: i.severity, onclick: () => goToIssue(i) },
        el('span', { class: 'sev', text: i.severity === 'error' ? '!' : '·' }),
        el('span', { class: 'msg', text: t('v.' + i.code, i.params) }),
        el('span', { class: 'where', text: i.floor || '' })));
    });
    box.appendChild(ul);
  }
  function goToIssue(i) {
    if (i.floor && i.floor !== S.floorId) setFloor(i.floor);
    const r = i.refs || {};
    if (r.room) select('room', [r.room].concat(r.other ? [r.other] : []));
    else if (r.vertex) select('vertex', [r.vertex]);
    else if (r.opening) select('opening', [r.opening]);
    else if (r.edge) select('edge', [r.edge]);
    render();
  }

  function renderHistory() {
    const box = $('panel-history');
    box.replaceChildren();
    if (!S.model) return;
    const ul = el('ul', { class: 'history' });
    (S.model.history || []).slice(-300).reverse().forEach((h) => {
      const when = h.at ? new Date(h.at) : null;
      ul.appendChild(el('li', {},
        el('div', { class: 'when', text: (when && !isNaN(when) ? when.toLocaleString(lang) : (h.at || '')) + (h.floors && h.floors.length ? ' · ' + h.floors.join(', ') : '') }),
        el('div', { text: t('op.' + h.op) === 'op.' + h.op ? h.op : t('op.' + h.op) }),
        h.note ? el('div', { class: 'note', text: h.note }) : null));
    });
    box.appendChild(ul);
  }

  /* ---------- dialogs ---------- */

  function dialog(title, body, buttons) {
    const d = $('dialog'), form = $('dialog-form');
    form.replaceChildren(el('h3', { text: title }), body,
      el('div', { class: 'buttons' }, buttons.map((b) => el('button', {
        type: 'button', class: b.primary ? 'primary' : '', text: b.label,
        onclick: () => { if (b.onClick && b.onClick() === false) return; d.close(); }
      }))));
    if (!d.open) d.showModal();
  }
  function confirmDialog(text, onOk) {
    dialog(t('a.deleteGeometry').replace('…', ''), el('p', { text }), [{ label: t('cancel') }, { label: t('ok'), primary: true, onClick: onOk }]);
  }
  function copyFloorDialog(f) {
    const level = Math.max.apply(null, S.model.floors.map((x) => x.level || 0)) + 1;
    let n = Math.max(0, level);
    while (H.findFloor(S.model, String(n))) n++;
    const id = el('input', { type: 'text', value: String(n), pattern: '[a-z0-9]+', autocapitalize: 'off', spellcheck: false });
    id.addEventListener('input', () => { id.value = id.value.toLowerCase().replace(/[^a-z0-9]/g, ''); });
    const name = el('input', { type: 'text', value: '' });
    const lv = el('input', { type: 'number', step: '1', value: String(level) });
    dialog(t('d.copyFloor', { id: f.id }), el('div', {}, el('p', { class: 'why', text: t('d.copyHelp') }),
      field(t('d.newId'), id), field(t('f.name'), name), field(t('f.level'), lv)), [
      { label: t('cancel') },
      { label: t('ok'), primary: true, onClick: () => {
        const r = commit('copyFloor', { from: f.id, id: id.value.trim(), name: name.value.trim(), level: parseInt(lv.value, 10) });
        if (r) setFloor(id.value.trim());
        return !!r || false;
      } }
    ]);
  }
  function applyDialog() {
    const lc = S.lastCross;
    if (!lc) return;
    const opName = t('op.' + lc.op);
    const cands = H.crossFloorCandidates(S.model, lc.op, lc.portable);
    const boxes = [];
    const list = el('div', {}, cands.length ? cands.map((c) => {
      const f = H.findFloor(S.model, c.floor);
      const cb = el('input', { type: 'checkbox', checked: c.ok, disabled: !c.ok });
      boxes.push([cb, c.floor]);
      return el('label', { class: 'row' + (c.ok ? '' : ' off') }, cb, el('span', { text: floorLabel(f) + ' (' + c.floor + ')' }),
        c.ok ? null : el('span', { class: 'why', text: t('e.' + c.code, Object.assign({ floor: c.floor }, c.params)) }));
    }) : el('p', { text: t('d.applyNone') }));
    dialog(t('d.apply', { op: opName }), el('div', {}, el('p', { class: 'why', text: t('d.applyHelp') }), list), [
      { label: t('cancel') },
      { label: t('ok'), primary: true, onClick: () => {
        const ids = boxes.filter((b) => b[0].checked).map((b) => b[1]);
        if (!ids.length) return true;
        const r = H.applyToFloors(S.model, lc.op, lc.portable, ids, { note: takeNote() });
        if (r.applied.length) { pushUndo(); S.model = r.model; S.dirty = true; $('change-note').value = ''; }
        S.lastCross = null;
        render();
        const notApplied = cands.filter((c) => !c.ok).map((c) => ({ floor: c.floor, code: c.code, params: c.params })).concat(r.failed);
        dialog(t('d.apply', { op: opName }), el('div', {},
          el('p', { text: t('d.applied', { list: r.applied.join(', ') || t('none') }) }),
          notApplied.length ? el('p', { text: t('d.notApplied') }) : null,
          notApplied.length ? el('ul', {}, notApplied.map((x) => el('li', {
            text: x.floor + ': ' + t('e.' + x.code, Object.assign({ floor: x.floor }, x.params))
          }))) : null), [{ label: t('close'), primary: true }]);
        status(t('d.applied', { list: r.applied.join(', ') || t('none') }), r.applied.length ? 'good' : 'error');
        return false;
      } }
    ]);
  }

  /* ---------- pointer interaction ---------- */

  function hitTest(cx, cy) {
    const hit = {};
    document.elementsFromPoint(cx, cy).forEach((n) => {
      if (!n.closest || !n.closest('#canvas')) return;
      if (!hit.vertex && n.getAttribute('data-vertex')) hit.vertex = n.getAttribute('data-vertex');
      const o = n.closest('[data-opening-id]');
      if (!hit.opening && o) hit.opening = o.getAttribute('data-opening-id');
      if (!hit.edge && n.classList.contains('ed-edge-hit')) hit.edge = n.getAttribute('data-edge');
      const r = n.closest('[data-room-id]');
      if (!hit.room && r && r.classList.contains('hp-room')) hit.room = r.getAttribute('data-room-id');
    });
    return hit;
  }

  function snapPoint(cx, cy, opts) {
    opts = opts || {};
    const f = curFloor(), p = toModel(cx, cy), k = pxSize();
    let best = null, bd = SNAP_PX * k;
    const verts = opts.vertices || Object.keys(f.vertices);
    verts.forEach((v) => {
      if (v === opts.except || !f.vertices[v]) return;
      const d = H.geom.dist(f.vertices[v], p);
      if (d <= bd) { bd = d; best = v; }
    });
    if (best) return { vertex: best, at: f.vertices[best].slice() };
    let ne = null;
    if (opts.edges) {
      opts.edges.forEach((ab) => {
        const pr = H.geom.project(p, f.vertices[ab[0]], f.vertices[ab[1]]);
        if (!ne || pr.d < ne.d) ne = { a: ab[0], b: ab[1], d: pr.d, pt: pr.pt };
      });
    } else ne = H.nearestEdge(f, p, false);
    if (ne && ne.d < (opts.edgePx != null ? opts.edgePx : 8) * k) {
      const a = f.vertices[ne.a], b = f.vertices[ne.b];
      const g = H.geom.project(H.geom.snapGrid(p, GRID), a, b);
      const at = g.d < 1e-6 && g.t > 0 && g.t < 1 ? g.pt : ne.pt;
      return { edge: [ne.a, ne.b], at: [Math.round(at[0] * 1000) / 1000, Math.round(at[1] * 1000) / 1000] };
    }
    if (opts.mustHit) return null;
    return { at: H.geom.snapGrid(p, GRID) };
  }

  function onPointerDown(e) {
    if (!S.model || !S.svg) return;
    try { $('canvas').setPointerCapture(e.pointerId); } catch (err) { /* synthetic or already released pointer */ }
    S.pointers.set(e.pointerId, [e.clientX, e.clientY]);
    if (S.pointers.size === 2) {
      const ps = Array.from(S.pointers.values());
      const mid = [(ps[0][0] + ps[1][0]) / 2, (ps[0][1] + ps[1][1]) / 2];
      S.gesture = { type: 'pinch', d0: Math.hypot(ps[0][0] - ps[1][0], ps[0][1] - ps[1][1]) || 1, view0: S.view.slice(), anchor: toModel(mid[0], mid[1]) };
      S.preview = null;
      return;
    }
    if (S.pointers.size > 2) return;
    S.gesture = {
      type: 'press', x0: e.clientX, y0: e.clientY, view0: S.view.slice(), hit: hitTest(e.clientX, e.clientY),
      moved: false, mouse: e.pointerType === 'mouse', button: e.button, shift: e.shiftKey
    };
  }

  function onPointerMove(e) {
    if (S.pointers.has(e.pointerId)) S.pointers.set(e.pointerId, [e.clientX, e.clientY]);
    const g = S.gesture;
    if (!g) { hover(e); return; }
    if (g.type === 'pinch') {
      const ps = Array.from(S.pointers.values());
      if (ps.length < 2) return;
      const d = Math.hypot(ps[0][0] - ps[1][0], ps[0][1] - ps[1][1]) || 1;
      const mid = [(ps[0][0] + ps[1][0]) / 2, (ps[0][1] + ps[1][1]) / 2];
      const r = canvasRect();
      const w = Math.min(600, Math.max(0.8, g.view0[2] * g.d0 / d)), h = w * g.view0[3] / g.view0[2];
      S.view = [g.anchor[0] - (mid[0] - r.left) / r.width * w, g.anchor[1] - (mid[1] - r.top) / r.height * h, w, h];
      applyView();
      return;
    }
    const dx = e.clientX - g.x0, dy = e.clientY - g.y0;
    if (!g.moved) {
      if (Math.hypot(dx, dy) < 4) return;
      g.moved = true;
      const canEdit = S.tool === 'select' && g.mouse && g.button === 0 && !g.shift;
      g.kind = canEdit && g.hit.vertex ? 'vertex' : canEdit && g.hit.opening ? 'opening' : 'pan';
      if (g.kind === 'vertex') select('vertex', [g.hit.vertex]);
      if (g.kind === 'opening') select('opening', [g.hit.opening]);
    }
    if (g.kind === 'pan') {
      const k = g.view0[2] / canvasRect().width;
      S.view = [g.view0[0] - dx * k, g.view0[1] - dy * k, g.view0[2], g.view0[3]];
      applyView();
    } else if (g.kind === 'vertex') {
      const f = curFloor();
      const sp = snapPoint(e.clientX, e.clientY, { except: g.hit.vertex, edgePx: 0 });
      g.weld = sp.vertex || null;
      g.to = sp.at;
      const m = H.clone(S.model);
      H.findFloor(m, f.id).vertices[g.hit.vertex] = sp.at;
      S.preview = m;
      renderPlan();
    } else if (g.kind === 'opening') {
      const f = curFloor(), p = toModel(e.clientX, e.clientY);
      const ne = H.nearestEdge(f, p, false);
      g.to = ne && ne.d <= H.OPENING_MAX_DIST ? ne.pt : p;
      const m = H.clone(S.model);
      const o = H.findFloor(m, f.id).openings.find((x) => x.id === g.hit.opening);
      if (o) o.at = g.to;
      S.preview = m;
      renderPlan();
    }
  }

  function onPointerUp(e) {
    S.pointers.delete(e.pointerId);
    const g = S.gesture;
    if (!g) return;
    if (g.type === 'pinch') { if (S.pointers.size === 0) S.gesture = null; return; }
    S.gesture = null;
    if (e.type === 'pointercancel') { S.preview = null; renderPlan(); return; }
    if (!g.moved) { click(g, e); return; }
    const f = curFloor();
    if (g.kind === 'vertex' && g.to) {
      if (g.weld) {
        if (commit('weldVertex', { floor: f.id, from: g.hit.vertex, into: g.weld })) { select('vertex', [g.weld]); render(); }
      } else commit('moveVertex', { floor: f.id, vertex: g.hit.vertex, to: g.to });
    } else if (g.kind === 'opening' && g.to) {
      commit('moveOpening', { floor: f.id, id: g.hit.opening, at: g.to });
    }
  }

  function hover(e) {
    if (!S.model || !S.svg || S.tool === 'select') return;
    S.cursor = S.tool === 'split' ? splitSnap(e.clientX, e.clientY) || { at: toModel(e.clientX, e.clientY) } : snapPoint(e.clientX, e.clientY);
    drawOverlay();
  }

  function splitSnap(cx, cy) {
    const rooms = selRooms();
    if (rooms.length !== 1) return null;
    const o = rooms[0].outline;
    return snapPoint(cx, cy, { vertices: o, edges: o.map((v, i) => [v, o[(i + 1) % o.length]]), edgePx: 14, mustHit: true });
  }

  function click(g, e) {
    const f = curFloor(), hit = g.hit;
    if (S.tool === 'select') {
      if (hit.vertex) select('vertex', [hit.vertex]);
      else if (hit.opening) select('opening', [hit.opening]);
      else if (hit.edge && !g.shift) select('edge', [hit.edge]);
      else if (hit.room) {
        if (g.shift && S.sel.type === 'room') {
          const ids = S.sel.ids.slice(), i = ids.indexOf(hit.room);
          if (i >= 0) ids.splice(i, 1); else ids.push(hit.room);
          select('room', ids);
        } else select('room', [hit.room]);
      } else select(null, []);
      render();
      return;
    }
    if (S.tool === 'draw') {
      const sp = snapPoint(e.clientX, e.clientY);
      const first = S.draw[0];
      if (first && S.draw.length >= 3 && (sp.vertex ? sp.vertex === first.vertex : H.geom.dist(sp.at, first.at) < SNAP_PX * pxSize())) { finishDraw(); return; }
      const last = S.draw[S.draw.length - 1];
      if (!last || H.geom.dist(last.at, sp.at) > 1e-6) S.draw.push(sp);
      drawOverlay();
      return;
    }
    if (S.tool === 'split') {
      const rooms = selRooms();
      if (rooms.length !== 1) { if (hit.room) { select('room', [hit.room]); render(); } else status(t('hint.splitNoRoom')); return; }
      const sp = splitSnap(e.clientX, e.clientY);
      if (!sp) { status(t('m.noRoomHere')); return; }
      if (!S.splitP) { S.splitP = sp; drawOverlay(); return; }
      const p = S.splitP;
      S.splitP = null;
      const r = commit('split', { floor: f.id, stack: rooms[0].stack, p, q: sp });
      if (r) { S.tool = 'select'; select('room', [rooms[0].id, r.roomId]); render(); }
      return;
    }
    if (S.tool === 'door' || S.tool === 'window' || S.tool === 'passage') {
      const r = commit('addOpening', { floor: f.id, type: S.tool, at: toModel(e.clientX, e.clientY) });
      if (r) { select('opening', [r.openingId]); render(); }
    }
  }

  function finishDraw() {
    if (S.draw.length < 3) return;
    const f = curFloor();
    const near = selRooms()[0];
    const section = (near && near.section) || ((S.model.sections || [])[0] || {}).id;
    const pts = S.draw.map((d) => (d.vertex ? { vertex: d.vertex } : d.edge ? { edge: d.edge, at: d.at } : { at: d.at }));
    S.draw = [];
    const r = commit('addRoom', { floor: f.id, points: pts, section, kind: 'room' });
    if (r) { S.tool = 'select'; select('room', [r.roomId]); render(); }
  }

  function onDblClick(e) {
    if (!S.model || S.tool !== 'select') return;
    const hit = hitTest(e.clientX, e.clientY);
    if (hit.edge && !hit.vertex) {
      const ab = H.splitEdgeKey(hit.edge);
      const p = toModel(e.clientX, e.clientY);
      const r = commit('insertVertex', { floor: S.floorId, edge: ab, at: H.geom.snapGrid(p, GRID) });
      if (r) { select('vertex', [r.vertexId]); render(); }
    }
  }

  function onKey(e) {
    const tag = (e.target && e.target.tagName) || '';
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); save(); return; }
    if (/INPUT|TEXTAREA|SELECT/.test(tag) || $('dialog').open) return;
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') { e.preventDefault(); if (e.shiftKey) redo(); else undo(); return; }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'y') { e.preventDefault(); redo(); return; }
    if (!S.model) return;
    if (e.key === 'Escape') {
      if (S.tool !== 'select') setTool('select'); else { select(null, []); render(); }
    } else if (e.key === 'Enter' && S.tool === 'draw') finishDraw();
    else if (e.key === 'Backspace' && S.tool === 'draw') { e.preventDefault(); S.draw.pop(); drawOverlay(); }
    else if (e.key === 'Delete' || e.key === 'Backspace') {
      const f = curFloor();
      if (S.sel.type === 'vertex') { if (commit('deleteVertex', { floor: f.id, vertex: S.sel.ids[0] })) { select(null, []); render(); } }
      else if (S.sel.type === 'opening') { if (commit('deleteOpening', { floor: f.id, id: S.sel.ids[0] })) { select(null, []); render(); } }
      else if (S.sel.type === 'room') commit('removeRoom', { floor: f.id, stacks: selRooms().map((r) => r.stack) });
    }
  }

  /* ---------- static texts, theme, wiring ---------- */

  function applyStaticTexts() {
    document.documentElement.lang = lang;
    document.querySelectorAll('[data-i18n]').forEach((n) => { n.textContent = t(n.getAttribute('data-i18n')); });
    document.querySelectorAll('[data-i18n-title]').forEach((n) => { n.title = t(n.getAttribute('data-i18n-title')); });
    document.querySelectorAll('[data-i18n-ph]').forEach((n) => { n.placeholder = t(n.getAttribute('data-i18n-ph')); });
    $('btn-theme').textContent = t('theme.' + S.theme);
    $('sel-lang').value = lang;
  }
  function applyTheme() {
    if (S.theme === 'auto') delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = S.theme;
  }
  function installCoreStyle() {
    try {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync(H.STYLE);
      document.adoptedStyleSheets = document.adoptedStyleSheets.concat([sheet]);
    } catch (e) {
      const st = document.createElement('style');
      st.textContent = H.STYLE;
      document.head.appendChild(st);
    }
  }

  function wire() {
    const fi = $('file-input');
    const openPicker = () => fi.click();
    $('btn-open').addEventListener('click', openPicker);
    $('btn-open2').addEventListener('click', openPicker);
    fi.addEventListener('change', () => { readFiles(fi.files); fi.value = ''; });
    $('btn-save').addEventListener('click', save);
    $('btn-export').addEventListener('click', exportSvg);
    $('btn-undo').addEventListener('click', undo);
    $('btn-redo').addEventListener('click', redo);
    $('btn-fit').addEventListener('click', () => { fitView(); applyView(); });
    $('btn-apply').addEventListener('click', applyDialog);
    document.querySelectorAll('#tools button').forEach((b) => b.addEventListener('click', () => setTool(b.dataset.tool)));
    $('chk-removed').addEventListener('change', (e) => { S.showRemoved = e.target.checked; render(); });
    $('chk-underlay').addEventListener('change', (e) => { S.showUnderlays = e.target.checked; renderPlan(); });
    $('rng-underlay').addEventListener('input', (e) => { S.underlayOpacity = parseFloat(e.target.value); renderPlan(); });
    $('btn-theme').addEventListener('click', () => {
      S.theme = { auto: 'light', light: 'dark', dark: 'auto' }[S.theme] || 'auto';
      setPref('theme', S.theme); applyTheme(); applyStaticTexts();
    });
    $('sel-lang').addEventListener('change', (e) => { lang = e.target.value; setPref('lang', lang); render(); });
    document.querySelectorAll('#panel .tabs button').forEach((b) => b.addEventListener('click', () => {
      S.tab = b.dataset.tab;
      document.querySelectorAll('#panel .tabs button').forEach((x) => x.classList.toggle('active', x === b));
      ['props', 'checks', 'history'].forEach((k) => { $('panel-' + k).hidden = k !== S.tab; });
    }));
    const c = $('canvas');
    c.addEventListener('pointerdown', onPointerDown);
    c.addEventListener('pointermove', onPointerMove);
    c.addEventListener('pointerup', onPointerUp);
    c.addEventListener('pointercancel', onPointerUp);
    c.addEventListener('pointerleave', () => { if (!S.gesture && S.cursor) { S.cursor = null; drawOverlay(); } });
    c.addEventListener('dblclick', onDblClick);
    c.addEventListener('wheel', (e) => {
      if (!S.model) return;
      e.preventDefault();
      zoomAt(toModel(e.clientX, e.clientY), Math.exp(e.deltaY * (e.deltaMode === 1 ? 0.05 : 0.0015)));
    }, { passive: false });
    document.addEventListener('keydown', onKey);
    let dragDepth = 0;
    window.addEventListener('dragenter', (e) => { e.preventDefault(); dragDepth++; $('drop-overlay').hidden = false; });
    window.addEventListener('dragleave', () => { dragDepth = Math.max(0, dragDepth - 1); if (!dragDepth) $('drop-overlay').hidden = true; });
    window.addEventListener('dragover', (e) => e.preventDefault());
    window.addEventListener('drop', (e) => {
      e.preventDefault(); dragDepth = 0; $('drop-overlay').hidden = true;
      if (e.dataTransfer && e.dataTransfer.files.length) readFiles(e.dataTransfer.files);
    });
    window.addEventListener('beforeunload', (e) => { if (S.dirty) { e.preventDefault(); e.returnValue = ''; } });
    if (window.ResizeObserver) new ResizeObserver(() => { keepAspect(); applyView(); }).observe(c);
  }

  function boot() {
    installCoreStyle();
    applyTheme();
    wire();
    const emb = $('embedded-model');
    if (emb && emb.textContent.trim()) {
      try {
        loadModel(H.parse(emb.textContent), { name: emb.getAttribute('data-file-name') || undefined });
        const q = new URLSearchParams(location.search);
        if (q.get('floor')) setFloor(q.get('floor'));
        if (q.has('removed')) { S.showRemoved = $('chk-removed').checked = true; render(); }
        return;
      }
      catch (e) { status(errText(e), 'error'); }
    }
    $('empty').hidden = false;
    render();
  }

  window.PlanEditor = {
    load: (m, opts) => loadModel(H.parse(m), opts),
    commit, undo, redo, setFloor, setTool, fit: () => { fitView(); applyView(); },
    toScreen: (p) => { const r = canvasRect(); return [r.left + (p[0] - S.view[0]) * r.width / S.view[2], r.top + (p[1] - S.view[1]) * r.height / S.view[3]]; },
    model: () => S.model, floorId: () => S.floorId, selection: () => S.sel,
    select: (type, ids) => { select(type, ids); render(); }
  };
  boot();
})();
