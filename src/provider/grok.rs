//! Grok adapter (xAI API).

use std::time::Duration;

use async_trait::async_trait;
use reqwest::StatusCode;
use sea_orm::prelude::Decimal;
use serde::Deserialize;

use super::{
    Adapter, Effort, ModelInfo, Provider, ProviderError, ProviderId, Question, Reply, TokenPrice,
    fetch_json, responses, token_type,
};
use crate::config::{ProviderSettings, Secret};

/// The tools that let a model search the web and X (TEAM-002). The provider
/// bills what they fetch apart from the tokens.
const SEARCH_TOOLS: [&str; 2] = ["web_search", "x_search"];

pub struct Grok {
    base_url: String,
    http: reqwest::Client,
}

impl Adapter for Grok {
    const NAME: &'static str = "Grok";
    const ISSUER: &'static str = "xAI";
    const HUE: &'static str = "mono";

    /// The limit for one call is the one that `http` keeps.
    fn new(settings: &ProviderSettings, http: reqwest::Client, _timeout: Duration) -> Self {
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
    context_length: Option<i64>,
    // The prices of text tokens, in US cents for 100 million tokens. A model
    // that makes pictures has none.
    prompt_text_token_price: Option<i64>,
    cached_prompt_text_token_price: Option<i64>,
    completion_text_token_price: Option<i64>,
    // What the model can be told. The list tells it of some models only.
    capabilities: Option<Capabilities>,
}

#[derive(Deserialize)]
struct Capabilities {
    /// The efforts that a question may name to the model, in the words of
    /// the API. A model that reasons as it does whatever it is told has
    /// none.
    reasoning_effort: Option<Vec<String>>,
}

impl Capabilities {
    /// Every level that a question may name: a model that lacks one of them
    /// refuses the question that names it.
    fn effort(&self) -> bool {
        let named = self.reasoning_effort.as_deref().unwrap_or_default();
        Effort::ALL.into_iter().all(|effort| {
            named
                .iter()
                .any(|level| level == responses::effort_level(effort))
        })
    }
}

/// A price as the API tells it, in US cents for 100 million tokens, as US
/// dollars for one million. Exact: one of the API's units is a ten-thousandth
/// of a dollar for a million tokens.
fn usd_per_million(cents_per_100_million: i64) -> Decimal {
    Decimal::new(cents_per_100_million, 4)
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

    fn token_types(&self) -> &'static [&'static str] {
        &[
            token_type::INPUT,
            token_type::OUTPUT,
            token_type::CACHE_READ,
        ]
    }

    /// The list tells a model's context size and its prices (CAT-004), and
    /// of a model that can be told how much effort to take, the efforts it
    /// can be told (PRF-002). It tells no stage of life, and nothing of
    /// structured output or live search. The prices of a longer context are
    /// not taken.
    async fn list_models(&self, key: &Secret) -> Result<Vec<ModelInfo>, ProviderError> {
        let request = self
            .http
            .get(format!("{}/v1/models", self.base_url))
            .bearer_auth(key.expose());
        let list: ModelList = fetch_json(request, rejects_key).await?;
        let models = list.data.into_iter().filter_map(|model| {
            // A model that answers in text prices the text it answers with.
            // One that makes pictures or video does not.
            let output = model.completion_text_token_price?;
            let told = [
                (token_type::INPUT, model.prompt_text_token_price),
                (token_type::CACHE_READ, model.cached_prompt_text_token_price),
                (token_type::OUTPUT, Some(output)),
            ];
            let prices = told.into_iter().filter_map(|(token_type, price)| {
                // No price is below nothing: such a number is not one.
                let price = price.filter(|price| *price >= 0)?;
                Some(TokenPrice {
                    token_type,
                    usd_per_million: usd_per_million(price),
                })
            });
            Some(ModelInfo {
                // The API gives a model no name other than its identifier.
                display_name: model.id.clone(),
                effort: model.capabilities.as_ref().map(Capabilities::effort),
                context_tokens: model.context_length,
                prices: prices.collect(),
                id: model.id,
                ..Default::default()
            })
        });
        Ok(models.collect())
    }

