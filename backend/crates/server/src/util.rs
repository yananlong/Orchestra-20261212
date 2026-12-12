//! Small shared helpers.

use std::io::Write;
use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use hmac::{Hmac, Mac};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub type Obj = Map<String, Value>;

pub fn iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn sha256_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

pub fn ct_eq(a: &str, b: &str) -> bool {
    // Compare digests so length does not leak.
    let (x, y) = (Sha256::digest(a.as_bytes()), Sha256::digest(b.as_bytes()));
    let mut d = 0u8;
    for (p, q) in x.iter().zip(y.iter()) {
        d |= p ^ q;
    }
    d == 0
}

pub fn hmac_hex(secret: &str, msg: &str) -> String {
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("hmac accepts any key length");
    m.update(msg.as_bytes());
    hex::encode(m.finalize().into_bytes())
}

/// Temp file, fsync, rename, fsync directory.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    std::fs::File::open(dir)?.sync_all()
}

pub fn s<'a>(m: &'a Obj, k: &str) -> Option<&'a str> {
    m.get(k).and_then(Value::as_str)
}
pub fn i(m: &Obj, k: &str) -> Option<i64> {
    m.get(k).and_then(Value::as_i64)
}
pub fn so(m: &Obj, k: &str) -> String {
    s(m, k).unwrap_or_default().to_owned()
}

/// `harbor-4471`, `harbor:4471` and `4471` all name the same order key.
pub fn order_key(id: &str) -> String {
    let id = id.trim();
    if let Some(r) = id.strip_prefix("harbor:").or_else(|| id.strip_prefix("harbor-")) {
        format!("harbor:{r}")
    } else {
        format!("harbor:{id}")
    }
}

pub fn order_id(key: &str) -> String {
    key.replacen("harbor:", "harbor-", 1)
}

pub fn csv(items: &[String]) -> String {
    items.join(",")
}

pub fn uncsv(v: Option<&str>) -> Vec<String> {
    v.map(|x| x.split(',').filter(|p| !p.is_empty()).map(str::to_owned).collect()).unwrap_or_default()
}
