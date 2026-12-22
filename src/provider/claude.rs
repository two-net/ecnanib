//! Claude adapter, built on Anthropic's official Rust SDK.

use std::time::Duration;

use anthropic::{
    CallError, Client,
    error::{ConfigError, RequestError},
    types::models::{ModelInfoLifecycle, ModelListParams},
};
use async_trait::async_trait;

use super::{ModelInfo, Provider, ProviderError, ProviderId, status_error, token_type};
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

    fn token_types(&self) -> &'static [&'static str] {
        &[
            token_type::INPUT,
            token_type::OUTPUT,
            token_type::CACHE_READ,
            token_type::CACHE_WRITE,
        ]
    }

    /// The list tells a model's stage of life, its context size and what it
    /// supports. It tells no price.
    async fn list_models(&self, key: &Secret) -> Result<Vec<ModelInfo>, ProviderError> {
        let client = self.client(key)?;
        // Asked for no stage of life, the API lists the active and the
        // deprecated models. A retired model is no longer listed.
        let mut pages = client
            .models()
            .list(ModelListParams::new().limit(1000))
            .auto_pager();
        let mut models = Vec::new();
        while let Some(model) = pages.try_next().await.map_err(call_error)? {
            // No call reaches a retired model, whatever lists it.
            if model.lifecycle == ModelInfoLifecycle::Retired {
                continue;
            }
            let capabilities = model.capabilities.as_ref();
            models.push(ModelInfo {
                deprecated: model.lifecycle == ModelInfoLifecycle::Deprecated,
                structured_output: capabilities.map(|told| told.structured_outputs.supported),
                live_search: capabilities
                    .and_then(|told| told.server_tools.as_ref())
                    .map(|tools| tools.web_search.supported),
                context_tokens: model.max_input_tokens,
                prices: Vec::new(),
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
        let supported = |supported: bool| json!({ "supported": supported });
        // Every capability that the API tells of a model.
        let capabilities = |structured_outputs: bool, web_search: bool| {
            json!({
                "async_tools": supported(true),
                "batch": supported(true),
                "citations": supported(true),
                "code_execution": supported(true),
                "context_management": {
                    "supported": true,
                    "clear_thinking_20251015": supported(true),
                    "clear_tool_uses_20250919": supported(true),
                    "compact_20260112": supported(true)
                },
                "effort": {
                    "supported": true,
                    "low": supported(true),
                    "medium": supported(true),
                    "high": supported(true),
                    "xhigh": supported(false),
                    "max": supported(true)
                },
                "image_input": supported(true),
                "pdf_input": supported(true),
                "server_tools": {
                    "supported": true,
                    "code_execution": supported(true),
                    "web_search": supported(web_search)
                },
                "structured_outputs": supported(structured_outputs),
                "thinking": {
                    "supported": true,
                    "types": {
                        "adaptive": supported(true),
                        "enabled": supported(true)
                    }
                }
            })
        };
        let model = |id: &str, name: &str, lifecycle: &str| {
            json!({
                "type": "model",
                "id": id,
                "display_name": name,
                "created_at": "2026-09-21T00:00:00Z",
                "lifecycle": lifecycle,
                "line": null,
                "capabilities": null,
                "max_input_tokens": 1000000,
                "max_tokens": 128000,
                "deprecated_at": null,
                "retires_at": null
            })
        };
        let mut current = model("claude-test-2", "Claude Test 2", "active");
        current["capabilities"] = capabilities(true, true);
        let mut leaving = model("claude-test-1", "Claude Test 1", "deprecated");
        leaving["capabilities"] = capabilities(false, false);
        leaving["max_input_tokens"] = json!(200000);
        leaving["deprecated_at"] = json!("2026-11-01T00:00:00Z");
        leaving["retires_at"] = json!("2027-05-01T00:00:00Z");
        // Told nothing of what it supports, and nothing of its size.
        let mut untold = model("claude-test-3", "Claude Test 3", "active");
        untold["max_input_tokens"] = json!(null);
        let gone = model("claude-test-0", "Claude Test 0", "retired");
        Json(json!({
            "data": [current, leaving, untold, gone],
            "first_id": "claude-test-2",
            "last_id": "claude-test-0",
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

    /// CAT-001: the list tells a model's stage of life, what it supports and
    /// its context size. A retired model is not offered.
    #[tokio::test]
    async fn lists_models_with_what_the_api_tells_of_them() {
        let models = claude().await.list_models(&testutil::key()).await.unwrap();
        assert_eq!(
            models,
            [
                ModelInfo {
                    id: "claude-test-2".into(),
                    display_name: "Claude Test 2".into(),
                    deprecated: false,
                    structured_output: Some(true),
                    live_search: Some(true),
                    context_tokens: Some(1_000_000),
                    prices: vec![],
                },
                ModelInfo {
                    id: "claude-test-1".into(),
                    display_name: "Claude Test 1".into(),
                    deprecated: true,
                    structured_output: Some(false),
                    live_search: Some(false),
                    context_tokens: Some(200_000),
                    prices: vec![],
                },
                ModelInfo {
                    id: "claude-test-3".into(),
                    display_name: "Claude Test 3".into(),
                    ..Default::default()
                },
            ]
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