    async fn ask(&self, key: &Secret, question: &Question<'_>) -> Result<Reply, ProviderError> {
        responses::ask(
            &self.http,
            &self.base_url,
            key,
            question,
            &SEARCH_TOOLS,
            rejects_key,
        )
        .await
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
    use crate::{provider::responses::tests as api, testutil};

    fn question(live_search: bool) -> Question<'static> {
        Question {
            model: "grok-test-1",
            prompt: "You are the Sentiment & News Analyst.",
            data: "{\"pair\": \"BTCUSDT\"}",
            live_search,
            effort: None,
            timeout: std::time::Duration::from_secs(5),
        }
    }

    /// TEAM-002, COST-001: with a search allowed, the model gets the tools
    /// for the web and for X. Its reasoning is counted beside its output,
    /// and is output.
    #[tokio::test]
    async fn asks_a_model_one_question_with_live_search() {
        let usage = json!({
            "input_tokens": 4000,
            "input_tokens_details": { "cached_tokens": 1000 },
            "output_tokens": 90,
            "output_tokens_details": { "reasoning_tokens": 110 },
            "total_tokens": 4200,
            "num_sources_used": 4,
            "num_server_side_tools_used": 2
        });
        let (router, received) = api::server(api::completed("{\"stance\": \"neutral\"}", usage));
        let grok = grok(router).await;

        let reply = grok.ask(&testutil::key(), &question(true)).await.unwrap();
        assert_eq!(reply.text, "{\"stance\": \"neutral\"}");
        assert_eq!(
            reply.tokens,
            [
                (token_type::INPUT, 3000),
                (token_type::OUTPUT, 200),
                (token_type::CACHE_READ, 1000)
            ]
        );
        let sent = received.lock().unwrap()[0].clone();
        assert_eq!(
            sent,
            json!({
                "model": "grok-test-1",
                "instructions": "You are the Sentiment & News Analyst.",
                "input": [{ "role": "user", "content": "{\"pair\": \"BTCUSDT\"}" }],
                "max_output_tokens": 16000,
                "store": false,
                "tools": [{ "type": "web_search" }, { "type": "x_search" }]
            })
        );

        grok.ask(&testutil::key(), &question(false)).await.unwrap();
        let sent = received.lock().unwrap()[1].clone();
        assert!(sent.get("tools").is_none(), "{sent}");
    }

