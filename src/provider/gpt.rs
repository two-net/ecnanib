//! GPT adapter (OpenAI API).

use async_trait::async_trait;
use serde::Deserialize;

use super::{ModelInfo, Provider, ProviderError, ProviderId, fetch_json};
use crate::config::{ProviderSettings, Secret};

pub struct Gpt {
    base_url: String,
    http: reqwest::Client,
}

impl Gpt {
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

#[async_trait]
impl Provider for Gpt {
    fn id(&self) -> ProviderId {
        ProviderId::Gpt
    }

    async fn list_models(&self, key: &Secret) -> Result<Vec<ModelInfo>, ProviderError> {
        let request = self
            .http
            .get(format!("{}/v1/models", self.base_url))
            .bearer_auth(key.expose());
        let list: ModelList = fetch_json(request, |_, _| false).await?;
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
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::get,
    };
    use serde_json::json;

    use super::*;
    use crate::testutil;

    async fn models(headers: HeaderMap) -> Response {
        if !testutil::has_bearer(&headers) {
            let body = json!({ "error": { "code": "invalid_api_key" } });
            return (StatusCode::UNAUTHORIZED, Json(body)).into_response();
        }
        Json(json!({
            "object": "list",
            "data": [
                { "id": "gpt-test-1", "object": "model", "created": 1, "owned_by": "openai" },
                { "id": "gpt-test-2", "object": "model", "created": 2, "owned_by": "openai",
                  "shutdown_date": null }
            ]
        }))
        .into_response()
    }

    async fn gpt(router: Router) -> Gpt {
        let base_url = testutil::serve(router).await;
        Gpt::new(
            &testutil::provider_settings(&base_url),
            crate::http_client().unwrap(),
        )
    }

    #[tokio::test]
    async fn lists_models() {
        let gpt = gpt(Router::new().route("/v1/models", get(models))).await;
        let models = gpt.list_models(&testutil::key()).await.unwrap();
        let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["gpt-test-1", "gpt-test-2"]);
        assert_eq!(models[0].display_name, "gpt-test-1");
    }

    #[tokio::test]
    async fn reports_a_rejected_key() {
        let gpt = gpt(Router::new().route("/v1/models", get(models))).await;
        let result = gpt.list_models(&Secret::new("wrong")).await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");
    }

    #[tokio::test]
    async fn does_not_follow_a_redirect() {
        let (base_url, reached_elsewhere) = testutil::redirecting_server().await;
        let gpt = Gpt::new(
            &testutil::provider_settings(&base_url),
            crate::http_client().unwrap(),
        );
        let result = gpt.list_models(&testutil::key()).await;
        assert!(result.is_err(), "{result:?}");
        assert!(!reached_elsewhere.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// A 403 counts against the key only when the API itself sent it.
    #[tokio::test]
    async fn tells_a_refused_key_from_a_blocked_address() {
        let api = Router::new().route(
            "/v1/models",
            get(|| async {
                let body = json!({ "error": { "code": "insufficient_permissions" } });
                (StatusCode::FORBIDDEN, Json(body))
            }),
        );
        let result = gpt(api).await.list_models(&testutil::key()).await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");

        let edge = Router::new().route(
            "/v1/models",
            get(|| async { (StatusCode::FORBIDDEN, "<html>Access denied</html>") }),
        );
        let result = gpt(edge).await.list_models(&testutil::key()).await;
        assert!(
            matches!(result, Err(ProviderError::Unavailable(_))),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn maps_failures_onto_the_contract() {
        let limited = Router::new().route(
            "/v1/models",
            get(|| async { StatusCode::TOO_MANY_REQUESTS }),
        );
        let result = gpt(limited).await.list_models(&testutil::key()).await;
        assert!(
            matches!(result, Err(ProviderError::RateLimited)),
            "{result:?}"
        );

        let down = Router::new().route(
            "/v1/models",
            get(|| async { StatusCode::SERVICE_UNAVAILABLE }),
        );
        let result = gpt(down).await.list_models(&testutil::key()).await;
        assert!(
            matches!(result, Err(ProviderError::Unavailable(_))),
            "{result:?}"
        );

        let odd = Router::new().route(
            "/v1/models",
            get(|| async { Json(json!({ "models": [] })) }),
        );
        let result = gpt(odd).await.list_models(&testutil::key()).await;
        assert!(
            matches!(result, Err(ProviderError::InvalidResponse(_))),
            "{result:?}"
        );
    }
}
