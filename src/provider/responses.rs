//! The Responses API, which GPT and Grok both speak: `POST /v1/responses`.
//!
//! Each of the two adapters says which search tools its provider has and how
//! its provider refuses a key. The rest is the same.

use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Effort, MAX_OUTPUT_TOKENS, ProviderError, Question, Reply, fetch_json, tokens_by_type,
};
use crate::config::Secret;

#[derive(Deserialize)]
struct Response {
    status: Option<String>,
    #[serde(default)]
    output: Vec<Value>,
    usage: Option<Usage>,
    error: Option<Failure>,
}

#[derive(Deserialize)]
struct Failure {
    code: Option<String>,
}

/// The names of the Responses API, and those of the older API that one
/// provider still answers a stored response with.
#[derive(Deserialize)]
struct Usage {
    #[serde(alias = "prompt_tokens")]
    input_tokens: i64,
    #[serde(alias = "completion_tokens")]
    output_tokens: i64,
    total_tokens: Option<i64>,
    #[serde(default, alias = "prompt_tokens_details")]
    input_tokens_details: Option<InputDetails>,
    #[serde(default, alias = "completion_tokens_details")]
    output_tokens_details: Option<OutputDetails>,
}

#[derive(Deserialize)]
struct InputDetails {
    #[serde(default)]
    cached_tokens: i64,
}

#[derive(Deserialize)]
struct OutputDetails {
    #[serde(default)]
    reasoning_tokens: i64,
}

/// An effort as the API names it.
pub(super) fn effort_level(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
    }
}

/// Asks `question` of the provider at `base_url`. `search_tools` are the
/// types of the provider's own search tools, which the model gets when the
/// question allows a search. A question with an effort tells the model how
/// long to reason before it answers (PRF-002): told nothing, a model
/// reasons as long as its provider has it reason, which may be its longest.
pub(super) async fn ask(
    http: &reqwest::Client,
    base_url: &str,
    key: &Secret,
    question: &Question<'_>,
    search_tools: &[&str],
    rejects_key: fn(StatusCode, &str) -> bool,
) -> Result<Reply, ProviderError> {
    let mut body = json!({
        "model": question.model,
        "instructions": question.prompt,
        "input": [{ "role": "user", "content": question.data }],
        "max_output_tokens": MAX_OUTPUT_TOKENS,
        // The decision record is the service's own. The provider keeps no
        // copy to continue from.
        "store": false,
    });
    if question.live_search {
        let tools: Vec<Value> = search_tools
            .iter()
            .map(|tool| json!({ "type": tool }))
            .collect();
        body["tools"] = Value::Array(tools);
    }
    if let Some(effort) = question.effort {
        body["reasoning"] = json!({ "effort": effort_level(effort) });
    }
    let request = http
        .post(format!("{base_url}/v1/responses"))
        .bearer_auth(key.expose())
        .timeout(question.timeout)
        .json(&body);
    let response: Response = fetch_json(request, rejects_key).await?;

    if response.status.as_deref() == Some("failed") {
        let code = response.error.and_then(|failure| failure.code);
        return Err(match code.as_deref() {
            Some("rate_limit_exceeded") => ProviderError::RateLimited,
            // The provider's own words are not passed on.
            _ => ProviderError::Unavailable("the provider could not answer".to_owned()),
        });
    }
    // An answer that was cut short is passed on as far as it goes: the
    // caller finds that it is not valid.
    let usage = response
        .usage
        .ok_or_else(|| ProviderError::InvalidResponse("the answer tells no token usage".into()))?;
    Ok(Reply {
        text: text(&response.output),
        tokens: tokens(&usage),
    })
}

/// The text of the answer: every `output_text` part of every `message`
/// item. The other items are the model's reasoning and its searches.
fn text(output: &[Value]) -> String {
    output
        .iter()
        .filter(|item| item["type"] == "message")
        .filter_map(|item| item["content"].as_array())
        .flatten()
        .filter(|part| part["type"] == "output_text")
        .filter_map(|part| part["text"].as_str())
        .collect()
}

