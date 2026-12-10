# Plan editor (house-plan/1)

View and correct floor plans in the `house-plan/1` format (see `SCHEMA.md`). No build step, no network.

## Open
- Double-click a bundled HTML file (see *Bundle*): it shows the embedded building at once.
- Or open `index.html` and use **Open…** / drag and drop. Select the JSON *together with* its underlay
  images; a page opened from `file://` cannot read files next to the JSON by itself.
- **Save** downloads the JSON (stable key order, small diffs). **Export SVG** downloads the current floor.
- `index.html?selftest` runs the tests; `?floor=1` opens a floor, `?removed` shows removed rooms.

## Work
- Click selects a room, wall, vertex or opening; Shift-click adds rooms. Wheel/pinch zooms, dragging pans.
- Side panel: edit properties; tab *Checks* lists validation problems (click to jump), *History* the log.
- Type an optional note into the status bar before a change; it goes into the history entry.
- Undo/redo: Ctrl+Z, Ctrl+Shift+Z (or Ctrl+Y). Esc cancels a tool, Delete removes the selection.

## Operations
- **Merge** (2+ rooms sharing walls): keeps the first selected id and stack; the others are retired.
- **Split**: select one room, tool *Split*, click two points on its outline; the new room gets the next free stack.
- **Mark as removed** / **Restore** keep the record; **Delete geometry** really deletes (ids are retired).
- **Draw room**: click corners (snaps to vertices, walls, 5 cm grid), click the first corner or Enter.
- **Vertices**: drag (5 cm grid); drop onto another vertex to weld; double-click a wall to insert one;
  Delete removes one if all outlines stay valid. Wall type/confidence in the side panel.
- **Door / Window / Passage**: click on a wall; drag to move; edit or delete in the side panel.
- **Apply to other floors…** (status bar, after rename/kind/state/confidence, merge, split, remove,
  restore, vertex move or weld): lists floors with the same stacks / vertex ids, says why others can't take it.
- **Copy floor…** (floor panel): same vertex ids and stacks, new room ids.

## Bundle
`house-plan bundle MODEL.json --editor DIR -o OUT.html` (the Rust CLI) writes one self-contained HTML file:
the lines for `plan-editor.css` and the scripts in `index.html` are inlined, the model is embedded, underlays become data URIs.

## Reuse
`plan-core.js` (global `HousePlan`) has no editor code: `parse`, `serialize`, `validate`, `execute(model, op, args)`,
`applyToFloors`, `renderFloorSVG(model, floorId, opts)` (CSS classes, `--hp-*` variables, `HousePlan.STYLE`, markers).
