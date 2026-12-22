//! GPT adapter (OpenAI API).

use async_trait::async_trait;
use serde::Deserialize;

use super::{ModelInfo, Provider, ProviderError, ProviderId, fetch_json, token_type};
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

/// Far more pages than a real catalog has. Stops a list that never ends.
const MAX_PAGES: usize = 20;

/// The start of the identifier of a fine-tuned model. Such a model belongs
/// to the organization of the key that lists it, and no other key reaches it.
const FINE_TUNED: &str = "ft:";

#[derive(Deserialize)]
struct ModelList {
    data: Vec<Model>,
    /// Told only where the list comes in pages.
    #[serde(default)]
    has_more: bool,
    last_id: Option<String>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
    /// The day the model shuts down, once that is announced.
    shutdown_date: Option<String>,
}

#[async_trait]
impl Provider for Gpt {
    fn id(&self) -> ProviderId {
        ProviderId::Gpt
    }

    fn token_types(&self) -> &'static [&'static str] {
        &[
            token_type::INPUT,
            token_type::OUTPUT,
            token_type::CACHE_READ,
        ]
    }

    /// The list tells whether a model has a day to shut down, and nothing
    /// else: no price, no context size, nothing of what a model supports,
    /// and not whether it answers a prompt at all.
    async fn list_models(&self, key: &Secret) -> Result<Vec<ModelInfo>, ProviderError> {
        let mut models = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut request = self
                .http
                .get(format!("{}/v1/models", self.base_url))
                .bearer_auth(key.expose());
            if let Some(last) = &after {
                request = request.query(&[("after", last)]);
            }
            let list: ModelList = fetch_json(request, |_, _| false).await?;
            let listed = list
                .data
                .into_iter()
                .filter(|model| !model.id.starts_with(FINE_TUNED));
            models.extend(listed.map(|model| {
                ModelInfo {
                    // The API gives a model no name other than its identifier.
                    display_name: model.id.clone(),
                    deprecated: model
                        .shutdown_date
                        .is_some_and(|date| !date.trim().is_empty()),
                    id: model.id,
                    ..Default::default()
                }
            }));
            if !list.has_more {
                return Ok(models);
            }
            // A list that goes on says where from. One that does not is not
            // whole, and is not taken for one (CAT-003).
            match list.last_id {
                Some(last) if !last.is_empty() => after = Some(last),
                _ => {
                    return Err(ProviderError::InvalidResponse(
                        "the model list goes on from nowhere".into(),
                    ));
                }
            }
        }
        Err(ProviderError::InvalidResponse(
            "the model list does not end".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use axum::{
        Json, Router,
        extract::Query,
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
                  "shutdown_date": null },
                { "id": "gpt-test-0", "object": "model", "created": 0, "owned_by": "openai",
                  "shutdown_date": "2027-03-31" },
                { "id": "ft:gpt-test-1:operator::abc123", "object": "model", "created": 3,
                  "owned_by": "org-operator" },
                { "id": "text-embedding-test", "object": "model", "created": 4,
                  "owned_by": "system" }
            ]
        }))
        .into_response()
    }

    /// The same list in pages of one model, as the API serves a long one.
    async fn paged(Query(query): Query<HashMap<String, String>>) -> Response {
        let page = |id: &str, has_more: bool| {
            Json(json!({
                "object": "list",
                "data": [{ "id": id, "object": "model", "created": 1, "owned_by": "openai" }],
                "first_id": id,
                "last_id": id,
                "has_more": has_more
            }))
        };
        match query.get("after").map(String::as_str) {
            None => page("gpt-test-1", true),
            Some("gpt-test-1") => page("gpt-test-2", true),
            Some("gpt-test-2") => page("gpt-test-3", false),
            Some(_) => return StatusCode::UNPROCESSABLE_ENTITY.into_response(),
        }
        .into_response()
    }

    async fn gpt(router: Router) -> Gpt {
        let base_url = testutil::serve(router).await;
        Gpt::new(
            &testutil::provider_settings(&base_url),
            testutil::http_client(),
        )
    }

    /// CAT-001: the list tells that a model is on its way out. The
    /// operator's own fine-tuned models are not offered. What the list does
    /// not tell apart stays in.
    #[tokio::test]
    async fn lists_models_with_what_the_api_tells_of_them() {
        let gpt = gpt(Router::new().route("/v1/models", get(models))).await;
        let models = gpt.list_models(&testutil::key()).await.unwrap();
        let listed = |id: &str, deprecated: bool| ModelInfo {
            id: id.into(),
            display_name: id.into(),
            deprecated,
            ..Default::default()
        };
        assert_eq!(
            models,
            [
                listed("gpt-test-1", false),
                listed("gpt-test-2", false),
                listed("gpt-test-0", true),
                listed("text-embedding-test", false),
            ]
        );
    }

    /// CAT-003: a list that comes in pages is read to its end, so that no
    /// model is missed and taken as removed.
    #[tokio::test]
    async fn lists_models_across_pages() {
        let gpt = gpt(Router::new().route("/v1/models", get(paged))).await;
        let models = gpt.list_models(&testutil::key()).await.unwrap();
        let ids: Vec<_> = models.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids, ["gpt-test-1", "gpt-test-2", "gpt-test-3"]);

        let endless = get(|| async {
            Json(json!({ "object": "list", "data": [], "last_id": "again", "has_more": true }))
        });
        let gpt = self::gpt(Router::new().route("/v1/models", endless)).await;
        let result = gpt.list_models(&testutil::key()).await;
        assert!(
            matches!(result, Err(ProviderError::InvalidResponse(_))),
            "{result:?}"
        );

        let cut_short = get(|| async {
            Json(json!({ "object": "list", "data": [{ "id": "gpt-test-1" }], "has_more": true }))
        });
        let gpt = self::gpt(Router::new().route("/v1/models", cut_short)).await;
        let result = gpt.list_models(&testutil::key()).await;
        assert!(
            matches!(result, Err(ProviderError::InvalidResponse(_))),
            "{result:?}"
        );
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
            testutil::http_client(),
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
