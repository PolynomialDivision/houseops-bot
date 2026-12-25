//! The JSON API (docs/API.md). Reads for everyone the proxy lets in; writes with their Matrix
//! account and `X-HouseOps: 1`; what changes the house's set-up (devices, maintenance plans,
//! responsibilities, settings, deleting) for admins.

use axum::{
    extract::{
        multipart::{Multipart, MultipartError},
        Path, RawQuery, State,
    },
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::NaiveDate;
use mxbot_common::web::site;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{query_pairs, ApiError, Body, WebState, Who};
use crate::{
    domain::{
        nullable, Device, DeviceFields, DeviceState, Draft, Event, EventType, Item, ItemChange,
        Mode, Place, Plan, Priority, Responsibility, Scope, Status, Who as Responsible,
    },
    house::House,
    parse,
    render::{self, Names},
    store::{self, ItemFilter, Journal, PlanFields},
};

type ApiResult<T = Json<Value>> = Result<T, ApiError>;

// ── JSON views ──────────────────────────────────────────────────────────────

/// Labels for what the website shows: places (a private room by name for admins only),
/// people, devices.
struct View {
    names: Names,
    admin: bool,
}

impl View {
    async fn of(house: &House, who: &Who) -> Result<View, ApiError> {
        Ok(View {
            names: house.names().await?,
            admin: who.admin,
        })
    }

    fn place(&self, house: &House, place: &Place) -> Option<String> {
        render::place_label(place, house.places(), self.admin)
    }

    fn item(&self, house: &House, item: &Item) -> Value {
        let mut v = serde_json::to_value(item).unwrap_or_default();
        v["place_label"] = json!(self.place(house, &item.place));
        v["reporter_name"] = json!(self.names.person(&item.reporter));
        v["assignee_name"] = json!(item.assignee.as_deref().map(|a| self.names.person(a)));
        v["closed_by_name"] = json!(item.closed_by.as_deref().map(|a| self.names.person(a)));
        v["device_name"] = json!(item.device_id.map(|d| self.names.device(d)));
        v["url"] = json!(render::item_url(house.public_url(), item.id));
        v
    }

    fn event(&self, house: &House, e: &Event) -> Value {
        let mut v = serde_json::to_value(e).unwrap_or_default();
        v["actor_name"] = json!(self.names.person(&e.actor));
        v["place_label"] = json!(e
            .place
            .as_ref()
            .and_then(|p| self.place(house, &Place::model(p.clone(), None))));
        // what the value names, in words
        let value_label = match (e.kind, e.value.as_deref()) {
            (EventType::Assigned | EventType::Unassigned, Some(user)) => {
                Some(self.names.person(user))
            }
            (EventType::Place, Some(place)) => self.place(house, &Place::model(place, None)),
            (EventType::Device, Some(id)) => id.parse().ok().map(|id| self.names.device(id)),
            (EventType::Status, Some(s)) => Status::from_key(s).map(|s| s.label().to_owned()),
            (EventType::Priority, Some(p)) => Priority::from_key(p).map(|p| p.label().to_owned()),
            (EventType::DeviceState, Some(s)) => {
                DeviceState::from_key(s).map(|s| s.label().to_owned())
            }
            (EventType::Kind | EventType::Created, Some(k)) => {
                house.config().kind(k).map(|k| k.label.clone())
            }
            _ => None,
        };
        v["value_label"] = json!(value_label);
        if e.kind == EventType::Photo {
            v["photo_url"] = json!(e.value.as_deref().map(|p| format!("/api/photos/{p}")));
        }
        v
    }

    fn device(&self, house: &House, d: &Device) -> Value {
        let mut v = serde_json::to_value(d).unwrap_or_default();
        v["place_label"] = json!(self.place(house, &d.place));
        v["qr_url"] = json!(format!(
            "{}/q/d/{}",
            house.public_url().unwrap_or_default(),
            d.id
        ));
        v
    }

    fn plan(&self, house: &House, p: &Plan) -> Value {
        let mut v = serde_json::to_value(p).unwrap_or_default();
        v["place_label"] = json!(p
            .place
            .as_ref()
            .and_then(|id| self.place(house, &Place::model(id.clone(), None))));
        v["device_name"] = json!(p.device_id.map(|d| self.names.device(d)));
        v["assignee_name"] = json!(p.assignee.as_deref().map(|a| self.names.person(a)));
        v
    }

    fn responsibility(&self, house: &House, r: &Responsibility) -> Value {
        let mut v = serde_json::to_value(r).unwrap_or_default();
        let target = match r.scope {
            Scope::Place => self.place(house, &Place::model(r.target.clone(), None)),
            Scope::Device => r.target.parse().ok().map(|d| self.names.device(d)),
            Scope::Kind => house.config().kind(&r.target).map(|k| k.label.clone()),
        };
        v["target_label"] = json!(target);
        v["who_name"] = json!(match &r.who {
            Responsible::Person(p) => self.names.person(p),
            Responsible::Group(g) => g.clone(),
        });
        v
    }
}

fn created(body: Value) -> Response {
    (StatusCode::CREATED, Json(body)).into_response()
}

fn no_content() -> Response {
    StatusCode::NO_CONTENT.into_response()
}

fn query_value(query: &RawQuery, key: &str) -> Option<String> {
    query_pairs(query)
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
        .filter(|v| !v.is_empty())
}

fn query_number<T: std::str::FromStr>(query: &RawQuery, key: &str) -> Result<Option<T>, ApiError> {
    query_value(query, key)
        .map(|v| {
            v.parse()
                .map_err(|_| ApiError::bad(format!("{key}: not a number")))
        })
        .transpose()
}

// ── Who, what there is ──────────────────────────────────────────────────────

/// The visitor and what the page needs to know once.
pub async fn me(State(web): State<WebState>, who: Who) -> ApiResult {
    let house = &web.house;
    let config = house.config();
    Ok(Json(json!({
        "name": who.person.name,
        "login": who.person.login,
        "account": who.account,
        "admin": who.admin,
        "can_write": who.account.is_some(),
        "groups": who.person.groups,
        "lang": who.lang.code(),
        "today": house.today(),
        "preview": web.is_preview(),
        "house": {
            "name": config.name,
            "building": house.places().is_some(),
            "directory": house.people().snapshot().is_some(),
            "public_url": web.public_url(),
            "locations": config.locations,
            "kinds": config.kinds,
            "default_kind": config.fallback_kind(),
        },
        "statuses": Status::ALL.iter().map(|s| json!({"key": s.key(), "label": s.label()})).collect::<Vec<_>>(),
        "priorities": Priority::ALL.iter().map(|p| json!({"key": p.key(), "label": p.label()})).collect::<Vec<_>>(),
        "device_states": DeviceState::ALL.iter().map(|s| json!({"key": s.key(), "label": s.label()})).collect::<Vec<_>>(),
        "version": house.version(),
    })))
}

/// Changes with every write: poll it to know when to reload.
pub async fn version(State(web): State<WebState>, _who: Who) -> ApiResult {
    Ok(Json(json!({ "version": web.house.version() })))
}

/// The building model for the floor plans.
pub async fn building(State(web): State<WebState>, who: Who) -> ApiResult {
    let places = web
        .house
        .places()
        .ok_or_else(|| ApiError::not_found("There is no building model.").code("no_building"))?;
    Ok(Json(json!({
        "name": places.building_name,
        "model": places.model_for(who.admin),
    })))
}

/// Floors and rooms, as pickers and labels need them.
pub async fn places(State(web): State<WebState>, who: Who) -> ApiResult {
    let Some(places) = web.house.places() else {
        return Ok(Json(json!({ "floors": [], "rooms": [] })));
    };
    let floors: Vec<Value> = places
        .floors
        .iter()
        .map(|f| json!({"id": f.id, "name": f.name, "level": f.level}))
        .collect();
    let rooms: Vec<Value> = places
        .rooms()
        .map(|r| {
            let name = if r.private && !who.admin {
                String::new()
            } else {
                r.name.clone()
            };
            json!({
                "id": r.id,
                "floor": r.floor,
                "number": r.number,
                "name": name,
                "kind": r.kind,
                "private": r.private,
                "label": places.label(&r.id, who.admin),
                "qr_url": format!("{}/q/r/{}", web.public_url(), super::qr::encode(&r.id)),
            })
        })
        .collect();
    Ok(Json(json!({ "floors": floors, "rooms": rooms })))
}

pub async fn people(State(web): State<WebState>, _who: Who) -> ApiResult {
    let members = web.house.read(store::members).await?;
    Ok(Json(
        json!({ "people": web.house.people().picks(&members) }),
    ))
}

pub async fn groups(State(web): State<WebState>, _who: Who) -> ApiResult {
    Ok(Json(json!({ "groups": web.house.people().groups() })))
}

// ── Items ───────────────────────────────────────────────────────────────────

/// `?status=open|closed|all&place=&device=&kind=&assignee=me|<id>&limit=`
pub async fn items(State(web): State<WebState>, who: Who, query: RawQuery) -> ApiResult {
    let open = match query_value(&query, "status").as_deref() {
        None | Some("open") => None,
        Some("all") => Some(true),
        Some("closed") => Some(false),
        Some(other) => {
            return Err(ApiError::bad(format!(
                "status: open, closed or all, not {other:?}"
            )))
        }
    };
    let assignee = match query_value(&query, "assignee").as_deref() {
        Some("me") => Some(who.account.clone().unwrap_or_default()),
        other => other.map(str::to_owned),
    };
    let filter = ItemFilter {
        open,
        place: query_value(&query, "place"),
        device: query_number(&query, "device")?,
        kind: query_value(&query, "kind"),
        assignee,
        closed_since: None,
        limit: Some(
            query_number::<u32>(&query, "limit")?
                .unwrap_or(500)
                .min(2000),
        ),
    };
    let items = web.house.read(move |c| store::items(c, &filter)).await?;
    let view = View::of(&web.house, &who).await?;
    Ok(Json(json!({
        "items": items.iter().map(|i| view.item(&web.house, i)).collect::<Vec<_>>(),
        "version": web.house.version(),
    })))
}

/// An item reported: the fields, or `text` in the quick-add syntax of `!task`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewItem {
    text: Option<String>,
    title: Option<String>,
    kind: Option<String>,
    priority: Option<Priority>,
    #[serde(default)]
    description: String,
    place: Option<String>,
    point: Option<[f64; 2]>,
    place_text: Option<String>,
    device_id: Option<i64>,
    due: Option<NaiveDate>,
}

