# houseops-bot: the website's API

Everything the page (`assets/`) does goes through this JSON API; nothing else writes. It is
served by the bot itself (`[web] bind_addr`) behind the house's reverse proxy.

## Who may ask

**Through the proxy only.** The proxy signs people in (forward auth) and passes on:

| header | |
|---|---|
| `X-HouseOps-Proxy-Secret` | the shared secret; the bot compares it with `HOUSEOPS_PROXY_SECRET` in constant time (at least 32 characters) |
| `X-House-Uid` | the login's stable id |
| `X-House-User` | the login name (the localpart of the house account) |
| `X-House-Groups` | the login's groups, comma-separated |
| `X-House-Name` | the display name (optional) |
| `X-House-Email` | (optional) |

The proxy must strip these headers from what the browser sends.

| answer | when |
|---|---|
| `403` | no secret, or a wrong one (not through the proxy) |
| `401` | through the proxy, but nobody signed in |
| `403` | signed in, in none of `[web] allowed_groups` |

Members of `[web] admin_groups` are the website's **admins**. Every route below, the page
`/` and the QR links included, needs a login; only the static assets do not: the page's
scripts and styles under `/s/<version>/<path>` (`js/app.js`, `css/base.css`, `plan-core.js`,
…; `<version>` is a hash of their contents that the page links, any value is served, an
unknown path is `404`), `/icon.svg` and `/manifest.webmanifest`.

**Who someone is in the house.** Their entry in the house directory (`[directory]`, by
`X-House-Uid`, when it is active and has the same login) gives their Matrix account; without
a directory, `@<login>:<the bot's homeserver>`. Without an account they can look, not
change. The history and the cards name the same person on the website and in Matrix.

**Writes** (`POST`, `PATCH`, `DELETE`) also need `X-HouseOps: 1` (a form on another site
cannot send it) and an account; otherwise `403`.

**Language.** `?lang=de|en|uk`, the house-wide `house_lang` cookie, `Accept-Language`, else
German. It sets `<html lang>` and `GET /api/me`'s `lang`, and what a browser reads that gets
no page (`/` and the QR links refused); the API's own texts are English.

## Answers

* JSON (`application/json`), with `Cache-Control: no-store` and a policy of
  `default-src 'none'; frame-ancestors 'none'`.
