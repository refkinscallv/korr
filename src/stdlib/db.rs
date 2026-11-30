//! `db` module: one API for SQLite, PostgreSQL and MySQL / MariaDB.
//!
//! ```korr
//! let conn = db.open("sqlite:app.db")              // or postgres://... / mysql://...
//! conn.exec("CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY, email TEXT)")
//! conn.exec("INSERT INTO users (email) VALUES (?)", ["ana@example.com"])
//! let rows = conn.query("SELECT * FROM users WHERE id = :id", { id: 1 })
//! ```
//!
//! Values are always sent as bound parameters (never spliced into the SQL
//! text), so SQL injection through values is impossible.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use super::json::{decode as json_decode, encode_value};
use super::{arity, fn_arg, make_module, str_arg};
use crate::runtime::interp::{Flow, Interp, R, rt, rt_hint, type_error};
use crate::runtime::value::{Map, Value};

/// Driver-neutral value used for parameters and results.
#[derive(Debug, Clone)]
pub enum DbVal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    /// JSON text (from json/jsonb columns, or maps/arrays sent as parameters)
    Json(String),
}

impl DbVal {
    #[allow(dead_code)]
    fn as_text(&self) -> Option<String> {
        Some(match self {
            DbVal::Null => return None,
            DbVal::Bool(b) => b.to_string(),
            DbVal::Int(n) => n.to_string(),
            DbVal::Float(f) => crate::runtime::value::fmt_float(*f),
            DbVal::Text(s) | DbVal::Json(s) => s.clone(),
        })
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Sqlite,
    Postgres,
    Mysql,
}

enum Conn {
    #[cfg(feature = "sqlite")]
    Sqlite(rusqlite::Connection),
    #[cfg(feature = "postgres")]
    Postgres(postgres::Client),
    #[cfg(feature = "mysql")]
    Mysql(mysql::Conn),
    /// Keeps the enum non-empty when Korr is built without any driver.
    #[allow(dead_code)]
    Never(std::convert::Infallible),
}

fn db_err(msg: impl Into<String>) -> Flow {
    rt("DatabaseError", msg)
}

// ---------- placeholders ----------

/// Rewrites placeholders for the target driver.
/// * array params: `?` placeholders (rewritten to `$1, $2` for PostgreSQL)
/// * map params:   `:name` placeholders (rewritten to `?` / `$n`)
///
/// Quoted strings, quoted identifiers and comments are left untouched.
fn prepare_sql(sql: &str, kind: Kind, params: &Value) -> R<(String, Vec<DbVal>)> {
    let named = match params {
        Value::Map(m) => Some(m.borrow().clone()),
        _ => None,
    };
    let positional: Vec<Value> = match params {
        Value::Null => Vec::new(),
        Value::Array(a) => a.borrow().clone(),
        Value::Map(_) => Vec::new(),
        other => {
            return Err(rt_hint(
                "TypeError",
                format!("SQL parameters must be an array or a map, got {}", other.type_name()),
                "conn.query(\"... WHERE id = ?\", [id]) or conn.query(\"... WHERE id = :id\", { id: id })",
            ));
        }
    };
    let chars: Vec<char> = sql.chars().collect();
    let mut out = String::with_capacity(sql.len() + 8);
    let mut vals = Vec::new();
    let mut count = 0usize;
    let mut i = 0;
    let push_placeholder = |out: &mut String, n: usize| {
        if kind == Kind::Postgres {
            out.push_str(&format!("${}", n));
        } else {
            out.push('?');
        }
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' | '"' | '`' => {
                out.push(c);
                i += 1;
                while i < chars.len() {
                    out.push(chars[i]);
                    if chars[i] == c {
                        if chars.get(i + 1) == Some(&c) {
                            out.push(c);
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            '-' if chars.get(i + 1) == Some(&'-') => {
                while i < chars.len() && chars[i] != '\n' {
                    out.push(chars[i]);
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    out.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() {
                    out.push_str("*/");
                    i += 2;
                }
            }
            '?' if named.is_none() => {
                count += 1;
                let v = positional.get(count - 1).ok_or_else(|| {
                    rt(
                        "DatabaseError",
                        format!("SQL has more '?' placeholders than the {} value(s) given", positional.len()),
                    )
                })?;
                vals.push(to_dbval(v)?);
                push_placeholder(&mut out, count);
                i += 1;
            }
            ':' if chars.get(i + 1) == Some(&':') => {
                out.push_str("::");
                i += 2;
            }
            ':' if named.is_some() && chars.get(i + 1).is_some_and(|c| c.is_alphabetic() || *c == '_') => {
                let start = i + 1;
                let mut j = start;
                while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                    j += 1;
                }
                let name: String = chars[start..j].iter().collect();
                let m = named.as_ref().unwrap();
                let v = m
                    .get(&name)
                    .ok_or_else(|| rt("DatabaseError", format!("No value given for SQL parameter ':{}'", name)))?;
                count += 1;
                vals.push(to_dbval(v)?);
                push_placeholder(&mut out, count);
                i = j;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    if named.is_none() && count < positional.len() {
        return Err(rt(
            "DatabaseError",
            format!("SQL has {} '?' placeholder(s) but {} value(s) were given", count, positional.len()),
        ));
    }
    Ok((out, vals))
}

fn to_dbval(v: &Value) -> R<DbVal> {
    Ok(match v {
        Value::Null => DbVal::Null,
        Value::Bool(b) => DbVal::Bool(*b),
        Value::Int(n) => DbVal::Int(*n),
        Value::Float(f) => DbVal::Float(*f),
        Value::Str(s) | Value::Html(s) => DbVal::Text(s.to_string()),
        Value::Array(_) | Value::Map(_) | Value::Instance(_) => DbVal::Json(encode_value(v)?),
        other => return Err(type_error(format!("Cannot use {} as an SQL parameter", other.type_name()))),
    })
}

fn from_dbval(v: DbVal) -> Value {
    match v {
        DbVal::Null => Value::Null,
        DbVal::Bool(b) => Value::Bool(b),
        DbVal::Int(n) => Value::Int(n),
        DbVal::Float(f) => Value::Float(f),
        DbVal::Text(s) => Value::string(s),
        DbVal::Json(s) => json_decode(&s).unwrap_or_else(|_| Value::string(s)),
    }
}

// ---------- drivers ----------

type Rows = (Vec<String>, Vec<Vec<DbVal>>);

impl Conn {
    fn kind(&self) -> Kind {
        match self {
            #[cfg(feature = "sqlite")]
            Conn::Sqlite(_) => Kind::Sqlite,
            #[cfg(feature = "postgres")]
            Conn::Postgres(_) => Kind::Postgres,
            #[cfg(feature = "mysql")]
            Conn::Mysql(_) => Kind::Mysql,
            Conn::Never(n) => match *n {},
        }
    }

    /// Returns (affected rows, last insert id).
    fn exec(&mut self, sql: &str, params: Vec<DbVal>) -> Result<(i64, Option<i64>), String> {
        match self {
            #[cfg(feature = "sqlite")]
            Conn::Sqlite(c) => sqlite_impl::exec(c, sql, params),
            #[cfg(feature = "postgres")]
            Conn::Postgres(c) => pg_impl::exec(c, sql, params),
            #[cfg(feature = "mysql")]
            Conn::Mysql(c) => mysql_impl::exec(c, sql, params),
            Conn::Never(n) => {
                let _ = (sql, params);
                match *n {}
            }
        }
    }

    fn query(&mut self, sql: &str, params: Vec<DbVal>) -> Result<Rows, String> {
        match self {
            #[cfg(feature = "sqlite")]
            Conn::Sqlite(c) => sqlite_impl::query(c, sql, params),
            #[cfg(feature = "postgres")]
            Conn::Postgres(c) => pg_impl::query(c, sql, params),
            #[cfg(feature = "mysql")]
            Conn::Mysql(c) => mysql_impl::query(c, sql, params),
            Conn::Never(n) => {
                let _ = (sql, params);
                match *n {}
            }
        }
    }
}

#[cfg(feature = "sqlite")]
mod sqlite_impl {
    use super::{DbVal, Rows};
    use rusqlite::types::{Value as SV, ValueRef};

    fn param(v: DbVal) -> SV {
        match v {
            DbVal::Null => SV::Null,
            DbVal::Bool(b) => SV::Integer(b as i64),
            DbVal::Int(n) => SV::Integer(n),
            DbVal::Float(f) => SV::Real(f),
            DbVal::Text(s) | DbVal::Json(s) => SV::Text(s),
        }
    }

    pub fn open(path: &str) -> Result<rusqlite::Connection, String> {
        let c =
            if path == ":memory:" { rusqlite::Connection::open_in_memory() } else { rusqlite::Connection::open(path) }
                .map_err(|e| e.to_string())?;
        c.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
        c.execute_batch("PRAGMA foreign_keys = ON;").map_err(|e| e.to_string())?;
        Ok(c)
    }

    pub fn exec(c: &mut rusqlite::Connection, sql: &str, params: Vec<DbVal>) -> Result<(i64, Option<i64>), String> {
        let affected = if params.is_empty() {
            c.execute_batch(sql).map_err(|e| e.to_string())?;
            c.changes() as i64
        } else {
            let mut stmt = c.prepare(sql).map_err(|e| e.to_string())?;
            stmt.execute(rusqlite::params_from_iter(params.into_iter().map(param))).map_err(|e| e.to_string())? as i64
        };
        let id = c.last_insert_rowid();
        Ok((affected, if id > 0 { Some(id) } else { None }))
    }

    pub fn query(c: &mut rusqlite::Connection, sql: &str, params: Vec<DbVal>) -> Result<Rows, String> {
        let mut stmt = c.prepare(sql).map_err(|e| e.to_string())?;
        let cols: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let mut rows =
            stmt.query(rusqlite::params_from_iter(params.into_iter().map(param))).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let mut vals = Vec::with_capacity(cols.len());
            for i in 0..cols.len() {
                vals.push(match row.get_ref(i).map_err(|e| e.to_string())? {
                    ValueRef::Null => DbVal::Null,
                    ValueRef::Integer(n) => DbVal::Int(n),
                    ValueRef::Real(f) => DbVal::Float(f),
                    ValueRef::Text(t) => DbVal::Text(String::from_utf8_lossy(t).to_string()),
                    ValueRef::Blob(b) => DbVal::Text(crate::stdlib::crypto::hex(b)),
                });
            }
            out.push(vals);
        }
        Ok((cols, out))
    }
}

#[cfg(feature = "postgres")]
mod pg_impl {
    use super::{DbVal, Rows};
    use bytes::BytesMut;
    use postgres::types::{Format, FromSql, IsNull, ToSql, Type};
    use std::error::Error;

    type BoxErr = Box<dyn Error + Sync + Send>;

    /// Every parameter is sent in PostgreSQL's *text* format, so the server
    /// converts it to whatever type the column or expression expects
    /// (int4, numeric, timestamptz, uuid, jsonb, ...).
    #[derive(Debug)]
    struct Param(Option<String>);

    impl ToSql for Param {
        fn to_sql(&self, _ty: &Type, out: &mut BytesMut) -> Result<IsNull, BoxErr> {
            match &self.0 {
                None => Ok(IsNull::Yes),
                Some(s) => {
                    out.extend_from_slice(s.as_bytes());
                    Ok(IsNull::No)
                }
            }
        }
        fn accepts(_ty: &Type) -> bool {
            true
        }
        fn encode_format(&self, _ty: &Type) -> Format {
            Format::Text
        }
        postgres::types::to_sql_checked!();
    }

    struct Out(DbVal);

    fn be<const N: usize>(raw: &[u8]) -> Result<[u8; N], BoxErr> {
        raw.get(..N).and_then(|s| s.try_into().ok()).ok_or_else(|| "short value".into())
    }

    const PG_EPOCH_DAYS: i64 = 10_957; // 2000-01-01 minus 1970-01-01

    fn date_str(days_since_2000: i64) -> String {
        let (y, m, d) = crate::stdlib::sys::civil_from_days(days_since_2000 + PG_EPOCH_DAYS);
        format!("{:04}-{:02}-{:02}", y, m, d)
    }

    fn time_str(micros: i64) -> String {
        let secs = micros.div_euclid(1_000_000);
        let frac = micros.rem_euclid(1_000_000);
        let base = format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60);
        if frac == 0 { base } else { format!("{}.{:06}", base, frac).trim_end_matches('0').to_string() }
    }

    fn timestamp_str(micros: i64, utc: bool) -> String {
        let day = micros.div_euclid(86_400_000_000);
        let rest = micros.rem_euclid(86_400_000_000);
        format!("{}{}{}{}", date_str(day), if utc { "T" } else { " " }, time_str(rest), if utc { "Z" } else { "" })
    }

    pub(super) fn numeric_str(raw: &[u8]) -> Result<String, BoxErr> {
        let nd = i16::from_be_bytes(be(raw)?) as usize;
        let weight = i16::from_be_bytes(be(&raw[2..])?) as i64;
        let sign = u16::from_be_bytes(be(&raw[4..])?);
        let dscale = u16::from_be_bytes(be(&raw[6..])?) as usize;
        if sign == 0xC000 {
            return Ok("NaN".into());
        }
        let digits: Vec<i64> = (0..nd).map(|i| i16::from_be_bytes([raw[8 + 2 * i], raw[9 + 2 * i]]) as i64).collect();
        let digit = |idx: i64| if idx >= 0 && (idx as usize) < digits.len() { digits[idx as usize] } else { 0 };
        let mut s = String::new();
        if sign == 0x4000 {
            s.push('-');
        }
        if weight < 0 {
            s.push('0');
        } else {
            for i in 0..=weight {
                if i == 0 { s.push_str(&digit(i).to_string()) } else { s.push_str(&format!("{:04}", digit(i))) }
            }
        }
        if dscale > 0 {
            let mut frac = String::new();
            let mut idx = weight + 1;
            while frac.len() < dscale {
                frac.push_str(&format!("{:04}", digit(idx)));
                idx += 1;
            }
            frac.truncate(dscale);
            s.push('.');
            s.push_str(&frac);
        }
        Ok(s)
    }

    impl<'a> FromSql<'a> for Out {
        fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, BoxErr> {
            let v = match *ty {
                Type::BOOL => DbVal::Bool(raw.first().copied().unwrap_or(0) != 0),
                Type::INT2 => DbVal::Int(i16::from_be_bytes(be(raw)?) as i64),
                Type::INT4 => DbVal::Int(i32::from_be_bytes(be(raw)?) as i64),
                Type::INT8 => DbVal::Int(i64::from_be_bytes(be(raw)?)),
                Type::OID => DbVal::Int(u32::from_be_bytes(be(raw)?) as i64),
                Type::FLOAT4 => DbVal::Float(f32::from_be_bytes(be(raw)?) as f64),
                Type::FLOAT8 => DbVal::Float(f64::from_be_bytes(be(raw)?)),
                Type::NUMERIC => DbVal::Text(numeric_str(raw)?),
                Type::DATE => DbVal::Text(date_str(i32::from_be_bytes(be(raw)?) as i64)),
                Type::TIME => DbVal::Text(time_str(i64::from_be_bytes(be(raw)?))),
                Type::TIMESTAMP => DbVal::Text(timestamp_str(i64::from_be_bytes(be(raw)?), false)),
                Type::TIMESTAMPTZ => DbVal::Text(timestamp_str(i64::from_be_bytes(be(raw)?), true)),
                Type::UUID => {
                    let h = crate::stdlib::crypto::hex(raw);
                    if h.len() != 32 {
                        return Err("bad uuid".into());
                    }
                    DbVal::Text(format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
                }
                Type::JSON => DbVal::Json(String::from_utf8_lossy(raw).to_string()),
                Type::JSONB => DbVal::Json(String::from_utf8_lossy(raw.get(1..).unwrap_or_default()).to_string()),
                Type::BYTEA => DbVal::Text(crate::stdlib::crypto::hex(raw)),
                _ => match std::str::from_utf8(raw) {
                    Ok(s) => DbVal::Text(s.to_string()),
                    Err(_) => DbVal::Text(crate::stdlib::crypto::hex(raw)),
                },
            };
            Ok(Out(v))
        }
        fn from_sql_null(_ty: &Type) -> Result<Self, BoxErr> {
            Ok(Out(DbVal::Null))
        }
        fn accepts(_ty: &Type) -> bool {
            true
        }
    }

    fn params(vals: &[DbVal]) -> Vec<Param> {
        vals.iter().map(|v| Param(v.as_text())).collect()
    }

    fn err(e: postgres::Error) -> String {
        match e.as_db_error() {
            Some(db) => db.message().to_string(),
            None => e.to_string(),
        }
    }

    pub fn exec(c: &mut postgres::Client, sql: &str, vals: Vec<DbVal>) -> Result<(i64, Option<i64>), String> {
        if vals.is_empty() {
            c.batch_execute(sql).map_err(err)?;
            return Ok((0, None));
        }
        let ps = params(&vals);
        let refs: Vec<&(dyn ToSql + Sync)> = ps.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        let n = c.execute(sql, &refs).map_err(err)?;
        Ok((n as i64, None))
    }

    pub fn query(c: &mut postgres::Client, sql: &str, vals: Vec<DbVal>) -> Result<Rows, String> {
        let ps = params(&vals);
        let refs: Vec<&(dyn ToSql + Sync)> = ps.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
        let stmt = c.prepare(sql).map_err(err)?;
        let cols: Vec<String> = stmt.columns().iter().map(|c| c.name().to_string()).collect();
        let rows = c.query(&stmt, &refs).map_err(err)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let mut vals = Vec::with_capacity(cols.len());
            for i in 0..cols.len() {
                let Out(v) = row.try_get::<_, Out>(i).map_err(err)?;
                vals.push(v);
            }
            out.push(vals);
        }
        Ok((cols, out))
    }
}

#[cfg(feature = "mysql")]
mod mysql_impl {
    use super::{DbVal, Rows};
    use mysql::Value as MV;
    use mysql::consts::ColumnType as CT;
    use mysql::prelude::Queryable;

    fn param(v: DbVal) -> MV {
        match v {
            DbVal::Null => MV::NULL,
            DbVal::Bool(b) => MV::Int(b as i64),
            DbVal::Int(n) => MV::Int(n),
            DbVal::Float(f) => MV::Double(f),
            DbVal::Text(s) | DbVal::Json(s) => MV::Bytes(s.into_bytes()),
        }
    }

    fn convert(v: MV, ty: CT) -> DbVal {
        match v {
            MV::NULL => DbVal::Null,
            MV::Int(n) => DbVal::Int(n),
            MV::UInt(n) => {
                if n <= i64::MAX as u64 {
                    DbVal::Int(n as i64)
                } else {
                    DbVal::Float(n as f64)
                }
            }
            MV::Float(f) => DbVal::Float(f as f64),
            MV::Double(f) => DbVal::Float(f),
            MV::Date(y, mo, d, h, mi, s, us) => {
                let base = if ty == CT::MYSQL_TYPE_DATE {
                    format!("{:04}-{:02}-{:02}", y, mo, d)
                } else {
                    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, mo, d, h, mi, s)
                };
                DbVal::Text(if us > 0 { format!("{}.{:06}", base, us) } else { base })
            }
            MV::Time(neg, days, h, mi, s, _) => {
                DbVal::Text(format!("{}{:02}:{:02}:{:02}", if neg { "-" } else { "" }, days * 24 + h as u32, mi, s))
            }
            MV::Bytes(b) => {
                let text = String::from_utf8_lossy(&b).to_string();
                match ty {
                    CT::MYSQL_TYPE_TINY
                    | CT::MYSQL_TYPE_SHORT
                    | CT::MYSQL_TYPE_LONG
                    | CT::MYSQL_TYPE_LONGLONG
                    | CT::MYSQL_TYPE_INT24
                    | CT::MYSQL_TYPE_YEAR => text.parse().map(DbVal::Int).unwrap_or(DbVal::Text(text)),
                    CT::MYSQL_TYPE_FLOAT | CT::MYSQL_TYPE_DOUBLE => {
                        text.parse().map(DbVal::Float).unwrap_or(DbVal::Text(text))
                    }
                    CT::MYSQL_TYPE_JSON => DbVal::Json(text),
                    _ => DbVal::Text(text),
                }
            }
        }
    }

    fn err(e: mysql::Error) -> String {
        match e {
            mysql::Error::MySqlError(m) => m.message,
            other => other.to_string(),
        }
    }

    pub fn exec(c: &mut mysql::Conn, sql: &str, vals: Vec<DbVal>) -> Result<(i64, Option<i64>), String> {
        if vals.is_empty() {
            c.query_drop(sql).map_err(err)?;
        } else {
            c.exec_drop(sql, mysql::Params::Positional(vals.into_iter().map(param).collect())).map_err(err)?;
        }
        let id = c.last_insert_id();
        Ok((c.affected_rows() as i64, if id > 0 { Some(id as i64) } else { None }))
    }

    pub fn query(c: &mut mysql::Conn, sql: &str, vals: Vec<DbVal>) -> Result<Rows, String> {
        let mut cols: Vec<String> = Vec::new();
        let mut out = Vec::new();
        let mut collect = |row: mysql::Row| {
            let types: Vec<CT> = row.columns_ref().iter().map(|c| c.column_type()).collect();
            if cols.is_empty() {
                cols = row.columns_ref().iter().map(|c| c.name_str().to_string()).collect();
            }
            out.push(row.unwrap().into_iter().zip(types).map(|(v, t)| convert(v, t)).collect::<Vec<_>>());
        };
        if vals.is_empty() {
            for row in c.query_iter(sql).map_err(err)? {
                collect(row.map_err(err)?);
            }
        } else {
            let params = mysql::Params::Positional(vals.into_iter().map(param).collect());
            for row in c.exec_iter(sql, params).map_err(err)? {
                collect(row.map_err(err)?);
            }
        }
        Ok((cols, out))
    }
}

// ---------- opening ----------

fn open(url: &str) -> R<Conn> {
    let lower = url.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("sqlite:").map(|_| &url[7..]) {
        #[cfg(feature = "sqlite")]
        {
            let path = rest.strip_prefix("//").unwrap_or(rest);
            let path = if path.is_empty() { ":memory:" } else { path };
            return sqlite_impl::open(path)
                .map(Conn::Sqlite)
                .map_err(|e| db_err(format!("Cannot open SQLite database '{}': {}", path, e)));
        }
        #[cfg(not(feature = "sqlite"))]
        {
            let _ = rest;
            return Err(db_err("This Korr was built without SQLite support (feature 'sqlite')"));
        }
    }
    if lower.starts_with("postgres://") || lower.starts_with("postgresql://") {
        #[cfg(feature = "postgres")]
        {
            return postgres::Client::connect(url, postgres::NoTls)
                .map(Conn::Postgres)
                .map_err(|e| db_err(format!("Cannot connect to PostgreSQL: {}", e)));
        }
        #[cfg(not(feature = "postgres"))]
        return Err(db_err("This Korr was built without PostgreSQL support (feature 'postgres')"));
    }
    if lower.starts_with("mysql://") || lower.starts_with("mariadb://") {
        #[cfg(feature = "mysql")]
        {
            let fixed =
                if lower.starts_with("mariadb://") { format!("mysql://{}", &url[10..]) } else { url.to_string() };
            let opts = mysql::Opts::from_url(&fixed).map_err(|e| db_err(format!("Invalid MySQL URL: {}", e)))?;
            return mysql::Conn::new(opts)
                .map(Conn::Mysql)
                .map_err(|e| db_err(format!("Cannot connect to MySQL: {}", e)));
        }
        #[cfg(not(feature = "mysql"))]
        return Err(db_err("This Korr was built without MySQL support (feature 'mysql')"));
    }
    Err(rt_hint(
        "DatabaseError",
        "Unknown database URL",
        "use sqlite:app.db, sqlite::memory:, postgres://user:pass@host/db or mysql://user:pass@host/db",
    ))
}

type Shared = Rc<RefCell<Option<Conn>>>;

fn with_conn<T>(conn: &Shared, f: impl FnOnce(&mut Conn) -> R<T>) -> R<T> {
    let mut guard = conn.borrow_mut();
    match guard.as_mut() {
        Some(c) => f(c),
        None => Err(db_err("The database connection is closed")),
    }
}

fn rows_to_value(cols: Vec<String>, rows: Vec<Vec<DbVal>>) -> Vec<Value> {
    let keys: Vec<Rc<str>> = cols.iter().map(|c| Rc::from(c.as_str())).collect();
    rows.into_iter()
        .map(|r| {
            let mut m = Map::new();
            for (k, v) in keys.iter().zip(r) {
                m.insert(k.clone(), from_dbval(v));
            }
            Value::map(m)
        })
        .collect()
}

fn run_query(conn: &Shared, name: &str, args: &[Value]) -> R<Vec<Value>> {
    arity(name, args, 1, 2)?;
    let sql = str_arg(name, args, 0)?;
    let params = args.get(1).cloned().unwrap_or(Value::Null);
    with_conn(conn, |c| {
        let (sql, vals) = prepare_sql(&sql, c.kind(), &params)?;
        let (cols, rows) = c.query(&sql, vals).map_err(db_err)?;
        Ok(rows_to_value(cols, rows))
    })
}

fn connection(conn: Conn) -> Value {
    let kind = conn.kind();
    let shared: Shared = Rc::new(RefCell::new(Some(conn)));
    let map = Value::map(Map::new());
    let Value::Map(m) = &map else { unreachable!() };
    let weak: Weak<RefCell<Map>> = Rc::downgrade(m);
    let mut mm = m.borrow_mut();
    mm.set(
        "driver",
        Value::str(match kind {
            Kind::Sqlite => "sqlite",
            Kind::Postgres => "postgres",
            Kind::Mysql => "mysql",
        }),
    );

    let c = shared.clone();
    mm.set(
        "exec",
        Value::native("conn.exec", move |_, args| {
            arity("exec", &args, 1, 2)?;
            let sql = str_arg("exec", &args, 0)?;
            let params = args.get(1).cloned().unwrap_or(Value::Null);
            with_conn(&c, |conn| {
                let (sql, vals) = prepare_sql(&sql, conn.kind(), &params)?;
                let (affected, id) = conn.exec(&sql, vals).map_err(db_err)?;
                let mut r = Map::new();
                r.set("affected", Value::Int(affected));
                r.set("last_id", id.map(Value::Int).unwrap_or(Value::Null));
                Ok(Value::map(r))
            })
        }),
    );
    let c = shared.clone();
    mm.set("query", Value::native("conn.query", move |_, args| Ok(Value::array(run_query(&c, "query", &args)?))));
    let c = shared.clone();
    mm.set(
        "one",
        Value::native("conn.one", move |_, args| {
            Ok(run_query(&c, "one", &args)?.into_iter().next().unwrap_or(Value::Null))
        }),
    );
    let c = shared.clone();
    mm.set(
        "value",
        Value::native("conn.value", move |_, args| {
            let first = run_query(&c, "value", &args)?.into_iter().next();
            Ok(match first {
                Some(Value::Map(m)) => m.borrow().values().first().cloned().unwrap_or(Value::Null),
                _ => Value::Null,
            })
        }),
    );
    let c = shared.clone();
    mm.set(
        "transaction",
        Value::native("conn.transaction", move |it: &mut Interp, args| {
            arity("transaction", &args, 1, 1)?;
            let f = fn_arg("transaction", &args, 0)?;
            let begin = match with_conn(&c, |conn| Ok(conn.kind()))? {
                Kind::Mysql => "START TRANSACTION",
                _ => "BEGIN",
            };
            with_conn(&c, |conn| conn.exec(begin, Vec::new()).map_err(db_err))?;
            let this = weak.upgrade().map(Value::Map).unwrap_or(Value::Null);
            match it.call_simple(&f, vec![this]) {
                Ok(v) => {
                    with_conn(&c, |conn| conn.exec("COMMIT", Vec::new()).map_err(db_err))?;
                    Ok(v)
                }
                Err(e) => {
                    let _ = with_conn(&c, |conn| conn.exec("ROLLBACK", Vec::new()).map_err(db_err));
                    Err(e)
                }
            }
        }),
    );
    let c = shared.clone();
    mm.set(
        "migrate",
        Value::native("conn.migrate", move |_, args| {
            arity("migrate", &args, 1, 1)?;
            let dir = str_arg("migrate", &args, 0)?;
            with_conn(&c, |conn| migrate(conn, &dir))
        }),
    );
    let c = shared;
    mm.set(
        "close",
        Value::native("conn.close", move |_, _| {
            c.borrow_mut().take();
            Ok(Value::Null)
        }),
    );
    drop(mm);
    map
}

/// Applies the `*.sql` files in `dir` that have not run yet, in file-name order,
/// each in its own transaction together with its row in `korr_migrations`.
/// Returns the names of the files it applied.
///
/// MySQL commits schema statements (CREATE, ALTER, DROP) immediately, so a
/// failed MySQL migration may be half applied; SQLite and PostgreSQL roll the
/// whole file back.
fn migrate(conn: &mut Conn, dir: &str) -> R<Value> {
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| rt("IOError", format!("Cannot read migrations folder '{}': {}", dir, e)))?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            (name.ends_with(".sql") && e.path().is_file()).then_some(name)
        })
        .collect();
    files.sort();
    let kind = conn.kind();
    conn.exec(
        "CREATE TABLE IF NOT EXISTS korr_migrations (name VARCHAR(255) PRIMARY KEY, applied_at VARCHAR(40) NOT NULL)",
        Vec::new(),
    )
    .map_err(db_err)?;
    let (_, rows) = conn.query("SELECT name FROM korr_migrations", Vec::new()).map_err(db_err)?;
    let done: Vec<String> = rows
        .into_iter()
        .filter_map(|r| match r.into_iter().next() {
            Some(DbVal::Text(s)) => Some(s),
            _ => None,
        })
        .collect();
    let begin = if kind == Kind::Mysql { "START TRANSACTION" } else { "BEGIN" };
    let mut applied = Vec::new();
    for name in files.into_iter().filter(|f| !done.contains(f)) {
        let path = std::path::Path::new(dir).join(&name);
        let script = std::fs::read_to_string(&path)
            .map_err(|e| rt("IOError", format!("Cannot read migration '{}': {}", path.display(), e)))?;
        conn.exec(begin, Vec::new()).map_err(db_err)?;
        let when = super::sys::format_time("%Y-%m-%dT%H:%M:%SZ", now_ms(), 0);
        let record = prepare_sql(
            "INSERT INTO korr_migrations (name, applied_at) VALUES (?, ?)",
            kind,
            &Value::array(vec![Value::str(&name), Value::string(when)]),
        )?;
        let result = conn.exec(&script, Vec::new()).and_then(|_| conn.exec(&record.0, record.1));
        if let Err(e) = result {
            let _ = conn.exec("ROLLBACK", Vec::new());
            return Err(db_err(format!("Migration {} failed: {}", name, e)));
        }
        conn.exec("COMMIT", Vec::new()).map_err(db_err)?;
        applied.push(Value::string(name));
    }
    Ok(Value::array(applied))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

#[allow(unused_mut, clippy::vec_init_then_push)]
fn drivers() -> Vec<&'static str> {
    let mut v = Vec::new();
    #[cfg(feature = "sqlite")]
    v.push("sqlite");
    #[cfg(feature = "postgres")]
    v.push("postgres");
    #[cfg(feature = "mysql")]
    v.push("mysql");
    v
}

