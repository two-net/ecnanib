//! The AI provider contract (ARC-004).
//!
//! Agent logic depends on [`Provider`] and nothing else. Each provider's
//! protocol, authentication and error conventions stay in its own module.
//! A model list carries what the catalog holds of a model (CAT-001), and
//! [`Provider::ask`] is the one call that a decision makes (DEC-004).

use std::{collections::HashMap, fmt, sync::Arc, time::Duration};

use async_trait::async_trait;
use reqwest::StatusCode;
use sea_orm::{DeriveActiveEnum, EnumIter, prelude::Decimal};
use serde::{Deserialize, de::DeserializeOwned};

use crate::config::{ProvidersSettings, Secret};

pub mod claude;
pub mod gemini;
pub mod gpt;
pub mod grok;
pub mod limits;
mod responses;

/// In the configuration file and in the database a provider is written as it
/// is displayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, EnumIter, DeriveActiveEnum)]
#[serde(rename_all = "lowercase")]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "lowercase")]
pub enum ProviderId {
    Claude,
    Gemini,
    Gpt,
    Grok,
}

impl ProviderId {
    /// In the order a page shows them.
    pub const ALL: [Self; 4] = [Self::Claude, Self::Gemini, Self::Gpt, Self::Grok];
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Claude => "claude",
            Self::Gemini => "gemini",
            Self::Gpt => "gpt",
            Self::Grok => "grok",
        })
    }
}

/// A responsibility within a decision (TEAM-002). In the database a role is
/// written as its key in `[initial_roles]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Role {
    MarketAnalyst,
    SentimentNewsAnalyst,
    Strategist,
    RiskReviewer,
}

impl Role {
    /// In the order a decision consults them (DEC-006).
    pub const ALL: [Self; 4] = [
        Self::MarketAnalyst,
        Self::SentimentNewsAnalyst,
        Self::Strategist,
        Self::RiskReviewer,
    ];

    /// The role that `slug` names, if it names one.
    pub fn named(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.slug() == slug)
    }

    /// The role as the database, the configuration file, a form and the
    /// address of a page write it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::MarketAnalyst => "market_analyst",
            Self::SentimentNewsAnalyst => "sentiment_news_analyst",
            Self::Strategist => "strategist",
            Self::RiskReviewer => "risk_reviewer",
        }
    }

    /// What the role does in a decision (Table 2).
    pub fn responsibility(self) -> &'static str {
        match self {
            Self::MarketAnalyst => "Reads trend, structure and volatility from the snapshot.",
            Self::SentimentNewsAnalyst => {
                "Summarizes current news and social sentiment for the pair, using the model's \
                 live search where it has one."
            }
            Self::Strategist => "Proposes the action: entry, stop-loss, take-profit and leverage.",
            Self::RiskReviewer => "Challenges the proposal and approves, reduces or rejects it.",
        }
    }
}

/// The role as a person reads it (Table 2).
impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MarketAnalyst => "Market Analyst",
            Self::SentimentNewsAnalyst => "Sentiment & News Analyst",
            Self::Strategist => "Strategist",
            Self::RiskReviewer => "Risk Reviewer",
        })
    }
}

/// What a model's tokens are priced by (CAT-004), and what an AI call counts
/// them by (COST-001). An adapter names the types of its provider with these
/// words, whatever the provider calls them.
pub mod token_type {
    pub const INPUT: &str = "input";
    pub const OUTPUT: &str = "output";
    /// Input that the provider read from its cache.
    pub const CACHE_READ: &str = "cache_read";
    /// Input that the provider wrote to its cache.
    pub const CACHE_WRITE: &str = "cache_write";
}

/// The price of one token type of a model, as its provider tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenPrice {
    /// One of [`token_type`].
    pub token_type: &'static str,
    /// US dollars for one million tokens.
    pub usd_per_million: Decimal,
}