pub async fn create_item(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Body(new): Body<NewItem>,
) -> ApiResult<Response> {
    let actor = who.writer(&headers)?.to_owned();
    let house = &web.house;
    let mut draft = Draft {
        title: new.title.unwrap_or_default(),
        kind: new.kind,
        priority: new.priority,
        description: new.description,
        place: Place {
            place: new.place,
            point: new.point,
            place_text: new.place_text,
        },
        device_id: new.device_id,
        due: new.due,
    };
    if let Some(text) = new.text {
        let quick = parse::parse_quick(&text, house.config())
            .ok_or_else(|| ApiError::bad("What needs doing? The text has no title."))?;
        draft.title = quick.title;
        draft.kind = draft.kind.or(quick.kind);
        draft.priority = draft.priority.or(quick.priority);
        if let (Some(words), true) = (quick.place, draft.place.is_none()) {
            draft.place =
                parse::place_from_words(&words, house.places(), &house.config().locations)
                    .map_err(|candidates| ApiError {
                        candidates,
                        ..ApiError::bad("Which place? Several fit.")
                    })?;
        }
    }
    let item = house.create(draft, &actor).await?;
    let view = View::of(house, &who).await?;
    Ok(created(view.item(house, &item)))
}

/// One item with its photos, its history, its device and plan.
pub async fn item(State(web): State<WebState>, who: Who, Path(id): Path<i64>) -> ApiResult {
    let house = &web.house;
    let (item, photos, events) = house
        .read(move |c| {
            let item = store::item(c, id)?.ok_or_else(|| {
                crate::domain::not_found("no_item", format!("There is no #{id}."))
            })?;
            Ok((item, store::photos_of(c, id)?, store::item_events(c, id)?))
        })
        .await?;
    let (device, plan) = {
        let (d, p) = (item.device_id, item.plan_id);
        house
            .read(move |c| {
                Ok((
                    d.map(|d| store::device(c, d)).transpose()?.flatten(),
                    p.map(|p| store::plan(c, p)).transpose()?.flatten(),
                ))
            })
            .await?
    };
    let view = View::of(house, &who).await?;
    Ok(Json(json!({
        "item": view.item(house, &item),
        "photos": photos.iter().map(|p| {
            let mut v = serde_json::to_value(p).unwrap_or_default();
            v["url"] = json!(format!("/api/photos/{}", p.id));
            v["added_by_name"] = json!(view.names.person(&p.added_by));
            v
        }).collect::<Vec<_>>(),
        "events": events.iter().map(|e| view.event(house, e)).collect::<Vec<_>>(),
        "device": device.map(|d| view.device(house, &d)),
        "plan": plan.map(|p| view.plan(house, &p)),
    })))
}

