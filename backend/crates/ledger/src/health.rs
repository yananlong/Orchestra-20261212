//! Append-only, fsynced source-health journal (`health.jsonl`).
//!
//! Fail-closed rules: see architecture.md "Per-source health and recovery".

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use pecunia_core::domain::{Clock, HealthRevision, HealthState, PublishedBatch, Timestamp};

use crate::error::HealthError;

pub const PORTAL_SOURCE: &str = "portal";
pub const PORTAL_STALE_AFTER_S: i64 = 15 * 60;

struct Inner {
    file: File,
    /// Length of the last confirmed-durable prefix; a failed append is truncated back to it.
    good_len: u64,
    last_revision: u64,
    revisions: Vec<HealthRevision>,
    latest: BTreeMap<String, HealthRevision>,
    /// Sources fenced in memory (failure reported, or a write was not confirmed).
    fenced: BTreeSet<String>,
    /// Set when an append could not be confirmed; everything reads as not fresh until a
    /// later append succeeds.
    write_poisoned: bool,
    inject_write_failure: bool,
    integrity_issue: Option<String>,
}

pub struct HealthJournal {
    path: PathBuf,
    inner: Mutex<Inner>,
}

fn fsync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Atomic whole-file replace: temp file, fsync, rename, fsync directory.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let tmp = path.with_extension("tmp");
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    fsync_dir(dir)
}

fn parse(bytes: &[u8]) -> (Vec<HealthRevision>, bool) {
    let mut ok = Vec::new();
    let mut corrupt = false;
    let Ok(text) = std::str::from_utf8(bytes) else {
        return (ok, true);
    };
    let mut parts: Vec<&str> = text.split('\n').collect();
    // Our writer always terminates lines, so a non-empty tail is a truncated write.
    match parts.pop() {
        Some("") | None => {}
        Some(_) => corrupt = true,
    }
    let mut prev = 0u64;
    for line in parts {
        match serde_json::from_str::<HealthRevision>(line) {
            Ok(r) if r.revision > prev => {
                prev = r.revision;
                ok.push(r);
            }
            _ => corrupt = true,
        }
    }
    (ok, corrupt)
}

fn encode(r: &HealthRevision) -> Vec<u8> {
    let mut b = serde_json::to_vec(r).expect("revision serializes");
    b.push(b'\n');
    b
}

impl Inner {
    fn append(&mut self, mut rev: HealthRevision) -> Result<HealthRevision, HealthError> {
        rev.revision = self.last_revision + 1;
        let line = encode(&rev);
        let inject = self.inject_write_failure;
        let res = (|| -> std::io::Result<()> {
            if inject {
                return Err(std::io::Error::other("injected write failure"));
            }
            // Drop any partial bytes from an earlier failed attempt.
            self.file.set_len(self.good_len)?;
            self.file.seek(SeekFrom::Start(self.good_len))?;
            self.file.write_all(&line)?;
            self.file.sync_data()
        })();
        match res {
            Ok(()) => {
                self.good_len += line.len() as u64;
                self.last_revision = rev.revision;
                self.write_poisoned = false;
                self.latest.insert(rev.source_id.clone(), rev.clone());
                self.revisions.push(rev.clone());
                Ok(rev)
            }
            Err(e) => {
                self.write_poisoned = true;
                Err(HealthError::WriteFailed(e.to_string()))
            }
        }
    }
}

fn unknown_from(prev: Option<&HealthRevision>, source: &str, now: Timestamp, why: &str) -> HealthRevision {
    HealthRevision {
        revision: 0,
        source_id: source.to_owned(),
        attempt_id: format!("restore:{why}"),
        state: HealthState::Unknown,
        started_at: now,
        outcome_at: Some(now),
        last_success_acquired_lower: prev.and_then(|p| p.last_success_acquired_lower),
        last_success_batch_id: prev.and_then(|p| p.last_success_batch_id.clone()),
        last_success_snapshot: prev.and_then(|p| p.last_success_snapshot.clone()),
        error: Some(why.to_owned()),
    }
}

