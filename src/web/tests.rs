//! The website against requests as the proxy sends them: who gets in, who may write, what
//! residents and admins see, and the API's round trips.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use axum::{
    body::Body as HttpBody,
    http::{Method, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

use super::*;
use crate::{preview, store};

const SECRET: &str = "a-proxy-secret-of-at-least-32-characters";

struct Site {
    router: Router,
    house: House,
    _dir: tempfile::TempDir,
}

/// The website of a house on the test building (no Matrix), behind the proxy: residents and
/// house-admins may use it.
async fn site() -> Site {
    let dir = tempfile::tempdir().unwrap();
    let house = preview::house(Some(crate::places::tests::places()), dir.path())
        .await
        .unwrap();
    let cfg: WebConfig = toml::from_str(
        "bind_addr = \"127.0.0.1:0\"\npublic_url = \"https://house.example.org\"\n\
         allowed_groups = [\"residents\"]\nadmin_groups = [\"house-admins\"]",
    )
    .unwrap();
    let secret = ProxySecret::new(PROXY_SECRET_HEADER, SECRET).unwrap();
    let web = Web::new(house.clone(), &cfg, secret, "example.org").unwrap();
    Site {
        router: router(Arc::new(web)),
        house,
        _dir: dir,
    }
}

/// A request as the proxy passes it on for `login` (in `groups`); `None`: no login headers.
fn request(
    method: Method,
    path: &str,
    login: Option<(&str, &str)>,
    body: Option<Value>,
) -> Request<HttpBody> {
    let mut r = Request::builder()
        .method(method)
        .uri(path)
        .header(PROXY_SECRET_HEADER, SECRET);
    if let Some((login, groups)) = login {
        r = r
            .header(forward_auth::UID_HEADER, format!("id-{login}"))
            .header(forward_auth::USER_HEADER, login)
            .header(forward_auth::GROUPS_HEADER, groups)
            .header(WRITE_HEADER, "1");
    }
    match body {
        Some(body) => r
            .header(header::CONTENT_TYPE, "application/json")
            .body(HttpBody::from(body.to_string()))
            .unwrap(),
        None => r.body(HttpBody::empty()).unwrap(),
    }
}

const KIM: Option<(&str, &str)> = Some(("kim", "residents"));
const ROBIN: Option<(&str, &str)> = Some(("robin", "residents,house-admins"));

async fn call(site: &Site, req: Request<HttpBody>) -> (StatusCode, Value) {
    let response = site.router.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn get(site: &Site, path: &str, who: Option<(&str, &str)>) -> (StatusCode, Value) {
    call(site, request(Method::GET, path, who, None)).await
}

async fn send(
    site: &Site,
    method: Method,
    path: &str,
    who: Option<(&str, &str)>,
    body: Value,
) -> (StatusCode, Value) {
    call(site, request(method, path, who, Some(body))).await
}

#[tokio::test]
async fn nobody_gets_in_without_the_proxy_and_a_login_of_an_allowed_group() {
    let site = site().await;
    for path in ["/", "/api/items", "/api/building", "/api/me", "/q/r/1-k"] {
        // no secret, a wrong one: not through the proxy
        let mut bare = request(Method::GET, path, KIM, None);
        bare.headers_mut().remove(PROXY_SECRET_HEADER);
        assert_eq!(call(&site, bare).await.0, StatusCode::FORBIDDEN, "{path}");
        let mut wrong = request(Method::GET, path, KIM, None);
        wrong.headers_mut().insert(
            PROXY_SECRET_HEADER,
            "a-wrong-secret-of-at-least-32-characters".parse().unwrap(),
        );
        assert_eq!(call(&site, wrong).await.0, StatusCode::FORBIDDEN, "{path}");
        // through the proxy without a login, or in no allowed group
        assert_eq!(
            get(&site, path, None).await.0,
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
        assert_eq!(
            get(&site, path, Some(("guest", "visitors"))).await.0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    // the assets need nobody; any version gets the current file, an unknown file is 404
    let fetch = |path: &'static str| {
        site.router
            .clone()
            .oneshot(Request::get(path).body(HttpBody::empty()).unwrap())
    };
    for path in [
        "/s/old/plan-core.js",
        "/s/old/js/app.js",
        "/s/old/css/base.css",
    ] {
        let asset = fetch(path).await.unwrap();
        assert_eq!(asset.status(), StatusCode::OK, "{path}");
        assert_eq!(asset.headers()[header::CACHE_CONTROL], "max-age=3600");
    }
    assert_eq!(
        fetch("/s/old/js/nothing.js").await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    // a resident gets the page, with the policy
    let page = site
        .router
        .clone()
        .oneshot(request(Method::GET, "/", KIM, None))
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    assert!(page.headers()[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .unwrap()
        .contains("script-src 'self'"));
    let html = page.into_body().collect().await.unwrap().to_bytes();
    let html = String::from_utf8_lossy(&html);
    assert!(
        html.contains(&format!("/s/{}/js/app.js", super::assets_version())),
        "the page names its assets with their version"
    );
    let (status, me) = get(&site, "/api/me", KIM).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["account"], "@kim:example.org", "the directory's account");
    assert!(me["today"].as_str().is_some_and(|d| d.len() == 10), "{me}");
    assert_eq!(
        (me["admin"].clone(), me["can_write"].clone()),
        (json!(false), json!(true))
    );
}

#[tokio::test]
async fn writes_need_the_header_and_items_round_trip() {
    let site = site().await;
    let new = json!({"title": "Water under the sink", "kind": "damage", "priority": "urgent",
                     "place": "1-k", "point": [1.0, 1.0]});
    let mut forged = request(Method::POST, "/api/items", KIM, Some(new.clone()));
    forged.headers_mut().remove(WRITE_HEADER);
    assert_eq!(
        call(&site, forged).await.0,
        StatusCode::FORBIDDEN,
        "a cross-site form"
    );

    let (status, item) = send(&site, Method::POST, "/api/items", KIM, new).await;
    assert_eq!(status, StatusCode::CREATED, "{item}");
    assert_eq!(item["place_label"], "1.01 Kitchen · First floor");
    assert_eq!(item["reporter"], "@kim:example.org");
    let id = item["id"].as_i64().unwrap();

    // a point outside its room, a place the building does not have (both with a code the page
    // has words for), an unknown field
    for (bad, why, code) in [
        (
            json!({"title": "x", "place": "1-k", "point": [6.0, 1.0]}),
            "not in that place",
            json!("point_outside"),
        ),
        (
            json!({"title": "x", "place": "9-z"}),
            "no place",
            json!("no_place"),
        ),
        (
            json!({"title": "x", "colour": "red"}),
            "unknown field",
            Value::Null,
        ),
    ] {
        let (status, body) = send(&site, Method::POST, "/api/items", KIM, bad).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["error"].as_str().unwrap().contains(why), "{body}");
        assert_eq!(body["code"], code, "{body}");
    }
    // quick add: a place several rooms fit names them
    let (status, body) = send(
        &site,
        Method::POST,
        "/api/items",
        KIM,
        json!({"text": "Leak #kitchen"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["candidates"].as_array().unwrap().len(), 2);

    // take it, comment, close; the history says so, the list too
    let path = format!("/api/items/{id}");
    let (status, taken) = send(
        &site,
        Method::POST,
        &format!("{path}/action"),
        KIM,
        json!({"action": "take"}),
    )
    .await;
    assert_eq!(
        (status, taken["status"].clone()),
        (StatusCode::OK, json!("in_progress"))
    );
    let (status, _) = send(
        &site,
        Method::POST,
        &format!("{path}/comments"),
        KIM,
        json!({"text": "seal ordered"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, edited) = send(
        &site,
        Method::PATCH,
        &path,
        KIM,
        json!({"due": "2026-12-24", "status": "done"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(
        (edited["status"].clone(), edited["due"].clone()),
        (json!("done"), json!("2026-12-24"))
    );
    let (_, detail) = get(&site, &path, KIM).await;
    let kinds: Vec<&str> = detail["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["created", "assigned", "comment", "due", "status"]);
    assert_eq!(detail["events"][1]["value_label"], "Kim");
    let (_, open) = get(&site, "/api/items", KIM).await;
    assert_eq!(open["items"].as_array().unwrap().len(), 0);
    let (_, closed) = get(&site, "/api/items?status=closed&place=1", KIM).await;
    assert_eq!(closed["items"].as_array().unwrap().len(), 1);

    // the kitchen's journal has it all, newest first
    let (_, journal) = get(&site, "/api/journal?place=1-k", KIM).await;
    assert_eq!(journal["events"][0]["type"], "status");

    // only admins delete
    assert_eq!(
        call(&site, request(Method::DELETE, &path, KIM, None))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&site, request(Method::DELETE, &path, ROBIN, None))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(get(&site, &path, KIM).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn residents_see_private_rooms_neutrally_and_cannot_change_the_set_up() {
    let site = site().await;
    let (_, building) = get(&site, "/api/building", KIM).await;
    let text = building.to_string();
    assert!(
        !text.contains("Kim's room") && !text.contains("keys under the mat"),
        "{text}"
    );
    assert!(get(&site, "/api/building", ROBIN)
        .await
        .1
        .to_string()
        .contains("Kim's room"));
    let (_, places) = get(&site, "/api/places", KIM).await;
    let rooms = places["rooms"].as_array().unwrap();
    assert!(
        rooms.iter().all(|r| r["id"] != "0-s"),
        "a removed room is no place"
    );
    let private = rooms.iter().find(|r| r["id"] == "1-b").unwrap();
    assert_eq!(
        (private["name"].clone(), private["label"].clone()),
        (json!(""), json!("1.02 Private room · First floor"))
    );

    for (path, body) in [
        ("/api/devices", json!({"name": "Boiler"})),
        (
            "/api/plans",
            json!({"title": "Service", "interval_days": 365}),
        ),
        (
            "/api/responsibilities",
            json!({"scope": "kind", "target": "damage", "who": {"group": "caretakers"}}),
        ),
    ] {
        let (status, _) = send(&site, Method::POST, path, KIM, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(get(&site, "/api/qr", KIM).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        get(&site, "/api/settings", KIM).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, settings) = send(
        &site,
        Method::PATCH,
        "/api/settings",
        ROBIN,
        json!({"digest_time": "08:30", "stale_days": 10, "weekly_enabled": false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    assert_eq!(
        (
            settings["digest_time"].clone(),
            settings["stale_days"].clone(),
            settings["weekly_enabled"].clone()
        ),
        (json!("08:30"), json!(10), json!(false))
    );
}

#[tokio::test]
async fn devices_plans_and_responsibilities_work_together() {
    let site = site().await;
    let (status, device) = send(
        &site,
        Method::POST,
        "/api/devices",
        ROBIN,
        json!({"name": "Boiler", "kind": "heating", "place": "0-h", "installed": "2020-05-01"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{device}");
    let device_id = device["id"].as_i64().unwrap();
    // anyone may say it is broken, not rename it
    let path = format!("/api/devices/{device_id}");
    let (status, _) = send(
        &site,
        Method::PATCH,
        &path,
        KIM,
        json!({"state": "faulty", "note": "cold water"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&site, Method::PATCH, &path, KIM, json!({"name": "Mine"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // the caretakers get damage, Sam the boiler
    let (status, r) = send(
        &site,
        Method::POST,
        "/api/responsibilities",
        ROBIN,
        json!({"scope": "kind", "target": "damage", "who": {"group": "caretakers"}}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{r}");
    send(
        &site,
        Method::POST,
        "/api/responsibilities",
        ROBIN,
        json!({"scope": "device", "target": device_id.to_string(), "who": {"person": "@sam:example.org"}}),
    )
    .await;
    let (_, crack) = send(
        &site,
        Method::POST,
        "/api/items",
        KIM,
        json!({"title": "Crack", "kind": "damage"}),
    )
    .await;
    assert_eq!(crack["group"], "caretakers");
    let (_, noise) = send(
        &site,
        Method::POST,
        "/api/items",
        KIM,
        json!({"title": "Noise", "device_id": device_id}),
    )
    .await;
    assert_eq!(noise["assignee"], "@sam:example.org");
    assert_eq!(noise["status"], "in_progress");

    // a plan due within its lead time raises its item at once, once
    let (status, plan) = send(
        &site,
        Method::POST,
        "/api/plans",
        ROBIN,
        json!({"title": "Service the boiler", "device_id": device_id, "interval_days": 365,
               "lead_days": 14, "next_due": site.house.today().to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{plan}");
    let raised = plan["open_item"].as_i64().expect("raised");
    site.house.raise_due_plans().await.unwrap();
    let (_, detail) = get(&site, &path, KIM).await;
    let open: Vec<i64> = detail["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_i64().unwrap())
        .collect();
    assert!(open.contains(&raised) && open.len() == 2, "{open:?}");
    let journal: Vec<&str> = detail["journal"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["type"].as_str().unwrap())
        .collect();
    assert!(
        journal.contains(&"device_state") && journal.contains(&"plan_added"),
        "{journal:?}"
    );
    let (status, done) = send(
        &site,
        Method::POST,
        &format!("/api/items/{raised}/action"),
        KIM,
        json!({"action": "done"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let plans = site.house.read(|c| store::plans(c, false)).await.unwrap();
    assert_eq!(plans[0].last_done, Some(site.house.today()));
    assert_eq!(plans[0].open_item, None);

    // QR codes for admins: each room and the device
    let (_, codes) = get(&site, "/api/qr", ROBIN).await;
    let codes = codes["codes"].as_array().unwrap();
    assert_eq!(codes.len(), 5, "four rooms, one device");
    let svg = site
        .router
        .clone()
        .oneshot(request(
            Method::GET,
            &format!("/api/qr/device/{device_id}"),
            ROBIN,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(svg.headers()[header::CONTENT_TYPE], "image/svg+xml");
    let link = site
        .router
        .clone()
        .oneshot(request(Method::GET, "/q/r/1-k", KIM, None))
        .await
        .unwrap();
    assert_eq!(link.status(), StatusCode::SEE_OTHER);
    assert_eq!(link.headers()[header::LOCATION], "/#/report?place=1-k");
}

#[tokio::test]
async fn a_photo_round_trips() {
    let site = site().await;
    let (_, item) = send(
        &site,
        Method::POST,
        "/api/items",
        KIM,
        json!({"title": "Crack"}),
    )
    .await;
    let id = item["id"].as_i64().unwrap();
    let boundary = "x-boundary";
    let png = b"\x89PNG\r\n\x1a\nnot really";
    let upload = |file: &[u8]| {
        let mut body = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"../crack.png\"\r\nContent-Type: image/png\r\n\r\n"
        )
        .into_bytes();
        body.extend_from_slice(file);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let mut req = request(Method::POST, &format!("/api/items/{id}/photos"), KIM, None);
        req.headers_mut().insert(
            header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}")
                .parse()
                .unwrap(),
        );
        *req.body_mut() = HttpBody::from(body);
        req
    };
    // a little too large, and more than the server reads at all
    for more in [1, 1024 * 1024] {
        let large = vec![0; crate::house::MAX_PHOTO_BYTES + more];
        let (status, refused) = call(&site, upload(&large)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(refused["code"], "too_large", "{refused}");
    }
    let (status, photo) = call(&site, upload(png)).await;
    assert_eq!(status, StatusCode::CREATED, "{photo}");
    assert_eq!(photo["file_name"], "crack.png");
    let url = photo["url"].as_str().unwrap().to_owned();
    let got = site
        .router
        .clone()
        .oneshot(request(Method::GET, &url, KIM, None))
        .await
        .unwrap();
    assert_eq!(got.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(
        &got.into_body().collect().await.unwrap().to_bytes()[..],
        png
    );
    let (_, detail) = get(&site, &format!("/api/items/{id}"), KIM).await;
    assert_eq!(detail["item"]["photos"], 1);
    // only who added it (or an admin) removes it
    let photo_id = photo["id"].as_str().unwrap();
    let remove = format!("/api/items/{id}/photos/{photo_id}");
    assert_eq!(
        call(
            &site,
            request(Method::DELETE, &remove, Some(("sam", "residents")), None)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&site, request(Method::DELETE, &remove, KIM, None))
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(get(&site, &url, KIM).await.0, StatusCode::NOT_FOUND);
}

#[test]
fn query_values_are_decoded() {
    let pairs = query_pairs(&RawQuery(Some("place=1%2Dk&x=a+b&bad=%zz&cut=%4".into())));
    assert_eq!(
        pairs,
        [
            ("place".to_owned(), "1-k".to_owned()),
            ("x".to_owned(), "a b".to_owned()),
            ("bad".to_owned(), "%zz".to_owned()),
            ("cut".to_owned(), "%4".to_owned()),
        ]
    );
}

// ── The language ────────────────────────────────────────────────────────────

/// What a browser asking for `path` in `lang` (its Accept-Language) gets to see.
async fn seen(
    site: &Site,
    path: &str,
    who: Option<(&str, &str)>,
    lang: &str,
) -> (StatusCode, String) {
    let mut req = request(Method::GET, path, who, None);
    req.headers_mut()
        .insert(header::ACCEPT_LANGUAGE, lang.parse().unwrap());
    let response = site.router.clone().oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn the_page_is_in_the_visitors_language() {
    let site = site().await;
    for (lang, code) in [("de-AT", "de"), ("en-GB", "en"), ("uk-UA,en;q=0.5", "uk")] {
        let (_, page) = seen(&site, "/", KIM, lang).await;
        assert!(page.contains(&format!("<html lang=\"{code}\">")), "{lang}");
        let (_, me) = seen(&site, "/api/me", KIM, lang).await;
        let me: Value = serde_json::from_str(&me).unwrap();
        assert_eq!(me["lang"], code, "{lang}");
    }
    // the page's own switcher
    let (_, page) = seen(&site, "/?lang=uk", KIM, "de").await;
    assert!(page.contains("<html lang=\"uk\">"));
}

#[tokio::test]
async fn a_page_refused_says_why_in_the_visitors_language() {
    let site = site().await;
    let guest = Some(("guest", "visitors"));
    for (path, who, status, texts) in [
        (
            "/",
            guest,
            StatusCode::FORBIDDEN,
            [
                "Dein Login darf diese Website nicht benutzen.",
                "Your login may not use this website.",
                "Твоєму обліковому запису не дозволено користуватися цим вебсайтом.",
            ],
        ),
        (
            "/q/r/1-k",
            None,
            StatusCode::UNAUTHORIZED,
            [
                "Melde dich mit deinem Login des Hauses an.",
                "Sign in with your house login.",
                "Увійди зі своїм обліковим записом будинку.",
            ],
        ),
        (
            "/q/r/9-z",
            KIM,
            StatusCode::NOT_FOUND,
            [
                "Diesen Ort gibt es im Haus nicht mehr.",
                "This place is not in the building any more.",
                "Цього місця в будинку вже немає.",
            ],
        ),
        (
            "/q/d/99",
            KIM,
            StatusCode::NOT_FOUND,
            [
                "Dieses Gerät ist nicht mehr in Betrieb.",
                "This device is not in service any more.",
                "Цей пристрій уже не використовується.",
            ],
        ),
    ] {
        for (lang, text) in ["de", "en", "uk"].into_iter().zip(texts) {
            let answer = seen(&site, path, who, lang).await;
            assert_eq!(answer, (status, text.to_owned()), "{path} {lang}");
        }
    }
}

/// strings.js as (language, its table).
fn strings() -> Vec<(&'static str, BTreeMap<&'static str, &'static str>)> {
    let (_, js) = page_asset("js/strings.js").unwrap();
    js.split("export const ")
        .skip(1)
        .map(|block| {
            let (lang, rest) = block.split_once(" = {").unwrap();
            let (mut rest, _) = rest.split_once("\n};").unwrap();
            let mut table = BTreeMap::new();
            loop {
                rest = rest.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
                if rest.is_empty() {
                    return (lang, table);
                }
                let (key, text) = rest.split_once(':').unwrap();
                let (text, after) = text
                    .trim_start()
                    .strip_prefix('\'')
                    .and_then(|t| t.split_once('\''))
                    .unwrap_or_else(|| panic!("{lang}: {key} is no text in single quotes"));
                let key = key.trim_matches('\'');
                assert!(!text.is_empty() && !text.contains('\\'), "{lang}: {key}");
                assert!(table.insert(key, text).is_none(), "{lang}: {key} twice");
                rest = after;
            }
        })
        .collect()
}

/// The `{…}` of a text.
fn placeholders(text: &str) -> BTreeSet<&str> {
    text.split('{')
        .skip(1)
        .map(|part| part.split_once('}').unwrap().0)
        .collect()
}

#[test]
fn every_text_of_the_page_is_there_in_every_language() {
    let tables = strings();
    let languages: Vec<&str> = tables.iter().map(|(lang, _)| *lang).collect();
    assert_eq!(languages, ["en", "de", "uk"]);
    let en = &tables[0].1;
    assert!(en.len() > 300, "{}", en.len());
    // Ukrainian counts have a form more
    let counts = en.keys().filter_map(|key| key.strip_suffix(".other"));
    let few: Vec<String> = counts.map(|key| format!("{key}.few")).collect();
    for (lang, table) in &tables {
        let mut keys: BTreeSet<&str> = en.keys().copied().collect();
        if *lang == "uk" {
            keys.extend(few.iter().map(String::as_str));
        }
        assert_eq!(
            table.keys().copied().collect::<BTreeSet<_>>(),
            keys,
            "{lang}"
        );
        for (key, text) in table {
            let count = key.strip_suffix(".one").or(key.strip_suffix(".few"));
            let model = count.map_or((*key).to_owned(), |key| format!("{key}.other"));
            let (mut own, mut wanted) = (placeholders(text), placeholders(en[model.as_str()]));
            // "every day" needs no number; in Ukrainian .one is for 21 too
            if key.ends_with(".one") && *lang != "uk" {
                own.remove("n");
                wanted.remove("n");
            }
            assert_eq!(own, wanted, "{lang}: {key}");
        }
    }
}

/// Every code an error of the API can have has the page's words, or those of a page refused.
#[test]
fn every_error_code_has_words() {
    let tables = strings();
    let mut codes = BTreeSet::new();
    for source in [
        include_str!("../store.rs"),
        include_str!("../house.rs"),
        include_str!("../web.rs"),
        include_str!("api.rs"),
        include_str!("qr.rs"),
    ] {
        for call in ["invalid(", "not_found(", ".code("] {
            for rest in source.split(call).skip(1) {
                let text = rest.trim_start().strip_prefix('"');
                let code = text.and_then(|t| t.split_once('"')).map_or("", |(c, _)| c);
                if !code.is_empty() && code.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                    codes.insert(code);
                }
            }
        }
    }
    assert!(
        codes.contains("no_item") && codes.contains("not_allowed"),
        "{codes:?}"
    );
    // a sign-in that expired has its own words, and the page is never without the proxy
    for code in codes.iter().filter(|c| !["sign_in", "proxy"].contains(c)) {
        assert!(
            tables[0].1.contains_key(format!("err.{code}").as_str()),
            "{code}"
        );
    }
}
