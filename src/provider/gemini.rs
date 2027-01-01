//! Gemini adapter (Google Generative Language API).

use std::time::{Duration, Instant};

use async_trait::async_trait;
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::json;

use super::{
    Adapter, Effort, MAX_OUTPUT_TOKENS, ModelInfo, Provider, ProviderError, ProviderId, Question,
    Reply, fetch_json, read_json, token_type, tokens_by_type, transport_error,
};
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

impl Adapter for Gemini {
    const NAME: &'static str = "Gemini";
    const ISSUER: &'static str = "Google";
    const HUE: &'static str = "blue";

    /// The limit for one call is the one that `http` keeps.
    fn new(settings: &ProviderSettings, http: reqwest::Client, _timeout: Duration) -> Self {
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
    /// Whether the model thinks before it answers. The list tells it of
    /// some models only, and of none which levels it has.
    thinking: Option<bool>,
}

/// What `generateContent` answers, as far as the service reads it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Generated {
    /// None where the prompt was blocked.
    #[serde(default)]
    candidates: Vec<Candidate>,
    usage_metadata: Option<Usage>,
}

#[derive(Deserialize)]
struct Candidate {
    content: Option<Content>,
}

#[derive(Deserialize)]
struct Content {
    #[serde(default)]
    parts: Vec<Part>,
}

#[derive(Deserialize)]
struct Part {
    text: Option<String>,
    /// The part is the model's reasoning, not its answer.
    #[serde(default)]
    thought: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    /// The whole prompt, the cached part included.
    #[serde(default)]
    prompt_token_count: i64,
    #[serde(default)]
    cached_content_token_count: i64,
    #[serde(default)]
    candidates_token_count: i64,
    /// Counted beside the answer, and billed as output.
    #[serde(default)]
    thoughts_token_count: i64,
}

/// A model's identifier is part of the address of a question. One that
/// could change the address is not sent.
fn is_plain(model: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_');
    !model.is_empty() && model.bytes().all(plain)
}

/// Google answers a wrong key with 400 `INVALID_ARGUMENT` and the reason
/// `API_KEY_INVALID`.
fn rejects_key(status: StatusCode, body: &str) -> bool {
    status == StatusCode::BAD_REQUEST && body.contains("API_KEY_INVALID")
}

