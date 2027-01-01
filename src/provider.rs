//! The AI provider contract (ARC-004).
//!
//! Agent logic depends on [`Provider`] and nothing else. Each provider's
//! protocol, authentication and error conventions stay in its own module.
//! A model list carries what the catalog holds of a model (CAT-001), and
//! [`Provider::ask`] is the one call that a decision makes (DEC-004).
//!
//! # The providers
//!
//! A provider is named in its adapter and in [`with_providers`], the list
//! below, and nowhere else in the code (MNT-003). Its identifier, its key
//! among the credentials, its section of the configuration file and what
//! the pages say of it follow from the list. To add a provider:
//!
//! - write its adapter in a module of its own, `src/provider/<name>.rs`,
//!   which implements [`Provider`] and [`Adapter`],
//! - declare the module here and give it a line in the list,
//! - give it a `[providers.<name>]` section in the configuration file.
//!
//! A model is not named in the code at all: an adapter passes on what its
//! provider lists, and the catalog holds it.

use std::{collections::HashMap, fmt, sync::Arc, time::Duration};

use async_trait::async_trait;
use reqwest::StatusCode;
use sea_orm::{DeriveActiveEnum, EnumIter, prelude::Decimal};
use serde::{Deserialize, de::DeserializeOwned};

use crate::config::{ProviderSettings, ProvidersSettings, Secret};

pub mod claude;
pub mod gemini;
pub mod gpt;
pub mod grok;
pub mod limits;
mod responses;

/// The providers of the service (TEAM-001), in the order a page shows them:
/// each by its name in the code, and by the module and the type of its
/// adapter. The module's name is how the configuration file and the
/// database write the provider.
///
/// `$then` is a macro that is handed the list. That is how
/// [`crate::db::entity::credential::Service`] has a key for each provider.
macro_rules! with_providers {
    ($then:ident) => {
        $then! {
            Claude: claude::Claude,
            Gemini: gemini::Gemini,
            Gpt: gpt::Gpt,
            Grok: grok::Grok,
        }
    };
}
pub(crate) use with_providers;

/// What an adapter says of its provider beside its calls, and how it is
/// made. With [`Provider`], this is all that a new provider has to be.
pub trait Adapter: Provider + Sized + 'static {
    /// The provider as a person reads it.
    const NAME: &'static str;
    /// The company that gives out its keys.
    const ISSUER: &'static str;
    /// The hue that marks the provider beside its name on a page, which is
    /// the color of its brand: one that `static/app.css` names, and no other
    /// provider has. A provider that names none of them is marked in gray.
    const HUE: &'static str;

    /// The adapter that asks at the address of `settings`, with `http`.
    /// `timeout` is the limit for one call, for an adapter that does not
    /// leave it to `http`.
    fn new(settings: &ProviderSettings, http: reqwest::Client, timeout: Duration) -> Self;
}

/// What follows from the list of [`with_providers`].
macro_rules! declare {
    ($($id:ident: $module:ident::$adapter:ident),+ $(,)?) => {
        /// In the configuration file and in the database a provider is
        /// written as [`ProviderId::slug`] writes it.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, EnumIter, DeriveActiveEnum)]
        #[serde(rename_all = "lowercase")]
        #[sea_orm(rs_type = "String", db_type = "Text", rename_all = "lowercase")]
        pub enum ProviderId {
            $($id),+
        }

        /// How many providers there are.
        const COUNT: usize = [$(stringify!($id)),+].len();

        impl ProviderId {
            /// In the order a page shows them.
            pub const ALL: [Self; COUNT] = [$(Self::$id),+];

            /// Every provider as [`Self::slug`] writes it, in the same order.
            pub const SLUGS: [&'static str; COUNT] = [$(stringify!($module)),+];

            /// The provider as the configuration file, the database and a
            /// log entry write it.
            pub fn slug(self) -> &'static str {
                match self {
                    $(Self::$id => stringify!($module)),+
                }
            }

            /// The provider as a person reads it.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$id => <$module::$adapter as Adapter>::NAME),+
                }
            }

            /// The company that a user gets a key of the provider from.
            pub fn issuer(self) -> &'static str {
                match self {
                    $(Self::$id => <$module::$adapter as Adapter>::ISSUER),+
                }
            }
        }

        impl ProviderId {
            /// The hue that marks the provider, as the styles name it.
            pub fn hue(self) -> &'static str {
                match self {
                    $(Self::$id => <$module::$adapter as Adapter>::HUE),+
                }
            }
        }

        /// Every provider adapter, by provider. `timeout` is the limit for
        /// one call.
        pub fn all(
            settings: &ProvidersSettings,
            timeout: Duration,
            http: &reqwest::Client,
        ) -> HashMap<ProviderId, Arc<dyn Provider>> {
            let adapters: [Arc<dyn Provider>; COUNT] = [
                $(Arc::new(<$module::$adapter as Adapter>::new(
                    settings.get(ProviderId::$id),
                    http.clone(),
                    timeout,
                ))),+
            ];
            adapters
                .into_iter()
                .map(|adapter| (adapter.id(), adapter))
                .collect()
        }
    };
}
with_providers!(declare);