* Errors are `{"error": "<a sentence for people>"}`, in English (for `/` and the QR links just
  the sentence, in the visitor's language). What people can meet also has a `"code"` that
  never changes (`"no_item"`, `"too_large"`, …): the page says those in its language
  (`err.<code>` in `assets/js/strings.js`). A place several rooms fit also has
  `"candidates": ["1.01 Kitchen · 1st floor", …]`.
  * `400`: a bad request (an unknown field, a bad value, a place the building does not have,
    a point outside its room).
  * `403`: see above.
  * `404`: nothing there.
  * `413`: too large.
  * `500`: the bot's fault (logged).
* Times are RFC 3339 UTC (`"2026-12-10T09:30:00Z"`); days are `"YYYY-MM-DD"` in the
  house's time zone.
* `PATCH`: a field left out stays; `null` clears it (where it can be empty).
* Every write moves `version`.

### Places

A place is three flat fields on items and devices:

| field | |
|---|---|
| `place` | a floor's or room's ID in the building model |
| `point` | `[x, y]` in metres on that floor; with a room, it must lie in it |
| `place_text` | words, for a house without a model or an outdoor spot |

`place_label` is the place in words: `"1.01 Kitchen · 1st floor"`. A private room is
`"1.02 Private room · 1st floor"` for anyone but admins; a room no longer in the model is
`"place unknown"`.

Removed rooms are no places.

## The page and links

| | |
|---|---|
| `GET /` | the page (`text/html`, a strict Content-Security-Policy: scripts and styles only from the site) |
| `GET /q/r/<room>` | `303` to `/#/report?place=<room>`, the report form for that room (the QR code's link); `404` for a room no longer in the building |
| `GET /q/d/<device>` | `303` to `/#/report?device=<device>`; `404` for a retired device |

Item links in Matrix are `<public_url>/#/item/<id>`.

## Who, what there is

### `GET /api/me`

The visitor and what the page needs once:

```json
{
  "name": "Robin", "login": "robin", "account": "@robin:example.org",
  "admin": true, "can_write": true, "groups": ["residents", "house-admins"],
  "lang": "en", "preview": false,
  "house": {
    "name": "Our House", "building": true, "directory": true,
    "public_url": "https://house.example.org",
    "locations": ["Kitchen", "…"],
    "kinds": [{"key": "damage", "label": "Damage", "label_de": "Schaden", "label_uk": "Пошкодження", "emoji": "💥"}, …],
    "default_kind": "task"
  },
  "statuses": [{"key": "open", "label": "Open"}, …],
  "priorities": [{"key": "low", "label": "Low"}, …],
  "device_states": [{"key": "ok", "label": "OK"}, …],
  "today": "2026-12-10",
  "version": 42
}
```

`today` is the house's date (its time zone): what "due today" and "overdue" count from.

| field | values |
|---|---|
| statuses | `open`, `in_progress`, `done` (finished), `closed` (closed without doing it) |
| priorities | `low`, `normal`, `high`, `urgent` |
| device states | `ok`, `faulty`, `out_of_service` |

### `GET /api/version`

Returns `{"version": 42}`. The number moves with every change, from the website or Matrix.
Poll it and reload when it moves.

### `GET /api/building`

Returns `{"name": "…", "model": {…}}`: the building model (`house-plan/1`, see
`plan-editor/SCHEMA.md`) for the floor plans, drawn with `plan-core.js`.

Left out of the model:
* notes, history, retired IDs and underlays;
* removed rooms;
* for anyone but admins, the names of private rooms.

Every room reads as existing. Without a building model the answer is `404`.

### `GET /api/places`

The building's floors and rooms, without removed rooms:

```json
{"floors": [{"id": "1", "name": "1st floor", "level": 1}],
 "rooms": [{"id": "1-a05", "floor": "1", "number": "1.05", "name": "Kitchen", "kind": "kitchen",
            "private": false, "label": "1.05 Kitchen · 1st floor",
            "qr_url": "https://house.example.org/q/r/1-a05"}]}
```

Without a model both lists are empty. A private room's `name` is `""` for anyone but admins.

### `GET /api/people`

Returns `{"people": [{"id": "@sam:example.org", "name": "Sam", "groups": ["caretakers"]}]}`:
who can be given an item. That is the directory's active people with a Matrix account, else
the people the bot has seen in the house room.

### `GET /api/groups`

Returns `{"groups": ["caretakers", "garden", …]}`: the directory's working groups (empty
without a directory).

## Items

An item:

```json
{
  "id": 12, "kind": "repair", "title": "Kitchen tap drips", "description": "",
  "status": "in_progress", "priority": "high", "due": "2026-12-12",
  "place": "1-a05", "point": [3.2, 1.1], "place_text": null,
  "device_id": null, "plan_id": null,
  "reporter": "@kim:example.org", "assignee": "@sam:example.org", "group": null,
  "created_at": "…", "updated_at": "…", "closed_at": null, "closed_by": null,
  "photos": 1, "comments": 2,
  "place_label": "1.05 Kitchen · 1st floor", "reporter_name": "Kim",
  "assignee_name": "Sam", "closed_by_name": null, "device_name": null,
  "url": "https://house.example.org/#/item/12"
}
```

`group` is a working group that has the item. `plan_id` is the maintenance plan that raised
it.

### `GET /api/items`

Returns `{"items": [item, …], "version": 42}`, newest first. Query parameters:

| parameter | |
|---|---|
| `status` | `open` (default: open and in progress), `closed` (done and closed), `all` |
| `place` | a floor's or room's ID; a floor includes its rooms |
| `device` | a device's ID |
| `kind` | a kind's key |
| `assignee` | `me`, or a Matrix ID |
| `limit` | default 500, at most 2000 |

### `POST /api/items`

Report an item. Send either the fields:

```json
{"title": "Water under the sink", "kind": "damage", "priority": "urgent",
 "description": "", "place": "1-a05", "point": [1.0, 2.5], "place_text": null,
 "device_id": null, "due": "2026-12-12"}
```

or `{"text": "Water under the sink #kitchen #damage !urgent"}`, read like `!task`. Fields
sent beside `text` win.

* Only `title` (or `text`) is needed.
* `kind` defaults to `[house] default_kind`, `priority` to `normal`.
* A `#place` several rooms fit gives `400` with `candidates`.

Answers `201` with the item.

Who gets it: when there is a responsibility for the item's device, room, floor or kind (the
most specific wins), the item is assigned or the responsible person is told, as that
responsibility says. People given an item hear of it in their private chat with the bot.
The card is posted in the house room.

### `GET /api/items/<id>`

