//! Claude adapter, built on Anthropic's official Rust SDK.

use std::time::Duration;

use anthropic::{
    CallError, Client,
    error::{ConfigError, RequestError},
    types::models::ModelListParams,
};
use async_trait::async_trait;

use super::{ModelInfo, Provider, ProviderError, ProviderId, status_error};
use crate::config::{ProviderSettings, Secret};

pub struct Claude {
    base_url: String,
    http: reqwest::Client,
    timeout: Duration,
}

impl Claude {
    /// `timeout` is the limit for one call. The SDK keeps its own, so the
    /// shared client's limit is repeated to it.
    pub fn new(settings: &ProviderSettings, http: reqwest::Client, timeout: Duration) -> Self {
        Self {
            base_url: settings.base_url.clone(),
            http,
            timeout,
        }
    }

    /// An SDK client for one call. It is cheap: the connection pool is the
    /// shared one. `Client::builder()` reads no environment variable, so the
    /// key and the address come from the configuration file only.
    fn client(&self, key: &Secret) -> Result<Client, ProviderError> {
        Client::builder()
            .api_key(key.expose())
            .base_url(self.base_url.as_str())
            .http_client(self.http.clone())
            .timeout(self.timeout)
            .max_retries(0)
            // The SDK follows redirects itself, and one could lead to a host
            // that is not in the configuration (SEC-006).
            .max_redirects(0)
            .build()
            .map_err(|error| match error {
                // A problem with the key. The message is not passed on.
                ConfigError::Credentials { .. }
                | ConfigError::ConflictingCredentials { .. }
                | ConfigError::UnsupportedCredentials { .. } => ProviderError::Auth,
                other => ProviderError::Unavailable(other.to_string()),
            })
    }
}

#[async_trait]
impl Provider for Claude {
    fn id(&self) -> ProviderId {
        ProviderId::Claude
    }

    async fn list_models(&self, key: &Secret) -> Result<Vec<ModelInfo>, ProviderError> {
        let client = self.client(key)?;
        let mut pages = client
            .models()
            .list(ModelListParams::new().limit(1000))
            .auto_pager();
        let mut models = Vec::new();
        while let Some(model) = pages.try_next().await.map_err(call_error)? {
            models.push(ModelInfo {
                id: model.id,
                display_name: model.display_name,
            });
        }
        Ok(models)
    }
}

fn call_error(error: CallError) -> ProviderError {
    match error {
        CallError::Api(error) => status_error(error.status(), error.error_type().is_some()),
        // The SDK sends nothing without a usable key.
        CallError::Request(
            RequestError::MissingCredentials { .. } | RequestError::Credentials(_),
        ) => ProviderError::Auth,
        CallError::Timeout(_) => ProviderError::Timeout,
        CallError::Decode(error) => ProviderError::InvalidResponse(error.to_string()),
        other => ProviderError::Unavailable(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        Json, Router,
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::get,
    };
    use serde_json::json;

    use super::*;
    use crate::testutil;

    async fn models(headers: HeaderMap) -> Response {
        if !testutil::has_key(&headers, "x-api-key") && !testutil::has_bearer(&headers) {
            let body = json!({
                "type": "error",
                "error": { "type": "authentication_error", "message": "invalid x-api-key" }
            });
            return (StatusCode::UNAUTHORIZED, Json(body)).into_response();
        }
        Json(json!({
            "data": [{
                "type": "model",
                "id": "claude-test-1",
                "display_name": "Claude Test 1",
                "created_at": "2026-09-21T00:00:00Z",
                "lifecycle": "active",
                "line": null,
                "capabilities": null,
                "max_input_tokens": 1000000,
                "max_tokens": 128000,
                "deprecated_at": null,
                "retires_at": null
            }],
            "first_id": "claude-test-1",
            "last_id": "claude-test-1",
            "has_more": false
        }))
        .into_response()
    }

    async fn claude() -> Claude {
        let base_url = testutil::serve(Router::new().route("/v1/models", get(models))).await;
        Claude::new(
            &testutil::provider_settings(&base_url),
            testutil::http_client(),
            testutil::settings().http.timeout,
        )
    }

    #[tokio::test]
    async fn lists_models() {
        let models = claude().await.list_models(&testutil::key()).await.unwrap();
        assert_eq!(
            models,
            [ModelInfo {
                id: "claude-test-1".into(),
                display_name: "Claude Test 1".into()
            }]
        );
    }

    #[tokio::test]
    async fn reports_a_rejected_key() {
        let result = claude().await.list_models(&Secret::new("wrong")).await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");
    }

    #[tokio::test]
    async fn does_not_follow_a_redirect() {
        let (base_url, reached_elsewhere) = testutil::redirecting_server().await;
        let claude = Claude::new(
            &testutil::provider_settings(&base_url),
            testutil::http_client(),
            testutil::settings().http.timeout,
        );
        let result = claude.list_models(&testutil::key()).await;
        assert!(result.is_err(), "{result:?}");
        assert!(!reached_elsewhere.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// The SDK is given the limit for one call (DEC-010).
    #[tokio::test]
    async fn gives_up_after_the_configured_timeout() {
        let silent = get(std::future::pending::<()>);
        let base_url = testutil::serve(Router::new().route("/v1/models", silent)).await;
        let claude = Claude::new(
            &testutil::provider_settings(&base_url),
            testutil::http_client(),
            Duration::from_millis(50),
        );
        let result = claude.list_models(&testutil::key()).await;
        assert!(matches!(result, Err(ProviderError::Timeout)), "{result:?}");
    }

    #[tokio::test]
    async fn reports_a_missing_key() {
        let result = claude().await.list_models(&Secret::new("")).await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");
    }
}
