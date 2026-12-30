//! Claude adapter, built on Anthropic's official Rust SDK.

use std::{
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use anthropic::{
    CallError, Client,
    error::{ConfigError, RequestError},
    transport::{AttemptOptions, Body, Bytes, HttpClient, TransportError, http, http_body},
    types::{
        messages::{
            EffortLevel, MessageCreateParams, MessageParam, OutputConfig, StopReason,
            WebSearchTool20250305,
        },
        models::{ModelInfoLifecycle, ModelListParams},
    },
};
use async_trait::async_trait;

use super::{
    Adapter, Effort, MAX_OUTPUT_TOKENS, ModelInfo, Provider, ProviderError, ProviderId, Question,
    Reply, status_error, token_type, tokens_by_type,
};
use crate::config::{ProviderSettings, Secret};

/// The most searches of one answer. A search is billed apart from the
/// tokens, and each one takes of the time a cycle has.
const MAX_SEARCHES: i64 = 3;

/// How many times a turn that the API paused is taken up again. The API
/// pauses a long turn of searches, and goes on when it is sent back.
const MAX_CONTINUATIONS: usize = 2;

pub struct Claude {
    base_url: String,
    http: reqwest::Client,
    timeout: Duration,
}

impl Adapter for Claude {
    const NAME: &'static str = "Claude";
    const ISSUER: &'static str = "Anthropic";
    const HUE: &'static str = "orange";

    /// `timeout` is the limit for one call. The SDK keeps its own, so the
    /// shared client's limit is repeated to it.
    fn new(settings: &ProviderSettings, http: reqwest::Client, timeout: Duration) -> Self {
        Self {
            base_url: settings.base_url.clone(),
            http,
            timeout,
        }
    }
}

/// How the SDK sends with the shared client: each request with the limit of
/// its own attempt.
///
/// The shared client has a limit of its own, `http.timeout_seconds`, and
/// holds every request to it that names no other. Handed the client as it
/// is, the SDK names none: it only stops waiting at its own limit. So the
/// shorter of the two would end a call, and a question could not take longer
/// than the client allows, whatever `decision.call_timeout_seconds` gives it
/// (DEC-010).
struct Limited(reqwest::Client);

impl HttpClient for Limited {
    async fn send(
        &self,
        request: http::Request<Body>,
        options: AttemptOptions,
    ) -> Result<http::Response<Body>, TransportError> {
        let request = request.map(|body| match body.try_into_bytes() {
            Ok(bytes) => reqwest::Body::from(bytes),
            Err(streamed) => reqwest::Body::wrap(streamed),
        });
        let mut request = reqwest::Request::try_from(request).map_err(sending_error)?;
        // An attempt with no limit keeps that of the client.
        if let Some(limit) = options.timeout {
            *request.timeout_mut() = Some(limit);
        }
        let response = self.0.execute(request).await.map_err(sending_error)?;
        Ok(http::Response::from(response).map(|body| Body::new(Arriving(body))))
    }
}

/// The body of a response while it arrives. What goes wrong with it is told
/// as [`sending_error`] tells it, so that a limit that passes meanwhile is a
/// limit to the SDK too.
struct Arriving(reqwest::Body);

impl http_body::Body for Arriving {
    type Data = Bytes;
    type Error = TransportError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, TransportError>>> {
        Pin::new(&mut self.0).poll_frame(cx).map_err(sending_error)
    }

    fn is_end_stream(&self) -> bool {
        self.0.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.0.size_hint()
    }
}

/// What the shared client could not do, in the words of the SDK. The address
/// is left out of it, as it is of the failures of every other adapter.
fn sending_error(error: reqwest::Error) -> TransportError {
    let error = error.without_url();
    if error.is_timeout() && error.is_connect() {
        TransportError::connect_timeout(error)
    } else if error.is_timeout() {
        TransportError::timeout(error)
    } else if error.is_connect() {
        TransportError::connect(error)
    } else if error.is_builder() {
        TransportError::other(error)
    } else {
        TransportError::io(error)
    }
}

impl Claude {
    /// An SDK client for one call, which may take `timeout`. It is cheap:
    /// the connection pool is the shared one. `Client::builder()` reads no
    /// environment variable, so the key and the address come from the
    /// configuration file only.
    fn client(&self, key: &Secret, timeout: Duration) -> Result<Client, ProviderError> {
        Client::builder()
            .api_key(key.expose())
            .base_url(self.base_url.as_str())
            .http_client(Limited(self.http.clone()))
            .timeout(timeout)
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
        let client = self.client(key, self.timeout)?;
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
                // Every level that a question may name: a model that lacks
                // one of them refuses the request that names it.
                effort: capabilities.map(|told| {
                    let effort = &told.effort;
                    effort.supported
                        && effort.low.supported
                        && effort.medium.supported
                        && effort.high.supported
                }),
                context_tokens: model.max_input_tokens,
                prices: Vec::new(),
                id: model.id,
                display_name: model.display_name,
            });
        }
        Ok(models)
    }

    /// With a search allowed, the model gets the basic web search tool,
    /// which every model has. A question with an effort tells the model how
    /// much to think before it answers, and so how long it takes: the levels
    /// are the API's own. Without one nothing is said about thinking, and
    /// each model thinks as it does when it is not told: not every model
    /// does the same then.
    async fn ask(&self, key: &Secret, question: &Question<'_>) -> Result<Reply, ProviderError> {
        let client = self.client(key, question.timeout)?;
        let mut params = MessageCreateParams::new(
            question.model,
            [MessageParam::user(question.data)],
            i64::from(MAX_OUTPUT_TOKENS),
        )
        .system(question.prompt);
        if question.live_search {
            params = params.add_tool(WebSearchTool20250305::new().max_uses(MAX_SEARCHES));
        }
        if let Some(effort) = question.effort {
            let level = match effort {
                Effort::Low => EffortLevel::Low,
                Effort::Medium => EffortLevel::Medium,
                Effort::High => EffortLevel::High,
            };
            params = params.output_config(OutputConfig::new().effort(level));
        }
        // The limit is for the whole answer, however many requests a paused
        // turn takes.
        let answered = async {
            let mut tokens = Counted::default();
            for _ in 0..=MAX_CONTINUATIONS {
                let message = client
                    .messages()
                    .create(&params)
                    .await
                    .map_err(call_error)?;
                tokens.add(&message.usage);
                if message.stop_reason != Some(StopReason::PauseTurn) {
                    // An answer that was cut short or refused is passed on
                    // as far as it goes: the caller finds that it is not
                    // valid.
                    return Ok(Reply {
                        text: message.text(),
                        tokens: tokens.by_type(),
                    });
                }
                params = params.add_message(message);
            }
            Err(ProviderError::Unavailable(
                "the answer was paused too many times".to_owned(),
            ))
        };
        match tokio::time::timeout(question.timeout, answered).await {
            Ok(result) => result,
            Err(_) => Err(ProviderError::Timeout),
        }
    }
}

