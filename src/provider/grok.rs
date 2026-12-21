//! Grok adapter (xAI API).

use async_trait::async_trait;
use reqwest::StatusCode;
use serde::Deserialize;

use super::{ModelInfo, Provider, ProviderError, ProviderId, fetch_json};
use crate::config::{ProviderSettings, Secret};

pub struct Grok {
    base_url: String,
    http: reqwest::Client,
}

impl Grok {
    pub fn new(settings: &ProviderSettings, http: reqwest::Client) -> Self {
        Self {
            base_url: settings.base_url.clone(),
            http,
        }
    }
}

#[derive(Deserialize)]
struct ModelList {
    data: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
}

/// xAI answers a wrong key with 400 and
/// `{"code":"invalid-argument","error":"Incorrect API key provided. …"}`.
fn rejects_key(status: StatusCode, body: &str) -> bool {
    status == StatusCode::BAD_REQUEST && body.contains("API key")
}

#[async_trait]
impl Provider for Grok {
    fn id(&self) -> ProviderId {
        ProviderId::Grok
    }

    async fn list_models(&self, key: &Secret) -> Result<Vec<ModelInfo>, ProviderError> {
        let request = self
            .http
            .get(format!("{}/v1/models", self.base_url))
            .bearer_auth(key.expose());
        let list: ModelList = fetch_json(request, rejects_key).await?;
        // The API gives a model no name other than its identifier.
        Ok(list
            .data
            .into_iter()
            .map(|model| ModelInfo {
                display_name: model.id.clone(),
                id: model.id,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        Json, Router,
        http::HeaderMap,
        response::{IntoResponse, Response},
        routing::get,
    };
    use serde_json::json;

    use super::*;
    use crate::testutil;

    async fn models(headers: HeaderMap) -> Response {
        if !testutil::has_bearer(&headers) {
            let body = json!({
                "code": "invalid-argument",
                "error": "Incorrect API key provided. You can obtain an API key from https://console.x.ai."
            });
            return (StatusCode::BAD_REQUEST, Json(body)).into_response();
        }
        Json(json!({
            "object": "list",
            "data": [{
                "id": "grok-test-1", "object": "model", "created": 1, "owned_by": "xai",
                "aliases": ["grok-test"], "context_length": 2000000
            }]
        }))
        .into_response()
    }

    async fn grok(router: Router) -> Grok {
        let base_url = testutil::serve(router).await;
        Grok::new(
            &testutil::provider_settings(&base_url),
            crate::http_client().unwrap(),
        )
    }

    #[tokio::test]
    async fn lists_models() {
        let grok = grok(Router::new().route("/v1/models", get(models))).await;
        let models = grok.list_models(&testutil::key()).await.unwrap();
        assert_eq!(
            models,
            [ModelInfo {
                id: "grok-test-1".into(),
                display_name: "grok-test-1".into()
            }]
        );
    }

    #[tokio::test]
    async fn reports_a_rejected_key() {
        let grok = grok(Router::new().route("/v1/models", get(models))).await;
        let result = grok.list_models(&Secret::new("wrong")).await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");
    }

    #[tokio::test]
    async fn another_bad_request_is_not_a_rejected_key() {
        let router = Router::new().route(
            "/v1/models",
            get(|| async {
                (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": "bad cursor" })),
                )
            }),
        );
        let result = grok(router).await.list_models(&testutil::key()).await;
        assert!(
            matches!(result, Err(ProviderError::InvalidResponse(_))),
            "{result:?}"
        );
    }
}
