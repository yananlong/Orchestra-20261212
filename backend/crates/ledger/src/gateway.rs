//! HTTP client for `graph-gateway`.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::GatewayError;

#[derive(Debug, Clone, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SubmitResult {
    pub head: Option<String>,
    pub history: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GatewayHealth {
    pub ready: bool,
    pub graph: String,
}

#[derive(Clone)]
pub struct GatewayClient {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl std::fmt::Debug for GatewayClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatewayClient").field("base", &self.base).finish_non_exhaustive()
    }
}

impl GatewayClient {
    pub fn new(base_url: impl Into<String>, token: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(5))
            .no_proxy()
            .build()
            .expect("reqwest client");
        Self { base: base_url.into().trim_end_matches('/').to_owned(), token: token.into(), http }
    }

    async fn send(&self, req: reqwest::RequestBuilder) -> Result<Value, GatewayError> {
        let resp = req
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|e| GatewayError::Transport(e.without_url().to_string()))?;
        let status = resp.status();
        let body = resp.text().await.map_err(|e| GatewayError::Transport(e.without_url().to_string()))?;
        if status.as_u16() == 401 {
            return Err(GatewayError::Unauthorized);
        }
        if !status.is_success() {
            if status.as_u16() == 400 {
                let msg = serde_json::from_str::<Value>(&body)
                    .ok()
                    .and_then(|v| v["detail"]["message"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| "rejected".into());
                return Err(GatewayError::Graph(msg));
            }
            return Err(GatewayError::Http { status: status.as_u16() });
        }
        serde_json::from_str(&body).map_err(|e| GatewayError::Decode(e.to_string()))
    }

    fn decode<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, GatewayError> {
        serde_json::from_value(v).map_err(|e| GatewayError::Decode(e.to_string()))
    }

    /// Run parameterized Cypher, optionally inside `change` or against historical `commit`.
    pub async fn query(
        &self,
        cypher: &str,
        params: Option<Value>,
        change: Option<&str>,
        commit: Option<&str>,
    ) -> Result<QueryResult, GatewayError> {
        let body = json!({"cypher": cypher, "params": params, "change": change, "commit": commit});
        let v = self.send(self.http.post(format!("{}/v1/query", self.base)).json(&body)).await?;
        Self::decode(v)
    }

    pub async fn new_change(&self) -> Result<String, GatewayError> {
        let v = self.send(self.http.post(format!("{}/v1/change/new", self.base))).await?;
        v["change"].as_str().map(str::to_owned).ok_or_else(|| GatewayError::Decode("missing change".into()))
    }

    pub async fn submit(&self, change: &str) -> Result<SubmitResult, GatewayError> {
        let v = self
            .send(self.http.post(format!("{}/v1/change/submit", self.base)).json(&json!({"change": change})))
            .await?;
        Self::decode(v)
    }

    /// Commits, newest first.
    pub async fn history(&self) -> Result<Vec<String>, GatewayError> {
        let v = self.send(self.http.get(format!("{}/v1/history", self.base))).await?;
        Self::decode(v["commits"].clone())
    }

    pub async fn health(&self) -> Result<GatewayHealth, GatewayError> {
        let v = self.send(self.http.get(format!("{}/v1/health", self.base))).await?;
        Self::decode(v)
    }
}