impl ProviderId {
    /// The provider that `slug` names, if it names one.
    pub fn named(slug: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.slug() == slug)
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

/// The providers as a sentence names them, the last one after `last`:
/// "A, B, C and D" or "A, B, C or D".
pub fn in_words(last: &str) -> String {
    listed(&ProviderId::ALL.map(|id| id.name().to_owned()), last)
}

/// The companies behind the providers, each with its provider, as a
/// sentence names them: "X (A), Y (B) and Z (C)". The service says of these
/// that it is independent of them (LEG-003).
pub fn with_issuers(last: &str) -> String {
    listed(
        &ProviderId::ALL.map(|id| format!("{} ({})", id.issuer(), id.name())),
        last,
    )
}

/// `names` as a sentence lists them, the last one after `last`.
fn listed(names: &[String], last: &str) -> String {
    match names.split_last() {
        Some((only, [])) => only.clone(),
        Some((end, first)) => format!("{} {last} {end}", first.join(", ")),
        None => String::new(),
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
    /// Whether the model can be told how much effort to put into an answer
    /// ([`Effort`]).
    pub effort: Option<bool>,
    /// The context size, in tokens.
    pub context_tokens: Option<i64>,
    /// Empty where the provider's list tells no price (CAT-004).
    pub prices: Vec<TokenPrice>,
}

/// How much effort a model is told to put into an answer: how long it
/// reasons before it answers, and so how long the answer takes and what it
/// costs. A cycle that has little time tells its models (PRF-002,
/// `decision.effort`).
///
/// These are the levels that a model has which can be told at all. Where a
/// provider's list does not tell the levels of a model, its adapter says
/// how it asks a model that lacks one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    Low,
    Medium,
    High,
}

impl Effort {
    pub const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    /// The effort that `slug` names, if it names one.
    pub fn named(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|effort| effort.slug() == slug)
    }

    /// The effort as the configuration file writes it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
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
    /// How much effort the model is told to put into the answer. `None`: it
    /// is told nothing, and works as it does then. Only a model that the
    /// catalog knows can be told is asked with one.
    pub effort: Option<Effort>,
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

/// Sends `request` and decodes the JSON body of a successful response.
///
/// `rejects_key` lets an adapter recognise a refused key that its provider
/// does not report as 401 or 403.
async fn fetch_json<T: DeserializeOwned>(
    request: reqwest::RequestBuilder,
    rejects_key: fn(StatusCode, &str) -> bool,
) -> Result<T, ProviderError> {
    let response = request.send().await.map_err(transport_error)?;
    read_json(response, rejects_key).await
}

/// Decodes the JSON body of a successful `response`, or says what another
/// one means. For an adapter that looks at a response before it is read.
async fn read_json<T: DeserializeOwned>(
    response: reqwest::Response,
    rejects_key: fn(StatusCode, &str) -> bool,
) -> Result<T, ProviderError> {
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
        pub effort: Option<Effort>,
        pub timeout: Duration,
    }

    /// The tokens of an answer that says nothing of its own.
    pub const TOKENS: [(&str, i64); 2] = [(token_type::INPUT, 1_000), (token_type::OUTPUT, 200)];