/// A model as its provider lists it (CAT-001). An adapter passes on what the
/// list tells and adds nothing of its own: what the list does not tell is
/// `None`, or empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: String,
    /// The provider says that the model is on its way out.
    pub deprecated: bool,
    pub structured_output: Option<bool>,
    pub live_search: Option<bool>,
    /// The context size, in tokens.
    pub context_tokens: Option<i64>,
    /// Empty where the provider's list tells no price (CAT-004).
    pub prices: Vec<TokenPrice>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("provider rejected the credential")]
    Auth,
    #[error("provider rate limit reached")]
    RateLimited,
    #[error("provider call timed out")]
    Timeout,
    #[error("provider unavailable: {0}")]
    Unavailable(String),
    #[error("unexpected provider response: {0}")]
    InvalidResponse(String),
}

/// What one role is asked in a decision cycle.
///
/// The prompt and the data travel apart, so that a provider is told which is
/// which: the prompt as its instructions, the data as the message it answers
/// (PRM-005, SEC-007).
#[derive(Debug, Clone, Copy)]
pub struct Question<'a> {
    /// The model, by the identifier its provider gives it.
    pub model: &'a str,
    /// The rendered prompt: the instructions.
    pub prompt: &'a str,
    /// The snapshot and what the roles before said, as JSON.
    pub data: &'a str,
    /// Whether the model may search the web with its provider's own tool.
    pub live_search: bool,
    /// The limit for the call (DEC-010).
    pub timeout: Duration,
}

/// What a model answered, and what the answer used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The text of the answer, as the model wrote it. The caller validates
    /// it (DEC-004): an adapter does not.
    pub text: String,
    /// Token counts by [`token_type`], as the provider reports them
    /// (COST-001). Input and output are always told. Tokens that a provider
    /// spends on reasoning are output: that is what they are billed as.
    pub tokens: Vec<(&'static str, i64)>,
}

/// The most tokens one answer may take, reasoning included. The answer
/// itself is a small JSON object; the rest is room for a model that reasons
/// before it answers.
const MAX_OUTPUT_TOKENS: u32 = 16_000;

/// The token counts of a call, in the words of [`token_type`]: input and
/// output always, the cache types only where the provider counted any.
fn tokens_by_type(
    input: i64,
    output: i64,
    cache_read: i64,
    cache_write: i64,
) -> Vec<(&'static str, i64)> {
    let mut tokens = vec![(token_type::INPUT, input), (token_type::OUTPUT, output)];
    for (token_type, count) in [
        (token_type::CACHE_READ, cache_read),
        (token_type::CACHE_WRITE, cache_write),
    ] {
        if count > 0 {
            tokens.push((token_type, count));
        }
    }
    tokens
}

/// One adapter serves every user: it holds no credential, and each call gets
/// the key it needs (KEY-005). An adapter does not retry; the caller decides.
#[async_trait]
pub trait Provider: Send + Sync {
    fn id(&self) -> ProviderId;

    /// The token types that the provider's models are priced by, each one of
    /// [`token_type`]. Every provider prices input and output.
    fn token_types(&self) -> &'static [&'static str];

    /// The models the provider offers to `key` that an agent can decide
    /// with, as far as the list tells them apart. The whole list, or an
    /// error: the catalog takes a model that is missing from it as removed
    /// (CAT-003).
    async fn list_models(&self, key: &Secret) -> Result<Vec<ModelInfo>, ProviderError>;

    /// Asks a model of the provider one question, with the user's `key`,
    /// and waits for the whole answer or for `question.timeout`.
    async fn ask(&self, key: &Secret, question: &Question<'_>) -> Result<Reply, ProviderError>;
}

/// Every provider adapter, by provider. `timeout` is the limit for one call.
pub fn all(
    settings: &ProvidersSettings,
    timeout: Duration,
    http: &reqwest::Client,
) -> HashMap<ProviderId, Arc<dyn Provider>> {
    let adapters: [Arc<dyn Provider>; 4] = [
        Arc::new(claude::Claude::new(&settings.claude, http.clone(), timeout)),
        Arc::new(gemini::Gemini::new(&settings.gemini, http.clone())),
        Arc::new(gpt::Gpt::new(&settings.gpt, http.clone())),
        Arc::new(grok::Grok::new(&settings.grok, http.clone())),
    ];
    adapters
        .into_iter()
        .map(|adapter| (adapter.id(), adapter))
        .collect()
}

