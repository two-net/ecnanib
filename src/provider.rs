//! The AI provider contract (ARC-004).
//!
//! Agent logic depends on [`Provider`] and nothing else. Each provider's
//! protocol, authentication and error conventions stay in its own module.
//! Issue #8 adds catalog details and issue #12 adds decisions to the trait.

use std::{collections::HashMap, fmt, sync::Arc, time::Duration};

use async_trait::async_trait;
use reqwest::StatusCode;
use sea_orm::{DeriveActiveEnum, EnumIter};
use serde::{Deserialize, de::DeserializeOwned};

use crate::config::{ProvidersSettings, Secret};

pub mod claude;
pub mod gemini;
pub mod gpt;
pub mod grok;

/// In the configuration file and in the database a provider is written as it
/// is displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, EnumIter, DeriveActiveEnum)]
#[serde(rename_all = "lowercase")]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "lowercase")]
pub enum ProviderId {
    Claude,
    Gemini,
    Gpt,
    Grok,
}

impl ProviderId {
    #[cfg(test)]
    pub const ALL: [Self; 4] = [Self::Claude, Self::Gemini, Self::Gpt, Self::Grok];
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Claude => "claude",
            Self::Gemini => "gemini",
            Self::Gpt => "gpt",
            Self::Grok => "grok",
        })
    }
}

/// A responsibility within a decision (TEAM-002). In the database a role is
/// written as its key in `[initial_roles]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Role {
    MarketAnalyst,
    SentimentNewsAnalyst,
    Strategist,
    RiskReviewer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("provider rejected the credential")]
    Auth,
    #[error("provider rate limit reached")]
    RateLimited,
    #[error("provider call timed out")]
    Timeout,
    #[error("provider unavailable: {0}")]
    Unavailable(String),
    #[error("unexpected provider response: {0}")]
    InvalidResponse(String),
}

/// One adapter serves every user: it holds no credential, and each call gets
/// the key it needs (KEY-005). An adapter does not retry; the caller decides.
#[async_trait]
pub trait Provider: Send + Sync {
    fn id(&self) -> ProviderId;

    /// The models the provider offers to `key`.
    async fn list_models(&self, key: &Secret) -> Result<Vec<ModelInfo>, ProviderError>;
}

/// Every provider adapter, by provider. `timeout` is the limit for one call.
pub fn all(
    settings: &ProvidersSettings,
    timeout: Duration,
    http: &reqwest::Client,
) -> HashMap<ProviderId, Arc<dyn Provider>> {
    let adapters: [Arc<dyn Provider>; 4] = [
        Arc::new(claude::Claude::new(&settings.claude, http.clone(), timeout)),
        Arc::new(gemini::Gemini::new(&settings.gemini, http.clone())),
        Arc::new(gpt::Gpt::new(&settings.gpt, http.clone())),
        Arc::new(grok::Grok::new(&settings.grok, http.clone())),
    ];
    adapters
        .into_iter()
        .map(|adapter| (adapter.id(), adapter))
        .collect()
}

/// Sends `request` and decodes the JSON body of a successful response.
///
/// `rejects_key` lets an adapter recognise a refused key that its provider
/// does not report as 401 or 403.
async fn fetch_json<T: DeserializeOwned>(
    request: reqwest::RequestBuilder,
    rejects_key: fn(StatusCode, &str) -> bool,
) -> Result<T, ProviderError> {
    let response = request.send().await.map_err(transport_error)?;
    let status = response.status();
    if status.is_success() {
        return response.json().await.map_err(transport_error);
    }
    let body = response.text().await.unwrap_or_default();
    if rejects_key(status, &body) {
        return Err(ProviderError::Auth);
    }
    // Providers describe their errors in a JSON object.
    let from_api =
        serde_json::from_str::<serde_json::Value>(&body).is_ok_and(|value| value.is_object());
    Err(status_error(status, from_api))
}

fn transport_error(error: reqwest::Error) -> ProviderError {
    let error = error.without_url();
    if error.is_timeout() {
        ProviderError::Timeout
    } else if error.is_decode() {
        ProviderError::InvalidResponse(error.to_string())
    } else {
        ProviderError::Unavailable(error.to_string())
    }
}

/// `from_api` says whether the provider's API itself described the error. A
/// 403 from something in front of the API, such as an edge that blocks the
/// service's address, says nothing about the key and must not count against it.
fn status_error(status: StatusCode, from_api: bool) -> ProviderError {
    match status.as_u16() {
        401 => ProviderError::Auth,
        403 if from_api => ProviderError::Auth,
        429 => ProviderError::RateLimited,
        403 | 500..=599 => ProviderError::Unavailable(format!("HTTP {status}")),
        _ => ProviderError::InvalidResponse(format!("HTTP {status}")),
    }
}

/// A test double, so that agent logic runs with no external call (MNT-002).
#[cfg(test)]
pub mod fake {
    use super::*;

    pub struct FakeProvider {
        pub id: ProviderId,
        pub models: Vec<ModelInfo>,
    }

    #[async_trait]
    impl Provider for FakeProvider {
        fn id(&self) -> ProviderId {
            self.id
        }

        async fn list_models(&self, _key: &Secret) -> Result<Vec<ModelInfo>, ProviderError> {
            Ok(self.models.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_map_onto_the_contract() {
        let status = |code| StatusCode::from_u16(code).unwrap();
        assert!(matches!(
            status_error(status(401), false),
            ProviderError::Auth
        ));
        assert!(matches!(
            status_error(status(403), true),
            ProviderError::Auth
        ));
        assert!(matches!(
            status_error(status(403), false),
            ProviderError::Unavailable(_)
        ));
        assert!(matches!(
            status_error(status(429), true),
            ProviderError::RateLimited
        ));
        assert!(matches!(
            status_error(status(503), false),
            ProviderError::Unavailable(_)
        ));
        assert!(matches!(
            status_error(status(404), true),
            ProviderError::InvalidResponse(_)
        ));
        assert!(matches!(
            status_error(status(302), false),
            ProviderError::InvalidResponse(_)
        ));
    }
}