    static ORDER: AtomicU64 = AtomicU64::new(0);

    pub struct FakeProvider {
        pub id: ProviderId,
        models: Mutex<Vec<ModelInfo>>,
        answer: Mutex<Answer>,
        /// The keys that it accepts no longer, whatever it says to others.
        refused: Mutex<Vec<String>>,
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
                refused: Mutex::new(Vec::new()),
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

        /// The provider accepts `key` no longer: it lists nothing for it,
        /// whatever it says to the other keys.
        pub fn refuse(&self, key: &str) {
            self.refused.lock().unwrap().push(key.to_owned());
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
            let refused = self.refused.lock().unwrap();
            if refused.iter().any(|refused| refused == key.expose()) {
                return Err(ProviderError::Auth);
            }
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
                effort: question.effort,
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

    /// MNT-003: a provider is written one way: the name of its adapter's
    /// module is its name in the configuration file, in the database, in a
    /// log entry and among the credentials. Its adapter says how a person
    /// reads it, and who gives out its keys.
    #[test]
    fn a_provider_is_written_one_way() {
        assert_eq!(ProviderId::iter().collect::<Vec<_>>(), ProviderId::ALL);
        for (provider, slug) in ProviderId::ALL.into_iter().zip(ProviderId::SLUGS) {
            assert_eq!(provider.slug(), slug);
            assert_eq!(provider.to_value(), slug);
            assert_eq!(provider.to_string(), slug);
            assert_eq!(ProviderId::named(slug), Some(provider));
            // As `[initial_roles]` of the configuration file names it.
            let read: ProviderId = serde_json::from_value(slug.into()).unwrap();
            assert_eq!(read, provider);

            let service = Service::from(provider);
            assert_eq!(service.provider(), Some(provider));
            assert_eq!(service.slug(), slug);
            assert_eq!(service.to_value(), slug);
            assert_eq!(service.to_string(), provider.name());
            for told in [provider.name(), provider.issuer()] {
                assert!(!told.is_empty() && told == told.trim(), "{provider}");
            }
        }
        for unknown in ["", "Claude", "claude ", "binance", "1"] {
            assert_eq!(ProviderId::named(unknown), None, "{unknown}");
        }
        // No two are written the same.
        let distinct = |written: fn(ProviderId) -> &'static str| {
            let written: std::collections::HashSet<&str> =
                ProviderId::ALL.into_iter().map(written).collect();
            written.len()
        };
        assert_eq!(distinct(ProviderId::slug), ProviderId::ALL.len());
        assert_eq!(distinct(ProviderId::name), ProviderId::ALL.len());

        // What a page says of all of them.
        assert_eq!(in_words("and"), "Claude, Gemini, GPT and Grok");
        assert_eq!(in_words("or"), "Claude, Gemini, GPT or Grok");
        // LEG-003: who the service is independent of, beside the exchange.
        assert_eq!(
            with_issuers("and"),
            "Anthropic (Claude), Google (Gemini), OpenAI (GPT) and xAI (Grok)"
        );
        assert_eq!(listed(&["Solo".to_owned()], "and"), "Solo");
        assert_eq!(listed(&[], "and"), "");
    }