/// Sends `request` and decodes the JSON body of a successful response.
///
/// `rejects_key` lets an adapter recognise a refused key that its provider
/// does not report as 401 or 403.
async fn fetch_json<T: DeserializeOwned>(
    request: reqwest::RequestBuilder,
    rejects_key: fn(StatusCode, &str) -> bool,
) -> Result<T, ProviderError> {
    let response = request.send().await.map_err(transport_error)?;
    let status = response.status();
    if status.is_success() {
        return response.json().await.map_err(transport_error);
    }
    let body = response.text().await.unwrap_or_default();
    if rejects_key(status, &body) {
        return Err(ProviderError::Auth);
    }
    // Providers describe their errors in a JSON object.
    let from_api =
        serde_json::from_str::<serde_json::Value>(&body).is_ok_and(|value| value.is_object());
    Err(status_error(status, from_api))
}

fn transport_error(error: reqwest::Error) -> ProviderError {
    let error = error.without_url();
    if error.is_timeout() {
        ProviderError::Timeout
    } else if error.is_decode() {
        ProviderError::InvalidResponse(error.to_string())
    } else {
        ProviderError::Unavailable(error.to_string())
    }
}

/// `from_api` says whether the provider's API itself described the error. A
/// 403 from something in front of the API, such as an edge that blocks the
/// service's address, says nothing about the key and must not count against it.
fn status_error(status: StatusCode, from_api: bool) -> ProviderError {
    match status.as_u16() {
        401 => ProviderError::Auth,
        403 if from_api => ProviderError::Auth,
        429 => ProviderError::RateLimited,
        403 | 500..=599 => ProviderError::Unavailable(format!("HTTP {status}")),
        _ => ProviderError::InvalidResponse(format!("HTTP {status}")),
    }
}

/// A test double, so that agent logic runs with no external call (MNT-002).
#[cfg(test)]
pub mod fake {
    use std::{
        collections::VecDeque,
        sync::{
            Mutex,
            atomic::{AtomicU64, Ordering},
        },
    };

    use super::*;

