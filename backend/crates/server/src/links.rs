//! Test-payment links and operator-visible link events. No money moves; the landing page is informational.
//!
//! Links and events persist under `data_dir/state/links.json` (atomic writes). An invalidated or expired link
//! never revives. Tokens are `<link id>.<mac>` and are never logged or stored in the clear.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use pecunia_core::domain::HealthState;
use pecunia_ledger::{PORTAL_SOURCE, PORTAL_STALE_AFTER_S};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::state::AppState;
use crate::util::{atomic_write, ct_eq, hmac_hex, iso, sha256_hex};

pub const LINK_TTL_MINUTES: i64 = 15;
const MAX_EVENTS: usize = 500;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Link {
    pub id: String,
    pub booking_ref: String,
    pub order_key: String,
    pub amount_cents: i64,
    pub currency: String,
    pub origin: String,
    pub dependency_revision: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    /// `valid` | `expired` | `invalidated`
    pub state: String,
    pub reason: Option<String>,
    pub ended_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct LinkEvent {
    pub id: String,
    /// `booking_checked` | `check_unavailable` | `test_link_created`
    #[serde(rename = "type")]
    pub kind: String,
    pub at: DateTime<Utc>,
    pub booking_ref: Option<String>,
    pub amount_cents: Option<i64>,
    pub link_id: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct KeyRec {
    pub link_id: String,
    pub dependency_revision: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct LinkStore {
    #[serde(skip)]
    path: PathBuf,
    pub links: Vec<Link>,
    pub events: Vec<LinkEvent>,
    /// sha256(idempotency key) -> the link it resolved to.
    pub keys: BTreeMap<String, KeyRec>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum PortalHealth {
    Fresh,
    /// A refresh is in flight: withhold, but do not condemn existing links.
    Refreshing,
    Bad,
}

impl LinkStore {
    pub fn load(path: &Path) -> Result<Self, String> {
        let mut s: LinkStore = match std::fs::read(path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|_| "link state is corrupt".to_owned())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => LinkStore::default(),
            Err(e) => return Err(format!("link state: {e}")),
        };
        s.path = path.to_owned();
        Ok(s)
    }

    pub fn persist(&self) -> std::io::Result<()> {
        atomic_write(&self.path, &serde_json::to_vec(self).map_err(std::io::Error::other)?)
    }

    pub fn event(&mut self, kind: &str, at: DateTime<Utc>, booking: Option<&str>, amount: Option<i64>, link: Option<&str>) {
        self.events.push(LinkEvent {
            id: format!("evt-{}", uuid::Uuid::new_v4().simple()),
            kind: kind.to_owned(),
            at,
            booking_ref: booking.map(str::to_owned),
            amount_cents: amount,
            link_id: link.map(str::to_owned),
        });
        let n = self.events.len();
        if n > MAX_EVENTS {
            self.events.drain(0..n - MAX_EVENTS);
        }
    }

    /// Apply time, origin and health rules to every valid link. Returns true if anything changed.
    pub fn sweep(&mut self, now: DateTime<Utc>, health: PortalHealth, origin: &str) -> bool {
        let mut changed = false;
        for l in self.links.iter_mut().filter(|l| l.state == "valid") {
            let end = if now >= l.expires_at {
                Some(("expired", "expired"))
            } else if l.origin != origin {
                Some(("invalidated", "origin_changed"))
            } else if health == PortalHealth::Bad {
                Some(("invalidated", "freshness_lost"))
            } else {
                None
            };
            if let Some((state, reason)) = end {
                l.state = state.into();
                l.reason = Some(reason.into());
                l.ended_at = Some(now);
                changed = true;
            }
        }
        changed
    }

    pub fn invalidate(&mut self, id: &str, now: DateTime<Utc>, reason: &str) -> bool {
        match self.links.iter_mut().find(|l| l.id == id && l.state == "valid") {
            Some(l) => {
                l.state = "invalidated".into();
                l.reason = Some(reason.into());
                l.ended_at = Some(now);
                true
            }
            None => false,
        }
    }
}

pub struct Obligation {
    pub order_key: String,
    pub booking_ref: String,
    pub amount_cents: i64,
    pub currency: String,
    pub revision: String,
}

impl AppState {
    pub fn portal_health(&self) -> PortalHealth {
        let h = self.ledger.health();
        match h.latest(PORTAL_SOURCE) {
            Some(r) if r.state == HealthState::Refreshing => PortalHealth::Refreshing,
            Some(_) if h.portal_fresh(self.clock.now(), PORTAL_STALE_AFTER_S) => PortalHealth::Fresh,
            _ => PortalHealth::Bad,
        }
    }

    pub fn token_for(&self, link_id: &str) -> String {
        format!("{link_id}.{}", &hmac_hex(&self.settings.token_secret, &format!("test-link:{link_id}"))[..32])
    }

    pub fn link_id_from_token(&self, token: &str) -> Option<String> {
        let (id, mac) = token.split_once('.')?;
        if id.len() != 32 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        ct_eq(mac, &hmac_hex(&self.settings.token_secret, &format!("test-link:{id}"))[..32]).then(|| id.to_owned())
    }

    pub fn link_url(&self, id: &str) -> String {
        format!("{}/test-pay/{}", self.settings.origin, self.token_for(id))
    }

    /// Synchronous sweep (time, origin, health). Persists on change; a persist failure fails closed by keeping memory state.
    pub fn sweep_links_sync(&self) {
        let (now, health) = (self.clock.now(), self.portal_health());
        let mut g = self.links.lock().unwrap();
        if g.sweep(now, health, &self.settings.origin) {
            let _ = g.persist();
        }
    }

    /// Invalidate every valid link (a portal refresh failed).
    pub fn invalidate_all_links(&self, reason: &str) {
        let now = self.clock.now();
        let mut g = self.links.lock().unwrap();
        let ids: Vec<String> = g.links.iter().filter(|l| l.state == "valid").map(|l| l.id.clone()).collect();
        let mut changed = false;
        for id in ids {
            changed |= g.invalidate(&id, now, reason);
        }
        if changed {
            let _ = g.persist();
        }
    }

    /// Also invalidate links whose obligation dependencies changed in the latest snapshot.
    pub async fn sweep_links(&self) {
        self.sweep_links_sync();
        let valid: Vec<(String, String, String)> = {
            let g = self.links.lock().unwrap();
            g.links.iter().filter(|l| l.state == "valid").map(|l| (l.id.clone(), l.booking_ref.clone(), l.dependency_revision.clone())).collect()
        };
        for (id, booking, rev) in valid {
            let ob = self.obligation(&booking).await;
            if ob.as_ref().map(|o| o.revision.as_str()) != Some(rev.as_str()) {
                let now = self.clock.now();
                let mut g = self.links.lock().unwrap();
                if g.invalidate(&id, now, "obligation_changed") {
                    let _ = g.persist();
                }
            }
        }
    }

    /// Verified total, distinct receipts, balance and currency for a booking at the latest snapshot.
    pub async fn obligation(&self, booking_ref: &str) -> Option<Obligation> {
        let v = self.view(None).await.ok()?;
        let key = v.nodes("Booking").iter().find(|b| crate::util::s(b, "booking_ref") == Some(booking_ref)).map(|b| crate::util::so(b, "key"))?;
        let okey = key.strip_suffix(":booking")?.to_owned();
        let m = crate::model::build_order(self, &v, &okey)?;
        let (total, balance) = (m.facts.total_cents?, m.balance?);
        let mut receipts: Vec<String> = m.facts.receipts.iter().map(|(r, c)| format!("{r}:{c}")).collect();
        receipts.sort();
        receipts.dedup();
        let (t, b) = (total.to_string(), balance.to_string());
        let mut parts: Vec<&str> = vec!["obligation", booking_ref, &t, &b, &m.facts.currency, &self.settings.origin];
        parts.extend(receipts.iter().map(String::as_str));
        Some(Obligation {
            order_key: okey,
            booking_ref: booking_ref.to_owned(),
            amount_cents: balance,
            currency: m.facts.currency.clone(),
            revision: pecunia_core::finance::dependency_revision(&parts),
        })
    }

    pub fn idem_hash(key: &str) -> String {
        sha256_hex(format!("link-key:{key}").as_bytes())
    }

    /// Operator-visible events. A URL is shown only while its link is valid.
    pub fn events_json(&self) -> Vec<Value> {
        self.sweep_links_sync();
        let now = self.clock.now();
        let g = self.links.lock().unwrap();
        let mut out: Vec<Value> = g
            .events
            .iter()
            .rev()
            .map(|e| {
                let link = e.link_id.as_ref().and_then(|id| g.links.iter().find(|l| &l.id == id));
                let mut v = json!({
                    "id": e.id, "type": e.kind, "at": iso(e.at), "booking_ref": e.booking_ref, "amount_cents": e.amount_cents,
                });
                if let Some(l) = link {
                    let valid = l.state == "valid" && now < l.expires_at;
                    v["state"] = json!(if valid { "valid" } else { l.state.as_str() });
                    v["valid_until"] = json!(iso(l.expires_at));
                    v["url"] = if valid { json!(self.link_url(&l.id)) } else { Value::Null };
                }
                v
            })
            .collect();
        out.truncate(200);
        out
    }
}
