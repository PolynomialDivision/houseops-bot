//! QR codes: a stable link per room and per device (`/q/r/<room>`, `/q/d/<device>`) that opens
//! the report form for it, through the house's login like every page; and, for admins, the
//! codes to print as SVG, with the place's name under each.

use axum::{
    extract::{Path, RawQuery, State},
    http::{header, HeaderMap, HeaderValue},
    response::{IntoResponse, Redirect, Response},
    Json,
};
use mxbot_common::web::site;
use serde_json::{json, Value};

use super::{refused, ApiError, Web, WebState, Who};
use crate::store;

/// `/q/r/<room>` → the report form for that place.
pub async fn room_link(
    State(web): State<WebState>,
    who: Result<Who, ApiError>,
    headers: HeaderMap,
    query: RawQuery,
    Path(room): Path<String>,
) -> Response {
    match who.and_then(|_| room_form(&web, &room)) {
        Ok(form) => form.into_response(),
        Err(error) => refused(error, &headers, &query),
    }
}

fn room_form(web: &Web, room: &str) -> Result<Redirect, ApiError> {
    let places = web
        .house
        .places()
        .ok_or_else(|| ApiError::not_found("There is no building model.").code("no_building"))?;
    if !places.exists(room) {
        return Err(
            ApiError::not_found("This place is not in the building any more.").code("no_place"),
        );
    }
    Ok(Redirect::to(&format!("/#/report?place={}", encode(room))))
}

/// `/q/d/<device>` → the report form for that device.
pub async fn device_link(
    State(web): State<WebState>,
    who: Result<Who, ApiError>,
    headers: HeaderMap,
    query: RawQuery,
    Path(device): Path<i64>,
) -> Response {
    let form = match who {
        Ok(_) => device_form(&web, device).await,
        Err(error) => Err(error),
    };
    match form {
        Ok(form) => form.into_response(),
        Err(error) => refused(error, &headers, &query),
    }
}

async fn device_form(web: &Web, device: i64) -> Result<Redirect, ApiError> {
    let found = web.house.read(move |c| store::device(c, device)).await?;
    if found.is_none_or(|d| d.retired_at.is_some()) {
        return Err(
            ApiError::not_found("This device is not in service any more.").code("no_device"),
        );
    }
    Ok(Redirect::to(&format!("/#/report?device={device}")))
}

/// Every code there is to print: the building's rooms (not removed ones) and the devices in
/// service.
pub async fn list(State(web): State<WebState>, who: Who) -> Result<Json<Value>, ApiError> {
    who.must_be_admin()?;
    let base = web.public_url();
    let mut codes = Vec::new();
    if let Some(places) = web.house.places() {
        for room in places.rooms() {
            codes.push(json!({
                "kind": "room",
                "id": room.id,
                "label": places.label(&room.id, true),
                "url": format!("{base}/q/r/{}", encode(&room.id)),
                "svg": format!("/api/qr/room/{}", encode(&room.id)),
            }));
        }
    }
    let devices = web.house.read(|c| store::devices(c, false)).await?;
    for d in devices {
        codes.push(json!({
            "kind": "device",
            "id": d.id,
            "label": d.name,
            "url": format!("{base}/q/d/{}", d.id),
            "svg": format!("/api/qr/device/{}", d.id),
        }));
    }
    Ok(Json(json!({ "codes": codes })))
}

pub async fn room_svg(
    State(web): State<WebState>,
    who: Who,
    Path(room): Path<String>,
) -> Result<Response, ApiError> {
    who.must_be_admin()?;
    let places = web
        .house
        .places()
        .ok_or_else(|| ApiError::not_found("There is no building model."))?;
    let label = places
        .label(&room, true)
        .filter(|_| places.room(&room).is_some())
        .ok_or_else(|| ApiError::not_found("No such room."))?;
    let url = format!("{}/q/r/{}", web.public_url(), encode(&room));
    svg_response(&url, &label)
}

pub async fn device_svg(
    State(web): State<WebState>,
    who: Who,
    Path(device): Path<i64>,
) -> Result<Response, ApiError> {
    who.must_be_admin()?;
    let d = web
        .house
        .read(move |c| store::device(c, device))
        .await?
        .filter(|d| d.retired_at.is_none())
        .ok_or_else(|| ApiError::not_found("No such device."))?;
    let url = format!("{}/q/d/{}", web.public_url(), d.id);
    svg_response(&url, &d.name)
}

fn svg_response(url: &str, label: &str) -> Result<Response, ApiError> {
    let svg = svg(url, label).map_err(|e| ApiError::bad(format!("No QR code for that: {e}")))?;
    let mut response = svg.into_response();
    let headers = response.headers_mut();
    site::page_headers(headers, "default-src 'none'; style-src 'unsafe-inline'");
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("image/svg+xml"),
    );
    Ok(response)
}

/// A printable code for `url` with `label` under it: one path of dark modules, a quiet zone of
/// four, in module units.
pub fn svg(url: &str, label: &str) -> Result<String, qrcode::types::QrError> {
    let code = qrcode::QrCode::with_error_correction_level(url, qrcode::EcLevel::M)?;
    let width = code.width();
    let quiet = 4;
    let size = width + 2 * quiet;
    let mut path = String::new();
    for (i, color) in code.to_colors().iter().enumerate() {
        if *color == qrcode::Color::Dark {
            let (x, y) = (i % width + quiet, i / width + quiet);
            path.push_str(&format!("M{x} {y}h1v1h-1z"));
        }
    }
    let text_height = 6;
    let label = mxbot_common::format::html_escape(label);
    Ok(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {height}" width="{px}" height="{px_h}" shape-rendering="crispEdges"><rect width="{size}" height="{height}" fill="#fff"/><path d="{path}" fill="#000"/><text x="{mid}" y="{text_y}" font-family="sans-serif" font-size="2.6" text-anchor="middle" fill="#000">{label}</text></svg>"##,
        height = size + text_height,
        px = size * 8,
        px_h = (size + text_height) * 8,
        mid = size as f64 / 2.0,
        text_y = size + 3,
    ))
}

/// A path segment or query value, percent-encoded but for what is safe in both.
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_an_svg_with_its_label_escaped() {
        let svg = svg("https://house.example.org/q/r/1-k", "Kim's <room>").unwrap();
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(
            svg.contains("Kim&#x27;s &lt;room&gt;") || svg.contains("Kim&#39;s &lt;room&gt;"),
            "{svg}"
        );
        assert!(
            svg.contains("<path d=\"M4 4h1v1h-1z"),
            "the finder pattern's corner"
        );
        assert_eq!(encode("1-a03 x/y"), "1-a03%20x%2Fy");
    }
}