/// An effort as the API names it: the level of a model's thinking.
fn thinking_level(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "LOW",
        Effort::Medium => "MEDIUM",
        Effort::High => "HIGH",
    }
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

    /// The list tells a model's context size, and whether it thinks before
    /// it answers: such a model can be told how much effort to take
    /// (PRF-002). It tells no stage of life, no price, and nothing of
    /// structured output or live search.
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
                    effort: model.thinking,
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

    /// With a search allowed, the model gets Grounding with Google Search.
    /// The provider bills a search apart from the tokens, and what a search
    /// brings into the prompt is not among the token counts taken here.
    ///
    /// A question with an effort tells the model how deeply to think before
    /// it answers (PRF-002): told nothing, a model thinks as deeply as its
    /// provider has it think. The list does not tell which levels a model
    /// has, and an older one that thinks takes none. Such a model refuses
    /// the question, and is then asked it as if it were told nothing, within
    /// the same limit: that is the question as the model takes it, and no
    /// second try of a call that failed.
    async fn ask(&self, key: &Secret, question: &Question<'_>) -> Result<Reply, ProviderError> {
        if !is_plain(question.model) {
            return Err(ProviderError::InvalidResponse(
                "the model's identifier cannot be part of an address".into(),
            ));
        }
        let url = format!(
            "{}/v1beta/models/{}:generateContent",
            self.base_url, question.model
        );
        let started = Instant::now();
        let mut effort = question.effort;
        let generated: Generated = loop {
            let mut body = json!({
                "systemInstruction": { "parts": [{ "text": question.prompt }] },
                "contents": [{ "role": "user", "parts": [{ "text": question.data }] }],
                "generationConfig": { "maxOutputTokens": MAX_OUTPUT_TOKENS },
            });
            if question.live_search {
                body["tools"] = json!([{ "google_search": {} }]);
            }
            if let Some(effort) = effort {
                body["generationConfig"]["thinkingConfig"] =
                    json!({ "thinkingLevel": thinking_level(effort) });
            }
            let request = self
                .http
                .post(&url)
                .header("x-goog-api-key", key.expose())
                .timeout(question.timeout.saturating_sub(started.elapsed()))
                .json(&body);
            let response = request.send().await.map_err(transport_error)?;
            if effort.is_some() && response.status() == StatusCode::BAD_REQUEST {
                let refusal = response.text().await.unwrap_or_default();
                if rejects_key(StatusCode::BAD_REQUEST, &refusal) {
                    return Err(ProviderError::Auth);
                }
                tracing::warn!(
                    model = question.model,
                    "a model refused the question with a thinking level, and is asked without one"
                );
                effort = None;
                continue;
            }
            break read_json(response, rejects_key).await?;
        };
        let usage = generated.usage_metadata.ok_or_else(|| {
            ProviderError::InvalidResponse("the answer tells no token usage".into())
        })?;
        // The first candidate is the answer: no more than one is asked for.
        // A blocked prompt has none, and so no text.
        let parts = generated
            .candidates
            .into_iter()
            .next()
            .and_then(|candidate| candidate.content)
            .map(|content| content.parts)
            .unwrap_or_default();
        let text = parts
            .into_iter()
            .filter(|part| !part.thought)
            .filter_map(|part| part.text)
            .collect();
        let cached = usage.cached_content_token_count;
        Ok(Reply {
            text,
            tokens: tokens_by_type(
                (usage.prompt_token_count - cached).max(0),
                usage.candidates_token_count + usage.thoughts_token_count,
                cached,
                0,
            ),
        })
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

    type Received = std::sync::Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>>;

    /// The API as far as one question goes: it knows the test key, keeps
    /// what it is sent and answers with `answer`.
    fn generating(answer: serde_json::Value) -> (Router, Received) {
        let received = Received::default();
        let seen = received.clone();
        let handler = move |headers: HeaderMap,
                            axum::extract::Path(call): axum::extract::Path<String>,
                            Json(body): Json<serde_json::Value>| async move {
            if !testutil::has_key(&headers, "x-goog-api-key") {
                let body = json!({ "error": {
                    "code": 400,
                    "message": "API key not valid. Please pass a valid API key.",
                    "status": "INVALID_ARGUMENT",
                    "details": [{ "reason": "API_KEY_INVALID", "domain": "googleapis.com" }]
                }});
                return (StatusCode::BAD_REQUEST, Json(body)).into_response();
            }
            seen.lock().unwrap().push((call, body));
            Json(answer.clone()).into_response()
        };
        let router = Router::new().route("/v1beta/models/{call}", axum::routing::post(handler));
        (router, received)
    }

    fn question(live_search: bool) -> Question<'static> {
        Question {
            model: "gemini-test-1",
            prompt: "You are the Market Analyst.",
            data: "{\"price\": \"88000\"}",
            live_search,
            effort: None,
            timeout: std::time::Duration::from_secs(5),
        }
    }

    /// DEC-004, COST-001: the prompt goes as the system instruction and the
    /// data as the user's content, with the key in a header. The answer's
    /// text comes back without the model's reasoning, and the tokens by
    /// type.
    #[tokio::test]
    async fn asks_a_model_one_question() {
        let answer = json!({
            "candidates": [{
                "content": { "role": "model", "parts": [
                    { "text": "Weighing the trend.", "thought": true },
                    { "text": "{\"stance\": " },
                    { "text": "\"bullish\"}" }
                ] },
                "finishReason": "STOP",
                "groundingMetadata": { "webSearchQueries": ["bitcoin"] }
            }],
            "usageMetadata": {
                "promptTokenCount": 1500,
                "cachedContentTokenCount": 500,
                "candidatesTokenCount": 40,
                "thoughtsTokenCount": 260,
                "toolUsePromptTokenCount": 700,
                "totalTokenCount": 2500
            },
            "modelVersion": "gemini-test-1"
        });
        let (router, received) = generating(answer);
        let gemini = gemini_at(router).await;

        let reply = gemini
            .ask(&testutil::key(), &question(false))
            .await
            .unwrap();
        assert_eq!(reply.text, "{\"stance\": \"bullish\"}");
        assert_eq!(
            reply.tokens,
            [
                (token_type::INPUT, 1000),
                (token_type::OUTPUT, 300),
                (token_type::CACHE_READ, 500)
            ]
        );
        let (call, sent) = received.lock().unwrap()[0].clone();
        assert_eq!(call, "gemini-test-1:generateContent");
        assert_eq!(
            sent,
            json!({
                "systemInstruction": { "parts": [{ "text": "You are the Market Analyst." }] },
                "contents": [
                    { "role": "user", "parts": [{ "text": "{\"price\": \"88000\"}" }] }
                ],
                "generationConfig": { "maxOutputTokens": 16000 }
            })
        );

        // TEAM-002: the model searches only where the question allows it.
        gemini.ask(&testutil::key(), &question(true)).await.unwrap();
        let (_, sent) = received.lock().unwrap()[1].clone();
        assert_eq!(sent["tools"], json!([{ "google_search": {} }]));
    }

    /// PRF-002: a question with an effort names it to the model, as the
    /// level of its thinking. A question without one names none: the model
    /// then thinks as its provider has it think.
    #[tokio::test]
    async fn tells_a_model_how_much_effort_to_take() {
        let answer = json!({
            "candidates": [{ "content": { "role": "model", "parts": [{ "text": "{}" }] } }],
            "usageMetadata": { "promptTokenCount": 10, "candidatesTokenCount": 5 }
        });
        let (router, received) = generating(answer);
        let gemini = gemini_at(router).await;

        for (effort, level) in [
            (Effort::Low, "LOW"),
            (Effort::Medium, "MEDIUM"),
            (Effort::High, "HIGH"),
        ] {
            let told = Question {
                effort: Some(effort),
                ..question(true)
            };
            gemini.ask(&testutil::key(), &told).await.unwrap();
            let (_, sent) = received.lock().unwrap().last().unwrap().clone();
            assert_eq!(
                sent["generationConfig"],
                json!({ "maxOutputTokens": 16000, "thinkingConfig": { "thinkingLevel": level } }),
                "{sent}"
            );
            // The level changes nothing else of the question.
            assert_eq!(sent["tools"], json!([{ "google_search": {} }]));
        }
        assert_eq!(received.lock().unwrap().len(), 3);

        gemini
            .ask(&testutil::key(), &question(false))
            .await
            .unwrap();
        let (_, sent) = received.lock().unwrap().last().unwrap().clone();
        assert!(
            sent["generationConfig"].get("thinkingConfig").is_none(),
            "{sent}"
        );
    }

    /// PRF-002: the list does not tell which levels a model has. One that
    /// refuses the question for its level is asked it without one, and
    /// answers as it does when it is told nothing.
    #[tokio::test]
    async fn asks_a_model_that_refuses_its_level_without_one() {
        let received = Received::default();
        let seen = received.clone();
        let handler = move |axum::extract::Path(call): axum::extract::Path<String>,
                            Json(body): Json<serde_json::Value>| async move {
            let told = body["generationConfig"].get("thinkingConfig").is_some();
            let unknown = call.starts_with("gemini-unknown");
            seen.lock().unwrap().push((call, body));
            if told || unknown {
                let body = json!({ "error": {
                    "code": 400,
                    "message": "Thinking level is not supported for this model.",
                    "status": "INVALID_ARGUMENT"
                }});
                return (StatusCode::BAD_REQUEST, Json(body)).into_response();
            }
            Json(json!({
                "candidates": [{ "content": { "parts": [{ "text": "{\"stance\": \"neutral\"}" }] } }],
                "usageMetadata": { "promptTokenCount": 10, "candidatesTokenCount": 5 }
            }))
            .into_response()
        };
        let router = Router::new().route("/v1beta/models/{call}", axum::routing::post(handler));
        let gemini = gemini_at(router).await;
        let told = Question {
            effort: Some(Effort::Medium),
            ..question(true)
        };

        let reply = gemini.ask(&testutil::key(), &told).await.unwrap();
        assert_eq!(reply.text, "{\"stance\": \"neutral\"}");
        let sent = std::mem::take(&mut *received.lock().unwrap());
        let levels = sent
            .iter()
            .map(|(_, body)| body["generationConfig"]["thinkingConfig"]["thinkingLevel"].clone());
        assert_eq!(levels.collect::<Vec<_>>(), [json!("MEDIUM"), json!(null)]);
        // The second question is the first one, but for the level.
        assert_eq!(sent[1].1["tools"], sent[0].1["tools"]);
        assert_eq!(sent[1].1["contents"], sent[0].1["contents"]);

        // A question that is refused for another reason is refused without
        // the level as well, and that is what came of it.
        let odd = Question {
            model: "gemini-unknown-1",
            ..told
        };
        let result = gemini.ask(&testutil::key(), &odd).await;
        assert!(
            matches!(result, Err(ProviderError::InvalidResponse(_))),
            "{result:?}"
        );
        assert_eq!(std::mem::take(&mut *received.lock().unwrap()).len(), 2);

        // A question that names no level is asked once.
        let untold = Question {
            model: "gemini-unknown-1",
            ..question(false)
        };
        let result = gemini.ask(&testutil::key(), &untold).await;
        assert!(
            matches!(result, Err(ProviderError::InvalidResponse(_))),
            "{result:?}"
        );
        assert_eq!(received.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_question_maps_failures_onto_the_contract() {
        let (router, received) = generating(json!({}));
        let gemini = gemini_at(router).await;
        let result = gemini.ask(&Secret::new("wrong"), &question(false)).await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");
        // Google refuses a wrong key as it refuses a level, with 400: the
        // key is not tried again without the level.
        let told = Question {
            effort: Some(Effort::Low),
            ..question(false)
        };
        let result = gemini.ask(&Secret::new("wrong"), &told).await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");
        assert!(received.lock().unwrap().is_empty());

        // An identifier that would change the address is not sent.
        for model in ["", "gemini-test-1:streamGenerateContent", "../files", "a b"] {
            let odd = Question {
                model,
                ..question(false)
            };
            let result = gemini.ask(&testutil::key(), &odd).await;
            assert!(
                matches!(result, Err(ProviderError::InvalidResponse(_))),
                "{model}: {result:?}"
            );
        }
        assert!(received.lock().unwrap().is_empty());

        // An answer that tells no usage has no cost to record.
        let result = gemini.ask(&testutil::key(), &question(false)).await;
        assert!(
            matches!(result, Err(ProviderError::InvalidResponse(_))),
            "{result:?}"
        );

        // A blocked prompt has no candidate, and so no text.
        let blocked = json!({
            "promptFeedback": { "blockReason": "SAFETY" },
            "usageMetadata": { "promptTokenCount": 12, "totalTokenCount": 12 }
        });
        let (router, _) = generating(blocked);
        let reply = gemini_at(router)
            .await
            .ask(&testutil::key(), &question(false))
            .await
            .unwrap();
        assert_eq!(reply.text, "");
        assert_eq!(
            reply.tokens,
            [(token_type::INPUT, 12), (token_type::OUTPUT, 0)]
        );

        let limited = Router::new().route(
            "/v1beta/models/{call}",
            axum::routing::post(|| async { StatusCode::TOO_MANY_REQUESTS }),
        );
        let result = gemini_at(limited)
            .await
            .ask(&testutil::key(), &question(false))
            .await;
        assert!(
            matches!(result, Err(ProviderError::RateLimited)),
            "{result:?}"
        );

        let silent = Router::new().route(
            "/v1beta/models/{call}",
            axum::routing::post(std::future::pending::<Response>),
        );
        let hurried = Question {
            timeout: std::time::Duration::from_millis(50),
            ..question(false)
        };
        let result = gemini_at(silent)
            .await
            .ask(&testutil::key(), &hurried)
            .await;
        assert!(matches!(result, Err(ProviderError::Timeout)), "{result:?}");
    }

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
                    "name": "models/gemini-test-3", "baseModelId": "gemini-test-3", "version": "1",
                    "thinking": false, "supportedGenerationMethods": ["generateContent"]
                }, {
                    "name": "models/gemini-untold-test", "baseModelId": "gemini-untold-test",
                    "version": "1"
                }]
            })),
            Some(_) => Json(json!({})),
        }
        .into_response()
    }

    async fn gemini_at(router: Router) -> Gemini {
        let base_url = testutil::serve(router).await;
        Gemini::new(
            &testutil::provider_settings(&base_url),
            testutil::http_client(),
            testutil::settings().http.timeout,
        )
    }

    async fn gemini() -> Gemini {
        let base_url = testutil::serve(Router::new().route("/v1beta/models", get(models))).await;
        Gemini::new(
            &testutil::provider_settings(&base_url),
            testutil::http_client(),
            testutil::settings().http.timeout,
        )
    }

    /// CAT-001: the list tells the context size, and whether the model
    /// thinks before it answers, which is whether it can be told its effort
    /// (PRF-002). A model that does not answer a prompt, such as one that
    /// embeds text, is not offered.
    #[tokio::test]
    async fn lists_the_generating_models_across_pages() {
        let models = gemini().await.list_models(&testutil::key()).await.unwrap();
        assert_eq!(
            models,
            [
                ModelInfo {
                    id: "gemini-test-1".into(),
                    display_name: "Gemini Test 1".into(),
                    effort: Some(true),
                    context_tokens: Some(1_000_000),
                    ..Default::default()
                },
                // Of this one the list does not tell whether it thinks.
                ModelInfo {
                    id: "gemini-test-2".into(),
                    display_name: "gemini-test-2".into(),
                    ..Default::default()
                },
                ModelInfo {
                    id: "gemini-test-3".into(),
                    display_name: "gemini-test-3".into(),
                    effort: Some(false),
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
            testutil::settings().http.timeout,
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