    /// xAI answers a wrong key with 400, also to a question.
    #[tokio::test]
    async fn a_question_reports_a_rejected_key() {
        let refuse = || async {
            let body = json!({
                "code": "invalid-argument",
                "error": "Incorrect API key provided. You can obtain an API key from https://console.x.ai."
            });
            (StatusCode::BAD_REQUEST, Json(body))
        };
        let router = Router::new().route("/v1/responses", axum::routing::post(refuse));
        let result = grok(router)
            .await
            .ask(&Secret::new("wrong"), &question(true))
            .await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");

        let limited = api::failing(StatusCode::TOO_MANY_REQUESTS);
        let result = grok(limited)
            .await
            .ask(&testutil::key(), &question(true))
            .await;
        assert!(
            matches!(result, Err(ProviderError::RateLimited)),
            "{result:?}"
        );
    }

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
                "aliases": ["grok-test"], "context_length": 2000000,
                "prompt_text_token_price": 12500, "cached_prompt_text_token_price": 2000,
                "completion_text_token_price": 25000, "prompt_image_token_price": 0,
                "prompt_text_token_price_long_context": 25000, "long_context_threshold": 200000,
                "capabilities": {
                    "reasoning_effort": ["low", "medium", "high", "xhigh"],
                    "default_reasoning_effort": "high"
                }
            }, {
                "id": "grok-test-2", "object": "model", "created": 2, "owned_by": "xai",
                "aliases": [], "context_length": null,
                "prompt_text_token_price": 3, "cached_prompt_text_token_price": null,
                "completion_text_token_price": 0
            }, {
                "id": "grok-imagine-test", "object": "model", "created": 3, "owned_by": "xai",
                "aliases": [], "context_length": 1024, "image_price": 200000000
            }]
        }))
        .into_response()
    }

    async fn grok(router: Router) -> Grok {
        let base_url = testutil::serve(router).await;
        Grok::new(
            &testutil::provider_settings(&base_url),
            testutil::http_client(),
            testutil::settings().http.timeout,
        )
    }

    /// CAT-001, CAT-004: the list tells the context size and the prices,
    /// and whether the model can be told its effort. A model that makes
    /// pictures is not offered.
    #[tokio::test]
    async fn lists_the_text_models_with_their_prices() {
        let grok = grok(Router::new().route("/v1/models", get(models))).await;
        let models = grok.list_models(&testutil::key()).await.unwrap();
        let price = |token_type, usd: &str| TokenPrice {
            token_type,
            usd_per_million: usd.parse().unwrap(),
        };
        assert_eq!(
            models,
            [
                ModelInfo {
                    id: "grok-test-1".into(),
                    display_name: "grok-test-1".into(),
                    effort: Some(true),
                    context_tokens: Some(2_000_000),
                    prices: vec![
                        price(token_type::INPUT, "1.25"),
                        price(token_type::CACHE_READ, "0.2"),
                        price(token_type::OUTPUT, "2.5"),
                    ],
                    ..Default::default()
                },
                // A price that is not told is none. One of nothing is told.
                ModelInfo {
                    id: "grok-test-2".into(),
                    display_name: "grok-test-2".into(),
                    prices: vec![
                        price(token_type::INPUT, "0.0003"),
                        price(token_type::OUTPUT, "0"),
                    ],
                    ..Default::default()
                },
            ]
        );
        assert_eq!(models[0].structured_output, None);
        assert_eq!(models[0].live_search, None);
        assert!(!models[0].deprecated);
    }

    /// PRF-002: a model can be told its effort when the list names every
    /// level that a question may name. Of a model that the list tells no
    /// capabilities of, it is not known.
    #[tokio::test]
    async fn lists_which_models_can_be_told_their_effort() {
        let listed = |capabilities: serde_json::Value| async move {
            let model = json!({
                "id": "grok-test-1", "object": "model", "created": 1, "owned_by": "xai",
                "context_length": 500000, "prompt_text_token_price": 20000,
                "completion_text_token_price": 60000, "capabilities": capabilities
            });
            let list = json!({ "object": "list", "data": [model] });
            let router = Router::new().route("/v1/models", get(|| async { Json(list) }));
            let models = grok(router).await.list_models(&testutil::key()).await;
            models.unwrap()[0].effort
        };
        let levels = |levels: &[&str]| json!({ "reasoning_effort": levels });

        assert_eq!(listed(levels(&["low", "medium", "high"])).await, Some(true));
        let more = ["none", "low", "medium", "high", "xhigh"];
        assert_eq!(listed(levels(&more)).await, Some(true));
        // A level that a question may name is missing: the model would
        // refuse the question that names it.
        assert_eq!(listed(levels(&["low", "high", "xhigh"])).await, Some(false));
        assert_eq!(listed(levels(&[])).await, Some(false));
        assert_eq!(
            listed(json!({ "reasoning_effort": null })).await,
            Some(false)
        );
        assert_eq!(listed(json!({})).await, Some(false));
        assert_eq!(listed(json!(null)).await, None);
    }

    /// PRF-002: a question with an effort names it to the model, at the
    /// level the API has for it. A question without one names none: the
    /// model then reasons as its provider has it reason.
    #[tokio::test]
    async fn tells_a_model_how_much_effort_to_take() {
        let usage = json!({ "input_tokens": 10, "output_tokens": 5 });
        let (router, received) = api::server(api::completed("{}", usage));
        let grok = grok(router).await;

        for (effort, level) in [
            (Effort::Low, "low"),
            (Effort::Medium, "medium"),
            (Effort::High, "high"),
        ] {
            let told = Question {
                effort: Some(effort),
                ..question(false)
            };
            grok.ask(&testutil::key(), &told).await.unwrap();
            let sent = received.lock().unwrap().last().unwrap().clone();
            assert_eq!(sent["reasoning"], json!({ "effort": level }), "{sent}");
        }

        grok.ask(&testutil::key(), &question(false)).await.unwrap();
        let sent = received.lock().unwrap().last().unwrap().clone();
        assert!(sent.get("reasoning").is_none(), "{sent}");
    }

    /// The API tells a price in US cents for 100 million tokens.
    #[test]
    fn a_price_is_told_in_cents_for_100_million_tokens() {
        for (told, usd) in [(12500, "1.25"), (2000, "0.2"), (80000, "8"), (1, "0.0001")] {
            let expected: Decimal = usd.parse().unwrap();
            assert_eq!(usd_per_million(told), expected, "{told}");
        }
        assert_eq!(usd_per_million(0), Decimal::ZERO);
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
