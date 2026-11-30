//! HTTP client: `http.get`, `http.post`, `http.put`, `http.patch`,
//! `http.delete` and `http.fetch(method, url, options)`.
//!
//! ```korr
//! let res = http.get("https://api.github.com/repos/rust-lang/rust")
//! print(res.status, res.json.stargazers_count)
//! let created = http.post("https://example.com/api", { json: { name: "Ana" }, headers: { authorization: "Bearer ..." } })
//! ```
//!
//! HTTPS uses rustls with the Mozilla root certificates; certificates are
//! always verified. Non-2xx statuses are returned (check `res.ok`), network
//! failures raise `HTTPError`.

use std::time::Duration;

use super::json::{decode as json_decode, encode_value};
use super::sys::url_encode;
use super::{arity, str_arg};
use crate::runtime::interp::{R, rt, rt_hint, type_error};
use crate::runtime::value::{Map, Value};

const MAX_RESPONSE: u64 = 50 * 1024 * 1024;

pub fn request(method: &str, url: &str, options: Option<&Value>) -> R<Value> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(rt_hint("HTTPError", format!("Invalid URL '{}'", url), "URLs must start with http:// or https://"));
    }
    let opts = match options {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Map(m)) => m.borrow().clone(),
        Some(v) => return Err(type_error(format!("http request options must be a map, got {}", v.type_name()))),
    };
    let timeout = match opts.get("timeout") {
        Some(Value::Int(ms)) if *ms > 0 => *ms as u64,
        _ => 30_000,
    };
    let mut full_url = url.to_string();
    if let Some(Value::Map(q)) = opts.get("query") {
        let pairs: Vec<String> =
            q.borrow().iter().map(|(k, v)| format!("{}={}", url_encode(k), url_encode(&v.to_display()))).collect();
        if !pairs.is_empty() {
            full_url.push(if full_url.contains('?') { '&' } else { '?' });
            full_url.push_str(&pairs.join("&"));
        }
    }
    let mut headers: Vec<(String, String)> = Vec::new();
    if let Some(Value::Map(h)) = opts.get("headers") {
        for (k, v) in h.borrow().iter() {
            headers.push((k.to_string(), v.to_display()));
        }
    }
    let has = |hs: &Vec<(String, String)>, name: &str| hs.iter().any(|(k, _)| k.eq_ignore_ascii_case(name));
    let body: Option<Vec<u8>> = if let Some(j) = opts.get("json") {
        if !has(&headers, "content-type") {
            headers.push(("content-type".into(), "application/json".into()));
        }
        Some(encode_value(j)?.into_bytes())
    } else if let Some(Value::Map(form)) = opts.get("form") {
        if !has(&headers, "content-type") {
            headers.push(("content-type".into(), "application/x-www-form-urlencoded".into()));
        }
        let enc: Vec<String> =
            form.borrow().iter().map(|(k, v)| format!("{}={}", url_encode(k), url_encode(&v.to_display()))).collect();
        Some(enc.join("&").into_bytes())
    } else {
        opts.get("body").map(|b| b.to_display().into_bytes())
    };

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_millis(timeout)))
        .user_agent(format!("korr/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut builder = ureq::http::Request::builder().method(method).uri(&full_url);
    for (k, v) in &headers {
        builder = builder.header(k.as_str(), v.as_str());
    }
    let fail = |e: String| rt("HTTPError", format!("{} {} failed: {}", method, url, e));
    let response = match body {
        Some(b) => agent.run(builder.body(b).map_err(|e| fail(e.to_string()))?),
        None => agent.run(builder.body(()).map_err(|e| fail(e.to_string()))?),
    }
    .map_err(|e| fail(e.to_string()))?;

    let status = response.status().as_u16() as i64;
    let mut hmap = Map::new();
    let mut content_type = String::new();
    for (k, v) in response.headers() {
        let val = String::from_utf8_lossy(v.as_bytes()).to_string();
        if k.as_str() == "content-type" {
            content_type = val.to_lowercase();
        }
        hmap.set(k.as_str(), Value::string(val));
    }
    let bytes =
        response.into_body().with_config().limit(MAX_RESPONSE).read_to_vec().map_err(|e| fail(e.to_string()))?;
    let text = String::from_utf8_lossy(&bytes).to_string();
    let json = if content_type.contains("json") { json_decode(&text).unwrap_or(Value::Null) } else { Value::Null };
    let mut out = Map::new();
    out.set("status", Value::Int(status));
    out.set("ok", Value::Bool((200..300).contains(&status)));
    out.set("headers", Value::map(hmap));
    out.set("body", Value::string(text));
    out.set("json", json);
    Ok(Value::map(out))
}

pub fn natives() -> Vec<(&'static str, Value)> {
    let mut v = Vec::new();
    for (name, method) in [("get", "GET"), ("post", "POST"), ("put", "PUT"), ("patch", "PATCH"), ("delete", "DELETE")] {
        let full = format!("http.{}", name);
        v.push((
            name,
            Value::native(&full.clone(), move |_, args| {
                arity(&full, &args, 1, 2)?;
                let url = str_arg(&full, &args, 0)?;
                request(method, &url, args.get(1))
            }),
        ));
    }
    v.push((
        "fetch",
        Value::native("http.fetch", |_, args| {
            arity("http.fetch", &args, 2, 3)?;
            let method = str_arg("http.fetch", &args, 0)?.to_uppercase();
            let url = str_arg("http.fetch", &args, 1)?;
            request(&method, &url, args.get(2))
        }),
    ));
    v
}
