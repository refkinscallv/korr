//! `multipart/form-data` request bodies: form fields and uploaded files.
//!
//! Each uploaded file becomes a map on `req.files`:
//!
//! ```korr
//! // no-check
//! app.post("/avatar", fn(req)
//!     let f = req.files.avatar                 // null when no file was sent
//!     f.save("{__dir__}/uploads/{f.filename}") // filename is already made safe
//!     return { name: f.filename, size: f.size, type: f.content_type })
//! ```
//!
//! The whole body is limited by `app.limit(bytes)` before it is parsed, so an
//! upload can never be larger than that.

use std::path::Path;
use std::rc::Rc;

use super::{arity, str_arg};
use crate::runtime::interp::{R, rt};
use crate::runtime::value::{Map, Value};

/// The boundary parameter of a `multipart/form-data` content type.
pub fn boundary(content_type: &str) -> Option<String> {
    let (kind, params) = content_type.split_once(';')?;
    if !kind.trim().eq_ignore_ascii_case("multipart/form-data") {
        return None;
    }
    params.split(';').find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        k.trim().eq_ignore_ascii_case("boundary").then(|| v.trim().trim_matches('"').to_string())
    })
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > hay.len() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// Value of `key="..."` in a Content-Disposition header.
fn disposition_param(header: &str, key: &str) -> Option<String> {
    header.split(';').skip(1).find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        k.trim().eq_ignore_ascii_case(key).then(|| v.trim().trim_matches('"').to_string())
    })
}

/// A file name that is safe to use in a path: the last path component,
/// letters, digits, `.`, `-` and `_` only, no leading dots, at most 100 bytes.
pub fn safe_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut out: String =
        base.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    while out.starts_with('.') {
        out.remove(0);
    }
    out.truncate(100);
    if out.is_empty() { "upload".to_string() } else { out }
}

fn file_value(field: &str, original: &str, content_type: &str, data: Vec<u8>) -> Value {
    let data = Rc::new(data);
    let mut m = Map::new();
    m.set("field", Value::str(field));
    m.set("filename", Value::string(safe_filename(original)));
    m.set("original_filename", Value::str(original));
    m.set("content_type", Value::str(if content_type.is_empty() { "application/octet-stream" } else { content_type }));
    m.set("size", Value::Int(data.len() as i64));
    let d = data.clone();
    m.set(
        "save",
        Value::native("file.save", move |_, args| {
            arity("file.save", &args, 1, 1)?;
            let path = str_arg("file.save", &args, 0)?;
            let p = Path::new(&*path);
            if let Some(parent) = p.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|e| rt("IOError", format!("Cannot create folder '{}': {}", parent.display(), e)))?;
            }
            std::fs::write(p, d.as_slice()).map_err(|e| rt("IOError", format!("Cannot write '{}': {}", path, e)))?;
            Ok(Value::Int(d.len() as i64))
        }),
    );
    m.set(
        "text",
        Value::native("file.text", move |_, args| {
            arity("file.text", &args, 0, 0)?;
            Ok(Value::string(String::from_utf8_lossy(&data).to_string()))
        }),
    );
    Value::map(m)
}

/// Parses a body into (form fields, files). A field or file name sent more
/// than once keeps the last value for fields and becomes an array for files.
pub fn parse(body: &[u8], boundary: &str) -> R<(Map, Map)> {
    let mut fields = Map::new();
    let mut files = Map::new();
    let delim = format!("--{}", boundary).into_bytes();
    let bad = || rt("ValueError", "Malformed multipart/form-data body");
    let mut pos = find(body, &delim, 0).ok_or_else(bad)? + delim.len();
    loop {
        if body[pos..].starts_with(b"--") {
            break; // closing delimiter
        }
        let start = if body[pos..].starts_with(b"\r\n") { pos + 2 } else { pos };
        let next = find(body, &delim, start).ok_or_else(bad)?;
        let part = &body[start..next];
        let part = part.strip_suffix(b"\r\n").unwrap_or(part);
        let head_end = find(part, b"\r\n\r\n", 0).ok_or_else(bad)?;
        let head = String::from_utf8_lossy(&part[..head_end]);
        let content = &part[head_end + 4..];
        let mut disposition = String::new();
        let mut content_type = String::new();
        for line in head.split("\r\n") {
            if let Some((k, v)) = line.split_once(':') {
                match k.trim().to_ascii_lowercase().as_str() {
                    "content-disposition" => disposition = v.trim().to_string(),
                    "content-type" => content_type = v.trim().to_string(),
                    _ => {}
                }
            }
        }
        if let Some(name) = disposition_param(&disposition, "name") {
            match disposition_param(&disposition, "filename") {
                Some(original) if !original.is_empty() || !content.is_empty() => {
                    let f = file_value(&name, &original, &content_type, content.to_vec());
                    let existing = files.get(&name).cloned();
                    match existing {
                        Some(Value::Array(a)) => a.borrow_mut().push(f),
                        Some(prev) => files.set(&name, Value::array(vec![prev, f])),
                        None => files.set(&name, f),
                    }
                }
                Some(_) => {} // an empty <input type="file">: no file chosen
                None => fields.set(&name, Value::string(String::from_utf8_lossy(content).to_string())),
            }
        }
        pos = next + delim.len();
    }
    Ok((fields, files))
}

/// Builds a multipart body (used by `app.request` in tests).
pub fn encode(fields: &[(String, String)], files: &[(String, String, String, Vec<u8>)]) -> (String, Vec<u8>) {
    let boundary = "korr-boundary-7f3a9c2e5b1d";
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    }
    for (name, filename, content_type, data) in files {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\n\
                 Content-Type: {content_type}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames_are_made_safe() {
        assert_eq!(safe_filename("../../etc/passwd"), "passwd");
        assert_eq!(safe_filename("C:\\Users\\a\\photo 1.png"), "photo_1.png");
        assert_eq!(safe_filename(".htaccess"), "htaccess");
        assert_eq!(safe_filename(""), "upload");
    }

    #[test]
    fn round_trip() {
        let (ct, body) = encode(
            &[("title".into(), "Hi".into())],
            &[("doc".into(), "a.txt".into(), "text/plain".into(), b"x\r\n--y".to_vec())],
        );
        let b = boundary(&ct).unwrap();
        let (fields, files) = parse(&body, &b).unwrap();
        assert_eq!(fields.get("title").unwrap().to_display(), "Hi");
        let Value::Map(f) = files.get("doc").unwrap() else { panic!() };
        assert_eq!(f.borrow().get("size").unwrap().to_display(), "6");
    }
}