```json
{"item": item,
 "photos": [{"id": "…", "item_id": 12, "file_name": "tap.jpg", "mime": "image/jpeg",
             "size": 123456, "added_by": "@kim:example.org", "added_at": "…",
             "url": "/api/photos/…", "added_by_name": "Kim"}],
 "events": [event, …],
 "device": device | null,
 "plan": plan | null}
```

`events` is the item's history, oldest first. A deleted item is `404`.

### `PATCH /api/items/<id>`

Change any of these fields:

| field | `null` clears |
|---|---|
| `title`, `description`, `kind`, `priority`, `status` | no |
| `due`, `place`, `point`, `place_text`, `device_id`, `assignee`, `group` | yes |

The place fields are set together: what is not sent is cleared.

Answers with the item. Each change is one history event.

Side effects:
* An assignee on an open item starts it (`in_progress`).
* Clearing the assignee of an item in progress reopens it.
* `done` or `closed` on a maintenance plan's item finishes that round of the plan (see
  Plans).
* A new assignee or group is told privately.
* The card is edited in place, quietly.

### `DELETE /api/items/<id>` (admins)

Answers `204`. The item and its photos disappear. A "deleted" event stays in the journals,
and the card says it was removed. To close without doing the work, use `status: "closed"`.

### `POST /api/items/<id>/action`

`{"action": "take" | "release" | "start" | "done" | "close" | "reopen"}`: the buttons.

| action | |
|---|---|
| `take` | assign it to me |
| `release` | give it back |
| `start` | in progress, mine when nobody has it |

Answers with the item.

### `POST /api/items/<id>/comments`

`{"text": "…"}`, at most 10,000 bytes. Answers `201` with the comment's event. The card
counts comments; no message goes to the room.

### `POST /api/items/<id>/photos`

Multipart form data with the field `file`. Allowed types: JPEG, PNG, WebP, GIF or HEIC, at
most 20 MB. Answers `201` with the photo (as in `GET /api/items/<id>`, with `url`). The
file name loses any path.

### `DELETE /api/items/<id>/photos/<photo>`

Allowed for whoever added it, or an admin. Answers `204`.

### `GET /api/photos/<photo>`

The image, with its type, `Cache-Control: private, max-age=86400`, and a sandboxing policy.

## Events and journals

An event:

```json
{"id": 301, "at": "…", "actor": "@sam:example.org", "type": "status",
 "item_id": 12, "device_id": null, "plan_id": null, "place": "1-a05",
 "value": "done", "text": null,
 "actor_name": "Sam", "place_label": "1.05 Kitchen · 1st floor", "value_label": "Done"}
```

| `type` | `value` · `text` |
|---|---|
| `created` | kind · title |
| `comment` | · the comment |
| `status`, `priority`, `kind`, `due`, `group` | the new value (`null`: cleared) |
| `title`, `description` | · the new text |
| `place` | the place's ID · its words |
| `device` | the device's ID |
| `assigned`, `unassigned` | the Matrix ID |
| `photo`, `photo_removed` | the photo's ID (`photo` also has `photo_url`) · the file name |
| `deleted` | |
| `device_added`, `device_edited`, `device_retired` | · the device's name |
| `device_state` | the state · the note |
| `plan_added`, `plan_edited`, `plan_removed` | · the plan's title |
| `maintenance_done`, `maintenance_skipped` | the next due day · the plan's title |

`value_label` is the value in words, where it names someone or something.

### `GET /api/journal`

Takes `?place=<id>` or `?device=<id>`, plus `&before=<event id>&limit=` (default 50, at most
200).

Returns `{"events": [event, …], "more": true}`, newest first: everything that happened
there. That covers items, a device's state and edits, and maintenance done or skipped. A
floor's journal includes its rooms.

## Devices

A device:

```json
{"id": 3, "name": "Boiler", "kind": "heating",
 "place": "0-a02", "point": null, "place_text": null,
 "maker": "…", "model": "…", "serial": "…", "installed": "2019-05-01", "notes": "",
 "state": "ok", "created_at": "…", "updated_at": "…", "retired_at": null,
 "place_label": "0.02 Storage · Cellar", "qr_url": "https://house.example.org/q/d/3"}
```

### `GET /api/devices`

Returns `{"devices": [device, …]}`. Add `?retired=1` for retired ones too.

### `GET /api/devices/<id>`

Returns `{"device": device, "items": [open items], "plans": [its plans, stopped ones too],
"journal": [the last 50 events]}`.

### `POST /api/devices` (admins)