/// The tokens of an answer, over every request it took.
#[derive(Default)]
struct Counted {
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
}

impl Counted {
    /// The API counts the input that was not cached, and the two cached
    /// kinds beside it. Thinking is within the output.
    fn add(&mut self, usage: &anthropic::types::messages::Usage) {
        self.input += usage.input_tokens;
        self.output += usage.output_tokens;
        self.cache_read += usage.cache_read_input_tokens.unwrap_or(0);
        self.cache_write += usage.cache_creation_input_tokens.unwrap_or(0);
    }

    fn by_type(&self) -> Vec<(&'static str, i64)> {
        tokens_by_type(self.input, self.output, self.cache_read, self.cache_write)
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
    use serde_json::{Value, json};

    use super::*;
    use crate::{config::HttpSettings, testutil};

    type Received = std::sync::Arc<std::sync::Mutex<Vec<Value>>>;

    /// A message as the API answers with it: `content`, why it stopped and
    /// what it used.
    fn message(content: Value, stop_reason: &str, usage: Value) -> Value {
        let mut whole = json!({
            "cache_creation": null,
            "cache_creation_input_tokens": null,
            "cache_read_input_tokens": null,
            "inference_geo": null,
            "input_tokens": 0,
            "output_tokens": 0,
            "output_tokens_details": null,
            "server_tool_use": null,
            "service_tier": "standard",
            "speed": null
        });
        for (name, count) in usage.as_object().unwrap() {
            whole[name] = count.clone();
        }
        json!({
            "id": "msg_test",
            "type": "message",
            "role": "assistant",
            "model": "claude-test-2",
            "container": null,
            "content": content,
            "diagnostics": null,
            "stop_details": null,
            "stop_reason": stop_reason,
            "stop_sequence": null,
            "usage": whole
        })
    }

    fn text(text: &str) -> Value {
        json!({ "type": "text", "text": text, "citations": null })
    }

    /// The Messages API as far as one question goes: it knows the test key,
    /// keeps what it is sent and answers with `answers` in turn.
    fn messages(answers: Vec<Value>) -> (Router, Received) {
        let received = Received::default();
        let seen = received.clone();
        let handler = move |headers: HeaderMap, Json(body): Json<Value>| async move {
            if !testutil::has_key(&headers, "x-api-key") && !testutil::has_bearer(&headers) {
                let body = json!({
                    "type": "error",
                    "error": { "type": "authentication_error", "message": "invalid x-api-key" }
                });
                return (StatusCode::UNAUTHORIZED, Json(body)).into_response();
            }
            let mut seen = seen.lock().unwrap();
            let answer = answers[seen.len().min(answers.len() - 1)].clone();
            seen.push(body);
            Json(answer).into_response()
        };
        let router = Router::new().route("/v1/messages", axum::routing::post(handler));
        (router, received)
    }

    async fn claude_at(router: Router) -> Claude {
        Claude::new(
            &testutil::provider_settings(&testutil::serve(router).await),
            testutil::http_client(),
            testutil::settings().http.timeout,
        )
    }

    fn question(live_search: bool) -> Question<'static> {
        Question {
            model: "claude-test-2",
            prompt: "You are the Risk Reviewer.",
            data: "{\"proposal\": {\"action\": \"open_long\"}}",
            live_search,
            effort: None,
            timeout: Duration::from_secs(5),
        }
    }

