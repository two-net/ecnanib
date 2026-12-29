//! The Models page (CAT-001, CAT-005, CAT-006): the catalog of the models
//! that the four providers offer, for every signed-in user.
//!
//! An Administrator finds here what ADM-001 gives them of the catalog: the
//! outcome of the last synchronization of each provider, a synchronization
//! on demand (CAT-002), and the prices that no provider tells (CAT-004). A
//! provider is synchronized with the key that an Administrator holds for
//! it, so the page names the providers that none holds a key for (CAT-008).
//! Such a price leads to the form of it, a page of its own that the script
//! opens over this one. A User is shown none of it, and is refused at both addresses.
//!
//! The rules are in [`catalog`].

use std::collections::{HashMap, HashSet};

use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use sea_orm::{DbErr, EntityTrait, QueryOrder, prelude::Decimal};
use serde::Deserialize;

use super::{
    minute, page,
    session::{Account, Administrator, CurrentUser},
};
use crate::{
    AppState, agents,
    catalog::{self, Outcome, Prices, Refusal, Synchronized},
    db::entity::{catalog_sync, credential::Service, provider_model, provider_model::Status, user},
    provider::{ProviderId, token_type},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/models", get(models_page))
        .route("/models/synchronize", post(synchronize))
        .route("/models/{id}/prices", get(price_page).post(set_price))
}

/// The token types in the order a page shows them, as a person reads them.
pub(super) const TOKEN_TYPES: [(&str, &str); 4] = [
    (token_type::INPUT, "Input"),
    (token_type::OUTPUT, "Output"),
    (token_type::CACHE_READ, "Cache read"),
    (token_type::CACHE_WRITE, "Cache write"),
];

#[derive(Template)]
#[template(path = "models.html")]
struct ModelsPage<'a> {
    account: Option<Account<'a>>,
    notice: Option<String>,
    error: Option<String>,
    /// The page is an Administrator's: it has the outcome of each
    /// synchronization and the forms (CAT-006, ADM-001).
    administrator: bool,
    /// The providers that no Administrator holds a valid key for, and that
    /// are not synchronized for it (CAT-008). None if each has one.
    unkeyed: Option<Unkeyed>,
    providers: Vec<ProviderView>,
}

/// The providers that no Administrator holds a valid key for.
struct Unkeyed {
    /// As a sentence names them: "Gemini, GPT and Grok".
    names: String,
    /// It is one provider.
    one: bool,
}

impl Unkeyed {
    /// None if an Administrator holds a valid key for every provider:
    /// `keyed` holds those that one does.
    fn of(keyed: &HashSet<ProviderId>) -> Option<Self> {
        let without = ProviderId::ALL
            .into_iter()
            .filter(|provider| !keyed.contains(provider));
        let names: Vec<String> = without.map(|provider| provider.name().to_owned()).collect();
        (!names.is_empty()).then(|| Self {
            names: catalog::in_words(&names),
            one: names.len() == 1,
        })
    }
}

impl ModelsPage<'_> {
    fn any_listed(&self) -> bool {
        self.providers.iter().any(|item| !item.listed.is_empty())
    }

    fn any_removed(&self) -> bool {
        self.providers.iter().any(|item| !item.removed.is_empty())
    }

    /// No provider was ever asked with success, and nothing is listed.
    fn never_filled(&self) -> bool {
        let mut providers = self.providers.iter();
        !self.any_listed() && providers.all(|item| item.synchronized.is_none())
    }
}

/// One provider on the page, with its part of the catalog.
struct ProviderView {
    provider: ProviderId,
    name: Service,
    /// When the catalog was last brought in line with the provider, in UTC.
    synchronized: Option<String>,
    /// The last synchronization, whatever its outcome.
    last: Option<AttemptView>,
    /// The models that the provider lists.
    listed: Vec<ModelView>,
    /// The models that it no longer lists (CAT-003).
    removed: Vec<ModelView>,
}

struct AttemptView {
    at: String,
    failed: bool,
    /// Why it failed.
    reason: Option<String>,
}

struct ModelView {
    id: i64,
    model_id: String,
    name: String,
    /// The status as a class of the style sheet, and as a word.
    status: (&'static str, &'static str),
    structured_output: &'static str,
    live_search: &'static str,
    context: String,
    /// What goes in and what comes out.
    rates: Vec<RateView>,
    /// What a provider keeps of a prompt: what has a price, or can be given
    /// one.
    cache: Vec<RateView>,
    first_seen: String,
    last_seen: String,
    /// How many agents of the user have it in their team.
    used_by: u64,
}

/// One token type of a model, with its price in force.
struct RateView {
    slug: &'static str,
    label: &'static str,
    price: Option<PriceView>,
    /// An Administrator sets it: the provider does not tell it. The price
    /// leads to its form then. Never on the page of a User.
    settable: bool,
}

struct PriceView {
    usd: String,
    since: String,
}

/// The page that takes a price that no provider tells (CAT-004).
#[derive(Template)]
#[template(path = "model_price.html")]
struct PricePage<'a> {
    account: Option<Account<'a>>,
    error: Option<String>,
    id: i64,
    name: String,
    /// The token types to choose from.
    settable: Vec<TokenTypeView>,
    /// The one that the page opens with: that of the price that led here, or
    /// of a form that was refused.
    chosen: &'a str,
}

struct TokenTypeView {
    slug: &'static str,
    label: &'static str,
}

/// The token types that an Administrator sets the price of (CAT-004): of
/// those that a model is `priced_by`, the ones its provider does not tell.
fn settable(priced_by: &[&str], prices: &Prices) -> Vec<TokenTypeView> {
    TOKEN_TYPES
        .into_iter()
        .filter(|(slug, _)| priced_by.contains(slug) && !prices.told_by_provider(slug))
        .map(|(slug, label)| TokenTypeView { slug, label })
        .collect()
}

impl ModelView {
    /// `priced_by` holds the token types that the model's provider prices by,
    /// or nothing where no price is set from this page. `used_by` tells how
    /// many agents of the user have each model.
    fn of(
        model: &provider_model::Model,
        prices: Option<&Prices>,
        priced_by: &[&str],
        used_by: &HashMap<i64, u64>,
    ) -> Self {
        let none = Prices::default();
        let prices = prices.unwrap_or(&none);
        let known = |capability: Option<bool>| match capability {
            Some(true) => "Yes",
            Some(false) => "No",
            None => "Not reported",
        };
        let settable = settable(priced_by, prices);
        let rate = |(slug, label): (&'static str, &'static str)| RateView {
            slug,
            label,
            price: prices.get(slug).map(|price| PriceView {
                usd: usd(price.usd_per_million),
                since: day(price.effective_from),
            }),
            settable: settable.iter().any(|kind| kind.slug == slug),
        };
        let [input, output, cache @ ..] = TOKEN_TYPES;
        let cache = cache.into_iter().map(rate);
        Self {
            id: model.id,
            model_id: model.model_id.clone(),
            name: model.display_name.clone(),
            status: match model.status {
                Status::Active => ("active", "Active"),
                Status::Deprecated => ("deprecated", "Deprecated"),
                Status::Removed => ("removed", "Removed"),
            },
            structured_output: known(model.structured_output),
            live_search: known(model.live_search),
            context: model
                .context_tokens
                .map_or_else(|| "Not reported".to_owned(), grouped),
            rates: vec![rate(input), rate(output)],
            cache: cache
                .filter(|rate| rate.price.is_some() || rate.settable)
                .collect(),
            first_seen: day(model.first_seen_at),
            last_seen: day(model.last_seen_at),
            used_by: used_by.get(&model.id).copied().unwrap_or_default(),
        }
    }
}