/// What a PATCH of an item may change; a field left out stays, `null` clears.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct ItemEdit {
    title: Option<String>,
    description: Option<String>,
    kind: Option<String>,
    priority: Option<Priority>,
    status: Option<Status>,
    #[serde(default, deserialize_with = "nullable")]
    due: Option<Option<NaiveDate>>,
    #[serde(default, deserialize_with = "nullable")]
    place: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    point: Option<Option<[f64; 2]>>,
    #[serde(default, deserialize_with = "nullable")]
    place_text: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    device_id: Option<Option<i64>>,
    #[serde(default, deserialize_with = "nullable")]
    assignee: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    group: Option<Option<String>>,
}

impl ItemEdit {
    fn changes(self) -> Vec<ItemChange> {
        let mut changes = Vec::new();
        if let Some(t) = self.title {
            changes.push(ItemChange::Title(t));
        }
        if let Some(d) = self.description {
            changes.push(ItemChange::Description(d));
        }
        if let Some(k) = self.kind {
            changes.push(ItemChange::Kind(k));
        }
        if let Some(p) = self.priority {
            changes.push(ItemChange::Priority(p));
        }
        if let Some(d) = self.due {
            changes.push(ItemChange::Due(d));
        }
        if self.place.is_some() || self.point.is_some() || self.place_text.is_some() {
            changes.push(ItemChange::Place(Place {
                place: self.place.flatten(),
                point: self.point.flatten(),
                place_text: self.place_text.flatten(),
            }));
        }
        if let Some(d) = self.device_id {
            changes.push(ItemChange::Device(d));
        }
        if let Some(g) = self.group {
            changes.push(ItemChange::Group(g));
        }
        if let Some(a) = self.assignee {
            changes.push(ItemChange::Assignee(a));
        }
        // last: an item closed in the same edit is closed with the rest changed
        if let Some(s) = self.status {
            changes.push(ItemChange::Status(s));
        }
        changes
    }
}

