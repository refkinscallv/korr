//! Cookie sessions and CSRF protection for `http.app()`.
//!
//! `app.sessions(secret)` turns them on. The session lives in one cookie:
//!
//! ```text
//! base64url(json { "d": data, "c": csrf token, "e": expiry }) "." base64url(hmac_sha256(secret, payload))
//! ```
//!
//! The signature stops clients from changing the data; they can still read it,
//! so keep secrets (passwords, keys) out of the session and store an id instead.
//! A cookie whose signature or expiry does not check out is ignored, which gives
//! an empty session.
//!
//! CSRF: unless turned off, every POST, PUT, PATCH and DELETE request that is not
//! `application/json` must send the session's token, as a `_csrf` form field or
//! an `x-csrf-token` header. Browsers cannot send JSON across sites without the
//! site's permission (CORS), so JSON APIs are protected by the `SameSite=Lax`
//! cookie alone.

use std::time::{SystemTime, UNIX_EPOCH};

use super::crypto::{constant_time_eq, hex, hmac_sha256, random_bytes};
use super::json::{decode as json_decode, encode_value};
use super::sys::{base64_decode, base64_encode};
use crate::runtime::interp::{R, rt, rt_hint};
use crate::runtime::value::{Map, Value};

/// Browsers drop cookies larger than about 4 KB.
const MAX_COOKIE: usize = 4000;

#[derive(Clone)]
pub struct Config {
    secret: Vec<u8>,
    pub cookie: String,
    max_age: i64,
    secure: bool,
    pub csrf: bool,
}

pub fn configure(args: &[Value]) -> R<Config> {
    let secret = match args.first() {
        Some(Value::Str(s)) => s.to_string(),
        _ => return Err(rt("TypeError", "app.sessions() needs a secret string")),
    };
    if secret.len() < 32 {
        return Err(rt_hint(
            "ValueError",
            "The session secret must be at least 32 characters",
            "generate one once with crypto.token() and load it from an environment variable",
        ));
    }
    let opts = match args.get(1) {
        Some(Value::Map(m)) => m.borrow().clone(),
        _ => Map::new(),
    };
    let cookie = opts.get("cookie").map(|v| v.to_display()).unwrap_or_else(|| "korr_session".into());
    if cookie.is_empty() || !cookie.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(rt("ValueError", "Invalid session cookie name"));
    }
    let max_age = match opts.get("max_age") {
        Some(Value::Int(n)) if *n > 0 => *n,
        Some(_) => return Err(rt("ValueError", "max_age must be a positive number of seconds")),
        None => 7 * 24 * 3600,
    };
    Ok(Config {
        secret: secret.into_bytes(),
        cookie,
        max_age,
        secure: opts.get("secure").is_some_and(|v| v.truthy()),
        csrf: opts.get("csrf").map(|v| v.truthy()).unwrap_or(true),
    })
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn b64url(data: &[u8]) -> String {
    base64_encode(data).replace('+', "-").replace('/', "_").trim_end_matches('=').to_string()
}

fn unb64url(s: &str) -> Option<Vec<u8>> {
    let mut t = s.replace('-', "+").replace('_', "/");
    while t.len() % 4 != 0 {
        t.push('=');
    }
    base64_decode(&t)
}

pub fn new_token() -> R<String> {
    Ok(hex(&random_bytes(32)?))
}

/// A loaded session: the data map handed to the program, the CSRF token, and
/// the JSON it was loaded from (to see whether it changed).
pub struct Loaded {
    pub data: Value,
    pub csrf: String,
    original: String,
}

fn fingerprint(data: &Value, csrf: &str) -> R<String> {
    Ok(format!("{}|{}", encode_value(data)?, csrf))
}