`{"name": "Boiler", "kind", "maker", "model", "serial", "installed", "notes", "place",
"point", "place_text", "state", "note"}`. Only `name` is needed. Answers `201` with the
device.

### `PATCH /api/devices/<id>`

* Anyone may send `{"state": "faulty", "note": "no hot water"}`.
* Changing any other field (the same as in `POST`) needs an admin.

Answers with the device. A state change is one journal event.

### `DELETE /api/devices/<id>` (admins)

Retires the device: it leaves the lists, its plans stop, and its journal stays. Answers
`204`.

## Maintenance plans

A plan:

```json
{"id": 1, "title": "Service the boiler", "device_id": 3, "place": null,
 "interval_days": 365, "lead_days": 14, "next_due": "2027-01-15", "last_done": "2026-01-10",
 "assignee": null, "group": "caretakers", "priority": "normal", "notes": "",
 "active": true, "open_item": 17,
 "place_label": null, "device_name": "Boiler", "assignee_name": null}
```

How a plan runs:
* `lead_days` before `next_due`, the plan raises one item of kind `maintenance`, due on
  `next_due`, for `assignee` or `group`.
* A plan never has two items open (`open_item`).
* That item done: `last_done` is today and `next_due` is today plus `interval_days`; the
  journals get `maintenance_done`.
* That item closed: `next_due` moves one interval on from the skipped day (not before
  today); the journals get `maintenance_skipped`.
* Maintenance that is due appears in the daily check-in.

### `GET /api/plans`

Returns `{"plans": [plan, …]}`. Add `?all=1` for stopped ones too.

### `POST /api/plans` (admins)

`{"title", "interval_days", "next_due", "lead_days", "device_id", "place", "assignee",
"group", "priority", "notes"}`.

* Needed: `title` and `interval_days` (1 or more).
* `next_due` defaults to today, `lead_days` to 7.
* A plan that is already due raises its item at once.

Answers `201` with the plan.

### `PATCH /api/plans/<id>` (admins)

Takes the same fields, plus `active`. `null` clears `device_id`, `place`, `assignee` and
`group`. Answers with the plan.

### `DELETE /api/plans/<id>` (admins)

Stops the plan (`active: false`). It stays in the journals, and its open item stays.
Answers `204`.

## Responsibilities

Who looks after what. A responsibility:

```json
{"id": 2, "scope": "kind", "target": "damage", "who": {"group": "caretakers"},
 "mode": "notify", "target_label": "Damage", "who_name": "caretakers"}
```

| field | values |
|---|---|
| `scope` | `place` (a floor's or room's ID; a floor covers its rooms), `device` (its ID as text), `kind` (a kind's key) |
| `who` | `{"person": "@sam:example.org"}` or `{"group": "caretakers"}` |
| `mode` | `assign` (an item reported there is assigned to the person or given to the group) or `notify` (they are told privately; nothing is assigned) |

When several apply, the most specific wins: device, then room, then floor, then kind. A
maintenance plan's own person or group comes first.

### `GET /api/responsibilities`

Returns `{"responsibilities": [responsibility, …]}`.

### `POST /api/responsibilities` (admins)

`{"scope", "target", "who", "mode"}`. `mode` defaults to `assign`. One scope, target and
who is kept only once: sending it again changes its mode. Answers `201`.

### `DELETE /api/responsibilities/<id>` (admins)

Answers `204`.

## Settings (admins)

### `GET /api/settings`

Returns the reminders' settings:

```json
{"digest_enabled": true, "digest_time": "09:00", "stale_days": 7,
 "weekly_enabled": true, "weekly_day": "sunday", "weekly_time": "18:00",
 "urgent_pings_room": true}
```

### `PATCH /api/settings`

`{"digest_time": "08:30", "stale_days": 10}`: each key is set as `!admin set` would. A bad
value is `400`. Answers with all settings.

## QR codes (admins)

### `GET /api/qr`

```json
{"codes": [{"kind": "room", "id": "1-a05", "label": "1.05 Kitchen · 1st floor",
            "url": "https://house.example.org/q/r/1-a05", "svg": "/api/qr/room/1-a05"},
           {"kind": "device", "id": 3, "label": "Boiler",
            "url": "https://house.example.org/q/d/3", "svg": "/api/qr/device/3"}]}
```

That is every room (removed ones excluded; private rooms by name) and every device in
service.

### `GET /api/qr/room/<room>` and `GET /api/qr/device/<id>`

The code as SVG (`image/svg+xml`), with the label under it, ready to print. A code scanned
on a phone opens the report form for that room or device, after the house's login.