pub fn module() -> Value {
    make_module(vec![
        (
            "open",
            Value::native("db.open", |_, args| {
                arity("db.open", &args, 1, 1)?;
                let url = str_arg("db.open", &args, 0)?;
                Ok(connection(open(&url)?))
            }),
        ),
        ("drivers", Value::array(drivers().into_iter().map(Value::str).collect())),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arr(v: Vec<Value>) -> Value {
        Value::array(v)
    }

    #[test]
    fn placeholders_skip_strings_and_comments() {
        let (sql, vals) = prepare_sql(
            "SELECT '?', \"a?\" -- ?\n FROM t WHERE a = ? /* ? */",
            Kind::Postgres,
            &arr(vec![Value::Int(1)]),
        )
        .ok()
        .unwrap();
        assert_eq!(sql, "SELECT '?', \"a?\" -- ?\n FROM t WHERE a = $1 /* ? */");
        assert_eq!(vals.len(), 1);
    }

    #[test]
    fn named_parameters_and_casts() {
        let mut m = Map::new();
        m.set("id", Value::Int(7));
        let (sql, vals) =
            prepare_sql("SELECT x::text FROM t WHERE id = :id OR parent = :id", Kind::Postgres, &Value::map(m))
                .ok()
                .unwrap();
        assert_eq!(sql, "SELECT x::text FROM t WHERE id = $1 OR parent = $2");
        assert_eq!(vals.len(), 2);
    }

    #[test]
    fn placeholder_count_mismatch_is_an_error() {
        assert!(prepare_sql("SELECT ?", Kind::Sqlite, &arr(vec![])).is_err());
        assert!(prepare_sql("SELECT 1", Kind::Sqlite, &arr(vec![Value::Int(1)])).is_err());
    }

    #[cfg(feature = "postgres")]
    #[test]
    fn numeric_decoding() {
        // 1234.5600 gives ndigits=2 weight=0 sign=0 dscale=4 digits=[1234, 5600]
        let raw = [0, 2, 0, 0, 0, 0, 0, 4, 0x04, 0xD2, 0x15, 0xE0];
        assert_eq!(pg_impl::numeric_str(&raw).unwrap(), "1234.5600");
        // -0.05 gives ndigits=1 weight=-1 sign=0x4000 dscale=2 digits=[500]
        let raw = [0, 1, 0xFF, 0xFF, 0x40, 0x00, 0, 2, 0x01, 0xF4];
        assert_eq!(pg_impl::numeric_str(&raw).unwrap(), "-0.05");
    }
}
