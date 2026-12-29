//! GPT adapter (OpenAI API).

use std::time::Duration;

use async_trait::async_trait;
use serde::Deserialize;

use super::{
    Adapter, ModelInfo, Provider, ProviderError, ProviderId, Question, Reply, fetch_json,
    responses, token_type,
};
use crate::config::{ProviderSettings, Secret};

pub struct Gpt {
    base_url: String,
    http: reqwest::Client,
}

impl Adapter for Gpt {
    const NAME: &'static str = "GPT";
    const ISSUER: &'static str = "OpenAI";
    const HUE: &'static str = "violet";

    /// The limit for one call is the one that `http` keeps.
    fn new(settings: &ProviderSettings, http: reqwest::Client, _timeout: Duration) -> Self {
        Self {
            base_url: settings.base_url.clone(),
            http,
        }
    }
}

/// Far more pages than a real catalog has. Stops a list that never ends.
const MAX_PAGES: usize = 20;

/// The tool that lets a model search the web (TEAM-002). The provider bills
/// a search apart from the tokens.
const SEARCH_TOOLS: [&str; 1] = ["web_search"];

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

    /// Tokens written to the cache are counted with the input: the provider
    /// prices input, output and what it reads from its cache.
    async fn ask(&self, key: &Secret, question: &Question<'_>) -> Result<Reply, ProviderError> {
        let no_other_refusal = |_, _: &str| false;
        responses::ask(
            &self.http,
            &self.base_url,
            key,
            question,
            &SEARCH_TOOLS,
            no_other_refusal,
        )
        .await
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
    use crate::{provider::responses::tests as api, testutil};

    fn question(live_search: bool, timeout: Duration) -> Question<'static> {
        Question {
            model: "gpt-test-1",
            prompt: "You are the Strategist.",
            data: "{\"price\": \"88000\"}",
            live_search,
            effort: None,
            timeout,
        }
    }

    const LIMIT: Duration = Duration::from_secs(5);

    /// DEC-004, COST-001: the prompt goes as the instructions and the data
    /// as the message, with the user's key. The answer's text and its tokens
    /// come back.
    #[tokio::test]
    async fn asks_a_model_one_question() {
        let usage = json!({
            "input_tokens": 1200,
            "input_tokens_details": { "cached_tokens": 200 },
            "output_tokens": 300,
            "output_tokens_details": { "reasoning_tokens": 250 },
            "total_tokens": 1500
        });
        let (router, received) = api::server(api::completed("{\"action\": \"hold\"}", usage));
        let gpt = gpt(router).await;

        let reply = gpt.ask(&testutil::key(), &question(false, LIMIT)).await;
        let reply = reply.unwrap();
        assert_eq!(reply.text, "{\"action\": \"hold\"}");
        assert_eq!(
            reply.tokens,
            [
                (token_type::INPUT, 1000),
                (token_type::OUTPUT, 300),
                (token_type::CACHE_READ, 200)
            ]
        );
        let sent = received.lock().unwrap()[0].clone();
        assert_eq!(
            sent,
            json!({
                "model": "gpt-test-1",
                "instructions": "You are the Strategist.",
                "input": [{ "role": "user", "content": "{\"price\": \"88000\"}" }],
                "max_output_tokens": 16000,
                "store": false
            })
        );

        // TEAM-002: the model searches only where the question allows it.
        gpt.ask(&testutil::key(), &question(true, LIMIT))
            .await
            .unwrap();
        let sent = received.lock().unwrap()[1].clone();
        assert_eq!(sent["tools"], json!([{ "type": "web_search" }]));
    }

    #[tokio::test]
    async fn a_question_maps_failures_onto_the_contract() {
        let (router, received) = api::server(json!({}));
        let result = gpt(router)
            .await
            .ask(&Secret::new("wrong"), &question(false, LIMIT))
            .await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");
        assert!(received.lock().unwrap().is_empty());

        for (status, limited) in [
            (StatusCode::TOO_MANY_REQUESTS, true),
            (StatusCode::SERVICE_UNAVAILABLE, false),
        ] {
            let gpt = gpt(api::failing(status)).await;
            let result = gpt.ask(&testutil::key(), &question(false, LIMIT)).await;
            match result {
                Err(ProviderError::RateLimited) => assert!(limited),
                Err(ProviderError::Unavailable(_)) => assert!(!limited),
                other => panic!("{other:?}"),
            }
        }

        // A response that the provider gave up on.
        let failed = |code: &str| {
            json!({ "status": "failed", "error": { "code": code, "message": "hunter2" },
                    "output": [], "usage": null })
        };
        let (router, _) = api::server(failed("rate_limit_exceeded"));
        let result = gpt(router)
            .await
            .ask(&testutil::key(), &question(false, LIMIT))
            .await;
        assert!(
            matches!(result, Err(ProviderError::RateLimited)),
            "{result:?}"
        );
        let (router, _) = api::server(failed("server_error"));
        let result = gpt(router)
            .await
            .ask(&testutil::key(), &question(false, LIMIT))
            .await;
        let Err(ProviderError::Unavailable(reason)) = result else {
            panic!("{result:?}");
        };
        assert!(!reason.contains("hunter2"), "{reason}");

        // An answer that tells no usage has no cost to record.
        let mut untold = api::completed("{}", json!(null));
        untold.as_object_mut().unwrap().remove("usage");
        let (router, _) = api::server(untold);
        let result = gpt(router)
            .await
            .ask(&testutil::key(), &question(false, LIMIT))
            .await;
        assert!(
            matches!(result, Err(ProviderError::InvalidResponse(_))),
            "{result:?}"
        );
    }

    /// DEC-010: the call has the limit of the question, not that of the
    /// shared client.
    #[tokio::test]
    async fn a_question_gives_up_at_its_own_limit() {
        let gpt = gpt(api::silent()).await;
        let limit = Duration::from_millis(50);
        let result = gpt.ask(&testutil::key(), &question(false, limit)).await;
        assert!(matches!(result, Err(ProviderError::Timeout)), "{result:?}");
    }

    /// An answer that was cut short is passed on as far as it goes.
    #[tokio::test]
    async fn passes_on_an_answer_that_was_cut_short() {
        let mut cut = api::completed(
            "{\"stance\": \"bull",
            json!({
                "input_tokens": 10, "output_tokens": 16000, "total_tokens": 16010
            }),
        );
        cut["status"] = json!("incomplete");
        cut["incomplete_details"] = json!({ "reason": "max_output_tokens" });
        let (router, _) = api::server(cut);
        let reply = gpt(router)
            .await
            .ask(&testutil::key(), &question(false, LIMIT))
            .await
            .unwrap();
        assert_eq!(reply.text, "{\"stance\": \"bull");
    }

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
            testutil::settings().http.timeout,
        )
    }

    /// CAT-001: the list tells that a model is on its way out. The
    /// fine-tuned models of the key's own organization are not offered. What
    /// the list does not tell apart stays in.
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
            testutil::settings().http.timeout,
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