    /// The code outside its tests, a line at a time, without what is
    /// written about it: of every file of `src`, and of the pages, the
    /// styles and the script.
    fn code() -> Vec<(String, String)> {
        let mut lines = Vec::new();
        for (file, code) in testutil::sources() {
            let file = file.rsplit_once("/src/").unwrap().1;
            let code = code
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"));
            lines.extend(code.map(|line| (file.to_owned(), line.to_owned())));
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for folder in ["templates", "static"] {
            let mut files: Vec<_> = std::fs::read_dir(root.join(folder))
                .unwrap()
                .map(|entry| entry.unwrap().path())
                // The typeface has a folder of its own, and names nobody.
                .filter(|path| path.is_file())
                .collect();
            files.sort();
            assert!(!files.is_empty(), "{folder}");
            for path in files {
                let file = format!("{folder}/{}", path.file_name().unwrap().display());
                let text = std::fs::read_to_string(&path).unwrap();
                lines.extend(text.lines().map(|line| (file.clone(), line.to_owned())));
            }
        }
        lines
    }

    /// Whether `file` is part of the adapters: this file, with the list,
    /// and the modules under it.
    fn of_the_adapters(file: &str) -> bool {
        file == "provider.rs" || file.starts_with("provider/")
    }

    /// MNT-003: adding a provider takes changes only inside a new adapter.
    ///
    /// A provider is named in its adapter and in the list of this file, and
    /// nowhere else in the code: not in the configuration, not among the
    /// credentials, not on a page. Everything else goes by [`ProviderId`]
    /// and by what the list gives it. So the code outside the adapters holds
    /// no provider's name: not as the code writes it, not as the file and
    /// the database write it, not as a person reads it, and not the name of
    /// who gives out its keys.
    ///
    /// The names that are looked for come from the list, so a provider that
    /// is added is held to this as the four are.
    #[test]
    fn a_provider_is_named_only_in_its_adapter() {
        let mut names = Vec::new();
        for provider in ProviderId::ALL {
            names.extend([
                format!("{provider:?}"),
                provider.slug().to_owned(),
                provider.name().to_owned(),
                provider.issuer().to_owned(),
            ]);
        }
        names.sort();
        names.dedup();
        let names: Vec<String> = names.iter().map(|name| regex::escape(name)).collect();
        let named = regex::Regex::new(&format!(r"\b(?:{})\b", names.join("|"))).unwrap();
        // What the pattern looks for is found where it is.
        for line in [
            "Service::Gpt => Some(\"OpenAI\"),",
            "pub gemini: ProviderSettings,",
            "<p>The models that Claude, Gemini, GPT and Grok offer.</p>",
            "ProviderId::Grok => &self.grok,",
        ] {
            assert!(named.is_match(line), "{line}");
        }
        assert!(!named.is_match("let provider = configuration.initial_roles.get(role);"));

        let code = code();
        let found: Vec<(&str, &str)> = code
            .iter()
            .filter(|(file, _)| !of_the_adapters(file))
            .filter(|(_, line)| named.is_match(line))
            .map(|(file, line)| (file.as_str(), line.trim()))
            .collect();
        assert_eq!(found, [], "a provider is named outside its adapter");
        // The adapters are among what was read, and they do name them.
        let adapters = code.iter().filter(|(file, _)| of_the_adapters(file));
        assert!(adapters.filter(|(_, line)| named.is_match(line)).count() >= 4 * 4);
    }

    /// MNT-003: adding a model takes no code change.
    ///
    /// No model is named in the code, in an adapter either: an adapter
    /// passes on what its provider lists (CAT-001), the catalog holds it,
    /// and a question names its model by the identifier that the catalog
    /// has. So nothing in the code is written like a model's identifier:
    /// the name of its provider, a dash, and what tells it apart.
    #[test]
    fn no_model_is_named_in_the_code() {
        let families = ProviderId::SLUGS.join("|");
        let model = regex::Regex::new(&format!(r"(?i)\b(?:{families})-[a-z0-9]")).unwrap();
        for line in [
            "default_model: \"claude-test-1\".to_owned(),",
            "if model.starts_with(\"GPT-5\") {",
            "<option>gemini-2.5-pro</option>",
            "const FAST: &str = \"grok-4-fast\";",
        ] {
            assert!(model.is_match(line), "{line}");
        }
        assert!(!model.is_match("let gpt = &fakes.providers[&ProviderId::Gpt];"));

        let code = code();
        assert!(code.iter().any(|(file, _)| of_the_adapters(file)));
        let found: Vec<(&str, &str)> = code
            .iter()
            .filter(|(_, line)| model.is_match(line))
            .map(|(file, line)| (file.as_str(), line.trim()))
            .collect();
        assert_eq!(found, [], "a model is named in the code");
        // Nor does the template of the configuration file propose one.
        let template = include_str!("../config.example.toml");
        assert_eq!(
            template.matches("default_model = \"\"").count(),
            ProviderId::ALL.len()
        );
        assert!(!model.is_match(template), "{template}");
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
