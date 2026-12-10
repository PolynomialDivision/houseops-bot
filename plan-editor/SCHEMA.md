# house-plan/1 — building model format

One JSON file describes one building. It is the only source of truth: SVGs and
previews are generated from it and never edited by hand. The format is generic;
nothing in it is specific to a particular house.

## Conventions

- Unit: metres. `x` grows to the right, `y` grows downwards (as in SVG).
- Geometry is traced along **wall centre lines**, so neighbouring rooms share
  their vertices and edges exactly. Wall thickness is a rendering matter.
- IDs are stable and never reused. Renaming changes `name`, never `id`.
- A vertex ID that appears on several floors means "the same spot, one above
  the other". A `stack` that appears on several floors means "the same room
  position, one above the other". Operations across floors rely on both.

## Document

```json
{
  "schema": "house-plan/1",
  "building": { "id": "demo", "name": "Demo House", "variant": "current", "note": "" },
  "sections": [ { "id": "a", "name": "Front house" } ],
  "floors": [ Floor, ... ],
  "retired": [ "1-a04", "v017" ],
  "history": [ { "at": "2026-01-01T12:00:00Z", "op": "merge", "floors": ["1"], "args": {}, "note": "" } ]
}
```

`building.variant` is `historic` (a trace of an old drawing, frozen once checked)
or `current` (the building as it stands, the one that gets edited).
`sections` are optional parts of the building (wings, staircases).
`retired` lists every room, opening and vertex ID that was given up (merged
away, deleted); an ID in it is never handed out again.

## Floor

```json
{
  "id": "1", "name": "1st floor", "level": 1,
  "status": "draft",
  "note": "",
  "underlays": [ { "id": "scan", "image": "underlays/scan.png", "size": [2400, 1700],
                   "transform": [a, b, c, d, e, f], "opacity": 0.4 } ],
  "vertices": { "v001": [0.0, 0.0], "v002": [4.2, 0.0] },
  "rooms": [ Room, ... ],
  "edges": { "v001|v002": { "type": "outer", "confidence": "confirmed" } },
  "openings": [ Opening, ... ]
}
```

- `id`: lower-case letters and digits only (`0`, `1`, `kg`, `dg`), no `-`, so that
  a room ID splits unambiguously at its first `-`.
- `level`: integer for ordering (cellar -1, ground floor 0, …).
- `status`: `draft` | `reviewed` | `confirmed`.
- `underlays[].transform`: affine matrix mapping image pixels to metres,
  `x = a*px + c*py + e`, `y = b*px + d*py + f` (the SVG `matrix(a b c d e f)`).
  `image` is a path relative to the JSON file and must stay inside its directory;
  `size` is the image's width and height in pixels. Coordinates in the file are
  rounded to 3 decimals; `transform` is the exception and keeps full precision.
- `edges` is optional and only holds overrides. Key: the two vertex IDs in
  ascending string order joined by `|`. `type`: `outer` | `bearing` |
  `partition` | `open` (no wall, just a boundary between two areas).
  Without an entry, an edge that belongs to exactly one room is `outer`,
  any other edge is `partition`.

## Room

```json
{
  "id": "1-a03", "stack": "a03", "section": "a", "number": "1.03",
  "name": "Kitchen", "kind": "kitchen",
  "outline": ["v001", "v002", "v007", "v006"],
  "private": false,
  "state": "existing", "confidence": "probable", "source": "historic",
  "note": ""
}
```

- `id` is `<floor id>-<stack>`.
- `number` (optional): what the house calls the room ("1.03", "B12"), free text,
  independent of `id`, `stack` and `name`; labels show it before the name. A
  number used by two rooms of one floor is a warning, not an error. Absent when
  the room has none.
- `kind`: `room` | `kitchen` | `bath` | `hall` | `stairs` | `shop` | `storage` |
  `shaft` | `passage` | `outdoor` | `unknown`.
- `outline`: vertex IDs in order, closed implicitly, no self-intersection.
- `state`: `existing` | `removed` (no longer there; kept for the record) |
  `disputed` (its existence is in doubt).
- `confidence`: `confirmed` | `probable` | `unknown`. Applies to shape and place.
- `source`: `historic` (taken from an old drawing) | `inferred` | `survey`
  (measured or seen on site) | `user` (stated by someone who knows the house).
- `private`: a private room (shown neutrally to other residents).

## Opening

```json
{ "id": "1-o04", "type": "door", "at": [2.1, 3.0], "width": 0.9,
  "confidence": "probable", "note": "" }
```

`type`: `door` | `window` | `passage`. `at` is the centre of the opening; it is
snapped to the nearest edge of the floor when drawn. An opening further than
0.4 m from any edge is an error the editor reports. An opening does not follow
its wall when the wall is moved; it has to be moved along by hand.

`into` (optional, doors): the ID of the room the leaf swings into, or `outside`.
Without it a door is drawn swinging into the room rather than the hall or
staircase, and inwards on an outer wall. An ID that is no room of the floor is
an error.

## History

Every change the editor makes appends one entry: time, operation, the floors it
touched, its arguments and an optional note. It is a record for people, not a
replay log.
