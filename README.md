# houseops-bot

The building's work for a communal house (damage, faults, repairs, tasks, recurring
maintenance) in the Matrix room you already use, and on a website with the house's floor
plans. Both are views of the same database: a change in one shows up in the other within
seconds.

Deliberately simple: an item is a sentence, everything else is optional.

## Using it (for housemates)

**Report**: in the house room:

```
!task Kitchen tap is dripping
!task Water coming through the ceiling #1.03 #damage !urgent
!task Light in the stairwell flickers #stairs #fault
```

`#word` sets a kind (`#damage`, `#fault`, `#repair`, `#task`, `#maintenance`, the German
and Ukrainian labels too) or a place: with a building model a floor or room by its number, ID or name
(`#1.03`, `#kitchen`, `#1st_floor`; several fitting: the bot asks which), without one any
words (`#roof_terrace`). `!urgent`, `!high`, `!low` set the priority. A photo captioned
`!task …` reports an item with that photo.

The bot answers with a **card** and keeps it up to date. It is edited in place, quietly,
never reposted:

```
🟠 #12 Kitchen tap is dripping
❗ High · 🔧 Repair · 📍 1.05 Kitchen · 1st floor · 📅 Tue 29 Sep
🙋 Up for grabs · ✍️ by Bob
📎 1 photo · 💬 2 comments
✋ take it · ✅ done · 💬 details in thread · https://house.example.org/#/item/12
```

**On a card**

| | |
|---|---|
| ✋ react | take it (remove the reaction to give it back) |
| ✅ react | done |
| reply in the thread | a comment; photos there are the item's photos |

**Commands**: in an item's thread, or anywhere with the number (`!done 12`):

| | |
|---|---|
| `!done` · `!close` · `!reopen` | done, closed without doing it, open again |
| `!claim` · `!unclaim` · `!assign @name` | who does it (`!assign me`, `!assign none`) |
| `!group caretakers` | a working group has it (`!group none`) |
| `!prio high` · `!loc 1.03` · `!kind repair` | details (`!loc none` clears) |
| `!device 3` | the device it is about (`!devices` lists them) |
| `!due fri` | also `tomorrow`, `in 3 days`, `3.10.`, `2026-10-03`, `none` |
| `!desc …` · `!rename …` | description, title |
| `!tasks` · `!mine` · `!tasks done` | lists |
| `!devices` · `!plans` | devices, recurring maintenance |
| `!web` | where the website is |
| `!help` | this overview |

A command that worked gets a 👍 reaction instead of a reply, to keep the room readable.
Someone given an item (or responsible for where it is) hears of it in their private chat
with the bot, not in the room.

**Reminders** are few on purpose:

* a daily **check-in**, only when something needs attention: overdue items, urgent items
  nobody took, maintenance that is due, taken items without news for a week. Each item is
  mentioned at most every three days, and only who has it is pinged.
* a **weekly summary** thanking whoever finished things.
* urgent items notify the whole room once, when reported.

**Maintenance**: a plan on a device or a place (every n days, raised a few days ahead, for a
person or a working group) raises one item when it is due, never two at once. Done, the next
is due an interval later; closed without doing it, the next is due an interval after the
skipped one. Both go into the device's and the room's journal.

## The website

The house's reverse proxy signs people in (forward auth) and passes who they are as
`X-House-Uid`, `X-House-User`, `X-House-Groups`, `X-House-Name` (and `X-House-Email`), with
its secret in `X-HouseOps-Proxy-Secret`; the bot compares it with `HOUSEOPS_PROXY_SECRET` in
constant time and lets in the groups in `[web] allowed_groups`; `[web] admin_groups` are its
admins (devices, maintenance plans, responsibilities, settings, QR codes, deleting). There is
no other sign-in. Who someone is in Matrix comes from the house directory (`[directory]`),
else their house account (`@<login>:<the bot's server>`): the history names the same person
in both places.

The building model (`[building] model`, a `house-plan/1` file made with `plan-editor/`) is
read from a read-only volume at the start, checked (errors stop the start), and served only
to people signed in, without notes, history, underlays, removed rooms, and private rooms'
names for anyone but admins. It is never part of the binary or the image.

Every room and device has a stable link (`/q/r/<room>`, `/q/d/<device>`) to the report form
for it; admins print them as QR codes (`/api/qr`).

The page itself (`assets/`) is plain JavaScript without a build step, under a strict
Content-Security-Policy; the floor plans are drawn by `plan-editor/plan-core.js`, the
editor's own renderer. The API is described in [docs/API.md](docs/API.md).

**Preview** on your machine, without Matrix or a proxy:

```
cargo run -- --web-preview plan-editor/demo/demo-building.json
# http://127.0.0.1:8094 as Robin (an admin); --resident: as Kim; --bind 127.0.0.1:9000
```

It listens on loopback only, keeps everything in memory (photos in a temporary directory)
and starts with made-up people, devices, maintenance plans and items in every state.

## How Matrix and the website stay in sync

Every edit (a command, a reaction, a tap on the website) is one `ItemChange` applied by
`store::change_item`, which writes the typed history event in the same transaction.
`House::change` (src/house.rs) runs it, then brings the item's card up to date (a live
message on the shared SQLite outbox, rendered from the database when it goes out). The
website polls `/api/version` and reloads when it moves.

## Setup

1. Create a Matrix account for the bot and get an access token + device ID (as for the
   other bots).
2. Copy `config.example.toml` to `config.toml`; set `[matrix]`, the house `room_id`, and
   `[web]` (`public_url`, `allowed_groups`, `admin_groups`); optionally `[building]` and
   `[directory]`.
3. Run the container: mount `/app/config` and `/app/store`, the building model read-only
   (e.g. at `/app/building`), publish port 8093 behind the house's proxy with forward auth.
   Environment: `HOUSEOPS_PROXY_SECRET` (with `[web]`), `DIRECTORY_TOKEN` (with
   `[directory]`), the Matrix secrets as for every bot.
4. Invite the bot to the house room. Verify it from Element if the room is encrypted
   (`!admin verify` in a direct chat with it, as admin).
5. Send `!help` in the room.

Everything lives in `store/houseops.sqlite3` (items, history, devices, plans,
responsibilities, the outbox of cards and messages) and `store/photos/`. Back up `store/`.

Admins can tune reminders at runtime in a direct chat with the bot (`!admin settings`,
`!admin set digest_time 08:30`) or on the website.

## Development

```
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

The editor's tests: `plan-editor/index.html?selftest` in a browser.
