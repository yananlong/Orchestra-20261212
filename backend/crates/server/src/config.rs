//! Environment-driven settings. Secrets are never printed (no `Debug`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::NaiveDate;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    Simulated,
    Firecrawl,
    /// Orders from the structured platform API (`/platform-api/v1/*`), not from HTML.
    PlatformApi,
}

#[derive(Clone)]
pub struct Settings {
    pub data_dir: PathBuf,
    pub operator_key: String,
    pub voice_key: String,
    pub token_secret: Vec<u8>,
    pub evidence_key: [u8; 32],
    /// Public origin used in test-link URLs (and the Firecrawl portal origin).
    pub origin: String,
    pub bind: String,
    pub capture_mode: CaptureMode,
    pub firecrawl_key: Option<String>,
    /// booking_ref -> synthetic verification code.
    pub demo_codes: BTreeMap<String, String>,
    pub frontend_dist: Option<PathBuf>,
    /// Directory of the static tourism site (default: `../catalogue-site` or `catalogue-site` beside the cwd).
    pub tourism_site: Option<PathBuf>,
    /// Competitor configuration file: catalogue sources and reviewed product mappings
    /// (`PECUNIA_COMPETITOR_CONFIG`; default `catalogue-site/competitor-sources.json` beside the cwd).
    pub competitor_config: Option<PathBuf>,
    pub gateway_url: Option<String>,
    pub gateway_token: Option<String>,
    /// Date on which settlement due states are evaluated (docs: 2026-12-12).
    pub eval_date: NaiveDate,
}

fn need(k: &str) -> Result<String, String> {
    std::env::var(k).ok().filter(|v| !v.is_empty()).ok_or_else(|| format!("missing environment variable {k}"))
}

impl Settings {
    pub fn from_env() -> Result<Self, String> {
        let ev = need("PECUNIA_EVIDENCE_KEY")?;
        let evb = hex::decode(&ev).map_err(|_| "PECUNIA_EVIDENCE_KEY must be 64 hex characters".to_owned())?;
        let evidence_key: [u8; 32] = evb.try_into().map_err(|_| "PECUNIA_EVIDENCE_KEY must be 64 hex characters".to_owned())?;
        let mut demo_codes = BTreeMap::new();
        for pair in std::env::var("PECUNIA_DEMO_CODES").unwrap_or_else(|_| "4471:012345".into()).split(',') {
            if let Some((b, c)) = pair.split_once(':') {
                demo_codes.insert(b.trim().to_owned(), c.trim().to_owned());
            }
        }
        let mode = match std::env::var("PECUNIA_CAPTURE_MODE").unwrap_or_else(|_| "platform_api".into()).as_str() {
            "platform_api" => CaptureMode::PlatformApi,
            "simulated" => CaptureMode::Simulated,
            "firecrawl" => CaptureMode::Firecrawl,
            _ => return Err("PECUNIA_CAPTURE_MODE must be platform_api, simulated or firecrawl".into()),
        };
        let firecrawl_key = std::env::var("FIRECRAWL_API_KEY").ok().filter(|v| !v.is_empty());
        if mode == CaptureMode::Firecrawl && firecrawl_key.is_none() {
            return Err("firecrawl capture mode needs FIRECRAWL_API_KEY".into());
        }
        Ok(Self {
            data_dir: PathBuf::from(std::env::var("PECUNIA_DATA_DIR").unwrap_or_else(|_| ".data".into())),
            operator_key: need("PECUNIA_OPERATOR_KEY")?,
            voice_key: need("PECUNIA_VOICE_KEY")?,
            token_secret: need("PECUNIA_TOKEN_SECRET")?.into_bytes(),
            evidence_key,
            origin: std::env::var("PECUNIA_ORIGIN").unwrap_or_else(|_| "http://127.0.0.1:8000".into()),
            bind: std::env::var("PECUNIA_BIND").unwrap_or_else(|_| "127.0.0.1:8000".into()),
            capture_mode: mode,
            firecrawl_key,
            demo_codes,
            frontend_dist: std::env::var("PECUNIA_FRONTEND_DIST").ok().map(PathBuf::from),
            tourism_site: std::env::var("PECUNIA_TOURISM_SITE").ok().map(PathBuf::from).or_else(|| {
                [std::path::PathBuf::from("../catalogue-site"), std::path::PathBuf::from("catalogue-site")].into_iter().find(|p| p.join("index.html").exists())
            }),
            competitor_config: std::env::var("PECUNIA_COMPETITOR_CONFIG").ok().filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| {
                ["../catalogue-site/competitor-sources.json", "catalogue-site/competitor-sources.json", "config/competitor-sources.json"]
                    .into_iter()
                    .map(PathBuf::from)
                    .find(|p| p.is_file())
            }),
            gateway_url: std::env::var("PECUNIA_GATEWAY_URL").ok().filter(|v| !v.is_empty()),
            gateway_token: std::env::var("PECUNIA_GATEWAY_TOKEN").ok().filter(|v| !v.is_empty()),
            eval_date: std::env::var("PECUNIA_EVAL_DATE")
                .ok()
                .and_then(|d| d.parse().ok())
                .unwrap_or_else(|| NaiveDate::from_ymd_opt(2026, 12, 12).unwrap()),
        })
    }
}