    /// What a request says the user said, however the SDK writes it.
    fn said(message: &Value) -> String {
        match &message["content"] {
            Value::String(text) => text.clone(),
            blocks => blocks[0]["text"].as_str().unwrap_or_default().to_owned(),
        }
    }

    /// DEC-004, COST-001: the prompt goes as the system prompt and the data
    /// as the user's message, with the user's key. The answer's text and its
    /// tokens by type come back.
    #[tokio::test]
    async fn asks_a_model_one_question() {
        let usage = json!({
            "input_tokens": 1000,
            "output_tokens": 240,
            "cache_read_input_tokens": 300,
            "cache_creation_input_tokens": 50
        });
        let content = json!([text("{\"verdict\": "), text("\"approve\"}")]);
        let (router, received) = messages(vec![message(content, "end_turn", usage)]);
        let claude = claude_at(router).await;

        let reply = claude
            .ask(&testutil::key(), &question(false))
            .await
            .unwrap();
        assert_eq!(reply.text, "{\"verdict\": \"approve\"}");
        assert_eq!(
            reply.tokens,
            [
                (token_type::INPUT, 1000),
                (token_type::OUTPUT, 240),
                (token_type::CACHE_READ, 300),
                (token_type::CACHE_WRITE, 50)
            ]
        );
        let sent = received.lock().unwrap()[0].clone();
        assert_eq!(sent["model"], "claude-test-2");
        assert_eq!(sent["max_tokens"], 16000);
        assert_eq!(sent["system"], "You are the Risk Reviewer.");
        assert_eq!(sent["messages"].as_array().unwrap().len(), 1);
        assert_eq!(sent["messages"][0]["role"], "user");
        assert_eq!(
            said(&sent["messages"][0]),
            "{\"proposal\": {\"action\": \"open_long\"}}"
        );
        // Nothing the question does not ask for: no tool, no thinking set,
        // no effort named.
        assert!(sent.get("tools").is_none(), "{sent}");
        assert!(sent.get("thinking").is_none(), "{sent}");
        assert!(sent.get("output_config").is_none(), "{sent}");

        // TEAM-002: the model searches only where the question allows it.
        claude.ask(&testutil::key(), &question(true)).await.unwrap();
        let sent = received.lock().unwrap()[1].clone();
        assert_eq!(
            sent["tools"],
            json!([{ "type": "web_search_20250305", "name": "web_search", "max_uses": 3 }])
        );
    }