    /// What the provider says to a key.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Answer {
        Models,
        Rejected,
        Unreachable,
    }

    /// Why a question got no answer.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Fault {
        Rejected,
        Limited,
        TimedOut,
        Unreachable,
    }

    /// A question as the provider received it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Asked {
        /// Its place among the questions to every test double of the
        /// process: a later question has a higher number.
        pub order: u64,
        /// When it came.
        pub at: tokio::time::Instant,
        pub key: String,
        pub model: String,
        pub prompt: String,
        pub data: String,
        pub live_search: bool,
        pub timeout: Duration,
    }

    /// The tokens of an answer that says nothing of its own.
    pub const TOKENS: [(&str, i64); 2] = [(token_type::INPUT, 1_000), (token_type::OUTPUT, 200)];

    static ORDER: AtomicU64 = AtomicU64::new(0);

    pub struct FakeProvider {
        pub id: ProviderId,
        models: Mutex<Vec<ModelInfo>>,
        answer: Mutex<Answer>,
        asked_with: Mutex<Vec<String>>,
        /// The answers to the next questions, in order.
        scripted: Mutex<VecDeque<Result<Reply, Fault>>>,
        /// The answer to a question once nothing is scripted.
        standing: Mutex<Option<Result<Reply, Fault>>>,
        /// The answers to the questions whose data holds a text, before
        /// the standing one.
        standing_where: Mutex<Vec<(String, Reply)>>,
        delay: Mutex<Duration>,
        questions: Mutex<Vec<Asked>>,
    }

    impl FakeProvider {
        pub fn new(id: ProviderId, models: Vec<ModelInfo>) -> Self {
            Self {
                id,
                models: Mutex::new(models),
                answer: Mutex::new(Answer::Models),
                asked_with: Mutex::new(Vec::new()),
                scripted: Mutex::new(VecDeque::new()),
                standing: Mutex::new(None),
                standing_where: Mutex::new(Vec::new()),
                delay: Mutex::new(Duration::ZERO),
                questions: Mutex::new(Vec::new()),
            }
        }

        fn reply(text: &str) -> Reply {
            Reply {
                text: text.to_owned(),
                tokens: TOKENS.to_vec(),
            }
        }

        /// The answer to the next question that has none yet.
        pub fn say(&self, text: &str) {
            self.say_with(Self::reply(text));
        }

        /// The same, with token counts of the test's choice.
        pub fn say_with(&self, reply: Reply) {
            self.scripted.lock().unwrap().push_back(Ok(reply));
        }

        /// The next question that has no answer yet gets none.
        pub fn fail(&self, fault: Fault) {
            self.scripted.lock().unwrap().push_back(Err(fault));
        }

        /// The answer to every question once nothing else is scripted.
        pub fn always(&self, text: &str) {
            *self.standing.lock().unwrap() = Some(Ok(Self::reply(text)));
        }

        /// The answer to every question whose data holds `part`, once
        /// nothing else is scripted: before the answer of [`Self::always`].
        pub fn always_where(&self, part: &str, text: &str) {
            let answer = (part.to_owned(), Self::reply(text));
            self.standing_where.lock().unwrap().push(answer);
        }

        /// How long the provider takes over an answer from now on.
        pub fn delay(&self, delay: Duration) {
            *self.delay.lock().unwrap() = delay;
        }

        /// Every question so far, oldest first.
        pub fn questions(&self) -> Vec<Asked> {
            self.questions.lock().unwrap().clone()
        }

        /// The models that the provider lists from now on.
        pub fn list(&self, models: Vec<ModelInfo>) {
            *self.models.lock().unwrap() = models;
        }

        /// What the provider says to a key from now on.
        pub fn answer(&self, answer: Answer) {
            *self.answer.lock().unwrap() = answer;
        }

        /// The key of every call so far, oldest first.
        pub fn asked_with(&self) -> Vec<String> {
            self.asked_with.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl Provider for FakeProvider {
        fn id(&self) -> ProviderId {
            self.id
        }

        fn token_types(&self) -> &'static [&'static str] {
            &[
                token_type::INPUT,
                token_type::OUTPUT,
                token_type::CACHE_READ,
            ]
        }

        async fn list_models(&self, key: &Secret) -> Result<Vec<ModelInfo>, ProviderError> {
            self.asked_with
                .lock()
                .unwrap()
                .push(key.expose().to_owned());
            match *self.answer.lock().unwrap() {
                Answer::Models => Ok(self.models.lock().unwrap().clone()),
                Answer::Rejected => Err(ProviderError::Auth),
                Answer::Unreachable => Err(ProviderError::Timeout),
            }
        }

        async fn ask(&self, key: &Secret, question: &Question<'_>) -> Result<Reply, ProviderError> {
            self.questions.lock().unwrap().push(Asked {
                order: ORDER.fetch_add(1, Ordering::SeqCst),
                at: tokio::time::Instant::now(),
                key: key.expose().to_owned(),
                model: question.model.to_owned(),
                prompt: question.prompt.to_owned(),
                data: question.data.to_owned(),
                live_search: question.live_search,
                timeout: question.timeout,
            });
            // As an adapter does: it gives up at the limit of the call.
            let delay = *self.delay.lock().unwrap();
            if delay >= question.timeout {
                tokio::time::sleep(question.timeout).await;
                return Err(ProviderError::Timeout);
            }
            tokio::time::sleep(delay).await;
            let scripted = self.scripted.lock().unwrap().pop_front();
            let standing = || {
                let by_data = self.standing_where.lock().unwrap();
                let fits = by_data
                    .iter()
                    .find(|(part, _)| question.data.contains(part));
                let fits = fits.map(|(_, reply)| Ok(reply.clone()));
                fits.or_else(|| self.standing.lock().unwrap().clone())
            };
            let answer = scripted.or_else(standing);
            match answer {
                Some(Ok(reply)) => Ok(reply),
                Some(Err(Fault::Rejected)) => Err(ProviderError::Auth),
                Some(Err(Fault::Limited)) => Err(ProviderError::RateLimited),
                Some(Err(Fault::TimedOut)) => Err(ProviderError::Timeout),
                Some(Err(Fault::Unreachable)) => {
                    Err(ProviderError::Unavailable("HTTP 503".to_owned()))
                }
                None => Err(ProviderError::Unavailable(
                    "the test scripted no answer".to_owned(),
                )),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use sea_orm::{ActiveEnum, Iterable};

    use super::*;
    use crate::{db::entity::credential::Service, testutil};

    /// TEAM-001: the service works with exactly four AI providers: Claude,
    /// Gemini, GPT and Grok. Each has one adapter and a key of its own, and
    /// there is one of them for each role of a decision (TEAM-002).
    #[test]
    fn there_are_exactly_four_providers() {
        use ProviderId::{Claude, Gemini, Gpt, Grok};
        assert_eq!(ProviderId::ALL, [Claude, Gemini, Gpt, Grok]);
        assert_eq!(ProviderId::iter().collect::<Vec<_>>(), ProviderId::ALL);
        let names = ProviderId::ALL.map(|provider| Service::from(provider).to_string());
        assert_eq!(names, ["Claude", "Gemini", "GPT", "Grok"]);

        let settings = testutil::settings();
        let http = testutil::http_client();
        let adapters = all(&settings.providers, settings.http.timeout, &http);
        assert_eq!(adapters.len(), 4);
        for provider in ProviderId::ALL {
            assert_eq!(adapters[&provider].id(), provider);
        }

        // A credential opens the exchange or one of the four (KEY-001).
        let with_a_key: Vec<ProviderId> = Service::iter().filter_map(Service::provider).collect();
        assert_eq!(with_a_key, ProviderId::ALL);
        assert_eq!(Service::iter().count(), 5);
        assert_eq!(Role::ALL.len(), ProviderId::ALL.len());
    }

    /// A role has one name in the database, in the configuration file and in
    /// the address of a page.
    #[test]
    fn a_role_is_written_one_way() {
        assert_eq!(Role::iter().collect::<Vec<_>>(), Role::ALL);
        for role in Role::ALL {
            assert_eq!(role.to_value(), role.slug());
            assert_eq!(Role::named(role.slug()), Some(role));
        }
        for unknown in ["", "Strategist", "strategist ", "trader", "1"] {
            assert_eq!(Role::named(unknown), None, "{unknown}");
        }
        assert_eq!(
            Role::SentimentNewsAnalyst.to_string(),
            "Sentiment & News Analyst"
        );
    }

    #[test]
    fn statuses_map_onto_the_contract() {
        let status = |code| StatusCode::from_u16(code).unwrap();
        assert!(matches!(
            status_error(status(401), false),
            ProviderError::Auth
        ));
        assert!(matches!(
            status_error(status(403), true),
            ProviderError::Auth
        ));
        assert!(matches!(
            status_error(status(403), false),
            ProviderError::Unavailable(_)
        ));
        assert!(matches!(
            status_error(status(429), true),
            ProviderError::RateLimited
        ));
        assert!(matches!(
            status_error(status(503), false),
            ProviderError::Unavailable(_)
        ));
        assert!(matches!(
            status_error(status(404), true),
            ProviderError::InvalidResponse(_)
        ));
        assert!(matches!(
            status_error(status(302), false),
            ProviderError::InvalidResponse(_)
        ));
    }
}
