//! Durable JSON state under `data_dir/state/`: idempotency records and test links.
//! Every write is temp file + fsync + rename + fsync of the directory.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Serialize, Deserialize)]
pub struct IdemRec {
    pub route: String,
    pub fingerprint: String,
    pub actor: String,
    pub status: u16,
    pub body: Value,
    pub at: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LinkRec {
    pub id: String,
    /// sha256 of the caller's Idempotency-Key (never the key itself).
    pub key_hash: String,
    pub booking_ref: String,
    pub order_key: String,
    pub amount_cents: i64,
    pub currency: String,
    pub obligation_rev: String,
    pub origin: String,
    pub created_at: String,
    pub expires_at: String,
    /// `valid` or `invalidated`. Expiry is derived from `expires_at`.
    pub state: String,
    pub invalidated_reason: Option<String>,
    pub invalidated_at: Option<String>,
}

pub struct Store {
    dir: PathBuf,
    idem: Mutex<BTreeMap<String, IdemRec>>,
    links: Mutex<Vec<LinkRec>>,
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = path.with_extension("tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    std::fs::File::open(dir)?.sync_all()
}

fn load<T: serde::de::DeserializeOwned + Default>(p: &Path) -> Result<T, String> {
    match std::fs::read(p) {
        Ok(b) => serde_json::from_slice(&b).map_err(|_| format!("state file {} is corrupt", p.file_name().unwrap_or_default().to_string_lossy())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(_) => Err("state file unreadable".into()),
    }
}

impl Store {
    pub fn open(data_dir: &Path) -> Result<Self, String> {
        let dir = data_dir.join("state");
        std::fs::create_dir_all(&dir).map_err(|_| "cannot create state dir".to_owned())?;
        Ok(Self { idem: Mutex::new(load(&dir.join("idempotency.json"))?), links: Mutex::new(load(&dir.join("links.json"))?), dir })
    }

    pub fn idem_get(&self, key: &str) -> Option<IdemRec> {
        self.idem.lock().unwrap().get(key).cloned()
    }

    pub fn idem_put(&self, key: &str, rec: IdemRec) -> std::io::Result<()> {
        let mut g = self.idem.lock().unwrap();
        g.insert(key.to_owned(), rec);
        atomic_write(&self.dir.join("idempotency.json"), &serde_json::to_vec(&*g).unwrap())
    }

    pub fn links(&self) -> Vec<LinkRec> {
        self.links.lock().unwrap().clone()
    }

    /// Mutate the link list and persist it. The in-memory change is kept even if the write fails
    /// (an invalidation must stay in force), and the error is returned.
    pub fn links_update<R>(&self, f: impl FnOnce(&mut Vec<LinkRec>) -> R) -> (R, std::io::Result<()>) {
        let mut g = self.links.lock().unwrap();
        let r = f(&mut g);
        let w = atomic_write(&self.dir.join("links.json"), &serde_json::to_vec(&*g).unwrap());
        (r, w)
    }
}