    /// PRF-002: a question with an effort names it to the model, at the
    /// level the API has for it. How the model thinks is still not set: the
    /// effort is what steers it.
    #[tokio::test]
    async fn tells_a_model_how_much_effort_to_take() {
        let answer = message(json!([text("{}")]), "end_turn", json!({}));
        let (router, received) = messages(vec![answer]);
        let claude = claude_at(router).await;

        for (effort, level) in [
            (Effort::Low, "low"),
            (Effort::Medium, "medium"),
            (Effort::High, "high"),
        ] {
            let told = Question {
                effort: Some(effort),
                ..question(false)
            };
            claude.ask(&testutil::key(), &told).await.unwrap();
            let sent = received.lock().unwrap().last().unwrap().clone();
            assert_eq!(sent["output_config"], json!({ "effort": level }), "{sent}");
            assert!(sent.get("thinking").is_none(), "{sent}");
        }
    }

    /// A long turn of searches is paused by the API and goes on when it is
    /// sent back. The tokens of every request count.
    #[tokio::test]
    async fn takes_up_a_paused_turn() {
        let searching = json!([
            text("Let me look."),
            { "type": "server_tool_use", "id": "srvtoolu_1", "name": "web_search",
              "input": { "query": "bitcoin news" }, "caller": { "type": "direct" } },
            { "type": "web_search_tool_result", "tool_use_id": "srvtoolu_1",
              "caller": { "type": "direct" },
              "content": [{ "type": "web_search_result", "url": "https://example.com/news",
                            "title": "News", "encrypted_content": "abc", "page_age": null }] }
        ]);
        let paused = message(
            searching,
            "pause_turn",
            json!({ "input_tokens": 900, "output_tokens": 60 }),
        );
        let done = message(
            json!([text("{\"stance\": \"neutral\"}")]),
            "end_turn",
            json!({ "input_tokens": 2100, "output_tokens": 140, "cache_read_input_tokens": 10 }),
        );
        let (router, received) = messages(vec![paused.clone(), done]);
        let claude = claude_at(router).await;

        let reply = claude.ask(&testutil::key(), &question(true)).await.unwrap();
        assert_eq!(reply.text, "{\"stance\": \"neutral\"}");
        assert_eq!(
            reply.tokens,
            [
                (token_type::INPUT, 3000),
                (token_type::OUTPUT, 200),
                (token_type::CACHE_READ, 10)
            ]
        );
        let received = received.lock().unwrap().clone();
        assert_eq!(received.len(), 2);
        // The paused turn is sent back as it came, with the same tools.
        let again = &received[1];
        assert_eq!(again["messages"].as_array().unwrap().len(), 2);
        assert_eq!(again["messages"][1]["role"], "assistant");
        let blocks = again["messages"][1]["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[1]["id"], "srvtoolu_1");
        assert_eq!(blocks[2]["content"][0]["encrypted_content"], "abc");
        assert_eq!(again["tools"], received[0]["tools"]);

        // A turn that is paused again and again is given up.
        let (router, received) = messages(vec![paused]);
        let result = claude_at(router)
            .await
            .ask(&testutil::key(), &question(true))
            .await;
        assert!(
            matches!(result, Err(ProviderError::Unavailable(_))),
            "{result:?}"
        );
        assert_eq!(received.lock().unwrap().len(), 1 + MAX_CONTINUATIONS);
    }

    #[tokio::test]
    async fn a_question_maps_failures_onto_the_contract() {
        let (router, received) = messages(vec![json!({})]);
        let claude = claude_at(router).await;
        let result = claude.ask(&Secret::new("wrong"), &question(false)).await;
        assert!(matches!(result, Err(ProviderError::Auth)), "{result:?}");
        assert!(received.lock().unwrap().is_empty());

        let failing = |status: StatusCode, kind: &'static str| {
            Router::new().route(
                "/v1/messages",
                axum::routing::post(move || async move {
                    let body = json!({
                        "type": "error", "error": { "type": kind, "message": "hunter2" }
                    });
                    (status, Json(body))
                }),
            )
        };
        let limited = failing(StatusCode::TOO_MANY_REQUESTS, "rate_limit_error");
        let result = claude_at(limited)
            .await
            .ask(&testutil::key(), &question(false))
            .await;
        assert!(
            matches!(result, Err(ProviderError::RateLimited)),
            "{result:?}"
        );
        let overloaded = failing(StatusCode::from_u16(529).unwrap(), "overloaded_error");
        let result = claude_at(overloaded)
            .await
            .ask(&testutil::key(), &question(false))
            .await;
        assert!(
            matches!(result, Err(ProviderError::Unavailable(_))),
            "{result:?}"
        );

        // An answer that was refused has no text, and is no failed call.
        let refused = message(json!([]), "refusal", json!({ "input_tokens": 40 }));
        let (router, _) = messages(vec![refused]);
        let reply = claude_at(router)
            .await
            .ask(&testutil::key(), &question(false))
            .await
            .unwrap();
        assert_eq!(reply.text, "");
        assert_eq!(
            reply.tokens,
            [(token_type::INPUT, 40), (token_type::OUTPUT, 0)]
        );
    }