fn tokens(usage: &Usage) -> Vec<(&'static str, i64)> {
    let cached = usage
        .input_tokens_details
        .as_ref()
        .map_or(0, |details| details.cached_tokens);
    let reasoning = usage
        .output_tokens_details
        .as_ref()
        .map_or(0, |details| details.reasoning_tokens);
    // Reasoning is billed as output. One provider counts it within
    // `output_tokens` and the other beside it: the total tells which.
    let beside = usage.total_tokens == Some(usage.input_tokens + usage.output_tokens + reasoning);
    let output = if beside {
        usage.output_tokens + reasoning
    } else {
        usage.output_tokens
    };
    // The cached part of the input is counted within `input_tokens`, and
    // priced apart.
    tokens_by_type((usage.input_tokens - cached).max(0), output, cached, 0)
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::{Arc, Mutex};

    use axum::{
        Json, Router,
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::post,
    };
    use serde_json::{Value, json};

    use super::*;
    use crate::{provider::token_type, testutil};

    /// The bodies of the requests that a test server received.
    pub type Received = Arc<Mutex<Vec<Value>>>;

    /// A provider that speaks the Responses API as far as one question goes:
    /// it knows the test key, keeps what it is sent and answers with
    /// `answer`.
    pub fn server(answer: Value) -> (Router, Received) {
        let received = Received::default();
        let seen = received.clone();
        let handler = move |headers: HeaderMap, Json(body): Json<Value>| async move {
            if !testutil::has_bearer(&headers) {
                let body = json!({ "error": { "code": "invalid_api_key" } });
                return (StatusCode::UNAUTHORIZED, Json(body)).into_response();
            }
            seen.lock().unwrap().push(body);
            Json(answer.clone()).into_response()
        };
        let router = Router::new().route("/v1/responses", post(handler));
        (router, received)
    }

    /// A server that answers every question with `status` and no body.
    pub fn failing(status: StatusCode) -> Router {
        Router::new().route("/v1/responses", post(move || async move { status }))
    }

    /// A server that never answers.
    pub fn silent() -> Router {
        Router::new().route("/v1/responses", post(std::future::pending::<Response>))
    }

    /// A completed response in which the model searched, reasoned and then
    /// answered with `text`.
    pub fn completed(text: &str, usage: Value) -> Value {
        json!({
            "id": "resp_test",
            "object": "response",
            "status": "completed",
            "error": null,
            "incomplete_details": null,
            "model": "test-model-1",
            "output": [
                { "type": "reasoning", "id": "rs_1", "summary": [],
                  "content": [{ "type": "reasoning_text", "text": "thinking it over" }] },
                { "type": "web_search_call", "id": "ws_1", "status": "completed",
                  "action": { "type": "search", "query": "bitcoin news" } },
                { "type": "message", "id": "msg_1", "role": "assistant", "status": "completed",
                  "content": [
                      { "type": "output_text", "text": text, "annotations": [], "logprobs": [] }
                  ] }
            ],
            "store": false,
            "usage": usage
        })
    }

    #[test]
    fn reads_the_text_of_the_message_items_only() {
        let output = completed("{\"stance\": \"bullish\"}", json!({}))["output"].clone();
        assert_eq!(
            text(output.as_array().unwrap()),
            "{\"stance\": \"bullish\"}"
        );

        // Several parts and several messages are one answer. A refusal is
        // no text.
        let output = json!([
            { "type": "message", "content": [
                { "type": "output_text", "text": "{\"a\"" },
                { "type": "refusal", "refusal": "no" },
                { "type": "output_text", "text": ": 1}" }
            ] },
            { "type": "message", "content": null },
            { "type": "message", "content": [{ "type": "output_text", "text": " " }] }
        ]);
        assert_eq!(text(output.as_array().unwrap()), "{\"a\": 1} ");
        assert_eq!(text(&[]), "");
    }

    /// COST-001: tokens by type, as the provider reports them. The cached
    /// part of the input is priced apart, and reasoning is output.
    #[test]
    fn counts_tokens_by_type() {
        let counted = |usage: Value| tokens(&serde_json::from_value(usage).unwrap());
        // Reasoning within the output, as GPT reports it.
        let within = counted(json!({
            "input_tokens": 1200,
            "input_tokens_details": { "cached_tokens": 200, "cache_write_tokens": 0 },
            "output_tokens": 1035,
            "output_tokens_details": { "reasoning_tokens": 832 },
            "total_tokens": 2235
        }));
        assert_eq!(
            within,
            [
                (token_type::INPUT, 1000),
                (token_type::OUTPUT, 1035),
                (token_type::CACHE_READ, 200)
            ]
        );
        // Reasoning beside the output, as Grok reports it.
        let beside = counted(json!({
            "input_tokens": 32,
            "input_tokens_details": { "cached_tokens": 0 },
            "output_tokens": 9,
            "output_tokens_details": { "reasoning_tokens": 110 },
            "total_tokens": 151,
            "num_sources_used": 3
        }));
        assert_eq!(beside, [(token_type::INPUT, 32), (token_type::OUTPUT, 119)]);
        // Nothing but the two counts.
        let bare = counted(json!({ "input_tokens": 10, "output_tokens": 5 }));
        assert_eq!(bare, [(token_type::INPUT, 10), (token_type::OUTPUT, 5)]);
        // The names of the older API.
        let older = counted(json!({
            "prompt_tokens": 50,
            "prompt_tokens_details": { "cached_tokens": 20 },
            "completion_tokens": 7,
            "completion_tokens_details": { "reasoning_tokens": 0 },
            "total_tokens": 57
        }));
        assert_eq!(
            older,
            [
                (token_type::INPUT, 30),
                (token_type::OUTPUT, 7),
                (token_type::CACHE_READ, 20)
            ]
        );
    }
}