pub async fn edit_item(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Body(edit): Body<ItemEdit>,
) -> ApiResult {
    let actor = who.writer(&headers)?.to_owned();
    let item = web.house.change(id, &actor, edit.changes()).await?;
    let view = View::of(&web.house, &who).await?;
    Ok(Json(view.item(&web.house, &item)))
}

/// Only admins delete; anyone may close.
pub async fn delete_item(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let actor = who.admin_writer(&headers)?.to_owned();
    web.house.delete_item(id, &actor).await?;
    Ok(no_content())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemAction {
    action: String,
}

/// The buttons: take, release, start, done, close, reopen.
pub async fn item_action(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Body(a): Body<ItemAction>,
) -> ApiResult {
    let actor = who.writer(&headers)?.to_owned();
    let house = &web.house;
    let changes = match a.action.as_str() {
        "take" => vec![ItemChange::Assignee(Some(actor.clone()))],
        "release" => vec![ItemChange::Assignee(None)],
        "start" => {
            let current = house.read(move |c| store::item(c, id)).await?;
            let mut changes = Vec::new();
            if current.as_ref().is_some_and(|i| i.assignee.is_none()) {
                changes.push(ItemChange::Assignee(Some(actor.clone())));
            }
            changes.push(ItemChange::Status(Status::InProgress));
            changes
        }
        "done" => vec![ItemChange::Status(Status::Done)],
        "close" => vec![ItemChange::Status(Status::Closed)],
        "reopen" => vec![ItemChange::Status(Status::Open)],
        other => {
            return Err(ApiError::bad(format!(
                "action: take, release, start, done, close or reopen, not {other:?}"
            )))
        }
    };
    let item = house.change(id, &actor, changes).await?;
    let view = View::of(house, &who).await?;
    Ok(Json(view.item(house, &item)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comment {
    text: String,
}

pub async fn comment(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Body(c): Body<Comment>,
) -> ApiResult<Response> {
    let actor = who.writer(&headers)?.to_owned();
    if c.text.trim().is_empty() {
        return Err(ApiError::bad("An empty comment.").code("comment_empty"));
    }
    if c.text.len() > 10_000 {
        return Err(ApiError::bad("That comment is too long.").code("comment_long"));
    }
    web.house
        .change(id, &actor, vec![ItemChange::Comment(c.text)])
        .await?;
    let events = web.house.read(move |c| store::item_events(c, id)).await?;
    let view = View::of(&web.house, &who).await?;
    let last = events
        .iter()
        .rev()
        .find(|e| e.kind == EventType::Comment)
        .map(|e| view.event(&web.house, e));
    Ok(created(json!(last)))
}

/// A photo as multipart form data, its field `file`.
pub async fn add_photo(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path(id): Path<i64>,
    mut form: Multipart,
) -> ApiResult<Response> {
    let actor = who.writer(&headers)?.to_owned();
    while let Some(field) = form.next_field().await.map_err(bad_form)? {
        if field.name() != Some("file") {
            continue;
        }
        let file_name = field.file_name().unwrap_or("photo").to_owned();
        let mime = field.content_type().unwrap_or_default().to_owned();
        let data = field.bytes().await.map_err(bad_form)?;
        let photo = web
            .house
            .add_photo(id, &actor, &file_name, &mime, data.to_vec())
            .await?;
        let mut v = serde_json::to_value(&photo).unwrap_or_default();
        v["url"] = json!(format!("/api/photos/{}", photo.id));
        return Ok(created(v));
    }
    Err(ApiError::bad("No field `file` in the form."))
}

/// What an upload got wrong.
fn bad_form(e: MultipartError) -> ApiError {
    let bad = ApiError::bad(e.body_text());
    match e.status() {
        StatusCode::PAYLOAD_TOO_LARGE => bad.code("too_large"),
        _ => bad,
    }
}

/// Whoever added it, or an admin.
pub async fn remove_photo(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path((id, photo)): Path<(i64, String)>,
) -> ApiResult<Response> {
    let actor = who.writer(&headers)?.to_owned();
    let pid = photo.clone();
    let found = web.house.read(move |c| store::photo(c, &pid)).await?;
    let Some(found) = found.filter(|p| p.item_id == id) else {
        return Err(ApiError::not_found("No such photo.").code("no_photo"));
    };
    if found.added_by != actor && !who.admin {
        return Err(
            ApiError::new(StatusCode::FORBIDDEN, "Only who added it, or an admin.")
                .code("photo_not_yours"),
        );
    }
    web.house.remove_photo(id, &photo, &actor).await?;
    Ok(no_content())
}

pub async fn photo(
    State(web): State<WebState>,
    _who: Who,
    Path(photo): Path<String>,
) -> ApiResult<Response> {
    let pid = photo.clone();
    let found = web
        .house
        .read(move |c| store::photo(c, &pid))
        .await?
        .ok_or_else(|| ApiError::not_found("No such photo.").code("no_photo"))?;
    let bytes = web.house.photo_bytes(&found).await?;
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    site::page_headers(headers, "default-src 'none'; sandbox");
    if let Ok(mime) = HeaderValue::from_str(&found.mime) {
        headers.insert(header::CONTENT_TYPE, mime);
    }
    // the same photo never changes: the browser may keep it, for this person only
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("inline"),
    );
    Ok(response)
}

// ── Devices ─────────────────────────────────────────────────────────────────

/// `?retired=1`: retired ones too.
pub async fn devices(State(web): State<WebState>, who: Who, query: RawQuery) -> ApiResult {
    let retired = query_value(&query, "retired").is_some_and(|v| v == "1" || v == "true");
    let devices = web.house.read(move |c| store::devices(c, retired)).await?;
    let view = View::of(&web.house, &who).await?;
    Ok(Json(json!({
        "devices": devices.iter().map(|d| view.device(&web.house, d)).collect::<Vec<_>>(),
    })))
}

/// A device as added or edited: its fields, its place, its state (with a note). Unknown keys
/// are refused by the flattened fields.
#[derive(Deserialize, Default)]
pub struct DeviceBody {
    #[serde(flatten)]
    fields: DeviceFields,
    #[serde(default, deserialize_with = "nullable")]
    place: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    point: Option<Option<[f64; 2]>>,
    #[serde(default, deserialize_with = "nullable")]
    place_text: Option<Option<String>>,
    state: Option<DeviceState>,
    note: Option<String>,
}

impl DeviceBody {
    fn place(&self) -> Option<Place> {
        (self.place.is_some() || self.point.is_some() || self.place_text.is_some()).then(|| Place {
            place: self.place.clone().flatten(),
            point: self.point.flatten(),
            place_text: self.place_text.clone().flatten(),
        })
    }

    fn has_fields(&self) -> bool {
        self.fields != DeviceFields::default() || self.place().is_some()
    }
}

pub async fn add_device(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Body(body): Body<DeviceBody>,
) -> ApiResult<Response> {
    let actor = who.admin_writer(&headers)?.to_owned();
    let house = &web.house;
    let place = house.check_place(&body.place().unwrap_or_default())?;
    let device = house
        .write(move |c, _| {
            let d = store::add_device(c, &body.fields, &place, &actor, chrono::Utc::now())?;
            if let Some(state) = body.state.filter(|s| *s != DeviceState::Ok) {
                store::set_device_state(
                    c,
                    d.id,
                    state,
                    body.note.as_deref(),
                    &actor,
                    chrono::Utc::now(),
                )?;
            }
            Ok(store::device(c, d.id)?.unwrap_or(d))
        })
        .await?;
    let view = View::of(house, &who).await?;
    Ok(created(view.device(house, &device)))
}

/// One device with its open items, its plans and its journal.
pub async fn device(State(web): State<WebState>, who: Who, Path(id): Path<i64>) -> ApiResult {
    let house = &web.house;
    let (device, items, plans, journal) = house
        .read(move |c| {
            let device = store::device(c, id)?.ok_or_else(|| {
                crate::domain::not_found("no_device", format!("There is no device {id}."))
            })?;
            let items = store::items(
                c,
                &ItemFilter {
                    device: Some(id),
                    ..Default::default()
                },
            )?;
            let plans: Vec<Plan> = store::plans(c, true)?
                .into_iter()
                .filter(|p| p.device_id == Some(id))
                .collect();
            let journal = store::journal(c, &Journal::Device(id), None, 50)?;
            Ok((device, items, plans, journal))
        })
        .await?;
    let view = View::of(house, &who).await?;
    Ok(Json(json!({
        "device": view.device(house, &device),
        "items": items.iter().map(|i| view.item(house, i)).collect::<Vec<_>>(),
        "plans": plans.iter().map(|p| view.plan(house, p)).collect::<Vec<_>>(),
        "journal": journal.iter().map(|e| view.event(house, e)).collect::<Vec<_>>(),
    })))
}

/// Its state (anyone: "it is broken"), its fields and place (admins).
pub async fn edit_device(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Body(body): Body<DeviceBody>,
) -> ApiResult {
    let actor = if body.has_fields() {
        who.admin_writer(&headers)?
    } else {
        who.writer(&headers)?
    }
    .to_owned();
    let house = &web.house;
    let place = body.place().map(|p| house.check_place(&p)).transpose()?;
    let device = house
        .write(move |c, _| {
            let now = chrono::Utc::now();
            if body.has_fields() {
                store::edit_device(c, id, &body.fields, place.as_ref(), &actor, now)?;
            }
            if let Some(state) = body.state {
                store::set_device_state(c, id, state, body.note.as_deref(), &actor, now)?;
            }
            store::device(c, id)?.ok_or_else(|| {
                crate::domain::not_found("no_device", format!("There is no device {id}."))
            })
        })
        .await?;
    let view = View::of(house, &who).await?;
    Ok(Json(view.device(house, &device)))
}

/// Out of service for good: out of the lists, its plans stopped; its journal stays.
pub async fn retire_device(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let actor = who.admin_writer(&headers)?.to_owned();
    web.house
        .write(move |c, _| store::retire_device(c, id, &actor, chrono::Utc::now()))
        .await?;
    Ok(no_content())
}

// ── Maintenance plans ───────────────────────────────────────────────────────

/// `?all=1`: stopped ones too.
pub async fn plans(State(web): State<WebState>, who: Who, query: RawQuery) -> ApiResult {
    let all = query_value(&query, "all").is_some_and(|v| v == "1" || v == "true");
    let plans = web.house.read(move |c| store::plans(c, all)).await?;
    let view = View::of(&web.house, &who).await?;
    Ok(Json(json!({
        "plans": plans.iter().map(|p| view.plan(&web.house, p)).collect::<Vec<_>>(),
    })))
}

fn check_plan(house: &House, f: &PlanFields) -> Result<(), ApiError> {
    if let Some(Some(place)) = &f.place {
        house.check_place(&Place::model(place.clone(), None))?;
    }
    if let Some(Some(group)) = &f.group {
        house.check_group(group)?;
    }
    if let Some(Some(person)) = &f.assignee {
        House::check_person(person)?;
    }
    Ok(())
}

async fn check_device(house: &House, device: Option<Option<i64>>) -> Result<(), ApiError> {
    if let Some(Some(id)) = device {
        let found = house.read(move |c| store::device(c, id)).await?;
        if found.is_none_or(|d| d.retired_at.is_some()) {
            return Err(ApiError::bad(format!("There is no device {id}.")).code("no_device"));
        }
    }
    Ok(())
}

pub async fn add_plan(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Body(f): Body<PlanFields>,
) -> ApiResult<Response> {
    let actor = who.admin_writer(&headers)?.to_owned();
    check_plan(&web.house, &f)?;
    check_device(&web.house, f.device_id).await?;
    let plan = web
        .house
        .write(move |c, today| store::add_plan(c, &f, &actor, chrono::Utc::now(), today))
        .await?;
    // one due already is raised now, not at the next round
    web.house.raise_due_plans().await?;
    let plan = web
        .house
        .read(move |c| store::plan(c, plan.id))
        .await?
        .unwrap_or(plan);
    let view = View::of(&web.house, &who).await?;
    Ok(created(view.plan(&web.house, &plan)))
}

pub async fn edit_plan(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Body(f): Body<PlanFields>,
) -> ApiResult {
    let actor = who.admin_writer(&headers)?.to_owned();
    check_plan(&web.house, &f)?;
    check_device(&web.house, f.device_id).await?;
    web.house
        .write(move |c, _| store::edit_plan(c, id, &f, &actor, chrono::Utc::now()))
        .await?;
    web.house.raise_due_plans().await?;
    let plan = web
        .house
        .read(move |c| store::plan(c, id))
        .await?
        .ok_or_else(|| ApiError::not_found("No such plan.").code("no_plan"))?;
    let view = View::of(&web.house, &who).await?;
    Ok(Json(view.plan(&web.house, &plan)))
}

/// A plan stopped (it stays in the journals; `PATCH {"active": true}` starts it again).
pub async fn stop_plan(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    let actor = who.admin_writer(&headers)?.to_owned();
    let stop = PlanFields {
        active: Some(false),
        ..Default::default()
    };
    web.house
        .write(move |c, _| store::edit_plan(c, id, &stop, &actor, chrono::Utc::now()))
        .await?;
    Ok(no_content())
}

// ── Responsibilities ────────────────────────────────────────────────────────

pub async fn responsibilities(State(web): State<WebState>, who: Who) -> ApiResult {
    let all = web.house.read(store::responsibilities).await?;
    let view = View::of(&web.house, &who).await?;
    Ok(Json(json!({
        "responsibilities": all.iter().map(|r| view.responsibility(&web.house, r)).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewResponsibility {
    scope: Scope,
    target: String,
    who: Responsible,
    #[serde(default = "assign")]
    mode: Mode,
}

fn assign() -> Mode {
    Mode::Assign
}

pub async fn add_responsibility(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Body(r): Body<NewResponsibility>,
) -> ApiResult<Response> {
    who.admin_writer(&headers)?;
    let house = &web.house;
    let target = r.target.trim().to_owned();
    match r.scope {
        Scope::Place => {
            house.check_place(&Place::model(target.clone(), None))?;
        }
        Scope::Device => {
            let id: i64 = target
                .parse()
                .map_err(|_| ApiError::bad("target: a device's number"))?;
            check_device(house, Some(Some(id))).await?;
        }
        Scope::Kind => {
            if house.config().kind(&target).is_none() {
                return Err(ApiError::bad(format!("There is no kind {target:?}.")).code("no_kind"));
            }
        }
    }
    match &r.who {
        Responsible::Person(p) => House::check_person(p)?,
        Responsible::Group(g) => house.check_group(g)?,
    }
    let (scope, mode, responsible) = (r.scope, r.mode, r.who);
    let added = house
        .write(move |c, _| {
            store::add_responsibility(c, scope, &target, &responsible, mode, chrono::Utc::now())
        })
        .await?;
    let view = View::of(house, &who).await?;
    Ok(created(view.responsibility(house, &added)))
}

pub async fn remove_responsibility(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Response> {
    who.admin_writer(&headers)?;
    let gone = web
        .house
        .write(move |c, _| store::remove_responsibility(c, id))
        .await?;
    if gone {
        Ok(no_content())
    } else {
        Err(ApiError::not_found("No such responsibility.").code("no_responsibility"))
    }
}

// ── Journals ────────────────────────────────────────────────────────────────

/// `?place=<id>` or `?device=<id>`, `&before=<event id>&limit=`: newest first.
pub async fn journal(State(web): State<WebState>, who: Who, query: RawQuery) -> ApiResult {
    let of = match (
        query_value(&query, "place"),
        query_number::<i64>(&query, "device")?,
    ) {
        (Some(place), None) => Journal::Place(place),
        (None, Some(device)) => Journal::Device(device),
        _ => return Err(ApiError::bad("Give place or device.")),
    };
    let before = query_number::<i64>(&query, "before")?;
    let limit = query_number::<u32>(&query, "limit")?
        .unwrap_or(50)
        .clamp(1, 200);
    let events = web
        .house
        .read(move |c| store::journal(c, &of, before, limit))
        .await?;
    let view = View::of(&web.house, &who).await?;
    Ok(Json(json!({
        "events": events.iter().map(|e| view.event(&web.house, e)).collect::<Vec<_>>(),
        "more": events.len() as u32 == limit,
    })))
}

// ── Settings ────────────────────────────────────────────────────────────────

pub async fn settings(State(web): State<WebState>, who: Who) -> ApiResult {
    who.must_be_admin()?;
    Ok(Json(
        serde_json::to_value(web.house.settings()).unwrap_or_default(),
    ))
}

/// `{"key": value, …}`: each set as `!admin set` would.
pub async fn edit_settings(
    State(web): State<WebState>,
    who: Who,
    headers: HeaderMap,
    Body(body): Body<serde_json::Map<String, Value>>,
) -> ApiResult {
    who.admin_writer(&headers)?;
    let store = web.house.settings_handle().store();
    for (key, value) in body {
        // as typed after `!admin set`: a string without its quotes
        let value = match value {
            Value::String(s) => s,
            other => other.to_string(),
        };
        store
            .set(&key, &value)
            .await
            .map_err(|e| ApiError::bad(format!("{key}: {e}")))?;
    }
    Ok(Json(
        serde_json::to_value(web.house.settings()).unwrap_or_default(),
    ))
}