impl HealthJournal {
    /// Restore the journal and reconcile it with the published manifest. Corrupt or truncated
    /// lines, a `Refreshing` tail and a `Fresh` revision naming a batch the manifest does not
    /// contain all become durable `Unknown` revisions (fail closed).
    pub fn restore(path: &Path, manifest: &[PublishedBatch], clock: &dyn Clock) -> Result<Self, HealthError> {
        let io = |e: std::io::Error| HealthError::Io(e.to_string());
        let now = clock.now();
        let existed = path.exists();
        let mut integrity_issue = None;
        let (mut revs, corrupt) = if existed { parse(&std::fs::read(path).map_err(io)?) } else { (vec![], false) };

        if corrupt {
            integrity_issue = Some("health_journal_corrupt".to_owned());
            // Keep the damaged original for inspection and rewrite only the valid lines.
            let _ = std::fs::copy(path, path.with_extension("jsonl.corrupt"));
            let bytes: Vec<u8> = revs.iter().flat_map(encode).collect();
            atomic_write(path, &bytes).map_err(io)?;
        } else if !existed {
            if !manifest.is_empty() {
                integrity_issue = Some("health_journal_missing".to_owned());
            }
            atomic_write(path, b"").map_err(io)?;
        }

        let file = OpenOptions::new().read(true).write(true).open(path).map_err(io)?;
        let good_len = file.metadata().map_err(io)?.len();
        let last_revision = revs.last().map_or(0, |r| r.revision);
        let mut latest = BTreeMap::new();
        for r in &revs {
            latest.insert(r.source_id.clone(), r.clone());
        }
        let mut inner = Inner {
            file,
            good_len,
            last_revision,
            revisions: std::mem::take(&mut revs),
            latest,
            fenced: BTreeSet::new(),
            write_poisoned: false,
            inject_write_failure: false,
            integrity_issue,
        };

        let sources: Vec<(String, HealthRevision)> = inner.latest.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (source, last) in sources {
            let why = if corrupt {
                Some("health_journal_corrupt")
            } else if last.state == HealthState::Refreshing {
                Some("refresh_interrupted")
            } else if last.state == HealthState::Fresh {
                let ok = last
                    .last_success_batch_id
                    .as_deref()
                    .and_then(|id| manifest.iter().find(|b| b.batch_id == id))
                    .is_some_and(|b| Some(&b.snapshot) == last.last_success_snapshot.as_ref());
                (!ok).then_some("success_batch_missing_from_manifest")
            } else {
                None
            };
            if let Some(why) = why
                && (last.state != HealthState::Unknown || corrupt)
            {
                inner.append(unknown_from(Some(&last), &source, now, why))?;
            }
        }
        Ok(Self { path: path.to_owned(), inner: Mutex::new(inner) })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Make REFRESHING durable. The caller must not start the refresh if this errors.
    pub fn begin(&self, source_id: &str, attempt_id: &str, now: Timestamp) -> Result<HealthRevision, HealthError> {
        let mut g = self.lock();
        let prev = g.latest.get(source_id).cloned();
        let rev = HealthRevision {
            revision: 0,
            source_id: source_id.to_owned(),
            attempt_id: attempt_id.to_owned(),
            state: HealthState::Refreshing,
            started_at: now,
            outcome_at: None,
            last_success_acquired_lower: prev.as_ref().and_then(|p| p.last_success_acquired_lower),
            last_success_batch_id: prev.as_ref().and_then(|p| p.last_success_batch_id.clone()),
            last_success_snapshot: prev.as_ref().and_then(|p| p.last_success_snapshot.clone()),
            error: None,
        };
        g.append(rev)
    }

    /// Record a failure: fence in memory first, then append durably. If the append cannot be
    /// confirmed the source stays fenced and the error is returned.
    pub fn fail(&self, source_id: &str, attempt_id: &str, now: Timestamp, error: &str) -> Result<HealthRevision, HealthError> {
        let mut g = self.lock();
        g.fenced.insert(source_id.to_owned());
        let prev = g.latest.get(source_id).cloned();
        let mut rev = unknown_from(prev.as_ref(), source_id, now, error);
        rev.attempt_id = attempt_id.to_owned();
        rev.state = HealthState::Failed;
        rev.started_at = prev
            .as_ref()
            .filter(|p| p.attempt_id == attempt_id)
            .map_or(now, |p| p.started_at);
        g.append(rev)
    }

    /// Record a durable success referencing a published batch. Requires the matching durable
    /// REFRESHING attempt to still be the latest revision of the source.
    pub fn succeed(
        &self,
        source_id: &str,
        attempt_id: &str,
        batch: &PublishedBatch,
        acquired_lower: Timestamp,
        now: Timestamp,
    ) -> Result<HealthRevision, HealthError> {
        let mut g = self.lock();
        let active = g
            .latest
            .get(source_id)
            .filter(|p| p.state == HealthState::Refreshing && p.attempt_id == attempt_id)
            .cloned()
            .ok_or_else(|| HealthError::NoActiveAttempt {
                source_id: source_id.to_owned(),
                attempt_id: attempt_id.to_owned(),
            })?;
        let rev = HealthRevision {
            revision: 0,
            source_id: source_id.to_owned(),
            attempt_id: attempt_id.to_owned(),
            state: HealthState::Fresh,
            started_at: active.started_at,
            outcome_at: Some(now),
            last_success_acquired_lower: Some(acquired_lower),
            last_success_batch_id: Some(batch.batch_id.clone()),
            last_success_snapshot: Some(batch.snapshot.clone()),
            error: None,
        };
        let r = g.append(rev)?;
        g.fenced.remove(source_id);
        g.integrity_issue = None;
        Ok(r)
    }

    /// Test hook: make every append fail as if the write or flush could not be confirmed.
    #[doc(hidden)]
    pub fn inject_write_failure(&self, on: bool) {
        self.lock().inject_write_failure = on;
    }

    /// Latest durable revision of a source (`None` = never recorded, which is unknown).
    pub fn latest(&self, source_id: &str) -> Option<HealthRevision> {
        self.lock().latest.get(source_id).cloned()
    }

    pub fn all_latest(&self) -> Vec<HealthRevision> {
        self.lock().latest.values().cloned().collect()
    }

    /// Global journal revision; a reader compares it before and after to detect a change
    /// that began while it was in flight.
    pub fn current_revision(&self) -> u64 {
        self.lock().last_revision
    }

    /// Every revision of a source, oldest first.
    pub fn history(&self, source_id: &str) -> Vec<HealthRevision> {
        self.lock().revisions.iter().filter(|r| r.source_id == source_id).cloned().collect()
    }

    /// The revision of a source in force at global journal revision `revision` (for
    /// historical views).
    pub fn at_revision(&self, source_id: &str, revision: u64) -> Option<HealthRevision> {
        self.lock()
            .revisions
            .iter()
            .rfind(|r| r.source_id == source_id && r.revision <= revision)
            .cloned()
    }

    /// `false` after a corrupt or missing journal until the next durable success.
    pub fn integrity_ok(&self) -> bool {
        self.lock().integrity_issue.is_none()
    }

    pub fn integrity_issue(&self) -> Option<String> {
        self.lock().integrity_issue.clone()
    }

    /// True only for a FRESH source, not fenced, whose acquisition lower bound is no more
    /// than `stale_after_s` before `now` (a lower bound in the future is not trusted).
    pub fn is_fresh(&self, source_id: &str, now: Timestamp, stale_after_s: i64) -> bool {
        let g = self.lock();
        if g.write_poisoned || g.fenced.contains(source_id) {
            return false;
        }
        let Some(r) = g.latest.get(source_id) else { return false };
        if r.state != HealthState::Fresh {
            return false;
        }
        let Some(lower) = r.last_success_acquired_lower else { return false };
        let age = (now - lower).num_seconds();
        (0..=stale_after_s).contains(&age)
    }

    pub fn portal_fresh(&self, now: Timestamp, stale_after_s: i64) -> bool {
        self.is_fresh(PORTAL_SOURCE, now, stale_after_s)
    }
}
