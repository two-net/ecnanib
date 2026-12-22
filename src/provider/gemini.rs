//! Gemini adapter (Google Generative Language API).

use async_trait::async_trait;
use reqwest::StatusCode;
use serde::Deserialize;

use super::{ModelInfo, Provider, ProviderError, ProviderId, fetch_json, token_type};
use crate::config::{ProviderSettings, Secret};

/// The largest page the API serves.
const PAGE_SIZE: &str = "1000";

/// Far more pages than a real catalog has. Stops a page token that never ends.
const MAX_PAGES: usize = 20;

/// The method of a model that answers a prompt. The list also holds models
/// that do other things, such as embedding text, and those have it not.
const GENERATES: &str = "generateContent";

pub struct Gemini {
    base_url: String,
    http: reqwest::Client,
}

impl Gemini {
    pub fn new(settings: &ProviderSettings, http: reqwest::Client) -> Self {
        Self {
            base_url: settings.base_url.clone(),
            http,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(default)]
    models: Vec<Model>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Model {
    /// `models/{id}`
    name: String,
    display_name: Option<String>,
    input_token_limit: Option<i64>,
    #[serde(default)]
    supported_generation_methods: Vec<String>,
}

/// Google answers a wrong key with 400 `INVALID_ARGUMENT` and the reason
/// `API_KEY_INVALID`.
fn rejects_key(status: StatusCode, body: &str) -> bool {
    status == StatusCode::BAD_REQUEST && body.contains("API_KEY_INVALID")
}

#[async_trait]
impl Provider for Gemini {
    fn id(&self) -> ProviderId {
        ProviderId::Gemini
    }

    fn token_types(&self) -> &'static [&'static str] {
        &[
            token_type::INPUT,
            token_type::OUTPUT,
            token_type::CACHE_READ,
        ]
    }

    /// The list tells a model's context size. It tells no stage of life, no
    /// price, and nothing of structured output or live search.
    async fn list_models(&self, key: &Secret) -> Result<Vec<ModelInfo>, ProviderError> {
        let mut models = Vec::new();
        let mut page_token: Option<String> = None;
        for _ in 0..MAX_PAGES {
            // The key travels in a header, not in the URL, so it cannot end up
            // in a logged address.
            let mut request = self
                .http
                .get(format!("{}/v1beta/models", self.base_url))
                .header("x-goog-api-key", key.expose())
                .query(&[("pageSize", PAGE_SIZE)]);
            if let Some(token) = &page_token {
                request = request.query(&[("pageToken", token)]);
            }
            let page: Page = fetch_json(request, rejects_key).await?;
            let generating = page.models.into_iter().filter(|model| {
                let methods = &model.supported_generation_methods;
                methods.iter().any(|method| method == GENERATES)
            });
            models.extend(generating.map(|model| {
                let id = model
                    .name
                    .strip_prefix("models/")
                    .unwrap_or(&model.name)
                    .to_owned();
                ModelInfo {
                    display_name: model.display_name.unwrap_or_else(|| id.clone()),
                    id,
                    context_tokens: model.input_token_limit,
                    ..Default::default()
                }
            }));
            match page.next_page_token {
                Some(token) if !token.is_empty() => page_token = Some(token),
                _ => return Ok(models),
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
        http::HeaderMap,
        response::{IntoResponse, Response},
        routing::get,
    };
    use serde_json::json;

    use super::*;
    use crate::testutil;

    /// Two pages, as the real API serves them.
    async fn models(headers: HeaderMap, Query(query): Query<HashMap<String, String>>) -> Response {
        if !testutil::has_key(&headers, "x-goog-api-key") {
            let body = json!({ "error": {
                "code": 400,
                "message": "API key not valid. Please pass a valid API key.",
                "status": "INVALID_ARGUMENT",
                "details": [{ "reason": "API_KEY_INVALID", "domain": "googleapis.com" }]
            }});
            return (StatusCode::BAD_REQUEST, Json(body)).into_response();
        }
        if query.get("pageSize").map(String::as_str) != Some(PAGE_SIZE) {
            return StatusCode::UNPROCESSABLE_ENTITY.into_response();
        }
        match query.get("pageToken").map(String::as_str) {
            None => Json(json!({
                "models": [{
                    "name": "models/gemini-test-1", "baseModelId": "gemini-test-1", "version": "1",
                    "displayName": "Gemini Test 1", "inputTokenLimit": 1000000,
                    "outputTokenLimit": 65536, "thinking": true,
                    "supportedGenerationMethods": ["generateContent", "countTokens"]
                }, {
                    "name": "models/gemini-embedding-test", "baseModelId": "gemini-embedding-test",
                    "version": "1", "displayName": "Gemini Embedding Test",
                    "inputTokenLimit": 2048, "supportedGenerationMethods": ["embedContent"]
                }],
                "nextPageToken": "page-2"
            })),
            Some("page-2") => Json(json!({
                "models": [{
                    "name": "models/gemini-test-2", "baseModelId": "gemini-test-2", "version": "1",
                    "supportedGenerationMethods": ["generateContent"]
                }, {
                    "name": "models/gemini-untold-test", "baseModelId": "gemini-untold-test",
                    "version": "1"
                }]
            })),
            Some(_) => Json(json!({})),
        }
        .into_response()
    }

    async fn gemini() -> Gemini {
        let base_url = testutil::serve(Router::new().route("/v1beta/models", get(models))).await;
        Gemini::new(
            &testutil::provider_settings(&base_url),
            testutil::http_client(),
        )
    }

    /// CAT-001: the list tells the context size. A model that does not
    /// answer a prompt, such as one that embeds text, is not offered.
    #[tokio::test]
    async fn lists_the_generating_models_across_pages() {
        let models = gemini().await.list_models(&testutil::key()).await.unwrap();
        assert_eq!(
            models,
            [
                ModelInfo {
                    id: "gemini-test-1".into(),
                    display_name: "Gemini Test 1".into(),
                    context_tokens: Some(1_000_000),
                    ..Default::default()
                },
                ModelInfo {
                    id: "gemini-test-2".into(),
                    display_name: "gemini-test-2".into(),
                    ..Default::default()
                },
            ]
        );
        // What the list does not tell is not made up.
        assert_eq!(models[0].structured_output, None);
        assert_eq!(models[0].live_search, None);
        assert!(!models[0].deprecated);
        assert!(models[0].prices.is_empty());
    }

    #[tokio::test]
    async fn gives_up_on_a_list_that_does_not_end() {
        let endless = get(|| async { Json(json!({ "models": [], "nextPageToken": "again" })) });
        let base_url = testutil::serve(Router::new().route("/v1beta/models", endless)).await;
        let gemini = Gemini::new(
            &testutil::provider_settings(&base_url),
            testutil::http_client(),
        );
        let result = gemini.list_models(&testutil::key()).await;
        assert!(
            matches!(result, Err(ProviderError::InvalidResponse(_))),
            "{result:?}"
        );
    }

    #[tokio::test]
    async fn reports_a_rejected_key() {
        let result = gemini().await.list_models(&Secret::new("wrong")).await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");
    }
}
