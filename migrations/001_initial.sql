-- houseops-bot: the building's items, devices, maintenance and who is responsible.
-- Times are RFC 3339 UTC text, days YYYY-MM-DD, people Matrix IDs, groups directory group
-- names, places building-model IDs (a floor `1` or a room `1-a03`).

-- Devices and installations (a boiler, a smoke detector, the front door's lock).
CREATE TABLE devices (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL,
    kind        TEXT NOT NULL DEFAULT '',
    place       TEXT,
    point_x     REAL,
    point_y     REAL,
    place_text  TEXT,
    maker       TEXT NOT NULL DEFAULT '',
    model       TEXT NOT NULL DEFAULT '',
    serial      TEXT NOT NULL DEFAULT '',
    installed   TEXT,
    notes       TEXT NOT NULL DEFAULT '',
    state       TEXT NOT NULL DEFAULT 'ok' CHECK (state IN ('ok', 'faulty', 'out_of_service')),
    created_at  TEXT NOT NULL,
    updated_at  TEXT NOT NULL,
    retired_at  TEXT
);

-- Recurring maintenance on a device or a place: one item when due, the next after it.
CREATE TABLE plans (
    id             INTEGER PRIMARY KEY,
    title          TEXT NOT NULL,
    device_id      INTEGER REFERENCES devices (id),
    place          TEXT,
    interval_days  INTEGER NOT NULL CHECK (interval_days > 0),
    lead_days      INTEGER NOT NULL DEFAULT 7 CHECK (lead_days >= 0),
    next_due       TEXT NOT NULL,
    last_done      TEXT,
    assignee       TEXT,
    group_name     TEXT,
    priority       TEXT NOT NULL DEFAULT 'normal',
    notes          TEXT NOT NULL DEFAULT '',
    active         INTEGER NOT NULL DEFAULT 1,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);

-- Everything that needs doing: damage, faults, repairs, tasks, maintenance.
CREATE TABLE items (
    id            INTEGER PRIMARY KEY,
    kind          TEXT NOT NULL,
    title         TEXT NOT NULL,
    description   TEXT NOT NULL DEFAULT '',
    status        TEXT NOT NULL DEFAULT 'open'
                  CHECK (status IN ('open', 'in_progress', 'done', 'closed')),
    priority      TEXT NOT NULL DEFAULT 'normal'
                  CHECK (priority IN ('low', 'normal', 'high', 'urgent')),
    due           TEXT,
    place         TEXT,
    point_x       REAL,
    point_y       REAL,
    place_text    TEXT,
    device_id     INTEGER REFERENCES devices (id),
    plan_id       INTEGER REFERENCES plans (id),
    reporter      TEXT NOT NULL,
    assignee      TEXT,
    group_name    TEXT,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL,
    closed_at     TEXT,
    closed_by     TEXT,
    card_room     TEXT,
    card_event    TEXT,
    last_reminded TEXT,
    deleted_at    TEXT,
    deleted_by    TEXT
);
CREATE INDEX items_open ON items (status) WHERE deleted_at IS NULL;
CREATE INDEX items_place ON items (place);
CREATE INDEX items_device ON items (device_id);
CREATE UNIQUE INDEX items_card ON items (card_event) WHERE card_event IS NOT NULL;
-- never more than one open item per maintenance plan
CREATE UNIQUE INDEX items_one_open_per_plan ON items (plan_id)
    WHERE plan_id IS NOT NULL AND status IN ('open', 'in_progress') AND deleted_at IS NULL;

-- Photos of an item: the file is <store>/photos/<id>.
CREATE TABLE photos (
    id         TEXT PRIMARY KEY,
    item_id    INTEGER NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    file_name  TEXT NOT NULL,
    mime       TEXT NOT NULL,
    size       INTEGER NOT NULL,
    added_by   TEXT NOT NULL,
    added_at   TEXT NOT NULL
);
CREATE INDEX photos_item ON photos (item_id);

-- What happened, typed: an item's history, a device's and a place's journal. `place` and
-- `device_id` are where it happened at the time.
CREATE TABLE events (
    id         INTEGER PRIMARY KEY,
    at         TEXT NOT NULL,
    actor      TEXT NOT NULL,
    type       TEXT NOT NULL,
    item_id    INTEGER REFERENCES items (id),
    device_id  INTEGER REFERENCES devices (id),
    plan_id    INTEGER REFERENCES plans (id),
    place      TEXT,
    value      TEXT,
    text       TEXT
);
CREATE INDEX events_item ON events (item_id, id);
CREATE INDEX events_device ON events (device_id, id);
CREATE INDEX events_place ON events (place, id);

-- Who looks after a place, a device or a kind of work: a person or a working group. `assign`:
-- new items there are theirs; `notify`: they are told.
CREATE TABLE responsibilities (
    id          INTEGER PRIMARY KEY,
    scope       TEXT NOT NULL CHECK (scope IN ('place', 'device', 'kind')),
    target      TEXT NOT NULL,
    person      TEXT,
    group_name  TEXT,
    mode        TEXT NOT NULL DEFAULT 'assign' CHECK (mode IN ('assign', 'notify')),
    created_at  TEXT NOT NULL,
    CHECK ((person IS NULL) <> (group_name IS NULL))
);
-- once per scope, target and person or group (NULLs never collide in a plain UNIQUE)
CREATE UNIQUE INDEX responsibilities_once
    ON responsibilities (scope, target, IFNULL(person, ''), IFNULL(group_name, ''));

-- ✋ reactions on cards that claimed an item, so taking the reaction back gives it back.
CREATE TABLE claims (
    reaction_id TEXT PRIMARY KEY,
    item_id     INTEGER NOT NULL REFERENCES items (id) ON DELETE CASCADE,
    user_id     TEXT NOT NULL
);

-- Display names seen in the house room.
CREATE TABLE members (
    user_id  TEXT PRIMARY KEY,
    name     TEXT NOT NULL
);

-- Direct messages to people (assigned, responsible), sent through their private chat.
CREATE TABLE notices (
    id         INTEGER PRIMARY KEY,
    user_id    TEXT NOT NULL,
    item_id    INTEGER REFERENCES items (id),
    text       TEXT NOT NULL,
    created_at TEXT NOT NULL,
    queued_at  TEXT
);
CREATE INDEX notices_waiting ON notices (id) WHERE queued_at IS NULL;

-- The bot's private chats (mxbot_common::private::Book).
CREATE TABLE private_chats (
    user_id  TEXT PRIMARY KEY,
    room_id  TEXT NOT NULL UNIQUE,
    joined   INTEGER NOT NULL DEFAULT 0
);

-- Small facts: the day of the last check-in and summary.
CREATE TABLE meta (
    key    TEXT PRIMARY KEY,
    value  TEXT NOT NULL
);
