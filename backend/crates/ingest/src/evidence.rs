//! Encrypted raw evidence (AES-256-GCM, external key) and keyed identity tokens (HMAC-SHA256).

use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};

use crate::error::IngestError;

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Deterministic opaque evidence id: `ev-` + 24 hex chars over source type, locator and content digest.
pub fn evidence_id(source_type: &str, locator: &str, content: &[u8]) -> String {
    let mut h = Sha256::new();
    for part in [source_type.as_bytes(), locator.as_bytes(), sha256_hex(content).as_bytes()] {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part);
    }
    format!("ev-{}", &hex::encode(h.finalize())[..24])
}

/// Keyed digest scoped by entity type and source namespace. Hex, 64 chars.
pub fn tokenize(entity_type: &str, namespace: &str, value: &str, secret: &[u8]) -> String {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret).expect("hmac accepts any key length");
    for part in [entity_type, namespace, value] {
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part.as_bytes());
    }
    hex::encode(mac.finalize().into_bytes())
}

/// Raw evidence bytes encrypted at rest under `<dir>/<evidence_id>.bin`.
/// File layout: 12-byte random nonce followed by ciphertext+tag. The evidence id is bound as AAD.
pub struct EvidenceStore {
    dir: PathBuf,
    cipher: Aes256Gcm,
}

impl EvidenceStore {
    pub fn new(dir: impl Into<PathBuf>, key: &[u8]) -> Result<Self, IngestError> {
        if key.len() != 32 {
            return Err(IngestError::Evidence("key must be 32 bytes".into()));
        }
        let dir = dir.into();
        std::fs::create_dir_all(&dir).map_err(|_| IngestError::Evidence("cannot create evidence dir".into()))?;
        let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| IngestError::Evidence("bad key".into()))?;
        Ok(Self { dir, cipher })
    }

    pub fn path_for(&self, id: &str) -> Result<PathBuf, IngestError> {
        let ok = !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !ok {
            return Err(IngestError::Evidence("invalid evidence id".into()));
        }
        Ok(self.dir.join(format!("{id}.bin")))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn put(&self, id: &str, bytes: &[u8]) -> Result<(), IngestError> {
        let path = self.path_for(id)?;
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let ct = self
            .cipher
            .encrypt(Nonce::from_slice(&nonce), Payload { msg: bytes, aad: id.as_bytes() })
            .map_err(|_| IngestError::Evidence("encryption failed".into()))?;
        let mut out = nonce.to_vec();
        out.extend_from_slice(&ct);
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, out).map_err(|_| IngestError::Evidence("write failed".into()))?;
        std::fs::rename(&tmp, &path).map_err(|_| IngestError::Evidence("write failed".into()))?;
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<Vec<u8>, IngestError> {
        let path = self.path_for(id)?;
        let data = std::fs::read(path).map_err(|_| IngestError::Evidence("evidence not found".into()))?;
        if data.len() < 12 + 16 {
            return Err(IngestError::Evidence("evidence corrupt".into()));
        }
        let (nonce, ct) = data.split_at(12);
        self.cipher
            .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: id.as_bytes() })
            .map_err(|_| IngestError::Evidence("evidence failed authentication".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_tamper() {
        let dir = tempfile::tempdir().unwrap();
        let store = EvidenceStore::new(dir.path(), &[7u8; 32]).unwrap();
        store.put("ev-abc", b"secret raw bytes").unwrap();
        let raw = std::fs::read(dir.path().join("ev-abc.bin")).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"secret"));
        assert_eq!(store.get("ev-abc").unwrap(), b"secret raw bytes");

        // tamper
        let mut bad = raw.clone();
        let n = bad.len();
        bad[n - 1] ^= 1;
        std::fs::write(dir.path().join("ev-abc.bin"), bad).unwrap();
        assert!(store.get("ev-abc").is_err());

        // wrong key
        std::fs::write(dir.path().join("ev-abc.bin"), raw.clone()).unwrap();
        let other = EvidenceStore::new(dir.path(), &[8u8; 32]).unwrap();
        assert!(other.get("ev-abc").is_err());

        // file swapped to another id fails (AAD binding)
        std::fs::copy(dir.path().join("ev-abc.bin"), dir.path().join("ev-xyz.bin")).unwrap();
        assert!(store.get("ev-xyz").is_err());
        assert!(store.get("../etc").is_err());
        assert!(EvidenceStore::new(dir.path(), &[1u8; 5]).is_err());
    }

    #[test]
    fn tokens_are_scoped_and_keyed() {
        let a = tokenize("Customer", "harbor", "C1", b"k1");
        assert_eq!(a, tokenize("Customer", "harbor", "C1", b"k1"));
        assert_ne!(a, tokenize("Customer", "harbor", "C1", b"k2"));
        assert_ne!(a, tokenize("Customer", "other", "C1", b"k1"));
        assert_ne!(a, tokenize("Agent", "harbor", "C1", b"k1"));
        assert_eq!(a.len(), 64);
    }
}