/// A price in US dollars, with its cents and with every digit beyond them
/// that it has: 3.00, 1.25, 0.075.
pub(super) fn usd(price: Decimal) -> String {
    let mut price = price.normalize();
    if price.scale() < 2 {
        price.rescale(2);
    }
    price.to_string()
}

/// A count with its digits in groups of three: 1,048,576.
fn grouped(count: i64) -> String {
    let digits = count.unsigned_abs().to_string();
    let mut text = String::from(if count < 0 { "-" } else { "" });
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn day(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%d").to_string()
}

/// What the link of a price says in the address of the form.
#[derive(Deserialize)]
struct Asked {
    #[serde(default)]
    token_type: String,
}

/// The form of a price. What is missing is refused by the rules, with the
/// reason.
#[derive(Deserialize)]
struct PriceForm {
    #[serde(default)]
    token_type: String,
    #[serde(default)]
    usd_per_million: String,
}

/// What an action that was carried out leaves in the address of the page it
/// returns to.
#[derive(Deserialize)]
struct Done {
    done: Option<String>,
    added: Option<String>,
    removed: Option<String>,
    paused: Option<String>,
}

impl Done {
    /// Only what is known is said: nothing of the address reaches the page.
    fn notice(&self) -> Option<String> {
        let count = |text: &Option<String>| {
            let count = text.as_deref().and_then(|count| count.parse::<u64>().ok());
            count.unwrap_or(0)
        };
        match self.done.as_deref()? {
            "synchronized" => {
                let mut notice = "The catalog is synchronized.".to_owned();
                match count(&self.added) {
                    0 => {}
                    1 => notice.push_str(" 1 model is new."),
                    count => notice.push_str(&format!(" {count} models are new.")),
                }
                match count(&self.removed) {
                    0 => {}
                    1 => notice.push_str(" 1 model is no longer listed, and is marked removed."),
                    count => notice.push_str(&format!(
                        " {count} models are no longer listed, and are marked removed."
                    )),
                }
                match count(&self.paused) {
                    0 => {}
                    1 => notice.push_str(" 1 running agent is paused."),
                    count => notice.push_str(&format!(" {count} running agents are paused.")),
                }
                Some(notice)
            }
            "priced" => Some("The price is set. It is in force from now.".to_owned()),
            _ => None,
        }
    }
}

/// The catalog, after an action that was carried out (`notice`), one that
/// was not (`error`), or neither.
async fn models(
    state: &AppState,
    current: &CurrentUser,
    status: StatusCode,
    notice: Option<String>,
    error: Option<String>,
) -> Response {
    let read = async {
        let models = provider_model::Entity::find()
            .order_by_asc(provider_model::Column::DisplayName)
            .order_by_asc(provider_model::Column::ModelId)
            .all(&state.db)
            .await?;
        let prices = catalog::prices_in_force(&state.db, Utc::now()).await?;
        let synchronized = catalog::last_synchronizations(&state.db).await?;
        let used_by = agents::on_models(&state.db, current.user.id).await?;
        let keyed = catalog::with_a_key(&state.db).await?;
        Ok::<_, DbErr>((models, prices, synchronized, used_by, keyed))
    };
    let (models, prices, synchronized, used_by, keyed) = match read.await {
        Ok(read) => read,
        Err(error) => {
            tracing::error!(%error, "reading the catalog");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let administrator = current.user.role == user::Role::Administrator;
    let view = ModelsPage {
        account: Some(current.account()),
        notice,
        error,
        administrator,
        unkeyed: Unkeyed::of(&keyed),
        providers: provider_views(
            state,
            administrator,
            &models,
            &prices,
            synchronized,
            &used_by,
        ),
    };
    page(status, &view)
}

/// The token types that the adapter of `provider` prices by.
fn priced_by(state: &AppState, provider: ProviderId) -> &'static [&'static str] {
    let adapter = state.providers.get(&provider);
    adapter.map_or(&[], |adapter| adapter.token_types())
}

/// The four providers, each with its part of the catalog. An
/// `administrator` is also given the prices to set.
fn provider_views(
    state: &AppState,
    administrator: bool,
    models: &[provider_model::Model],
    prices: &HashMap<i64, Prices>,
    mut synchronized: HashMap<ProviderId, Synchronized>,
    used_by: &HashMap<i64, u64>,
) -> Vec<ProviderView> {
    let view = |provider: ProviderId| {
        let synchronized = synchronized.remove(&provider).unwrap_or_default();
        // An Administrator sets a price by the token types that the
        // provider's adapter prices by.
        let priced_by = match administrator {
            true => priced_by(state, provider),
            false => &[],
        };
        let of_provider = models.iter().filter(|model| model.provider == provider);
        let (removed, listed): (Vec<_>, Vec<_>) =
            of_provider.partition(|model| model.status == Status::Removed);
        ProviderView {
            provider,
            name: Service::from(provider),
            synchronized: synchronized.succeeded_at.map(minute),
            last: attempt(&synchronized),
            listed: views(&listed, prices, priced_by, used_by),
            // No price is set for a model that no agent can use.
            removed: views(&removed, prices, &[], used_by),
        }
    };
    ProviderId::ALL.into_iter().map(view).collect()
}

fn views(
    models: &[&provider_model::Model],
    prices: &HashMap<i64, Prices>,
    priced_by: &[&str],
    used_by: &HashMap<i64, u64>,
) -> Vec<ModelView> {
    let view = |model: &&provider_model::Model| {
        ModelView::of(model, prices.get(&model.id), priced_by, used_by)
    };
    models.iter().map(view).collect()
}

fn attempt(synchronized: &Synchronized) -> Option<AttemptView> {
    let last = synchronized.last.as_ref()?;
    Some(AttemptView {
        at: minute(last.finished_at),
        failed: last.outcome == catalog_sync::Outcome::Failed,
        reason: last.error.clone(),
    })
}

async fn models_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(done): Query<Done>,
) -> Response {
    // Only an Administrator does what a notice tells of.
    let notice = match current.user.role {
        user::Role::Administrator => done.notice(),
        user::Role::User => None,
    };
    models(&state, &current, StatusCode::OK, notice, None).await
}

/// CAT-002: a synchronization on demand.
async fn synchronize(
    State(state): State<AppState>,
    Administrator(current): Administrator,
) -> Response {
    let outcomes = match catalog::synchronize(&state, Some(current.user.id), Utc::now()).await {
        Ok(outcomes) => outcomes,
        Err(error) => {
            tracing::error!(%error, "synchronizing the catalog");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let (mut asked, mut added, mut removed, mut paused) = (0, 0, 0, 0);
    let mut failed = Vec::new();
    for (provider, outcome) in &outcomes {
        match outcome {
            Outcome::NoKey => {}
            Outcome::Synchronized(changes) => {
                asked += 1;
                added += changes.added;
                removed += changes.removed;
                paused += changes.agents_paused;
            }
            Outcome::Failed(_) => {
                asked += 1;
                failed.push(Service::from(*provider).to_string());
            }
        }
    }
    // It was carried out, and this is what came of it.
    let error = if asked == 0 {
        "No Administrator holds a valid key of an AI provider, so there is nothing to \
         synchronize the catalog with. Store yours on the API keys page."
            .to_owned()
    } else if failed.is_empty() {
        let count = |name: &str, count: u64| match count {
            0 => String::new(),
            count => format!("&{name}={count}"),
        };
        let (added, removed) = (count("added", added), count("removed", removed));
        let paused = count("paused", paused);
        let to = format!("/models?done=synchronized{added}{removed}{paused}");
        return Redirect::to(&to).into_response();
    } else {
        format!(
            "The catalog is not synchronized with {}. What it holds of {} is as it was. The \
             reason is below.",
            catalog::in_words(&failed),
            if failed.len() == 1 { "it" } else { "them" },
        )
    };
    models(&state, &current, StatusCode::OK, None, Some(error)).await
}

/// The form of a price of the model `id`, after one that was refused with
/// `error`, or anew. It opens with the token type `chosen`, if that is one to
/// set. None if no price of the model is set here: it is not in the catalog, its provider
/// no longer lists it, or its provider tells every price of it.
async fn price_form(
    state: &AppState,
    current: &CurrentUser,
    id: i64,
    status: StatusCode,
    error: Option<&str>,
    chosen: &str,
) -> Option<Response> {
    let read = async {
        let model = provider_model::Entity::find_by_id(id)
            .one(&state.db)
            .await?;
        let prices = catalog::prices_of(&state.db, id, Utc::now()).await?;
        Ok::<_, DbErr>((model, prices))
    };
    let (model, prices) = match read.await {
        Ok((model, prices)) => (model?, prices),
        Err(error) => {
            tracing::error!(%error, "reading the prices of a model");
            return Some(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
    };
    let settable = settable(priced_by(state, model.provider), &prices);
    if model.status == Status::Removed || settable.is_empty() {
        return None;
    }
    let view = PricePage {
        account: Some(current.account()),
        error: error.map(str::to_owned),
        id,
        name: model.display_name,
        settable,
        chosen,
    };
    Some(page(status, &view))
}

async fn price_page(
    State(state): State<AppState>,
    Administrator(current): Administrator,
    Path(id): Path<String>,
    Query(asked): Query<Asked>,
) -> Response {
    // An address that names no model does not exist.
    let Ok(id) = id.parse::<i64>() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let form = price_form(
        &state,
        &current,
        id,
        StatusCode::OK,
        None,
        &asked.token_type,
    )
    .await;
    // There is no price to set: the catalog tells what there is.
    form.unwrap_or_else(|| Redirect::to("/models").into_response())
}

/// CAT-004: a price that no provider tells.
async fn set_price(
    State(state): State<AppState>,
    Administrator(current): Administrator,
    Path(id): Path<String>,
    Form(form): Form<PriceForm>,
) -> Response {
    // An address that names no model does not exist.
    let Ok(id) = id.parse::<i64>() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let set = catalog::set_price(
        &state,
        &current.user,
        id,
        &form.token_type,
        &form.usd_per_million,
        Utc::now(),
    )
    .await;
    match set {
        Ok(()) => Redirect::to("/models?done=priced").into_response(),
        Err(catalog::Error::Refused(refusal)) => {
            let status = match refusal {
                Refusal::NoModel => StatusCode::NOT_FOUND,
                Refusal::Unchanged => StatusCode::CONFLICT,
                _ => StatusCode::UNPROCESSABLE_ENTITY,
            };
            let error = format!("{refusal} No price was set.");
            let chosen = &form.token_type;
            match price_form(&state, &current, id, status, Some(&error), chosen).await {
                Some(form) => form,
                // The model has no form to come back to.
                None => models(&state, &current, status, None, Some(error)).await,
            }
        }
        Err(error) => {
            tracing::error!(%error, "setting the price of a model");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, header};
    use chrono::TimeZone;
    use sea_orm::{ColumnTrait, PaginatorTrait, QueryFilter};

    use super::*;
    use crate::{
        db::{
            entity::{audit_event, model_price},
            testing,
        },
        provider::{ModelInfo, TokenPrice, fake::Answer},
        testutil::{self, Fakes},
    };

    use ProviderId::{Claude, Gemini, Gpt, Grok};

    const PASSWORD: &str = "correct horse battery";

    const SYNCHRONIZE: &str = r#"<form class="end" method="post" action="/models/synchronize">"#;
    const UNPRICED: &str = r#"<span class="state unpriced">Unpriced</span>"#;

    /// Only a fixed vocabulary of the address reaches the page.
    #[test]
    fn a_notice_says_only_what_is_known() {
        let notice = |done: Option<&str>, counts: [Option<&str>; 3]| {
            let text = |part: Option<&str>| part.map(str::to_owned);
            let [added, removed, paused] = counts;
            let done = Done {
                done: text(done),
                added: text(added),
                removed: text(removed),
                paused: text(paused),
            };
            done.notice()
        };
        assert_eq!(
            notice(Some("synchronized"), [None; 3]).unwrap(),
            "The catalog is synchronized."
        );
        assert_eq!(
            notice(Some("synchronized"), [Some("1"), Some("1"), Some("1")]).unwrap(),
            "The catalog is synchronized. 1 model is new. 1 model is no longer listed, and is \
             marked removed. 1 running agent is paused."
        );
        assert_eq!(
            notice(Some("synchronized"), [Some("12"), Some("2"), Some("3")]).unwrap(),
            "The catalog is synchronized. 12 models are new. 2 models are no longer listed, and \
             are marked removed. 3 running agents are paused."
        );
        assert_eq!(
            notice(Some("priced"), [Some("4"), None, None]).unwrap(),
            "The price is set. It is in force from now."
        );
        // What is not a count is no count.
        for count in ["0", "", "-1", "many", "<b>2</b>", "2 "] {
            assert_eq!(
                notice(Some("synchronized"), [Some(count); 3]).unwrap(),
                "The catalog is synchronized.",
                "{count}"
            );
        }
        for done in [None, Some(""), Some("Synchronized"), Some("<script>")] {
            assert_eq!(notice(done, [Some("2"); 3]), None, "{done:?}");
        }
    }

    #[test]
    fn a_price_is_shown_with_its_cents() {
        for (price, shown) in [
            ("3", "3.00"),
            ("15.0", "15.00"),
            ("1.25", "1.25"),
            ("0.1", "0.10"),
            ("0.075", "0.075"),
            ("0.000001", "0.000001"),
            ("2.500000", "2.50"),
            ("0", "0.00"),
            ("1000000", "1000000.00"),
        ] {
            assert_eq!(usd(price.parse().unwrap()), shown, "{price}");
        }
    }

    #[test]
    fn a_count_is_shown_in_groups_of_three() {
        for (count, shown) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1,000"),
            (128_000, "128,000"),
            (1_048_576, "1,048,576"),
            (-2_000, "-2,000"),
        ] {
            assert_eq!(grouped(count), shown);
        }
    }

    fn december(day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, 9, 30, 0).unwrap()
    }

    /// A model that was first seen on the 1st and last on the 21st, and of
    /// which the provider's list tells nothing more.
    fn held(
        id: i64,
        provider: ProviderId,
        model_id: &str,
        status: Status,
    ) -> provider_model::Model {
        provider_model::Model {
            id,
            provider,
            model_id: model_id.to_owned(),
            display_name: model_id.replace('-', " "),
            status,
            structured_output: None,
            live_search: None,
            effort: None,
            context_tokens: None,
            first_seen_at: december(1),
            last_seen_at: december(21),
        }
    }

    /// The prices of a model, in force since the 2nd.
    fn prices(model: i64, source: model_price::Source, prices: &[(&str, &str)]) -> (i64, Prices) {
        let price = |(token_type, usd): &(&str, &str)| model_price::Model {
            id: 0,
            provider_model_id: model,
            token_type: (*token_type).to_owned(),
            usd_per_million: usd.parse().unwrap(),
            source,
            effective_from: december(2),
            created_at: december(2),
        };
        (model, prices.iter().map(price).collect())
    }

    /// The page of a catalog, as an Administrator or as a User reads it.
    /// An Administrator holds a valid key for each of `keyed`. Claude and
    /// Grok are synchronized: Claude failed at the last attempt.
    fn rendered_with(administrator: bool, keyed: &[ProviderId]) -> String {
        let state = testutil::state();
        let models = [
            provider_model::Model {
                display_name: "Claude <New>".to_owned(),
                structured_output: Some(true),
                live_search: Some(false),
                context_tokens: Some(1_000_000),
                ..held(1, Claude, "claude-new", Status::Active)
            },
            held(2, Claude, "claude-old", Status::Deprecated),
            provider_model::Model {
                last_seen_at: december(5),
                ..held(3, Claude, "claude-gone", Status::Removed)
            },
            held(4, Grok, "grok-priced", Status::Active),
            held(5, Grok, "grok-partly", Status::Active),
        ];
        let provider = model_price::Source::Provider;
        let in_force = HashMap::from([
            prices(1, model_price::Source::Administrator, &[("input", "3")]),
            prices(
                4,
                provider,
                &[("output", "2.5"), ("cache_read", "0.2"), ("input", "1.25")],
            ),
            prices(5, provider, &[("output", "10")]),
        ]);
        let attempt = |outcome, error: Option<&str>| catalog_sync::Model {
            id: 0,
            provider: Claude,
            outcome,
            error: error.map(str::to_owned),
            finished_at: december(22),
        };
        let synchronized = HashMap::from([
            (
                Claude,
                Synchronized {
                    last: Some(attempt(
                        catalog_sync::Outcome::Failed,
                        Some("Claude did not answer <in> time."),
                    )),
                    succeeded_at: Some(december(21)),
                },
            ),
            (
                Grok,
                Synchronized {
                    last: Some(attempt(catalog_sync::Outcome::Succeeded, None)),
                    succeeded_at: Some(december(22)),
                },
            ),
        ]);
        let view = ModelsPage {
            account: Some(testutil::account("ada@example.com")),
            notice: None,
            error: None,
            administrator,
            unkeyed: Unkeyed::of(&keyed.iter().copied().collect()),
            providers: provider_views(
                &state,
                administrator,
                &models,
                &in_force,
                synchronized,
                &HashMap::from([(1, 2), (2, 1)]),
            ),
        };
        testutil::unlabelled(&view.render().unwrap())
    }

    /// The same page, where an Administrator holds a valid key for Claude
    /// and for Grok.
    fn rendered(administrator: bool) -> String {
        rendered_with(administrator, &[Claude, Grok])
    }

    /// What the page says of when a provider was last synchronized.
    fn synchronized(page: &str, provider: ProviderId) -> &str {
        let name = format!("</span>{}</span> <span class=\"sub\">", provider.name());
        let (_, main) = page.split_once("<main").unwrap();
        let (_, rest) = main.split_once(&name).unwrap_or_else(|| panic!("{page}"));
        rest.split_once("</span>").unwrap().0
    }

    /// CAT-001, CAT-003 to CAT-006: the page tells every user what the
    /// catalog holds of each model, and when each provider was last
    /// synchronized. A User is shown nothing of its administration.
    #[test]
    fn a_user_is_shown_the_catalog_and_nothing_of_its_administration() {
        let page = rendered(false);
        assert!(page.contains(r#"<a href="/models">Models</a>"#), "{page}");
        // The providers, as their list names them.
        let offered = "The catalog of the models that Claude, Gemini, GPT and Grok offer, as each \
                       provider lists them.";
        assert!(page.contains(offered), "{page}");

        // CAT-006: the time of the last synchronization that succeeded.
        for (provider, told) in [
            (Claude, "Last synchronized: 2026-12-21 09:30 UTC"),
            (Grok, "Last synchronized: 2026-12-22 09:30 UTC"),
            (Gemini, "Not synchronized yet"),
            (Gpt, "Not synchronized yet"),
        ] {
            assert_eq!(synchronized(&page, provider), told, "{page}");
        }

        // CAT-001: what a provider names is text, never markup.
        let new = row(&page, "claude-new");
        assert!(new.contains("Claude &#60;New&#62;"), "{new}");
        assert!(!new.contains("<New>"), "{new}");
        assert!(new.contains("</span>Claude</span></td>"), "{new}");
        assert!(new.contains(r#"<span class="state active">Active</span>"#));
        assert!(new.contains("<td>Yes</td>"), "{new}");
        assert!(new.contains("<td>No</td>"), "{new}");
        assert!(
            new.contains(r#"<td class="number">1,000,000</td>"#),
            "{new}"
        );
        let seen = r#"<td>2026-12-01<span class="measured">2026-12-21</span></td>"#;
        assert!(new.contains(seen), "{new}");
        assert!(new.contains(r#"<td class="number">2 agents</td>"#), "{new}");
        // CAT-005: its output has no price.
        let input = r#"<td class="number">$3.00<span class="measured">from 2026-12-02</span></td>"#;
        assert!(new.contains(input), "{new}");
        assert_eq!(count(new, UNPRICED), 1, "{new}");
        // What the list does not tell is not reported.
        let old = row(&page, "claude-old");
        assert!(old.contains(r#"<span class="state deprecated">Deprecated</span>"#));
        assert_eq!(count(old, "<td>Not reported</td>"), 2, "{old}");
        assert!(old.contains(r#"<td class="number">Not reported</td>"#));
        assert_eq!(count(old, UNPRICED), 2, "{old}");
        assert!(!old.contains('$'), "{old}");
        assert!(old.contains(r#"<td class="number">1 agent</td>"#), "{old}");

        // CAT-003: a removed model is still there, apart from the others.
        let (listed, removed) = page.split_once(r#"<h2 id="removed">"#).unwrap();
        assert!(!listed.contains("claude-gone"), "{listed}");
        let gone = row(removed, "claude-gone");
        assert!(gone.contains(r#"<span class="state removed">Removed</span>"#));
        assert!(gone.contains("<td>2026-12-01</td>"), "{gone}");
        assert!(gone.contains("<td>2026-12-05</td>"), "{gone}");
        assert_eq!(count(removed, "<code translate=\"no\">"), 1, "{removed}");

        // CAT-004: the prices in force, in a fixed order.
        let priced = row(&page, "grok-priced");
        let shown: Vec<usize> = [">$1.25<", ">$2.50<", ">Cache read $0.20<"]
            .iter()
            .map(|price| priced.find(price).unwrap_or_else(|| panic!("{priced}")))
            .collect();
        assert!(shown.is_sorted(), "{priced}");
        assert!(!priced.contains("Unpriced"), "{priced}");
        let partly = row(&page, "grok-partly");
        let (input, output) = (partly.find(UNPRICED), partly.find(">$10.00<"));
        assert!(input.unwrap() < output.unwrap(), "{partly}");
        assert_eq!(count(partly, UNPRICED), 1, "{partly}");

        // Nothing of what an Administrator sees or does.
        for part in [
            "<form method=\"post\" action=\"/models",
            "Synchronize now",
            "Last attempt",
            "Outcome",
            "Failed",
            "did not answer",
            "not synchronized:",
            "Administrator",
            "/credentials\">API keys page",
            "Set the price",
            "/prices",
            "is yours to set",
        ] {
            assert!(!page.contains(part), "{part}: {page}");
        }
    }

    /// CAT-002, CAT-004, CAT-006, ADM-001: an Administrator is also shown
    /// how the last synchronization of each provider ended, and the forms.
    #[test]
    fn an_administrator_is_shown_the_outcomes_and_the_prices_to_set() {
        let page = rendered(true);
        assert_eq!(count(&page, SYNCHRONIZE), 1, "{page}");
        assert_eq!(count(&page, ">Synchronize now</button>"), 1, "{page}");

        // CAT-006: the last attempt, with why it failed. The time of the
        // last one that succeeded stays.
        assert_eq!(
            synchronized(&page, Claude),
            "Last synchronized: 2026-12-21 09:30 UTC"
        );
        let claude = attempt(&page, Claude);
        assert!(claude.contains("<td>2026-12-22 09:30 UTC</td>"), "{claude}");
        assert!(claude.contains(r#"<span class="state invalid">Failed</span>"#));
        let reason = r#"<td class="whole">Claude did not answer &#60;in&#62; time.</td>"#;
        assert!(claude.contains(reason), "{claude}");
        let grok = attempt(&page, Grok);
        assert!(grok.contains(r#"<span class="state valid">Succeeded</span>"#));
        assert!(
            grok.contains(r#"<td class="whole"><span class="sub">"#),
            "{grok}"
        );
        let gemini = attempt(&page, Gemini);
        assert!(gemini.contains("<td>None yet</td>"), "{gemini}");
        assert!(!gemini.contains(r#"class="state"#), "{gemini}");
        // CAT-008: the providers that no Administrator holds a valid key
        // for are told, in one sentence, with where a key is stored.
        let unkeyed = |keyed: &[ProviderId]| {
            let page = rendered_with(true, keyed);
            let (_, rest) = page.split_once(r#"<p class="warning" role="note">"#)?;
            Some(rest.split_once("</p>").unwrap().0.to_owned())
        };
        let stored = r#" Store yours on the <a href="/credentials">API keys page</a>. The models of a provider are read as soon as an Administrator stores a key for it."#;
        assert_eq!(
            unkeyed(&[Claude, Grok]).unwrap(),
            format!(
                "Gemini and GPT are not synchronized: no Administrator holds a valid key for \
                 them.{stored}"
            )
        );
        assert_eq!(
            unkeyed(&[Claude, Gemini, Grok]).unwrap(),
            format!("GPT is not synchronized: no Administrator holds a valid key for it.{stored}")
        );
        assert!(
            unkeyed(&[])
                .unwrap()
                .starts_with("Claude, Gemini, GPT and Grok are not synchronized: "),
        );
        assert_eq!(unkeyed(&ProviderId::ALL), None);
        assert_eq!(count(&page, r#"<p class="warning" role="note">"#), 1);
        // The configuration file holds no key, and the page names no setting.
        assert!(!page.contains("configuration file and restart"), "{page}");
        assert!(!page.contains("<code>providers."), "{page}");

        // CAT-004: each price that its provider does not tell leads to the
        // form of it, which opens over the page. The table holds no form, and
        // nothing beside the prices.
        for (model_id, id, name, leads) in [
            // One that an Administrator set can be set again.
            (
                "claude-new",
                1,
                "Claude &#60;New&#62;",
                vec![
                    ("input", "Input", "$3.00"),
                    ("output", "Output", "Unpriced"),
                    ("cache_read", "Cache read", "Not set"),
                ],
            ),
            (
                "claude-old",
                2,
                "claude old",
                vec![
                    ("input", "Input", "Unpriced"),
                    ("output", "Output", "Unpriced"),
                    ("cache_read", "Cache read", "Not set"),
                ],
            ),
            // Grok tells its output.
            (
                "grok-partly",
                5,
                "grok partly",
                vec![
                    ("input", "Input", "Unpriced"),
                    ("cache_read", "Cache read", "Not set"),
                ],
            ),
            // Grok tells every price of it.
            ("grok-priced", 4, "", vec![]),
            // No price is set for a model that is removed.
            ("claude-gone", 3, "", vec![]),
        ] {
            let row = row(&page, model_id);
            assert!(!row.contains("<form"), "{row}");
            assert_eq!(count(row, "<a "), leads.len(), "{row}");
            for (slug, label, shown) in leads {
                let link = to_form(id, slug, label, name, shown);
                assert_eq!(count(row, &link), 1, "{link}: {row}");
            }
        }
        assert!(page.contains("An underlined price is yours to set."));
    }

    /// CAT-004: the form of a price takes those that the provider does not
    /// tell, by what its models are priced by. One that was refused comes
    /// back with the reason and with the token type that was chosen, so that
    /// the next price is not set for another.
    #[test]
    fn the_form_of_a_price_offers_what_the_provider_does_not_tell() {
        let state = testutil::state();
        let form = |provider, in_force: &Prices, error: Option<&str>, chosen| {
            let view = PricePage {
                account: Some(testutil::account("admin@example.com")),
                error: error.map(str::to_owned),
                id: 7,
                name: "Claude <New>".to_owned(),
                settable: settable(priced_by(&state, provider), in_force),
                chosen,
            };
            view.render().unwrap()
        };
        let options = |page: &str| -> Vec<String> {
            let options = page.split("<option value=\"").skip(1);
            let slug = |option: &str| option.split_once('"').unwrap().0.to_owned();
            options.map(slug).collect()
        };

        let page = form(Claude, &Prices::default(), None, "");
        assert!(
            page.contains("<h1>Set a price of Claude &#60;New&#62;</h1>"),
            "{page}"
        );
        assert!(page.contains(r#"<form method="post" action="/models/7/prices">"#));
        assert_eq!(options(&page), ["input", "output", "cache_read"]);
        assert!(page.contains(r#"<option value="input">Input</option>"#));
        assert!(!page.contains(" selected"), "{page}");
        assert!(!page.contains(r#"class="error""#), "{page}");
        for field in ["token_type", "usd_per_million"] {
            let label = format!(r#"<label for="{field}">"#);
            assert_eq!(count(&page, &label), 1, "{page}");
            let named = format!(r#" id="{field}" name="{field}" "#);
            assert_eq!(count(&page, &named), 1, "{page}");
        }
        // It is left as a dialog is, or back to the catalog.
        let stays = r#"<a class="button quiet large" href="/models" data-stays>Not now</a>"#;
        assert!(page.contains(stays), "{page}");

        // What the provider tells is not offered. What an Administrator set
        // can be set again.
        let told = [("output", "10")];
        let (_, by_provider) = prices(7, model_price::Source::Provider, &told);
        let page = form(Grok, &by_provider, None, "");
        assert_eq!(options(&page), ["input", "cache_read"]);
        let (_, by_hand) = prices(7, model_price::Source::Administrator, &told);
        let page = form(Grok, &by_hand, None, "");
        assert_eq!(options(&page), ["input", "output", "cache_read"]);

        let page = form(Claude, &Prices::default(), Some("Not <that>."), "output");
        let error = r#"<p class="error" role="alert">Not &#60;that&#62;.</p>"#;
        assert!(page.contains(error), "{page}");
        let chosen = r#"<option value="output" selected>Output</option>"#;
        assert!(page.contains(chosen), "{page}");
        assert_eq!(count(&page, " selected"), 1, "{page}");
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// A service on an empty database, and its test doubles. Nobody holds
    /// a key yet.
    async fn service() -> (AppState, Fakes) {
        let (state, fakes) = testutil::state_with_fakes();
        let state = AppState {
            db: testing::migrated_schema(testing::SCHEMA).await,
            ..state
        };
        (state, fakes)
    }

    async fn get(
        state: &AppState,
        path: &str,
        token: Option<&str>,
    ) -> (StatusCode, HeaderMap, String) {
        testutil::send(state.clone(), testutil::page(path, token)).await
    }

    async fn post(
        state: &AppState,
        path: &str,
        token: Option<&str>,
        fields: &[(&str, &str)],
    ) -> (StatusCode, HeaderMap, String) {
        testutil::send(state.clone(), testutil::form(path, token, fields)).await
    }

    /// Signs up at the page, with the sign-up code if `administrator`.
    /// Returns the session token and the account.
    async fn signed_up(
        state: &AppState,
        email: &str,
        administrator: bool,
    ) -> (String, user::Model) {
        let code = if administrator {
            testutil::SIGN_UP_CODE
        } else {
            ""
        };
        let fields = [
            ("email", email),
            ("password", PASSWORD),
            ("sign_up_code", code),
            testutil::ACCEPTED,
        ];
        let (status, headers, body) = post(state, "/sign-up", None, &fields).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let user = user::Entity::find()
            .filter(user::Column::Email.eq(email))
            .one(&state.db)
            .await
            .unwrap()
            .expect("the account exists");
        let role = if administrator {
            user::Role::Administrator
        } else {
            user::Role::User
        };
        assert_eq!(user.role, role);
        (testutil::session_token(&headers).unwrap(), user)
    }

    /// Where a response leads.
    fn location(headers: &HeaderMap) -> &str {
        headers[header::LOCATION].to_str().unwrap()
    }

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    /// A price that leads to the form of it, as `shown` in the table.
    fn to_form(id: i64, slug: &str, label: &str, name: &str, shown: &str) -> String {
        let class = match shown {
            "Unpriced" => r#"class="state unpriced" "#,
            _ => "",
        };
        format!(
            r#"<a {class}href="/models/{id}/prices?token_type={slug}" data-dialog>{shown}<span class="unseen"> Set the price: {label}, {name}</span></a>"#
        )
    }

    /// The part of a page about one provider.
    fn attempt(page: &str, provider: ProviderId) -> &str {
        let (_, part) = page
            .split_once(r#"<h2 id="synchronization">"#)
            .unwrap_or_else(|| panic!("{page}"));
        let name = format!("</span>{}</span></th>", provider.name());
        let (_, rest) = part.split_once(&name).unwrap_or_else(|| panic!("{part}"));
        rest.split_once("</tr>").expect("the row ends").0
    }

    /// The row of the table about one model.
    fn row<'a>(page: &'a str, model_id: &str) -> &'a str {
        let id = format!(r#"<code translate="no">{model_id}</code>"#);
        let at = page.find(&id).unwrap_or_else(|| panic!("{page}"));
        let from = page[..at].rfind("<tr>").expect("the row starts");
        let length = page[from..].find("</tr>").expect("the row ends");
        &page[from..from + length]
    }

    async fn model(state: &AppState, model_id: &str) -> provider_model::Model {
        provider_model::Entity::find()
            .filter(provider_model::Column::ModelId.eq(model_id))
            .one(&state.db)
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("{model_id} is not in the catalog"))
    }

    /// The actions in the audit trail, oldest first.
    async fn audited(state: &AppState, actor: &user::Model) -> Vec<String> {
        audit_event::Entity::find()
            .filter(audit_event::Column::ActorUserId.eq(actor.id))
            .filter(audit_event::Column::Action.is_in(["catalog_synchronized", "model_price_set"]))
            .order_by_asc(audit_event::Column::Id)
            .all(&state.db)
            .await
            .unwrap()
            .into_iter()
            .map(|event| event.action)
            .collect()
    }

    /// What Grok lists: a model with its prices.
    fn grok_models() -> Vec<ModelInfo> {
        let price = |token_type, usd: &str| TokenPrice {
            token_type,
            usd_per_million: usd.parse().unwrap(),
        };
        vec![ModelInfo {
            id: "grok-priced".to_owned(),
            display_name: "Grok Priced".to_owned(),
            context_tokens: Some(2_000_000),
            prices: vec![
                price(token_type::INPUT, "1.25"),
                price(token_type::CACHE_READ, "0.2"),
                price(token_type::OUTPUT, "2.5"),
            ],
            ..Default::default()
        }]
    }

    /// CAT-001, CAT-005, CAT-006: every signed-in user reads the catalog and
    /// when it was last synchronized. A User is shown nothing of what an
    /// Administrator does, and can do none of it (ADM-001).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_catalog_and_changes_nothing() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        // An Administrator holds a key for three of the providers.
        let keyed = [Claude, Gemini, Grok];
        let holder = testutil::administrator(&state, "keyholder", &keyed).await;
        let mut claude_models = vec![
            ModelInfo {
                id: "claude-new".to_owned(),
                display_name: "Claude <New>".to_owned(),
                structured_output: Some(true),
                live_search: Some(false),
                context_tokens: Some(1_000_000),
                ..Default::default()
            },
            ModelInfo {
                id: "claude-old".to_owned(),
                display_name: "Claude Old".to_owned(),
                deprecated: true,
                ..Default::default()
            },
            ModelInfo {
                id: "claude-gone".to_owned(),
                display_name: "Claude Gone".to_owned(),
                ..Default::default()
            },
        ];
        fakes.providers[&Claude].list(claude_models.clone());
        fakes.providers[&Grok].list(grok_models());
        fakes.providers[&Gemini].answer(Answer::Rejected);
        let first = Utc::now() - chrono::TimeDelta::days(40);
        catalog::synchronize(&state, None, first).await.unwrap();
        // Since then Claude lists one model less.
        let second = Utc::now() - chrono::TimeDelta::days(1);
        claude_models.pop();
        fakes.providers[&Claude].list(claude_models);
        catalog::synchronize(&state, None, second).await.unwrap();
        let (token, _ada) = signed_up(&state, "ada@example.com", false).await;
        let token = Some(token.as_str());

        let (status, headers, page) = get(&state, "/models", token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(page.contains(r#"<a href="/models">Models</a>"#), "{page}");

        // CAT-006: the time of the synchronization, by provider.
        let at = format!("Last synchronized: {}", minute(second));
        for (provider, told) in [
            (Claude, at.as_str()),
            (Grok, at.as_str()),
            (Gemini, "Not synchronized yet"),
            (Gpt, "Not synchronized yet"),
        ] {
            assert_eq!(synchronized(&page, provider), told, "{page}");
        }
        let page = testutil::unlabelled(&page);

        // CAT-001: each model with what the catalog holds of it. What a
        // provider names is text, never markup.
        let new = row(&page, "claude-new");
        assert!(new.contains("Claude &#60;New&#62;"), "{new}");
        assert!(new.contains(r#"<span class="state active">Active</span>"#));
        assert!(new.contains("<td>Yes</td>"), "{new}");
        assert!(new.contains("<td>No</td>"), "{new}");
        assert!(
            new.contains(r#"<td class="number">1,000,000</td>"#),
            "{new}"
        );
        let seen = format!(
            r#"<td>{}<span class="measured">{}</span></td>"#,
            day(first),
            day(second)
        );
        assert!(new.contains(&seen), "{new}");
        // CAT-005: no price is known of it, for its input or its output.
        assert_eq!(count(new, UNPRICED), 2, "{new}");
        let old = row(&page, "claude-old");
        assert!(old.contains(r#"<span class="state deprecated">Deprecated</span>"#));
        assert_eq!(count(old, "<td>Not reported</td>"), 2, "{old}");
        assert!(old.contains(r#"<td class="number">Not reported</td>"#));
        // CAT-003: what is no longer listed is still there, apart.
        let (listed, removed) = page.split_once(r#"<h2 id="removed">"#).unwrap();
        assert!(!listed.contains("claude-gone"), "{listed}");
        assert_eq!(count(removed, "<code translate=\"no\">"), 1, "{removed}");
        let gone = row(removed, "claude-gone");
        assert!(gone.contains(r#"<span class="state removed">Removed</span>"#));
        assert_eq!(
            count(gone, &format!("<td>{}</td>", day(first))),
            2,
            "{gone}"
        );
        assert!(!gone.contains(&day(second)), "{gone}");

        // CAT-004: the prices that Grok tells, and since when.
        let priced = row(&page, "grok-priced");
        for price in [">$1.25<", ">$2.50<", ">Cache read $0.20<"] {
            assert!(priced.contains(price), "{priced}");
        }
        assert_eq!(
            count(priced, &format!("from {}", day(first))),
            3,
            "{priced}"
        );
        assert!(!priced.contains("Unpriced"), "{priced}");
        assert_eq!(count(&page, UNPRICED), 2 * 2, "{page}");

        // Nothing of what an Administrator sees or does.
        for part in [
            SYNCHRONIZE,
            "Synchronize now",
            "Outcome",
            "Failed",
            "not synchronized:",
            "Administrator",
            "Set the price",
            "/prices",
        ] {
            assert!(!page.contains(part), "{part}: {page}");
        }
        // KEY-004: no key of the Administrator is on the page.
        for provider in keyed {
            let key = testutil::provider_key(&holder, provider);
            assert!(!page.contains(&key), "{page}");
        }
        // Nor a notice of it.
        let (_, _, page) = get(&state, "/models?done=priced", token).await;
        assert!(!page.contains("class=\"notice\""), "{page}");

        // ADM-001: neither is theirs to do.
        let asked = fakes.providers[&Claude].asked_with().len();
        let (status, _, body) = post(&state, "/models/synchronize", token, &[]).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body, "");
        assert_eq!(fakes.providers[&Claude].asked_with().len(), asked);
        let new = model(&state, "claude-new").await;
        let fields = [("token_type", "input"), ("usd_per_million", "3")];
        let path = format!("/models/{}/prices", new.id);
        let (status, _, body) = get(&state, &path, token).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body, "");
        let (status, _, body) = post(&state, &path, token, &fields).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body, "");
        let prices = model_price::Entity::find()
            .filter(model_price::Column::ProviderModelId.eq(new.id))
            .count(&state.db)
            .await
            .unwrap();
        assert_eq!(prices, 0);

        // And to nobody without a session.
        for path in ["/models/synchronize", path.as_str()] {
            let (status, headers, _) = post(&state, path, None, &fields).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(location(&headers), "/sign-in", "{path}");
        }
    }

    /// CAT-002, CAT-004, CAT-006, ADM-001, ADM-003: an Administrator sees
    /// how the last synchronization of each provider ended, synchronizes on
    /// demand and sets the prices that no provider tells.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_administrator_synchronizes_the_catalog_and_sets_prices() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        fakes.providers[&Grok].list(grok_models());
        let (token, admin) = signed_up(&state, "admin@example.com", true).await;
        let token = Some(token.as_str());

        // Nothing is synchronized yet.
        let (status, _, page) = get(&state, "/models", token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&page, SYNCHRONIZE), 1, "{page}");
        for provider in ProviderId::ALL {
            assert_eq!(synchronized(&page, provider), "Not synchronized yet");
            let part = attempt(&page, provider);
            assert!(part.contains(">None yet</td>"), "{part}");
        }
        // CAT-008: no Administrator holds a key yet, and the page says so
        // of every provider. With no key there is nothing to ask with.
        let nobody = "Claude, Gemini, GPT and Grok are not synchronized: no Administrator holds \
                      a valid key for them.";
        assert!(page.contains(nobody), "{page}");
        let (status, _, page) = post(&state, "/models/synchronize", token, &[]).await;
        assert_eq!(status, StatusCode::OK);
        let nothing = r#"<p class="error" role="alert">No Administrator holds a valid key of an AI provider, so there is nothing to synchronize the catalog with. Store yours on the API keys page.</p>"#;
        assert!(page.contains(nothing), "{page}");
        assert!(page.contains(nobody), "{page}");
        assert_eq!(fakes.asked(), 0);

        // The Administrator stores a key for three of the providers, as the
        // rules store it: each is asked about its key once.
        let keyed = [Claude, Gemini, Grok];
        testutil::store_keys(&state, &admin, &keyed).await;
        let (_, _, page) = get(&state, "/models", token).await;
        let one = "GPT is not synchronized: no Administrator holds a valid key for it.";
        assert!(page.contains(one), "{page}");
        assert_eq!(count(&page, "not synchronized: "), 1, "{page}");
        // KEY-004: no key is shown, of any provider.
        for provider in keyed {
            let key = testutil::provider_key(&admin, provider);
            assert!(!page.contains(&key), "{page}");
        }

        // CAT-002: on demand.
        let (status, headers, body) = post(&state, "/models/synchronize", token, &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        assert_eq!(location(&headers), "/models?done=synchronized&added=3");
        assert_eq!(body, "");
        let (status, _, page) = get(&state, location(&headers), token).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains(
                r#"<p class="notice" role="status">The catalog is synchronized. 3 models are new.</p>"#
            ),
            "{page}"
        );
        for provider in [Claude, Gemini, Grok] {
            assert!(synchronized(&page, provider).starts_with("Last synchronized: "));
            let part = attempt(&page, provider);
            assert!(
                part.contains(r#"<span class="state valid">Succeeded</span>"#),
                "{part}"
            );
            assert!(
                part.contains(r#"<td class="whole" data-label="Reason"><span class="sub">"#),
                "{part}"
            );
            // CAT-008: about the key when it was stored, and for the list,
            // both with the key of the Administrator.
            let key = testutil::provider_key(&admin, provider);
            assert_eq!(fakes.providers[&provider].asked_with(), [key.clone(), key]);
        }
        assert_eq!(synchronized(&page, Gpt), "Not synchronized yet");
        assert!(fakes.providers[&Gpt].asked_with().is_empty());

        // CAT-004: a form for the prices that the provider does not tell,
        // by what its models are priced by. It is a page of its own.
        let claude = model(&state, "claude-fake-1").await;
        let path = format!("/models/{}/prices", claude.id);
        let name = claude.display_name.as_str();
        let link = |slug, label, shown| to_form(claude.id, slug, label, name, shown);
        let form = format!(r#"<form method="post" action="{path}">"#);
        let unpriced = row(&page, "claude-fake-1");
        for link in [
            link("input", "Input", "Unpriced"),
            link("output", "Output", "Unpriced"),
            link("cache_read", "Cache read", "Not set"),
        ] {
            assert_eq!(count(unpriced, &link), 1, "{link}: {unpriced}");
        }
        assert!(!row(&page, "grok-priced").contains("<a "), "{page}");
        // It opens with the token type of the price that led to it. One that
        // is not to be set is not taken from the address.
        for (asked, chosen) in [("output", 1), ("cache_write", 0), ("%3Cb%3E", 0)] {
            let to = format!("{path}?token_type={asked}");
            let (status, _, page) = get(&state, &to, token).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(count(&page, " selected"), chosen, "{page}");
            let output = r#"<option value="output" selected>Output</option>"#;
            assert_eq!(count(&page, output), chosen, "{page}");
        }
        let (status, _, page) = get(&state, &path, token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&page, &form), 1, "{page}");
        for option in [
            r#"<option value="input">Input</option>"#,
            r#"<option value="output">Output</option>"#,
            r#"<option value="cache_read">Cache read</option>"#,
        ] {
            assert_eq!(count(&page, option), 1, "{page}");
        }
        assert!(!page.contains("cache_write"), "{page}");
        // Grok tells every price of its model: none is set here. Nor is one
        // of a model that the catalog does not hold.
        let grok = model(&state, "grok-priced").await;
        let of_grok = format!("/models/{}/prices", grok.id);
        for path in [of_grok.as_str(), "/models/0/prices"] {
            let (status, headers, _) = get(&state, path, token).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(location(&headers), "/models", "{path}");
        }
        let (status, _, body) = get(&state, "/models/claude/prices", token).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, "");

        let input = [("token_type", "input"), ("usd_per_million", "3")];
        let (status, headers, body) = post(&state, &path, token, &input).await;
        assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
        assert_eq!(location(&headers), "/models?done=priced");
        let (_, _, page) = get(&state, location(&headers), token).await;
        assert!(
            page.contains(
                r#"<p class="notice" role="status">The price is set. It is in force from now.</p>"#
            ),
            "{page}"
        );
        let priced = row(&page, "claude-fake-1");
        assert!(priced.contains(">$3.00<"), "{priced}");
        // CAT-005: unpriced until its output has a price too.
        assert_eq!(count(priced, ">Unpriced<"), 1, "{priced}");
        let output = [("token_type", "output"), ("usd_per_million", "15.5")];
        let (status, _, _) = post(&state, &path, token, &output).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (_, _, page) = get(&state, "/models", token).await;
        let priced = row(&page, "claude-fake-1");
        let (of_input, of_output) = (priced.find(">$3.00<"), priced.find(">$15.50<"));
        assert!(of_input.unwrap() < of_output.unwrap(), "{priced}");
        assert!(!priced.contains("Unpriced"), "{priced}");
        // It can be set again.
        let again = link("input", "Input", "$3.00");
        assert_eq!(count(priced, &again), 1, "{priced}");

        // What is refused says why, and sets nothing.
        let unprocessable = StatusCode::UNPROCESSABLE_ENTITY;
        for (path, fields, expected, reason) in [
            (
                path.as_str(),
                [("token_type", "input"), ("usd_per_million", "three")],
                unprocessable,
                "Enter the price in US dollars for one million tokens",
            ),
            (
                path.as_str(),
                [("token_type", "cache_write"), ("usd_per_million", "1")],
                unprocessable,
                "A Claude model has no price for that kind of token.",
            ),
            (
                path.as_str(),
                [("token_type", "input"), ("usd_per_million", "3.0")],
                StatusCode::CONFLICT,
                "That is the price already.",
            ),
            (
                of_grok.as_str(),
                [("token_type", "input"), ("usd_per_million", "1")],
                unprocessable,
                "Grok tells this price itself.",
            ),
            (
                "/models/0/prices",
                [("token_type", "input"), ("usd_per_million", "1")],
                StatusCode::NOT_FOUND,
                "This model is not in the catalog.",
            ),
        ] {
            let (status, _, page) = post(&state, path, token, &fields).await;
            assert_eq!(status, expected, "{reason}");
            assert_eq!(count(&page, r#"<p class="error" role="alert">"#), 1);
            assert!(page.contains(reason), "{reason}: {page}");
            assert!(page.contains(" No price was set.</p>"), "{page}");
            // What was typed is not on the page.
            assert!(!page.contains("three"), "{page}");
        }
        // The form comes back with the token type that was chosen in it.
        let wrong = [("token_type", "output"), ("usd_per_million", "three")];
        let (_, _, page) = post(&state, &path, token, &wrong).await;
        assert_eq!(count(&page, &form), 1, "{page}");
        let chosen = r#"<option value="output" selected>Output</option>"#;
        assert_eq!(count(&page, chosen), 1, "{page}");
        // A form without its fields, and an address that names no model.
        let (status, _, page) = post(&state, &path, token, &[]).await;
        assert_eq!(status, unprocessable);
        assert!(page.contains("Enter the price in US dollars"), "{page}");
        let (status, _, body) = post(&state, "/models/claude/prices", token, &input).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, "");
        let prices = model_price::Entity::find().count(&state.db).await.unwrap();
        assert_eq!(prices, 5);

        // CAT-006: a provider that fails is told with its reason, and the
        // others are synchronized all the same.
        fakes.providers[&Claude].answer(Answer::Unreachable);
        fakes.providers[&Gemini].answer(Answer::Rejected);
        let (status, _, page) = post(&state, "/models/synchronize", token, &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains(
                r#"<p class="error" role="alert">The catalog is not synchronized with Claude and Gemini. What it holds of them is as it was. The reason is below.</p>"#
            ),
            "{page}"
        );
        let page = testutil::unlabelled(&page);
        let claude = attempt(&page, Claude);
        assert!(claude.contains(r#"<span class="state invalid">Failed</span>"#));
        assert!(claude.contains(">Claude did not answer in time.</td>"));
        // Its models are as they were, and so are their prices.
        assert!(row(&page, "claude-fake-1").contains(">$3.00<"));
        let gemini = attempt(&page, Gemini);
        assert!(
            gemini.contains(
                ">Gemini did not accept the key that an Administrator holds for it. The key is \
                 marked invalid. Its holder replaces it on the API keys page.</td>"
            ),
            "{gemini}"
        );
        let grok = attempt(&page, Grok);
        assert!(grok.contains(r#"<span class="state valid">Succeeded</span>"#));
        assert_eq!(fakes.providers[&Grok].asked_with().len(), 3);
        // KEY-009: the key that Gemini refused is invalid now, so Gemini is
        // one more provider that no Administrator holds a valid key for.
        let both = "Gemini and GPT are not synchronized: no Administrator holds a valid key for \
                    them.";
        assert!(page.contains(both), "{page}");

        // ADM-003: each action is in the audit trail.
        assert_eq!(
            audited(&state, &admin).await,
            [
                "catalog_synchronized",
                "catalog_synchronized",
                "model_price_set",
                "model_price_set",
                "catalog_synchronized",
            ]
        );
    }
}