pub fn load(cfg: &Config, cookie: Option<&str>) -> R<Loaded> {
    let decoded = cookie.and_then(|c| {
        let (payload, sig) = c.split_once('.')?;
        let expected = hmac_sha256(&cfg.secret, payload.as_bytes());
        if !constant_time_eq(&unb64url(sig)?, &expected) {
            return None;
        }
        let json = String::from_utf8(unb64url(payload)?).ok()?;
        let Value::Map(m) = json_decode(&json).ok()? else { return None };
        let m = m.borrow();
        match m.get("e") {
            Some(Value::Int(exp)) if *exp > now() => {}
            _ => return None,
        }
        let data = match m.get("d") {
            Some(d @ Value::Map(_)) => d.clone(),
            _ => return None,
        };
        let csrf = match m.get("c") {
            Some(Value::Str(s)) => s.to_string(),
            _ => String::new(),
        };
        Some((data, csrf))
    });
    let (data, csrf, original) = match decoded {
        Some((data, csrf)) => {
            let original = fingerprint(&data, &csrf)?;
            (data, csrf, original)
        }
        None => (Value::map(Map::new()), String::new(), String::new()),
    };
    let csrf = if csrf.is_empty() && cfg.csrf { new_token()? } else { csrf };
    Ok(Loaded { data, csrf, original })
}

/// The `Set-Cookie` value to send, or `None` when nothing changed.
pub fn save(cfg: &Config, s: &Loaded) -> R<Option<String>> {
    let empty = matches!(&s.data, Value::Map(m) if m.borrow().len() == 0);
    let current = fingerprint(&s.data, &s.csrf)?;
    if current == s.original {
        return Ok(None);
    }
    let attrs = format!("; Path=/; HttpOnly; SameSite=Lax{}", if cfg.secure { "; Secure" } else { "" });
    if empty && !cfg.csrf {
        // Session cleared: delete the cookie.
        return Ok(if s.original.is_empty() { None } else { Some(format!("{}=; Max-Age=0{}", cfg.cookie, attrs)) });
    }
    let mut payload = Map::new();
    payload.set("d", s.data.clone());
    payload.set("c", Value::string(s.csrf.clone()));
    payload.set("e", Value::Int(now() + cfg.max_age));
    let payload = b64url(encode_value(&Value::map(payload))?.as_bytes());
    let sig = b64url(&hmac_sha256(&cfg.secret, payload.as_bytes()));
    let value = format!("{}={}.{}; Max-Age={}{}", cfg.cookie, payload, sig, cfg.max_age, attrs);
    if value.len() > MAX_COOKIE {
        return Err(rt_hint(
            "ValueError",
            format!("Session data is too large for a cookie ({} bytes, limit about 4 KB)", value.len()),
            "store an id in the session and keep the data in the database",
        ));
    }
    Ok(Some(value))
}

/// True when a request with this method and content type must carry a CSRF token.
pub fn needs_csrf(method: &str, content_type: &str) -> bool {
    matches!(method, "POST" | "PUT" | "PATCH" | "DELETE") && !content_type.starts_with("application/json")
}

pub fn token_matches(expected: &str, sent: Option<&str>) -> bool {
    match sent {
        Some(t) => !expected.is_empty() && constant_time_eq(t.as_bytes(), expected.as_bytes()),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        configure(&[Value::str("0123456789abcdef0123456789abcdef")]).unwrap()
    }

    #[test]
    fn round_trip_and_tamper() {
        let c = cfg();
        let s = load(&c, None).unwrap();
        if let Value::Map(m) = &s.data {
            m.borrow_mut().set("user", Value::Int(7));
        }
        let header = save(&c, &s).unwrap().unwrap();
        let value = header.split(';').next().unwrap().split_once('=').unwrap().1;
        let back = load(&c, Some(value)).unwrap();
        assert_eq!(back.data.to_display(), "{ user: 7 }");
        assert_eq!(back.csrf, s.csrf);
        // unchanged session: no new cookie
        assert!(save(&c, &back).unwrap().is_none());
        // a changed payload with the old signature is ignored
        let (p, sig) = value.split_once('.').unwrap();
        let forged = format!("{}A.{}", p, sig);
        assert_eq!(load(&c, Some(&forged)).unwrap().data.to_display(), "{}");
    }

    #[test]
    fn short_secret_is_rejected() {
        assert!(configure(&[Value::str("short")]).is_err());
    }
}