    /// DEC-010: the call has the limit of the question, not that of the
    /// adapter.
    #[tokio::test]
    async fn a_question_gives_up_at_its_own_limit() {
        let silent = axum::routing::post(std::future::pending::<Response>);
        let claude = claude_at(Router::new().route("/v1/messages", silent)).await;
        let hurried = Question {
            timeout: Duration::from_millis(50),
            ..question(false)
        };
        let result = claude.ask(&testutil::key(), &hurried).await;
        assert!(matches!(result, Err(ProviderError::Timeout)), "{result:?}");
    }

    /// DEC-010: the limit of a question is its own also where it is the
    /// longer one. The client that an adapter is handed has a limit too,
    /// `http.timeout_seconds`, for a call that names none, and a model that
    /// reasons before it answers may take longer than that.
    #[tokio::test]
    async fn a_question_may_take_longer_than_the_shared_client_allows() {
        let of_the_client = Duration::from_millis(100);
        let answer = message(
            json!([text("{\"verdict\": \"approve\"}")]),
            "end_turn",
            json!({ "input_tokens": 11000, "output_tokens": 3000 }),
        );
        let slow = axum::routing::post(move || async move {
            tokio::time::sleep(of_the_client * 4).await;
            Json(answer)
        });
        let base_url = testutil::serve(Router::new().route("/v1/messages", slow)).await;
        let limits = HttpSettings {
            timeout: of_the_client,
            connect_timeout: Duration::from_secs(5),
        };
        let claude = Claude::new(
            &testutil::provider_settings(&base_url),
            crate::plain_http_client(&limits),
            of_the_client,
        );

        let patient = question(false);
        assert!(patient.timeout > of_the_client * 4);
        let reply = claude.ask(&testutil::key(), &patient).await.unwrap();
        assert_eq!(reply.text, "{\"verdict\": \"approve\"}");
        assert_eq!(
            reply.tokens,
            [(token_type::INPUT, 11000), (token_type::OUTPUT, 3000)]
        );

        // The limit of the question is still one: past the client's, and
        // before the answer.
        let hurried = Question {
            timeout: of_the_client * 2,
            ..question(false)
        };
        let asked = std::time::Instant::now();
        let result = claude.ask(&testutil::key(), &hurried).await;
        assert!(matches!(result, Err(ProviderError::Timeout)), "{result:?}");
        assert!(
            asked.elapsed() >= of_the_client * 2,
            "{:?}",
            asked.elapsed()
        );
    }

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
        let capabilities = |structured_outputs: bool, web_search: bool, effort: bool| {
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
                    "supported": effort,
                    "low": supported(effort),
                    "medium": supported(effort),
                    "high": supported(effort),
                    "xhigh": supported(false),
                    "max": supported(effort)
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
        current["capabilities"] = capabilities(true, true, true);
        let mut leaving = model("claude-test-1", "Claude Test 1", "deprecated");
        leaving["capabilities"] = capabilities(false, false, false);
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
                    effort: Some(true),
                    context_tokens: Some(1_000_000),
                    prices: vec![],
                },
                ModelInfo {
                    id: "claude-test-1".into(),
                    display_name: "Claude Test 1".into(),
                    deprecated: true,
                    structured_output: Some(false),
                    live_search: Some(false),
                    effort: Some(false),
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
