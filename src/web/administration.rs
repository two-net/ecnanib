//! The Administration screen (ADM-001 to ADM-003): what an Administrator
//! does, from one place.
//!
//! - **Administration** (`/administration`) has each function of ADM-001,
//!   with how it stands: the halt of new positions, the latest accounts, the
//!   prompt versions, and the catalog with its prices. What takes a page of
//!   its own has the link to it. Beside them is the audit trail of what
//!   Administrators did (ADM-003), a page at a time. Below them it shows
//!   service health, with what the service has measured of its own
//!   pace (PRF-001, PRF-002, PRF-004), how much of a month it was available
//!   (REL-004) and how many agents run of those it carries (PRF-005).
//! - **Accounts** (`/administration/accounts`) lists the accounts, a page
//!   at a time: all of them, the suspended ones, or those of an address. An
//!   Administrator suspends an account there and reactivates it.
//!
//! Every address here is an Administrator's: a User is refused at each, and
//! a visitor is sent to sign in.
//!
//! These are the only pages that take the identifier of an account from an
//! address, because here an Administrator acts on the accounts of others.
//! What they are shown of one is the line of [`suspension::Listed`]: nothing
//! of a credential, and of its agents how many there are (ADM-002). Service
//! health names no user and no agent.
//!
//! The rules are in [`suspension`] and [`health`].

use std::collections::HashMap;

use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ColumnTrait, DbErr, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
};
use serde::Deserialize;

use super::{
    decisions::identifier,
    minute,
    models::TOKEN_TYPES,
    page, prompts,
    risk::{self, HaltView, halt_view},
    session::{Account, Administrator, CurrentUser},
};
use crate::{
    AppState,
    accounts::{
        LONGEST_EMAIL,
        suspension::{self, Counts, Error, LONGEST_REASON, Listed, Refusal},
    },
    audit, catalog,
    db::entity::{
        audit_event, catalog_sync, credential::Service, prompt_version, provider_model, user,
    },
    decisions,
    exchange::MarketType,
    health::{
        self, Standing,
        availability::{self, Before, Month},
    },
    notifications::PAGE,
    orders::outage::Down,
    provider::{ProviderId, Role},
    risk::halt::LONGEST_REASON as LONGEST_HALT_REASON,
    web,
};

const ADMINISTRATION: &str = "/administration";
const ACCOUNTS: &str = "/administration/accounts";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(ADMINISTRATION, get(administration_page))
        .route(ACCOUNTS, get(accounts_page))
        .route("/administration/accounts/{id}/suspend", post(suspend))
        .route("/administration/accounts/{id}/reactivate", post(reactivate))
}

/// "1 account", "5 accounts".
fn counted(count: u64, what: &str) -> String {
    match count {
        1 => format!("1 {what}"),
        count => format!("{count} {what}s"),
    }
}

/// A length of time in words, in two units at most: "5 s", "1 min 30 s",
/// "15 min", "2 h 5 min", "3 d 4 h".
fn span(length: TimeDelta) -> String {
    const UNITS: [(i64, &str); 4] = [(86_400, "d"), (3_600, "h"), (60, "min"), (1, "s")];
    let seconds = length.num_seconds().max(0);
    let Some(first) = UNITS.iter().position(|(size, _)| seconds >= *size) else {
        return "0 s".to_owned();
    };
    let (size, unit) = UNITS[first];
    let mut words = format!("{} {unit}", seconds / size);
    if let Some((smaller, unit)) = UNITS.get(first + 1) {
        let rest = seconds % size / smaller;
        if rest > 0 {
            words.push_str(&format!(" {rest} {unit}"));
        }
    }
    words
}

/// A time to the minute, and how long before `now` it was.
fn when(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    format!("{}, {} ago", minute(at), span(now - at))
}

// Administration: the functions of ADM-001, and service health.

#[derive(Template)]
#[template(path = "administration.html")]
struct AdministrationPage<'a> {
    account: Option<Account<'a>>,
    notice: Option<String>,
    /// The halt of new positions in force.
    halt: Option<HaltView>,
    longest_reason: usize,
    /// How the other functions of ADM-001 stand, each in a line.
    stands: Stands,
    /// The accounts that registered last.
    users: Vec<Line>,
    trail: Trail,
    roles: [Role; 4],
    prompts: Vec<prompts::Row>,
    health: HealthView,
}

struct Stands {
    accounts: String,
    prompts: String,
    models: String,
}

/// What Administrators did (ADM-003), a page of it.
struct Trail {
    events: Vec<Event>,
    /// Whether the page holds the latest.
    latest: bool,
    /// The address of the page of older ones, if there are any.
    older: Option<String>,
}

struct Event {
    id: i64,
    at: String,
    did: String,
    by: String,
}

/// Service health, as the page shows it.
struct HealthView {
    /// When it was read.
    at: String,
    database: String,
    /// How the streams of market data stand that open pages follow.
    streams: String,
    markets: Vec<MarketView>,
    providers: Vec<ProviderView>,
    jobs: Vec<JobView>,
    /// What the service has measured of its own pace since it started
    /// (PRF-001, PRF-002, PRF-004).
    performance: Vec<PaceView>,
    /// How available the service was in this month and in the month before
    /// (REL-004).
    availability: Vec<PaceView>,
    /// The counts over all users: what is counted, how many, and what of
    /// them is worth a note.
    activity: Vec<(&'static str, String, Option<String>)>,
    /// What the page tells of the service itself.
    itself: Vec<(&'static str, String)>,
}

/// A word that tells how something stands, with the class that colors it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Told {
    class: &'static str,
    word: &'static str,
}

const fn told(class: &'static str, word: &'static str) -> Told {
    Told { class, word }
}

struct MarketView {
    name: String,
    state: Told,
    /// What else is known of it.
    detail: Option<String>,
    /// How much of the request limit of the minute is used.
    requests: String,
    /// That requests are held back, and until when.
    held: Option<Held>,
    /// When it was last asked whether it is open.
    asked: String,
}

struct Held {
    told: Told,
    until: String,
}

struct ProviderView {
    name: Service,
    /// Whether an Administrator holds a valid key to read its catalog with.
    keyed: bool,
    last: Option<Attempt>,
    /// When the catalog was last brought in line with the provider.
    succeeded: Option<String>,
}

/// The last synchronization of a provider: when, how it ended, and why it
/// failed.
struct Attempt {
    at: String,
    ended: Told,
    reason: Option<String>,
}

struct JobView {
    name: &'static str,
    does: &'static str,
    every: String,
    last: String,
    state: Told,
    /// When a pass last failed, if one has since the service started.
    failed: Option<String>,
}

/// Something that the service measures of its own pace, beside what is
/// wanted of it.
struct PaceView {
    name: &'static str,
    wanted: String,
    state: Told,
    measured: String,
}

/// A short time in words: in milliseconds below a second, "88 ms", and to
/// a tenth of a second from there on, "1.2 s".
fn briefly(length: TimeDelta) -> String {
    let milliseconds = length.num_milliseconds().max(0);
    if milliseconds < 1_000 {
        return format!("{milliseconds} ms");
    }
    format!("{}.{} s", milliseconds / 1_000, milliseconds % 1_000 / 100)
}

/// What the service has measured of its own pace, as the page shows it.
fn performance(measured: &health::Measured) -> Vec<PaceView> {
    let nothing = || told("waiting", "Nothing yet");
    let health::Measured {
        starts,
        ends,
        pages,
    } = measured;

    let within = decisions::START_WITHIN.num_seconds();
    let started = PaceView {
        name: "Decision cycles start",
        wanted: format!("Within {within} s of the candle close."),
        state: match (starts.cycles, starts.late) {
            (0, _) => nothing(),
            (_, 0) => told("ok", "In time"),
            _ => told("late", "Late"),
        },
        measured: match starts.slowest {
            Some(slowest) if starts.cycles > 0 => format!(
                "{} started, {} later than that. The slowest started {} after its close.",
                starts.cycles,
                starts.late,
                briefly(slowest)
            ),
            _ => "No cycle has started.".to_owned(),
        },
    };

    let mut told_of_ends = format!(
        "{} ended, {} of them as hold because the deadline passed.",
        ends.cycles, ends.by_deadline
    );
    if let Some(latest) = ends.latest {
        told_of_ends.push_str(&format!(
            " The latest record was written {} after its deadline.",
            briefly(latest)
        ));
    }
    let ended = PaceView {
        name: "Decision cycles end",
        wanted: "Within the deadline of the timeframe.".to_owned(),
        state: match (ends.cycles, ends.by_deadline) {
            (0, _) => nothing(),
            (_, 0) => told("ok", "In time"),
            _ => told("late", "Deadline missed"),
        },
        measured: match ends.cycles {
            0 => "No cycle has ended.".to_owned(),
            _ => told_of_ends,
        },
    };

    let limit = web::ANSWER_WITHIN;
    let answered = PaceView {
        name: "Pages answer",
        wanted: format!("95 in 100 within {} s.", limit.as_secs()),
        state: match pages.percentile_95 {
            None => nothing(),
            Some(took) if took <= limit => told("ok", "In time"),
            Some(_) => told("late", "Slow"),
        },
        measured: match (pages.percentile_95, pages.slowest) {
            (Some(most), Some(slowest)) => format!(
                "95 in 100 of the last {} within {} ms, the slowest in {} ms. {} of {} since the \
                 start took longer than {} s.",
                pages.latest,
                most.as_millis(),
                slowest.as_millis(),
                pages.slow,
                pages.answers,
                limit.as_secs()
            ),
            _ => "No page has been asked for.".to_owned(),
        },
    };
    vec![started, ended, answered]
}

/// A share in hundredths of a percent, as a percentage with no more digits
/// than it needs: "100%", "99.5%", "99.93%".
fn percent(share: u32) -> String {
    match (share / 100, share % 100) {
        (whole, 0) => format!("{whole}%"),
        (whole, part) if part % 10 == 0 => format!("{whole}.{}%", part / 10),
        (whole, part) => format!("{whole}.{part:02}%"),
    }
}

/// How available the service was in this month so far and in the month
/// before, as the page shows it, beside what is wanted of it (REL-004).
fn availability(months: &[Option<Month>; 2]) -> Vec<PaceView> {
    let nothing = || told("waiting", "Nothing yet");
    let view = |(name, month): (&'static str, &Option<Month>)| {
        let wanted = format!(
            "Available {} of the time, announced maintenance aside.",
            percent(availability::WANTED)
        );
        let Some(month) = month else {
            return PaceView {
                name,
                wanted,
                state: nothing(),
                measured: "Nothing was measured: the service had not run yet.".to_owned(),
            };
        };
        let (from, until) = (minute(month.from), minute(month.until));
        let mut measured = match month.share() {
            Some(share) => format!("{} available from {from} to {until}.", percent(share)),
            None => format!("From {from} to {until} all was announced maintenance."),
        };
        if month.down <= TimeDelta::zero() {
            measured.push_str(" Never down.");
        } else if month.announced <= TimeDelta::zero() {
            measured.push_str(&format!(" Down for {}.", span(month.down)));
        } else {
            measured.push_str(&format!(
                " Down for {}, of which {} while new positions were halted.",
                span(month.down),
                span(month.announced)
            ));
        }
        PaceView {
            name,
            wanted,
            state: match month.kept() {
                None => nothing(),
                Some(true) => told("ok", "Kept"),
                Some(false) => told("late", "Below"),
            },
            measured,
        }
    };
    let names = ["This month", "The month before"];
    names.into_iter().zip(months).map(view).collect()
}

/// How the run before this one ended, in a line (REL-004).
fn run_before(before: Option<&Before>) -> String {
    let Some(before) = before else {
        return "None: this is the first run that the service recorded.".to_owned();
    };
    let (ended, down) = (minute(before.ended_at), span(before.down));
    if before.stopped {
        format!("Stopped at {ended}. The service was down for {down}.")
    } else {
        format!(
            "Broke off at about {ended}: the service was killed, or its host went down. The \
             service was down for {down}."
        )
    }
}

impl HealthView {
    fn of(report: &health::Report) -> Self {
        let now = report.at;
        let market = |market: &health::Market| {
            let standing = &market.standing;
            let (state, detail) = match standing.down {
                Some((Down::Maintenance, since)) => (
                    told("down", "Down"),
                    Some(format!("Under maintenance since {}.", minute(since))),
                ),
                Some((Down::Unreachable, since)) => (
                    told("down", "Down"),
                    Some(format!("Not reachable since {}.", minute(since))),
                ),
                None if standing.probed_at.is_none() => (told("waiting", "Not asked yet"), None),
                None if standing.failures > 0 => {
                    let unanswered = match standing.failures {
                        1 => "The last probe got no answer.".to_owned(),
                        failures => format!("The last {failures} probes got no answer."),
                    };
                    (told("ok", "Open"), Some(unanswered))
                }
                None => (told("ok", "Open"), None),
            };
            let requests = &market.requests;
            let held = match (requests.banned_until, requests.paused_until) {
                (Some(until), _) => Some((told("down", "Banned"), until)),
                (None, Some(until)) => Some((told("late", "Slowed down"), until)),
                (None, None) => None,
            };
            let held = held.map(|(told, until)| Held {
                told,
                until: minute(until),
            });
            MarketView {
                name: format!("Binance {}", market.market),
                state,
                detail,
                requests: format!("{} of {}", requests.used, requests.limit),
                held,
                asked: standing
                    .probed_at
                    .map_or_else(|| "Not yet".to_owned(), |at| when(at, now)),
            }
        };
        let provider = |provider: &health::Provider| {
            let last = provider.synchronized.last.as_ref().map(|last| {
                let ended = match last.outcome {
                    catalog_sync::Outcome::Succeeded => told("ok", "Succeeded"),
                    catalog_sync::Outcome::Failed => told("failed", "Failed"),
                };
                Attempt {
                    at: minute(last.finished_at),
                    ended,
                    reason: last.error.clone(),
                }
            });
            ProviderView {
                name: Service::from(provider.provider),
                keyed: provider.keyed,
                last,
                succeeded: provider.synchronized.succeeded_at.map(minute),
            }
        };
        let job = |job: &health::Background| JobView {
            name: job.job.name(),
            does: job.job.does(),
            every: span(job.every),
            last: match job.passes.last {
                Some((at, _)) => when(at, now),
                None => "Not yet".to_owned(),
            },
            state: match job.standing {
                Standing::NotYet => told("waiting", "Not yet"),
                Standing::Fine => told("ok", "OK"),
                Standing::Failed => told("failed", "Failed"),
                Standing::Late => told("late", "Late"),
            },
            failed: job.passes.failed_at.map(|at| when(at, now)),
        };

        let activity = &report.activity;
        let live = |live: u64| (live > 0).then(|| format!("{live} Live"));
        let cycles = &activity.cycles;
        let calls = &activity.calls;
        let suspended = activity.accounts.suspended;
        let counts = vec![
            (
                "Accounts",
                activity.accounts.accounts.to_string(),
                (suspended > 0).then(|| format!("{suspended} suspended")),
            ),
            (
                // PRF-005: beside how many the service carries.
                "Running agents",
                format!(
                    "{} of {}",
                    activity.agents_running, activity.agents_running_most
                ),
                live(activity.agents_running_live),
            ),
            (
                "Agents in Error",
                activity.agents_in_error.to_string(),
                None,
            ),
            (
                "Open positions",
                activity.positions_open.to_string(),
                live(activity.positions_open_live),
            ),
            (
                "Decision cycles, last 24 h",
                (cycles.completed + cycles.skipped + cycles.failed + cycles.running).to_string(),
                Some(format!(
                    "{} completed, {} skipped, {} failed, {} running",
                    cycles.completed, cycles.skipped, cycles.failed, cycles.running
                )),
            ),
            (
                "AI calls, last 24 h",
                (calls.succeeded + calls.invalid_output + calls.timed_out + calls.failed)
                    .to_string(),
                Some(format!(
                    "{} succeeded, {} with invalid output, {} timed out, {} failed",
                    calls.succeeded, calls.invalid_output, calls.timed_out, calls.failed
                )),
            ),
        ];

        let itself = &report.itself;
        let schema = itself.migration.clone();
        let halted = match &itself.halt {
            Some(halt) => format!("Halted since {}", minute(halt.changed_at)),
            None => "Open".to_owned(),
        };
        // LEG-006: the operator opens it in the configuration file, once
        // the legal review is done.
        let live_mode = match itself.live_mode_open {
            true => "Open to users",
            false => "Closed to users. Only an Administrator trades with real funds.",
        };
        Self {
            at: minute(now),
            database: format!("Answered in {} ms.", report.database.as_millis()),
            streams: match report.streams {
                (0, _) => "No open page follows a market now.".to_owned(),
                (followed, 0) => {
                    format!(
                        "{} followed, none lost.",
                        counted(followed as u64, "stream")
                    )
                }
                (followed, lost) => format!(
                    "{} followed, {lost} lost. The service connects again by itself.",
                    counted(followed as u64, "stream")
                ),
            },
            markets: report.markets.iter().map(market).collect(),
            providers: report.providers.iter().map(provider).collect(),
            jobs: report.background.iter().map(job).collect(),
            performance: performance(&report.performance),
            availability: availability(&report.availability),
            activity: counts,
            itself: vec![
                ("Version", itself.version.to_owned()),
                ("Running since", when(itself.started_at, now)),
                ("The run before", run_before(itself.before.as_ref())),
                (
                    "Database schema",
                    schema.unwrap_or_else(|| "None".to_owned()),
                ),
                ("New positions", halted),
                ("Live mode", live_mode.to_owned()),
            ],
        }
    }
}

/// How the functions of ADM-001 stand, each in a line.
async fn stands(state: &AppState, report: &health::Report) -> Result<Stands, DbErr> {
    let db = &state.db;
    let Counts {
        accounts,
        suspended,
    } = report.activity.accounts;

    // A prompt is what one role is told on one market and timeframe. Its
    // first version is built in, and every later one was published.
    let prompts = prompt_version::Entity::find()
        .filter(prompt_version::Column::Version.eq(1))
        .count(db)
        .await?;
    let published = prompt_version::Entity::find().filter(prompt_version::Column::Version.gt(1));
    let versions = published.clone().count(db).await?;
    let last = published
        .order_by_desc(prompt_version::Column::CreatedAt)
        .one(db)
        .await?;
    let prompts = match last {
        Some(last) => format!(
            "{}, {} published. The last on {}.",
            counted(prompts, "prompt"),
            counted(versions, "version"),
            minute(last.created_at)
        ),
        None => format!(
            "{}, each as it is built in. No version has been published.",
            counted(prompts, "prompt")
        ),
    };

    let listed = provider_model::Entity::find()
        .filter(provider_model::Column::Status.ne(provider_model::Status::Removed))
        .all(db)
        .await?;
    let prices = catalog::prices_in_force(db, report.at).await?;
    let priced = |model: &&provider_model::Model| {
        let prices = prices.get(&model.id);
        prices.is_some_and(catalog::Prices::is_priced)
    };
    let unpriced = listed.len() - listed.iter().filter(priced).count();
    let models = format!(
        "{} listed, {} without a price.",
        counted(listed.len() as u64, "model"),
        unpriced
    );

    Ok(Stands {
        accounts: format!("{}, {suspended} suspended.", counted(accounts, "account")),
        prompts,
        models,
    })
}

/// How many accounts and how many events the page shows.
const SHOWN: u64 = 8;

/// The page of the audit trail before the event `before`, or its latest.
async fn trail(state: &AppState, before: Option<i64>) -> Result<Trail, DbErr> {
    let db = &state.db;
    // One more than the page holds tells whether another follows.
    let mut found = audit::administrative(db, before, SHOWN + 1).await?;
    let more = found.len() as u64 > SHOWN;
    found.truncate(SHOWN as usize);

    // What an event is about it names by its number.
    let named = |field: &str| {
        let events = found.iter();
        let numbers: Vec<i64> = events
            .filter_map(|(event, _)| number(event, field))
            .collect();
        numbers
    };
    let accounts: HashMap<i64, String> = user::Entity::find()
        .select_only()
        .columns([user::Column::Id, user::Column::Email])
        .filter(user::Column::Id.is_in(named("user")))
        .filter(user::Column::DeletedAt.is_null())
        .into_tuple::<(i64, String)>()
        .all(db)
        .await?
        .into_iter()
        .collect();
    let models: HashMap<i64, String> = provider_model::Entity::find()
        .select_only()
        .columns([
            provider_model::Column::Id,
            provider_model::Column::DisplayName,
        ])
        .filter(provider_model::Column::Id.is_in(named("model")))
        .into_tuple::<(i64, String)>()
        .all(db)
        .await?
        .into_iter()
        .collect();

    let older = found.last().filter(|_| more);
    Ok(Trail {
        latest: before.is_none(),
        older: older.map(|(last, _)| format!("{ADMINISTRATION}?before={}#audit", last.id)),
        events: found
            .iter()
            .map(|(event, actor)| Event {
                id: event.id,
                at: minute(event.occurred_at),
                did: did(event, &accounts, &models),
                by: actor
                    .clone()
                    .unwrap_or_else(|| "A deleted account".to_owned()),
            })
            .collect(),
    })
}

/// The number that the details of `event` hold as `field`.
fn number(event: &audit_event::Model, field: &str) -> Option<i64> {
    event.details.as_ref()?.get(field)?.as_i64()
}

/// What `event` tells of, in a sentence.
fn did(
    event: &audit_event::Model,
    accounts: &HashMap<i64, String>,
    models: &HashMap<i64, String>,
) -> String {
    let text = |field: &str| {
        let details = event.details.as_ref();
        details.and_then(|details| details.get(field)?.as_str())
    };
    let account = || {
        let named = number(event, "user").and_then(|id| accounts.get(&id));
        named.map_or("an account that is deleted since", String::as_str)
    };
    match event.action.as_str() {
        "account_suspended" => match number(event, "agents_paused") {
            Some(paused @ 1..) => format!(
                "Suspended {}, and paused {}.",
                account(),
                counted(paused.unsigned_abs(), "agent")
            ),
            _ => format!("Suspended {}.", account()),
        },
        "account_reactivated" => format!("Reactivated {}.", account()),
        "new_positions_halted" => "Halted new positions for the whole service.".to_owned(),
        "new_positions_resumed" => "Let agents open new positions again.".to_owned(),
        "prompt_version_published" => {
            let role = text("role").and_then(Role::named);
            let market = text("market_type").and_then(MarketType::named);
            let version = number(event, "version");
            match (role, market, text("timeframe"), version) {
                (Some(role), Some(market), Some(timeframe), Some(version)) => {
                    format!("Published version {version} of {role}, {market} {timeframe}.")
                }
                _ => "Published a version of a prompt.".to_owned(),
            }
        }
        "catalog_synchronized" => {
            let ended = |provider: ProviderId| {
                let word = match text(&provider.to_string())? {
                    "succeeded" => "succeeded",
                    "failed" => "failed",
                    _ => return None,
                };
                Some(format!("{} {word}", Service::from(provider)))
            };
            let ended: Vec<String> = ProviderId::ALL.into_iter().filter_map(ended).collect();
            match ended.as_slice() {
                [] => "Asked for the model catalog, but no Administrator holds a valid key of a \
                       provider."
                    .to_owned(),
                ended => format!("Synchronized the model catalog: {}.", ended.join(", ")),
            }
        }
        "model_price_set" => {
            let model = number(event, "model").and_then(|id| models.get(&id));
            let kinds = TOKEN_TYPES.into_iter();
            let kind = text("token_type").and_then(|slug| {
                let mut kinds = kinds;
                kinds.find(|(known, _)| *known == slug)
            });
            match (model, kind, text("usd_per_million")) {
                (Some(model), Some((_, kind)), Some(price)) => format!(
                    "Set a price of {model}: {}, ${price} for one million tokens.",
                    kind.to_lowercase()
                ),
                _ => "Set the price of a model.".to_owned(),
            }
        }
        "administrator_claimed" => "Took the Administrator role.".to_owned(),
        // No other action is read here: `audit::ADMINISTRATIVE`.
        _ => "Did something that this page does not know.".to_owned(),
    }
}

/// What the address of the page asks for.
#[derive(Deserialize)]
struct Turned {
    /// The event that the page of the audit trail starts before.
    before: Option<String>,
}

async fn administration_page(
    State(state): State<AppState>,
    Administrator(current): Administrator,
    Query(done): Query<risk::Done>,
    Query(turned): Query<Turned>,
) -> Response {
    let before = match turned.before.as_deref().map(identifier) {
        None => None,
        Some(Some(before)) => Some(before),
        Some(None) => return StatusCode::NOT_FOUND.into_response(),
    };
    let now = Utc::now();
    let read = async {
        let report = health::report(&state, now).await?;
        let stands = stands(&state, &report).await?;
        let halt = halt_view(&state, true).await?;
        let users = suspension::list(&state.db, false, "", None, SHOWN).await?;
        let trail = trail(&state, before).await?;
        let versions = crate::prompts::in_force_numbers(&state.db).await?;
        Ok::<_, DbErr>((report, stands, halt, users, trail, versions))
    };
    let (report, stands, halt, users, trail, versions) = match read.await {
        Ok(read) => read,
        Err(error) => {
            tracing::error!(%error, "reading how the service is doing");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let reader = current.user.id;
    let view = AdministrationPage {
        account: Some(current.account()),
        notice: done.notice(),
        halt,
        longest_reason: LONGEST_HALT_REASON,
        stands,
        users: users
            .iter()
            .map(|listed| Line::of(listed, reader, None, now))
            .collect(),
        trail,
        roles: Role::ALL,
        prompts: prompts::rows(&versions),
        health: HealthView::of(&report),
    };
    page(StatusCode::OK, &view)
}

// Accounts.

/// Which accounts a list holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Show {
    All,
    Suspended,
}

/// The list that an address names: which accounts, of which address, and
/// which page of them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct View {
    show: Show,
    /// What the address of an account holds. Empty: every account.
    address: String,
    /// The account that the page starts before. None: the latest.
    before: Option<i64>,
}

/// `text` as the value of a field in an address.
fn encoded(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(char::from(byte));
            }
            byte => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

impl View {
    /// What a form holds that leads back to the list.
    fn fields(&self) -> Vec<(&'static str, String)> {
        let show = match self.show {
            Show::All => None,
            Show::Suspended => Some(("show", "suspended".to_owned())),
        };
        let address = Some(("q", self.address.clone())).filter(|_| !self.address.is_empty());
        let before = self.before.map(|before| ("before", before.to_string()));
        show.into_iter().chain(address).chain(before).collect()
    }

    /// The address of the list, which also says `more`: words of this
    /// module, and numbers.
    fn address_with(&self, more: &[(&'static str, String)]) -> String {
        let mut address = ACCOUNTS.to_owned();
        let mut join = '?';
        for (name, value) in self.fields().iter().chain(more) {
            address.push_str(&format!("{join}{name}={}", encoded(value)));
            join = '&';
        }
        address
    }

    fn address(&self) -> String {
        self.address_with(&[])
    }
}

/// What the address of the list says, and a form that was sent from it.
#[derive(Deserialize)]
struct Asked {
    show: Option<String>,
    q: Option<String>,
    before: Option<String>,
    /// In the form that suspends an account.
    #[serde(default)]
    reason: String,
}

impl Asked {
    /// The list that is asked for. One that this module does not write
    /// names none.
    fn view(&self) -> Option<View> {
        let show = match self.show.as_deref() {
            None => Show::All,
            Some("suspended") => Show::Suspended,
            Some(_) => return None,
        };
        let before = match self.before.as_deref() {
            None => None,
            Some(before) => Some(identifier(before)?),
        };
        // An address is stored trimmed and in lower case, and none is
        // longer than this.
        let address = self.q.as_deref().unwrap_or_default().trim().to_lowercase();
        if address.len() > LONGEST_EMAIL {
            return None;
        }
        Some(View {
            show,
            address,
            before,
        })
    }
}

/// What an action that was carried out leaves in the address of the page it
/// returns to.
#[derive(Deserialize)]
struct Done {
    done: Option<String>,
    /// How many agents the suspension paused.
    paused: Option<String>,
}

impl Done {
    /// Only what is known is said: nothing of the address reaches the page
    /// but a number.
    fn notice(&self) -> Option<String> {
        match self.done.as_deref()? {
            "suspended" => {
                let paused = self.paused.as_deref().and_then(identifier).unwrap_or(0);
                let agents = match paused {
                    0 => "None of its agents ran.".to_owned(),
                    1 => "Its 1 running agent is paused.".to_owned(),
                    paused => format!("Its {paused} running agents are paused."),
                };
                Some(format!(
                    "The account is suspended: nobody signs in to it. {agents} Its open \
                     positions stay under their protective orders."
                ))
            }
            "reactivated" => Some(
                "The account is active again. Its agents stay paused until its holder resumes \
                 them."
                    .to_owned(),
            ),
            _ => None,
        }
    }
}

#[derive(Template)]
#[template(path = "administration_accounts.html")]
struct AccountsPage<'a> {
    account: Option<Account<'a>>,
    notice: Option<String>,
    error: Option<String>,
    tabs: [Tab; 2],
    /// Whether the list holds the suspended ones only.
    only_suspended: bool,
    /// What the address of an account is searched for.
    searched: String,
    /// The address of the list without the search.
    unsearched: String,
    /// How many accounts there are, in words.
    counts: String,
    lines: Vec<Line>,
    /// Whether the page holds the latest of its list.
    latest: bool,
    /// The address of the list from its start.
    first: String,
    /// The address of the page of older ones, if there are any.
    older: Option<String>,
    /// What a form says of the list, so that it leads back to this page.
    fields: Vec<(&'static str, String)>,
    longest_reason: usize,
    longest_address: usize,
}

/// One of the two lists, as the page offers it.
struct Tab {
    label: &'static str,
    address: String,
    current: bool,
}

/// An account as the list tells it (ADM-001, ADM-002).
struct Line {
    id: i64,
    email: String,
    role: &'static str,
    registered: String,
    /// The account of the Administrator who reads the page.
    own: bool,
    /// Since when it is suspended, and why.
    suspended: Option<(String, Option<String>)>,
    /// Until when it accepts no attempt (SEC-004), while that lasts.
    locked: Option<String>,
    agents: String,
    /// Whether the page offers to suspend it.
    may_suspend: bool,
    /// The reason as it was typed for this account, and refused.
    typed: Option<String>,
}

impl Line {
    fn of(
        listed: &Listed,
        reader: i64,
        refused: Option<&(i64, String)>,
        now: DateTime<Utc>,
    ) -> Self {
        let suspended = listed
            .suspended_at
            .map(|since| (minute(since), listed.suspension_reason.clone()));
        let agents = match (listed.agents, listed.running) {
            (0, _) => "None".to_owned(),
            (agents, 0) => agents.to_string(),
            (agents, running) => format!("{agents}, {running} running"),
        };
        let typed = refused.filter(|(id, _)| *id == listed.id);
        Self {
            id: listed.id,
            email: listed.email.clone(),
            role: match listed.role {
                user::Role::User => "User",
                user::Role::Administrator => "Administrator",
            },
            registered: minute(listed.created_at),
            own: listed.id == reader,
            may_suspend: suspended.is_none() && listed.role == user::Role::User,
            suspended,
            locked: listed.locked_until.filter(|until| *until > now).map(minute),
            agents,
            typed: typed.map(|(_, typed)| typed.clone()),
        }
    }
}

/// What the page of the list is given besides the list.
#[derive(Default)]
struct Said {
    status: Option<StatusCode>,
    notice: Option<String>,
    error: Option<String>,
    /// The account whose suspension was refused, and the reason as typed.
    refused: Option<(i64, String)>,
}

/// The page of the list `view`, for the Administrator `current`.
async fn accounts_view(
    state: &AppState,
    current: &CurrentUser,
    view: &View,
    said: Said,
) -> Response {
    let only_suspended = view.show == Show::Suspended;
    let read = async {
        // One more than a page holds tells whether another follows.
        let found = suspension::list(
            &state.db,
            only_suspended,
            &view.address,
            view.before,
            PAGE + 1,
        )
        .await?;
        let counts = suspension::counts(&state.db).await?;
        Ok::<_, DbErr>((found, counts))
    };
    let (mut found, counts) = match read.await {
        Ok(read) => read,
        Err(error) => {
            tracing::error!(%error, "reading the accounts");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let more = found.len() as u64 > PAGE;
    found.truncate(PAGE as usize);

    let now = Utc::now();
    let reader = current.user.id;
    let line = |listed: &Listed| Line::of(listed, reader, said.refused.as_ref(), now);
    let tab = |label, show| Tab {
        label,
        address: View {
            show,
            before: None,
            ..view.clone()
        }
        .address(),
        current: view.show == show,
    };
    let from_the_start = View {
        before: None,
        ..view.clone()
    };
    let older = found.last().filter(|_| more).map(|last| View {
        before: Some(last.id),
        ..view.clone()
    });
    let unsearched = View {
        address: String::new(),
        before: None,
        ..view.clone()
    };
    let page_view = AccountsPage {
        account: Some(current.account()),
        notice: said.notice,
        error: said.error,
        tabs: [tab("All", Show::All), tab("Suspended", Show::Suspended)],
        only_suspended,
        searched: view.address.clone(),
        unsearched: unsearched.address(),
        counts: format!(
            "{}, {} suspended.",
            counted(counts.accounts, "account"),
            counts.suspended
        ),
        lines: found.iter().map(line).collect(),
        latest: view.before.is_none(),
        first: from_the_start.address(),
        older: older.map(|older| older.address()),
        fields: view.fields(),
        longest_reason: LONGEST_REASON,
        longest_address: LONGEST_EMAIL,
    };
    page(said.status.unwrap_or(StatusCode::OK), &page_view)
}

async fn accounts_page(
    State(state): State<AppState>,
    Administrator(current): Administrator,
    Query(asked): Query<Asked>,
    Query(done): Query<Done>,
) -> Response {
    let Some(view) = asked.view() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let said = Said {
        notice: done.notice(),
        ..Said::default()
    };
    accounts_view(&state, &current, &view, said).await
}

/// How a suspension or a reactivation of the account `id` that was asked
/// for ended. One that was carried out leads back to the list with `done`.
async fn changed(
    state: &AppState,
    current: &CurrentUser,
    view: &View,
    id: i64,
    result: Result<Vec<(&'static str, String)>, Error>,
    typed: String,
) -> Response {
    match result {
        Ok(done) => Redirect::to(&view.address_with(&done)).into_response(),
        Err(Error::Refused(refusal)) => {
            let status = match refusal {
                Refusal::NoAccount => StatusCode::NOT_FOUND,
                Refusal::Administrator | Refusal::AlreadySuspended | Refusal::NotSuspended => {
                    StatusCode::CONFLICT
                }
                Refusal::TooLong | Refusal::NotText => StatusCode::UNPROCESSABLE_ENTITY,
            };
            let said = Said {
                status: Some(status),
                notice: None,
                error: Some(refusal.to_string()),
                refused: Some((id, typed)),
            };
            accounts_view(state, current, view, said).await
        }
        Err(error) => {
            tracing::error!(%error, "changing the suspension of an account");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The account that the address names, and the list that the form was sent
/// from.
fn addressed(id: &str, asked: &Asked) -> Result<(i64, View), StatusCode> {
    // An address that holds no number names no account.
    let id = identifier(id).ok_or(StatusCode::NOT_FOUND)?;
    let view = asked.view().ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    Ok((id, view))
}

/// ADM-001: suspends an account.
async fn suspend(
    State(state): State<AppState>,
    Administrator(current): Administrator,
    Path(id): Path<String>,
    Form(asked): Form<Asked>,
) -> Response {
    let (id, view) = match addressed(&id, &asked) {
        Ok(addressed) => addressed,
        Err(status) => return status.into_response(),
    };
    let suspended = suspension::suspend(&state, &current.user, id, &asked.reason, Utc::now());
    let done = suspended.await.map(|suspended| {
        vec![
            ("done", "suspended".to_owned()),
            ("paused", suspended.agents_paused.to_string()),
        ]
    });
    changed(&state, &current, &view, id, done, asked.reason).await
}

/// ADM-001: reactivates a suspended account.
async fn reactivate(
    State(state): State<AppState>,
    Administrator(current): Administrator,
    Path(id): Path<String>,
    Form(asked): Form<Asked>,
) -> Response {
    let (id, view) = match addressed(&id, &asked) {
        Ok(addressed) => addressed,
        Err(status) => return status.into_response(),
    };
    let reactivated = suspension::reactivate(&state, &current.user, id, Utc::now());
    let done = reactivated
        .await
        .map(|_| vec![("done", "reactivated".to_owned())]);
    changed(&state, &current, &view, id, done, String::new()).await
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use axum::http::{HeaderMap, header};
    use chrono::TimeZone;
    use sea_orm::{ActiveModelTrait, Set};
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        agents::{
            self, Action,
            tests::{PROVIDERS, catalog, form as agent_form, keys, service},
        },
        catalog::Synchronized,
        db::{
            entity::{agent, audit_event, halt},
            testing,
        },
        exchange::{MarketType, RequestStanding},
        health::{
            Activity, Background, Calls, Cycles, Ends, Itself, Job, Market, Measured, Pages,
            Passes, Provider, Starts,
        },
        orders::outage,
        provider::ProviderId,
        testutil,
    };

    const PASSWORD: &str = "correct horse battery";
    const SUSPEND: &str = r#"<form method="post" action="/administration/accounts/7/suspend">"#;
    const REACTIVATE: &str =
        r#"<form method="post" action="/administration/accounts/7/reactivate">"#;
    const LINK: &str = r#"<a href="/administration">Administration</a>"#;

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap()
    }

    /// So many seconds before [`now`].
    fn ago(seconds: i64) -> DateTime<Utc> {
        now() - TimeDelta::seconds(seconds)
    }

    fn administrator() -> Account<'static> {
        Account {
            administrator: true,
            ..testutil::account("grace@example.com")
        }
    }

    /// Only a fixed vocabulary of the address reaches the page.
    #[test]
    fn a_notice_says_only_what_is_known() {
        let notice = |done: Option<&str>, paused: Option<&str>| {
            let done = Done {
                done: done.map(str::to_owned),
                paused: paused.map(str::to_owned),
            };
            done.notice()
        };
        let suspended = "The account is suspended: nobody signs in to it.";
        let positions = "Its open positions stay under their protective orders.";
        assert_eq!(
            notice(Some("suspended"), Some("2")).unwrap(),
            format!("{suspended} Its 2 running agents are paused. {positions}")
        );
        assert_eq!(
            notice(Some("suspended"), Some("1")).unwrap(),
            format!("{suspended} Its 1 running agent is paused. {positions}")
        );
        // What is not a count is no count.
        for paused in [None, Some("0"), Some(""), Some("-1"), Some("<b>2</b>")] {
            assert_eq!(
                notice(Some("suspended"), paused).unwrap(),
                format!("{suspended} None of its agents ran. {positions}"),
                "{paused:?}"
            );
        }
        assert_eq!(
            notice(Some("reactivated"), Some("3")).unwrap(),
            "The account is active again. Its agents stay paused until its holder resumes them."
        );
        for done in [None, Some(""), Some("Suspended"), Some("<script>")] {
            assert_eq!(notice(done, Some("1")), None, "{done:?}");
        }
    }

    #[test]
    fn a_length_of_time_is_told_in_two_units() {
        for (seconds, words) in [
            (-5, "0 s"),
            (0, "0 s"),
            (5, "5 s"),
            (60, "1 min"),
            (90, "1 min 30 s"),
            (900, "15 min"),
            (3_600, "1 h"),
            (7_500, "2 h 5 min"),
            (86_400, "1 d"),
            (273_600 + 59, "3 d 4 h"),
        ] {
            assert_eq!(span(TimeDelta::seconds(seconds)), words);
        }
        assert_eq!(counted(1, "account"), "1 account");
        assert_eq!(counted(0, "account"), "0 accounts");
        assert_eq!(when(ago(8), now()), "2026-12-22 11:59 UTC, 8 s ago");
    }

    /// The list that an address names, and the address that leads back to
    /// it. What is searched for is written so that it stays one field.
    #[test]
    fn the_address_of_a_list_is_read_and_written() {
        let asked = |show: Option<&str>, q: Option<&str>, before: Option<&str>| {
            let asked = Asked {
                show: show.map(str::to_owned),
                q: q.map(str::to_owned),
                before: before.map(str::to_owned),
                reason: String::new(),
            };
            asked.view()
        };
        let all = asked(None, None, None).unwrap();
        assert_eq!((all.show, all.before), (Show::All, None));
        assert_eq!(all.address(), "/administration/accounts");
        assert_eq!(all.fields(), []);
        // An empty search is none.
        assert_eq!(asked(None, Some("  "), None).unwrap(), all);

        let searched = asked(
            Some("suspended"),
            Some(" Ada+b&c=d@Example.com "),
            Some("41"),
        );
        let searched = searched.unwrap();
        assert_eq!(searched.show, Show::Suspended);
        assert_eq!(searched.address, "ada+b&c=d@example.com");
        assert_eq!(searched.before, Some(41));
        assert_eq!(
            searched.address(),
            "/administration/accounts?show=suspended&q=ada%2Bb%26c%3Dd%40example.com&before=41"
        );
        let done = [("done", "suspended".to_owned()), ("paused", "2".to_owned())];
        assert_eq!(
            all.address_with(&done),
            "/administration/accounts?done=suspended&paused=2"
        );
        assert_eq!(encoded("a-b_c.d~e é%"), "a-b_c.d~e%20%C3%A9%25");

        // What this module does not write names no list.
        assert_eq!(asked(Some("all"), None, None), None);
        assert_eq!(asked(Some("Suspended"), None, None), None);
        assert_eq!(asked(None, None, Some("")), None);
        assert_eq!(asked(None, None, Some("-1")), None);
        assert_eq!(asked(None, None, Some("1 OR 1=1")), None);
        let longest = "a".repeat(LONGEST_EMAIL);
        assert!(asked(None, Some(&longest), None).is_some());
        assert_eq!(asked(None, Some(&format!("{longest}a")), None), None);
    }

    fn listed(id: i64, email: &str) -> Listed {
        Listed {
            id,
            email: email.to_owned(),
            role: user::Role::User,
            created_at: ago(86_400),
            locked_until: None,
            suspended_at: None,
            suspension_reason: None,
            agents: 0,
            running: 0,
        }
    }

    fn accounts(view: &View, found: &[Listed], more: bool, said: Said) -> String {
        let line = |listed: &Listed| Line::of(listed, 1, said.refused.as_ref(), now());
        let tab = |label, show| Tab {
            label,
            address: View {
                show,
                before: None,
                ..view.clone()
            }
            .address(),
            current: view.show == show,
        };
        let older = found.last().filter(|_| more).map(|last| View {
            before: Some(last.id),
            ..view.clone()
        });
        let page = AccountsPage {
            account: Some(administrator()),
            notice: said.notice.clone(),
            error: said.error.clone(),
            tabs: [tab("All", Show::All), tab("Suspended", Show::Suspended)],
            only_suspended: view.show == Show::Suspended,
            searched: view.address.clone(),
            unsearched: ACCOUNTS.to_owned(),
            counts: "3 accounts, 1 suspended.".to_owned(),
            lines: found.iter().map(line).collect(),
            latest: view.before.is_none(),
            first: ACCOUNTS.to_owned(),
            older: older.map(|older| older.address()),
            fields: view.fields(),
            longest_reason: LONGEST_REASON,
            longest_address: LONGEST_EMAIL,
        };
        testutil::unlabelled(&page.render().unwrap())
    }

    fn every_account() -> View {
        View {
            show: Show::All,
            address: String::new(),
            before: None,
        }
    }

    /// The part of `page` that is the line of the account `email`.
    fn row<'a>(page: &'a str, email: &str) -> &'a str {
        let start = page
            .find(&format!("<th scope=\"row\">{email}"))
            .unwrap_or_else(|| panic!("{email} is listed: {page}"));
        let end = page[start..].find("</tr>").expect("the line ends");
        &page[start..start + end]
    }

    /// The part of a page under the heading with `id`.
    fn section<'a>(page: &'a str, id: &str) -> &'a str {
        let labelled = format!(r#" aria-labelledby="{id}""#);
        let (_, rest) = page
            .split_once(&labelled)
            .unwrap_or_else(|| panic!("{id}: {page}"));
        rest.split_once("</section>").unwrap().0
    }

    /// ADM-001, ADM-002: the list tells of each account who it is, how it
    /// stands and how many agents it has, and offers what may be done with
    /// it: to suspend a User, to reactivate a suspended account, and nothing
    /// for an Administrator.
    #[test]
    fn the_list_offers_what_may_be_done_with_an_account() {
        let active = Listed {
            agents: 3,
            running: 1,
            ..listed(7, "ada@example.com")
        };
        let suspended = Listed {
            suspended_at: Some(ago(3_600)),
            suspension_reason: Some("Payment is <overdue>.".to_owned()),
            agents: 2,
            // A lock that still lasts is not told of a suspended account.
            locked_until: Some(now() + TimeDelta::minutes(5)),
            ..listed(8, "linus@example.com")
        };
        let locked = Listed {
            locked_until: Some(now() + TimeDelta::minutes(5)),
            ..listed(9, "<b>@example.com")
        };
        let unlocked = Listed {
            locked_until: Some(ago(60)),
            ..listed(10, "kay@example.com")
        };
        let own = Listed {
            role: user::Role::Administrator,
            ..listed(1, "grace@example.com")
        };
        let found = [active, suspended, locked, unlocked, own];
        let page = accounts(&every_account(), &found, false, Said::default());
        assert!(page.contains("<h1>Accounts</h1>"), "{page}");
        assert!(page.contains("3 accounts, 1 suspended."), "{page}");
        assert!(page.contains(LINK), "{page}");

        let ada = row(&page, "ada@example.com");
        assert!(ada.contains("<td>User</td>"), "{ada}");
        assert!(ada.contains("<td>2026-12-21 12:00 UTC</td>"), "{ada}");
        assert!(
            ada.contains(r#"<span class="state active">Active</span>"#),
            "{ada}"
        );
        assert!(ada.contains("<td>3, 1 running</td>"), "{ada}");
        assert_eq!((count(ada, SUSPEND), count(ada, REACTIVATE)), (1, 0));
        assert!(ada.contains("<details>"), "{ada}");
        assert!(ada.contains(r#"<label for="reason_7">"#), "{ada}");
        assert!(
            ada.contains(r#"name="reason" type="text" value="""#),
            "{ada}"
        );
        assert!(ada.contains(r#"maxlength="300""#), "{ada}");
        assert!(ada.contains("Suspend ada@example.com</button>"), "{ada}");

        let linus = row(&page, "linus@example.com");
        assert!(
            linus.contains(
                r#"<span class="state suspended">Suspended</span> since 2026-12-22 11:00 UTC"#
            ),
            "{linus}"
        );
        assert!(
            linus.contains("Reason: Payment is &#60;overdue&#62;."),
            "{linus}"
        );
        assert!(!linus.contains("Locked"), "{linus}");
        assert!(linus.contains("<td>2</td>"), "{linus}");
        let reactivate = r#"<form method="post" action="/administration/accounts/8/reactivate">"#;
        assert_eq!(count(linus, reactivate), 1, "{linus}");
        assert_eq!(count(linus, "/suspend"), 0, "{linus}");

        // An address is text, whatever it holds.
        let odd = row(&page, "&#60;b&#62;@example.com");
        assert!(
            odd.contains(r#"<span class="state locked">Locked</span> until 2026-12-22 12:05 UTC"#),
            "{odd}"
        );
        assert!(odd.contains("<td>None</td>"), "{odd}");
        assert_eq!(count(odd, "/accounts/9/suspend"), 1, "{odd}");
        // A lock that has ended is none.
        let kay = row(&page, "kay@example.com");
        assert!(kay.contains("Active"), "{kay}");

        // An Administrator, and the one who reads the page.
        let grace = row(&page, "grace@example.com");
        assert!(grace.contains("<small>You</small>"), "{grace}");
        assert!(grace.contains("<td>Administrator</td>"), "{grace}");
        assert_eq!(count(grace, "<form"), 0, "{grace}");
        assert_eq!(count(&page, "<small>You</small>"), 1, "{page}");

        // Nothing here is a credential or tells of an agent.
        for word in ["password", "api_key", "Scalper", "BTCUSDT"] {
            assert!(!page.contains(word), "{word}: {page}");
        }
        // The latest of the list, and no more follow.
        assert_eq!(count(&page, r#"<p class="pages">"#), 0, "{page}");
        assert_eq!(count(&page, r#"aria-current="page""#), 1, "{page}");
        assert!(
            page.contains(r#"<a href="/administration/accounts" aria-current="page">All</a>"#),
            "{page}"
        );
    }

    /// The forms of a list lead back to it, and a reason that was refused is
    /// given back in the form of its account.
    #[test]
    fn a_form_leads_back_to_its_list() {
        let view = View {
            show: Show::Suspended,
            address: "a&b\"@example".to_owned(),
            before: Some(41),
        };
        let suspended = Listed {
            suspended_at: Some(ago(60)),
            ..listed(7, "ada@example.com")
        };
        let page = accounts(&view, &[suspended], true, Said::default());
        let ada = row(&page, "ada@example.com");
        for field in [
            r#"<input type="hidden" name="show" value="suspended">"#,
            r#"<input type="hidden" name="q" value="a&#38;b&#34;@example">"#,
            r#"<input type="hidden" name="before" value="41">"#,
        ] {
            assert_eq!(count(ada, field), 1, "{field}: {ada}");
        }
        // The search keeps the list that it is of, and can be cleared.
        assert!(
            page.contains(r#"<input type="hidden" name="show" value="suspended">"#),
            "{page}"
        );
        assert!(
            page.contains(r#"name="q" type="search" value="a&#38;b&#34;@example""#),
            "{page}"
        );
        assert!(page.contains(r#"maxlength="254""#), "{page}");
        assert!(
            page.contains(r#"<a href="/administration/accounts">Clear</a>"#),
            "{page}"
        );
        // Both tabs keep the search, and neither the page.
        let tab = "/administration/accounts?show=suspended&#38;q=a%26b%22%40example";
        assert!(
            page.contains(&format!(
                r#"<a href="{tab}" aria-current="page">Suspended</a>"#
            )),
            "{page}"
        );
        assert!(
            page.contains(r#"<a href="/administration/accounts?q=a%26b%22%40example">All</a>"#),
            "{page}"
        );
        // An earlier page, with older ones to follow.
        assert!(
            page.contains(r#"<a href="/administration/accounts">Latest</a>"#),
            "{page}"
        );
        assert!(
            page.contains(&format!(r#"<a href="{tab}&#38;before=7">Older</a>"#)),
            "{page}"
        );

        // A reason that was refused, for one account of two.
        let found = [listed(7, "ada@example.com"), listed(8, "kay@example.com")];
        let said = Said {
            status: None,
            notice: None,
            error: Some(Refusal::TooLong.to_string()),
            refused: Some((7, "Too <long>".to_owned())),
        };
        let page = accounts(&every_account(), &found, false, said);
        assert!(page.contains(r#"role="alert""#), "{page}");
        let ada = row(&page, "ada@example.com");
        assert!(ada.contains("<details open>"), "{ada}");
        assert!(ada.contains(r#"value="Too &#60;long&#62;""#), "{ada}");
        let kay = row(&page, "kay@example.com");
        assert!(kay.contains("<details>"), "{kay}");
        assert!(kay.contains(r#"type="text" value="""#), "{kay}");

        // A list that holds nothing says which.
        let none = |view: &View| accounts(view, &[], false, Said::default());
        assert!(none(&every_account()).contains("There is no account."));
        let only_suspended = View {
            show: Show::Suspended,
            ..every_account()
        };
        assert!(none(&only_suspended).contains("No account is suspended."));
        let searched = View {
            address: "zed".to_owned(),
            ..only_suspended.clone()
        };
        assert!(
            none(&searched)
                .contains("No account that is suspended has an address that holds this.")
        );
        let earlier = View {
            before: Some(3),
            ..every_account()
        };
        assert!(none(&earlier).contains("There is no earlier account."));
    }

    /// A report of a service with trouble: Spot under maintenance, Futures
    /// banned, a provider whose synchronization failed, a job that is late.
    fn report() -> health::Report {
        let market = |market, standing, requests| Market {
            market,
            standing,
            requests,
        };
        let unused = RequestStanding {
            limit: 2400,
            used: 340,
            paused_until: None,
            banned_until: None,
        };
        let maintenance = outage::Standing {
            down: Some((Down::Maintenance, ago(600))),
            failures: 0,
            probed_at: Some(ago(8)),
        };
        let banned = RequestStanding {
            used: 2400,
            banned_until: Some(now() + TimeDelta::minutes(10)),
            ..unused
        };
        let unanswered = outage::Standing {
            down: None,
            failures: 2,
            probed_at: Some(ago(8)),
        };
        let provider = |provider, keyed, last: Option<(bool, &str)>| Provider {
            provider,
            keyed,
            synchronized: Synchronized {
                last: last.map(|(failed, error)| catalog_sync::Model {
                    id: 1,
                    provider,
                    outcome: if failed {
                        catalog_sync::Outcome::Failed
                    } else {
                        catalog_sync::Outcome::Succeeded
                    },
                    error: failed.then(|| error.to_owned()),
                    finished_at: ago(3_600),
                }),
                succeeded_at: last.filter(|(failed, _)| !failed).map(|_| ago(3_600)),
            },
        };
        let job = |job, last: Option<(i64, bool)>, standing| Background {
            job,
            every: TimeDelta::seconds(300),
            passes: Passes {
                last: last.map(|(seconds, failed)| (ago(seconds), failed)),
                failed_at: last.filter(|(_, failed)| *failed).map(|(at, _)| ago(at)),
            },
            standing,
        };
        let december = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
        health::Report {
            at: now(),
            database: Duration::from_millis(3),
            markets: [
                market(MarketType::Spot, maintenance, unused),
                market(MarketType::Futures, unanswered, banned),
            ],
            streams: (9, 2),
            providers: vec![
                provider(ProviderId::Claude, true, Some((false, ""))),
                provider(
                    ProviderId::Gpt,
                    true,
                    Some((true, "The key was <refused>.")),
                ),
                provider(ProviderId::Grok, false, None),
            ],
            background: vec![
                job(Job::Orders, Some((4, false)), Standing::Fine),
                job(Job::Reconciliation, Some((900, false)), Standing::Late),
                job(Job::Catalog, Some((3_600, true)), Standing::Failed),
                job(Job::Retention, None, Standing::NotYet),
            ],
            performance: Measured {
                starts: Starts {
                    cycles: 240,
                    late: 0,
                    slowest: Some(TimeDelta::milliseconds(1_260)),
                },
                ends: Ends {
                    cycles: 238,
                    by_deadline: 3,
                    latest: Some(TimeDelta::milliseconds(40)),
                },
                pages: Pages {
                    answers: 5_400,
                    slow: 2,
                    latest: 1_000,
                    percentile_95: Some(Duration::from_millis(180)),
                    slowest: Some(Duration::from_millis(1_450)),
                },
            },
            // December so far: down for 2 h 5 min, 1 h 30 min of it while
            // new positions were halted. November from the first run on:
            // down for 73 minutes of ten days, none of it announced.
            availability: [
                Some(Month {
                    from: december,
                    until: now(),
                    down: TimeDelta::minutes(125),
                    announced: TimeDelta::minutes(90),
                }),
                Some(Month {
                    from: december - TimeDelta::days(10),
                    until: december,
                    down: TimeDelta::minutes(73),
                    announced: TimeDelta::zero(),
                }),
            ],
            activity: Activity {
                accounts: Counts {
                    accounts: 12,
                    suspended: 1,
                },
                agents_running: 5,
                agents_running_most: 250,
                agents_running_live: 2,
                agents_in_error: 0,
                positions_open: 3,
                positions_open_live: 0,
                cycles: Cycles {
                    completed: 90,
                    skipped: 4,
                    failed: 2,
                    running: 1,
                },
                calls: Calls {
                    succeeded: 380,
                    invalid_output: 2,
                    timed_out: 1,
                    failed: 0,
                },
            },
            itself: Itself {
                version: "0.1.0",
                started_at: ago(90_000),
                before: Some(Before {
                    ended_at: ago(92_700),
                    stopped: false,
                    down: TimeDelta::minutes(45),
                }),
                migration: Some("m20261223_000013_administration".to_owned()),
                halt: Some(halt::Model {
                    id: 1,
                    halted: true,
                    actor_user_id: Some(1),
                    reason: Some("Binance is under maintenance.".to_owned()),
                    changed_at: ago(600),
                }),
                live_mode_open: true,
            },
        }
    }

    fn hub(report: &health::Report) -> String {
        let page = written(Some(administrator()), report).render().unwrap();
        testutil::unlabelled(&page)
    }

    /// The page of `account`, with one account of a user, one event of the
    /// audit trail, and the health that `report` tells of.
    fn written<'a>(
        account: Option<Account<'a>>,
        report: &health::Report,
    ) -> AdministrationPage<'a> {
        AdministrationPage {
            account,
            notice: None,
            halt: None,
            longest_reason: LONGEST_HALT_REASON,
            stands: Stands {
                accounts: "12 accounts, 1 suspended.".to_owned(),
                prompts: "32 prompts, each as it is built in.".to_owned(),
                models: "8 models listed, 1 without a price.".to_owned(),
            },
            users: vec![Line::of(&listed(7, "ada@example.com"), 1, None, now())],
            trail: Trail {
                events: vec![Event {
                    id: 4,
                    at: minute(ago(60)),
                    did: "Suspended <ada@example.com>.".to_owned(),
                    by: "grace@example.com".to_owned(),
                }],
                latest: true,
                older: Some("/administration?before=4#audit".to_owned()),
            },
            roles: Role::ALL,
            prompts: prompts::rows(&HashMap::new()),
            health: HealthView::of(report),
        }
    }

    /// ADM-003: the audit trail is told in sentences. What an event names
    /// that is no longer there is said to be gone, and nothing is made up
    /// for what an event does not hold.
    #[test]
    fn an_event_of_the_audit_trail_is_told_in_a_sentence() {
        let accounts = HashMap::from([(7, "ada@example.com".to_owned())]);
        let models = HashMap::from([(3, "Opus".to_owned())]);
        let said = |action: &str, details: Option<Value>| {
            let event = audit_event::Model {
                id: 1,
                actor_user_id: Some(1),
                action: action.to_owned(),
                details,
                occurred_at: now(),
            };
            did(&event, &accounts, &models)
        };
        let suspended = json!({ "user": 7, "agents_paused": 2 });
        let first = ProviderId::ALL[0];
        let synchronized = json!({ first.to_string(): "failed" });
        let priced = json!({
            "model": 3, "token_type": TOKEN_TYPES[0].0, "usd_per_million": "2.5",
        });
        let published = json!({
            "role": "risk_reviewer", "market_type": "futures", "timeframe": "1H", "version": 4,
        });
        for (action, details, told) in [
            (
                "account_suspended",
                Some(suspended),
                "Suspended ada@example.com, and paused 2 agents.".to_owned(),
            ),
            (
                "account_suspended",
                Some(json!({ "user": 7, "agents_paused": 0 })),
                "Suspended ada@example.com.".to_owned(),
            ),
            (
                "account_reactivated",
                Some(json!({ "user": 8 })),
                "Reactivated an account that is deleted since.".to_owned(),
            ),
            (
                "new_positions_halted",
                None,
                "Halted new positions for the whole service.".to_owned(),
            ),
            (
                "new_positions_resumed",
                None,
                "Let agents open new positions again.".to_owned(),
            ),
            (
                "prompt_version_published",
                Some(published),
                "Published version 4 of Risk Reviewer, Futures 1H.".to_owned(),
            ),
            (
                "prompt_version_published",
                Some(json!({ "role": "nobody" })),
                "Published a version of a prompt.".to_owned(),
            ),
            (
                "catalog_synchronized",
                Some(synchronized),
                format!(
                    "Synchronized the model catalog: {} failed.",
                    Service::from(first)
                ),
            ),
            (
                "catalog_synchronized",
                Some(json!({})),
                "Asked for the model catalog, but no Administrator holds a valid key of a \
                 provider."
                    .to_owned(),
            ),
            (
                "model_price_set",
                Some(priced),
                format!(
                    "Set a price of Opus: {}, $2.5 for one million tokens.",
                    TOKEN_TYPES[0].1.to_lowercase()
                ),
            ),
            (
                "model_price_set",
                Some(json!({ "model": 9 })),
                "Set the price of a model.".to_owned(),
            ),
            (
                "administrator_claimed",
                None,
                "Took the Administrator role.".to_owned(),
            ),
        ] {
            assert_eq!(said(action, details), told);
        }
        // Every action that is read here has its own sentence.
        for action in audit::ADMINISTRATIVE {
            let told = said(action, None);
            assert!(!told.contains("does not know"), "{action}: {told}");
        }
    }

    /// PRF-001, PRF-002, PRF-004: service health tells what the service has
    /// measured of its own pace, beside what is wanted of it.
    #[test]
    fn the_page_shows_what_the_service_measured_of_its_pace() {
        let page = hub(&report());
        let starts = row(&page, "Decision cycles start");
        assert!(
            starts.contains("<small>Within 5 s of the candle close.</small>"),
            "{starts}"
        );
        assert!(
            starts.contains(r#"<span class="state ok">In time</span>"#),
            "{starts}"
        );
        assert!(
            starts.contains(
                "240 started, 0 later than that. The slowest started 1.2 s after its close."
            ),
            "{starts}"
        );
        let ends = row(&page, "Decision cycles end");
        assert!(
            ends.contains(r#"<span class="state late">Deadline missed</span>"#),
            "{ends}"
        );
        assert!(
            ends.contains(
                "238 ended, 3 of them as hold because the deadline passed. The latest record \
                 was written 40 ms after its deadline."
            ),
            "{ends}"
        );
        let pages = row(&page, "Pages answer");
        assert!(
            pages.contains("<small>95 in 100 within 1 s.</small>"),
            "{pages}"
        );
        assert!(
            pages.contains(r#"<span class="state ok">In time</span>"#),
            "{pages}"
        );
        assert!(
            pages.contains(
                "95 in 100 of the last 1000 within 180 ms, the slowest in 1450 ms. 2 of 5400 \
                 since the start took longer than 1 s."
            ),
            "{pages}"
        );

        // Late starts, and slow pages.
        let mut slow = report();
        slow.performance.starts.late = 7;
        slow.performance.starts.slowest = Some(TimeDelta::milliseconds(8_950));
        slow.performance.ends.by_deadline = 0;
        slow.performance.ends.latest = None;
        slow.performance.pages.percentile_95 = Some(Duration::from_millis(1_001));
        let page = hub(&slow);
        let starts = row(&page, "Decision cycles start");
        assert!(
            starts.contains(r#"<span class="state late">Late</span>"#),
            "{starts}"
        );
        assert!(
            starts.contains("7 later than that. The slowest started 8.9 s after its close."),
            "{starts}"
        );
        let ends = row(&page, "Decision cycles end");
        assert!(
            ends.contains(r#"<span class="state ok">In time</span>"#),
            "{ends}"
        );
        assert!(
            ends.contains("238 ended, 0 of them as hold because the deadline passed.</td>"),
            "{ends}"
        );
        let pages = row(&page, "Pages answer");
        assert!(
            pages.contains(r#"<span class="state late">Slow</span>"#),
            "{pages}"
        );

        // A service that has just started has measured nothing.
        let mut fresh = report();
        fresh.performance = Measured::default();
        let page = hub(&fresh);
        for (name, measured) in [
            ("Decision cycles start", "No cycle has started."),
            ("Decision cycles end", "No cycle has ended."),
            ("Pages answer", "No page has been asked for."),
        ] {
            let pace = row(&page, name);
            assert!(
                pace.contains(r#"<span class="state waiting">Nothing yet</span>"#),
                "{pace}"
            );
            assert!(pace.contains(measured), "{pace}");
        }
    }

    /// REL-004: service health shows how much of this month and of the month
    /// before the service was available, beside what is wanted of it.
    #[test]
    fn the_page_shows_how_available_the_service_was() {
        let wanted = "<small>Available 99.5% of the time, announced maintenance aside.</small>";
        let page = hub(&report());
        // 35 minutes down, unannounced, of 21 days and a half less the 90
        // minutes that were announced.
        let this = row(&page, "This month");
        assert!(this.contains(wanted), "{this}");
        assert!(
            this.contains(r#"<span class="state ok">Kept</span>"#),
            "{this}"
        );
        assert!(
            this.contains(
                "99.88% available from 2026-12-01 00:00 UTC to 2026-12-22 12:00 UTC. Down for \
                 2 h 5 min, of which 1 h 30 min while new positions were halted."
            ),
            "{this}"
        );
        // 73 minutes of ten days are a minute more than is wanted.
        let last = row(&page, "The month before");
        assert!(last.contains(wanted), "{last}");
        assert!(
            last.contains(r#"<span class="state late">Below</span>"#),
            "{last}"
        );
        assert!(
            last.contains(
                "99.49% available from 2026-11-21 00:00 UTC to 2026-12-01 00:00 UTC. Down for \
                 1 h 13 min.</td>"
            ),
            "{last}"
        );

        // A service that was never down, in its first month.
        let mut young = report();
        let [this, last] = &mut young.availability;
        if let Some(this) = this {
            this.down = TimeDelta::zero();
            this.announced = TimeDelta::zero();
        }
        *last = None;
        young.itself.before = None;
        let page = hub(&young);
        let this = row(&page, "This month");
        assert!(
            this.contains(
                "100% available from 2026-12-01 00:00 UTC to 2026-12-22 12:00 UTC. Never \
                 down.</td>"
            ),
            "{this}"
        );
        let last = row(&page, "The month before");
        assert!(
            last.contains(r#"<span class="state waiting">Nothing yet</span>"#),
            "{last}"
        );
        assert!(
            last.contains("Nothing was measured: the service had not run yet."),
            "{last}"
        );
        assert!(
            page.contains(
                "<dt>The run before</dt>\n          <dd>None: this is the first run that the \
                 service recorded.</dd>"
            ),
            "{page}"
        );

        // Down throughout, and all of it announced.
        let mut closed = report();
        if let Some(this) = &mut closed.availability[0] {
            this.down = this.until - this.from;
            this.announced = this.down;
        }
        let page = hub(&closed);
        let this = row(&page, "This month");
        assert!(
            this.contains(r#"<span class="state waiting">Nothing yet</span>"#),
            "{this}"
        );
        assert!(
            this.contains(
                "From 2026-12-01 00:00 UTC to 2026-12-22 12:00 UTC all was announced \
                 maintenance. Down for 21 d 12 h, of which 21 d 12 h while new positions were \
                 halted."
            ),
            "{this}"
        );

        for (share, told) in [
            (10_000, "100%"),
            (9_950, "99.5%"),
            (9_949, "99.49%"),
            (9_905, "99.05%"),
            (9_900, "99%"),
            (5, "0.05%"),
            (0, "0%"),
        ] {
            assert_eq!(percent(share), told);
        }
    }

    /// ADM-001: service health tells of the external systems, of the
    /// background work, of the activity of all users, and of the service
    /// itself.
    #[test]
    fn the_page_shows_service_health() {
        let page = hub(&report());
        assert!(page.contains("<h1>Administration</h1>"), "{page}");
        assert!(
            page.contains(
                r#"<a class="end" href="/administration/accounts">View all accounts</a>"#
            ),
            "{page}"
        );
        assert!(page.contains("12 accounts, 1 suspended."), "{page}");
        assert!(
            page.contains("As it was at 2026-12-22 12:00 UTC."),
            "{page}"
        );
        for part in [
            "external",
            "background",
            "performance",
            "availability",
            "activity",
            "service",
        ] {
            assert_eq!(count(&page, &format!(r#"<h2 id="{part}">"#)), 1, "{part}");
            // UI-002: each is kept current for itself.
            assert_eq!(count(&page, &format!(r#" data-live="{part}">"#)), 1);
        }
        assert!(
            page.contains("<dt>Database</dt>\n          <dd>Answered in 3 ms.</dd>"),
            "{page}"
        );

        // EXC-012, EXC-009: each market, and its request limit.
        let spot = row(&page, "Binance Spot");
        assert!(
            spot.contains(
                r#"<span class="state down">Down</span> Under maintenance since 2026-12-22 11:50 UTC."#
            ),
            "{spot}"
        );
        assert!(
            spot.contains(r#"<td class="number">340 of 2400</td>"#),
            "{spot}"
        );
        assert!(
            spot.contains("<td>2026-12-22 11:59 UTC, 8 s ago</td>"),
            "{spot}"
        );
        let futures = row(&page, "Binance Futures");
        assert!(
            futures
                .contains(r#"<span class="state ok">Open</span> The last 2 probes got no answer."#),
            "{futures}"
        );
        assert!(
            futures.contains(
                r#"2400 of 2400<br><span class="state down">Banned</span> until 2026-12-22 12:10 UTC"#
            ),
            "{futures}"
        );

        // CAT-006: each provider, and its last synchronization.
        let claude = row(&page, "Claude");
        assert!(claude.contains("<td>Held</td>"), "{claude}");
        assert!(
            claude.contains(r#"<span class="state ok">Succeeded</span></td>"#),
            "{claude}"
        );
        assert!(claude.ends_with("<td>2026-12-22 11:00 UTC</td>\n              "));
        let gpt = row(&page, "GPT");
        assert!(
            gpt.contains(
                r#"<span class="state failed">Failed</span> The key was &#60;refused&#62;.</td>"#
            ),
            "{gpt}"
        );
        assert!(gpt.contains("<td>Never</td>"), "{gpt}");
        let grok = row(&page, "Grok");
        assert!(
            grok.contains(r#"<span class="state waiting">None held</span>"#),
            "{grok}"
        );
        assert!(grok.contains("<td>Not yet</td>"), "{grok}");

        // Each job: how often, its last pass, and how it stands.
        let orders = row(&page, "Order following");
        assert!(orders.contains("<td>5 min</td>"), "{orders}");
        assert!(
            orders.contains("<td>2026-12-22 11:59 UTC, 4 s ago</td>"),
            "{orders}"
        );
        assert!(
            orders.contains(r#"<span class="state ok">OK</span>"#),
            "{orders}"
        );
        assert!(orders.contains("<td>None</td>"), "{orders}");
        let reconciliation = row(&page, "Reconciliation");
        assert!(
            reconciliation.contains(r#"<span class="state late">Late</span>"#),
            "{reconciliation}"
        );
        let catalog = row(&page, "Catalog synchronization");
        assert!(
            catalog.contains(r#"<span class="state failed">Failed</span>"#),
            "{catalog}"
        );
        assert!(
            catalog.contains("<td>2026-12-22 11:00 UTC, 1 h ago</td>\n              "),
            "{catalog}"
        );
        let retention = row(&page, "Retention");
        assert!(retention.contains("<td>Not yet</td>"), "{retention}");
        assert!(
            retention.contains(r#"<span class="state waiting">Not yet</span>"#),
            "{retention}"
        );

        // Counts over all users.
        for (label, value) in [
            ("Accounts", "12 <small>1 suspended</small>"),
            ("Running agents", "5 of 250 <small>2 Live</small>"),
            ("Agents in Error", "0"),
            ("Open positions", "3"),
            (
                "Decision cycles, last 24 h",
                "97 <small>90 completed, 4 skipped, 2 failed, 1 running</small>",
            ),
            (
                "AI calls, last 24 h",
                "383 <small>380 succeeded, 2 with invalid output, 1 timed out, 0 failed</small>",
            ),
            ("Version", "0.1.0"),
            ("Running since", "2026-12-21 11:00 UTC, 1 d 1 h ago"),
            (
                "The run before",
                "Broke off at about 2026-12-21 10:15 UTC: the service was killed, or its host \
                 went down. The service was down for 45 min.",
            ),
            ("Database schema", "m20261223_000013_administration"),
            ("New positions", "Halted since 2026-12-22 11:50 UTC"),
            // LEG-006.
            ("Live mode", "Open to users"),
        ] {
            let told = format!("<dt>{label}</dt>\n          <dd>{value}</dd>");
            assert!(page.contains(&told), "{label}: {page}");
        }
        // Who halted, and why, is on the Risk page.
        assert!(!page.contains("Binance is under maintenance."), "{page}");

        // A service without trouble.
        let mut calm = report();
        calm.markets[0].standing = outage::Standing::default();
        calm.markets[1].standing.failures = 1;
        calm.markets[1].requests.banned_until = None;
        calm.markets[1].requests.paused_until = Some(now() + TimeDelta::seconds(30));
        calm.itself.halt = None;
        calm.itself.migration = None;
        calm.itself.live_mode_open = false;
        calm.itself.before = Some(Before {
            ended_at: ago(90_060),
            stopped: true,
            down: TimeDelta::seconds(60),
        });
        let page = hub(&calm);
        assert!(
            page.contains(
                "<dd>Stopped at 2026-12-21 10:59 UTC. The service was down for 1 min.</dd>"
            ),
            "{page}"
        );
        // LEG-006: until the operator opens it.
        assert!(
            page.contains(
                "<dt>Live mode</dt>\n          <dd>Closed to users. Only an Administrator \
                 trades with real funds.</dd>"
            ),
            "{page}"
        );
        let spot = row(&page, "Binance Spot");
        assert!(
            spot.contains(r#"<span class="state waiting">Not asked yet</span></td>"#),
            "{spot}"
        );
        assert!(spot.contains("<td>Not yet</td>"), "{spot}");
        let futures = row(&page, "Binance Futures");
        assert!(
            futures.contains("The last probe got no answer."),
            "{futures}"
        );
        assert!(
            futures.contains(
                r#"<span class="state late">Slowed down</span> until 2026-12-22 12:00 UTC"#
            ),
            "{futures}"
        );
        assert!(page.contains("<dd>Open</dd>"), "{page}");
        assert!(page.contains("<dd>None</dd>"), "{page}");
    }

    /// ADM-001: the header leads an Administrator to the screen, and nobody
    /// else.
    #[test]
    fn the_header_leads_an_administrator_to_the_screen() {
        let page =
            |account: Option<Account<'static>>| written(account, &report()).render().unwrap();
        assert_eq!(count(&page(Some(administrator())), LINK), 1);
        assert_eq!(
            count(&page(Some(testutil::account("ada@example.com"))), LINK),
            0
        );
        assert_eq!(count(&page(None), LINK), 0);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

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
        (testutil::session_token(&headers).unwrap(), user)
    }

    async fn reload(state: &AppState, id: i64) -> user::Model {
        let user = user::Entity::find_by_id(id).one(&state.db).await.unwrap();
        user.expect("the account exists")
    }

    /// What the audit trail holds of accounts that were suspended or
    /// reactivated, and of agents that were paused: the action and its
    /// actor.
    async fn audited(state: &AppState) -> Vec<(String, Option<i64>)> {
        let of_these = ["account_suspended", "account_reactivated", "agent_paused"];
        audit_event::Entity::find()
            .filter(audit_event::Column::Action.is_in(of_these))
            .order_by_asc(audit_event::Column::Id)
            .all(&state.db)
            .await
            .unwrap()
            .into_iter()
            .map(|event| (event.action, event.actor_user_id))
            .collect()
    }

    /// ADM-001: the Administration screen is an Administrator's. A visitor
    /// is sent to sign in, and a User is refused at every address of it and
    /// is not led there.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_screen_is_an_administrators() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (admin_token, grace) = signed_up(&state, "admin@example.com", true).await;
        let (token, ada) = signed_up(&state, "ada@example.com", false).await;
        let token = Some(token.as_str());
        // An account that an Administrator could suspend, and one that an
        // Administrator could reactivate.
        let (_, kay) = signed_up(&state, "kay@example.com", false).await;
        let (_, linus) = signed_up(&state, "linus@example.com", false).await;
        let suspended = suspension::suspend(&state, &grace, linus.id, "", Utc::now());
        let linus = suspended.await.unwrap().account;
        let events = audited(&state).await;
        let suspend = format!("/administration/accounts/{}/suspend", kay.id);
        let reactivate = format!("/administration/accounts/{}/reactivate", linus.id);

        for path in ["/administration", ACCOUNTS] {
            let (status, headers, _) = get(&state, path, None).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in", "{path}");
            let (status, _, body) = get(&state, path, token).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
            assert_eq!(body, "", "{path}");
        }
        for path in [&suspend, &reactivate] {
            let (status, ..) = post(&state, path, None, &[]).await;
            assert_ne!(status, StatusCode::OK, "{path}");
            let (status, _, body) = post(&state, path, token, &[("reason", "Mine.")]).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
            assert_eq!(body, "", "{path}");
        }
        assert_eq!(reload(&state, kay.id).await, kay);
        assert_eq!(reload(&state, linus.id).await, linus);
        assert!(linus.suspended_at.is_some());
        assert_eq!(reload(&state, ada.id).await, ada);
        assert_eq!(audited(&state).await, events);
        // Both are what an Administrator does.
        let admin = Some(admin_token.as_str());
        let (status, ..) = post(&state, &suspend, admin, &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let (status, ..) = post(&state, &reactivate, admin, &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);

        // The header leads an Administrator there, and not a User.
        let (_, _, page) = get(&state, "/agents", token).await;
        assert_eq!(count(&page, LINK), 0, "{page}");
        let (_, _, page) = get(&state, "/agents", Some(&admin_token)).await;
        assert_eq!(count(&page, LINK), 1, "{page}");
    }

    /// ADM-001: the screen names every function of ADM-001, tells how each
    /// stands and where it is done, and shows service health.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_screen_holds_the_functions_of_an_administrator() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        crate::prompts::apply_builtin(&state.db, Utc::now())
            .await
            .unwrap();
        let (token, _grace) = signed_up(&state, "admin@example.com", true).await;
        let token = Some(token.as_str());
        signed_up(&state, "ada@example.com", false).await;
        catalog(&state.db).await;
        let asked = fakes.asked();

        let (status, headers, page) = get(&state, "/administration", token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(count(&page, LINK), 1, "{page}");
        for (part, stands, link) in [
            (
                "users",
                "2 accounts, 0 suspended.",
                r#"<a class="end" href="/administration/accounts">View all accounts</a>"#,
            ),
            (
                "prompts",
                "each as it is built in. No version has been published.",
                r#"<a class="end" href="/prompts">Manage prompts</a>"#,
            ),
            (
                "catalog",
                "4 models listed, 4 without a price.",
                r#"<a class="end" href="/models">Manage models</a>"#,
            ),
            (
                "halt",
                "Agents open new positions.",
                r#"<form method="post" action="/risk/halt?from=administration">"#,
            ),
            (
                "audit",
                "No administrative action is recorded yet.",
                "What Administrators did.",
            ),
        ] {
            let function = section(&page, part);
            assert!(function.contains(stands), "{part}: {function}");
            assert!(function.contains(link), "{part}: {function}");
        }
        // The prompt sets are here to open, and the catalog to synchronize.
        assert_eq!(count(section(&page, "prompts"), " data-dialog>"), 32);
        let synchronize = r#"<form method="post" action="/models/synchronize">"#;
        assert_eq!(count(section(&page, "catalog"), synchronize), 1);
        for part in [
            "external",
            "background",
            "performance",
            "availability",
            "activity",
            "service",
        ] {
            assert_eq!(count(&page, &format!(r#"<h2 id="{part}">"#)), 1, "{part}");
        }
        assert!(
            page.contains("<dt>Accounts</dt>\n          <dd>2</dd>"),
            "{page}"
        );
        assert!(
            page.contains("<dd>m20261230_000023_take_profit_experience</dd>"),
            "{page}"
        );
        assert!(page.contains("<dt>New positions</dt>\n          <dd>Open</dd>"));
        for provider in ["Claude", "Gemini", "GPT", "Grok"] {
            assert!(row(&page, provider).contains("Not yet"), "{provider}");
        }
        for job in Job::ALL {
            assert!(row(&page, job.name()).contains("Not yet"), "{}", job.name());
        }
        // Reading it asked nothing of Binance, and of no provider.
        assert_eq!(fakes.asked(), asked);

        // What an Administrator does here shows here: the form leads back,
        // the halt is told with who and why, and the trail holds it (ADM-003).
        let halt = "/risk/halt?from=administration";
        let (status, headers, _) =
            post(&state, halt, token, &[("reason", "Upkeep <tonight>")]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let back = headers[header::LOCATION].to_str().unwrap().to_owned();
        assert!(back.starts_with("/administration?done="), "{back}");
        let (_, _, page) = get(&state, &back, token).await;
        assert!(page.contains(r#"<p class="notice" role="status">"#));
        let halted = section(&page, "halt");
        assert!(
            halted.contains("<strong>New positions are halted</strong>"),
            "{halted}"
        );
        assert!(halted.contains("by admin@example.com"), "{halted}");
        assert!(
            halted.contains("Reason: Upkeep &#60;tonight&#62;"),
            "{halted}"
        );
        assert!(!halted.contains("/risk/halt?"), "{halted}");
        assert!(page.contains("<dd>Halted since "), "{page}");
        let resume = "/risk/resume?from=administration";
        let form = format!(r#"<form method="post" action="{resume}">"#);
        assert_eq!(count(halted, &form), 1, "{halted}");
        let (status, headers, _) = post(&state, resume, token, &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let back = headers[header::LOCATION].to_str().unwrap().to_owned();
        assert!(back.starts_with("/administration?done="), "{back}");
        let (_, _, page) = get(&state, &back, token).await;
        assert!(
            section(&page, "halt").contains("Agents open new positions."),
            "{page}"
        );
        let trail = section(&page, "audit");
        assert_eq!(count(trail, "<li data-key="), 2, "{trail}");
        assert_eq!(
            count(trail, r#"<span class="why">admin@example.com"#),
            2,
            "{trail}"
        );
        // From elsewhere they lead back to the Risk page, as they did.
        let (_, headers, _) = post(&state, "/risk/halt", token, &[]).await;
        let back = headers[header::LOCATION].to_str().unwrap();
        assert!(back.starts_with("/risk?done="), "{back}");
    }

    /// ADM-001 to ADM-003: an Administrator suspends an account at the page
    /// and reactivates it. The account's holder is signed out and told why
    /// at sign-in, its agent is paused by the service, and both actions are
    /// in the audit trail.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_administrator_suspends_and_reactivates_at_the_page() {
        let _turn = testing::TURN.lock().await;
        let (state, fakes) = service().await;
        let (token, grace) = signed_up(&state, "admin@example.com", true).await;
        let token = Some(token.as_str());
        let (ada_token, ada) = signed_up(&state, "ada@example.com", false).await;
        // Ada has an agent that runs on paper.
        let team = catalog(&state.db).await;
        keys(&state, &ada, &PROVIDERS).await;
        let submitted = agent_form(&state, &team);
        let agent = agents::create(&state, &ada, &submitted, Utc::now())
            .await
            .unwrap();
        agents::act(&state, &ada, agent.id, Action::Start, Utc::now())
            .await
            .unwrap();
        let asked = fakes.asked();
        let suspend = format!("/administration/accounts/{}/suspend", ada.id);
        let reactivate = format!("/administration/accounts/{}/reactivate", ada.id);

        let (status, _, page) = get(&state, ACCOUNTS, token).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("2 accounts, 0 suspended."), "{page}");
        let line = row(&page, "ada@example.com");
        assert!(
            line.contains(r#"<td data-label="Agents">1, 1 running</td>"#),
            "{line}"
        );
        assert_eq!(count(line, &suspend), 1, "{line}");
        assert_eq!(count(row(&page, "admin@example.com"), "<form"), 0);
        // Nothing of the agent or of a key is on the page: neither a key
        // nor how it is shown masked, which both begin like this.
        for word in [agent.name.as_str(), agent.pair.as_str(), "sk-t", "••"] {
            assert!(!page.contains(word), "{word}: {page}");
        }

        // What is refused, and changes nothing: a reason that is too long,
        // an Administrator's account, an account that there is none of, and
        // an address or a list that names none.
        let long = "x".repeat(LONGEST_REASON + 1);
        let (status, _, page) = post(&state, &suspend, token, &[("reason", &long)]).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            page.contains("The reason is too long: 300 characters at most."),
            "{page}"
        );
        let line = row(&page, "ada@example.com");
        assert!(line.contains("<details open>"), "{line}");
        assert!(line.contains(&format!(r#"value="{long}""#)), "{line}");
        let own = format!("/administration/accounts/{}/suspend", grace.id);
        let (status, _, page) = post(&state, &own, token, &[]).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(
            page.contains("The account of an Administrator is not suspended."),
            "{page}"
        );
        let unknown = format!("/administration/accounts/{}/suspend", ada.id + 100);
        let (status, _, page) = post(&state, &unknown, token, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(page.contains("There is no such account."), "{page}");
        let (status, _, page) = post(&state, &reactivate, token, &[]).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("The account is not suspended."), "{page}");
        let (status, ..) = post(&state, "/administration/accounts/ada/suspend", token, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, ..) = post(&state, &suspend, token, &[("show", "everything")]).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, ..) = get(&state, "/administration/accounts?show=everything", token).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, ..) = get(&state, "/administration/accounts?before=x", token).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(reload(&state, ada.id).await, ada);
        assert_eq!(reload(&state, grace.id).await, grace);
        assert_eq!(audited(&state).await, []);
        assert_eq!(fakes.asked(), asked);
        let (status, ..) = get(&state, "/agents", Some(&ada_token)).await;
        assert_eq!(status, StatusCode::OK);
        // Her Dashboard reads what her pair is traded in.
        let asked = fakes.asked();

        // Suspended, from the list of a search, which the answer leads
        // back to.
        let fields = [("reason", " Payment is\noverdue. "), ("q", "ADA")];
        let (status, headers, _) = post(&state, &suspend, token, &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let back = "/administration/accounts?q=ada&done=suspended&paused=1";
        assert_eq!(headers[header::LOCATION], back);
        let (status, _, page) = get(&state, back, token).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            page.contains(
                "The account is suspended: nobody signs in to it. Its 1 running agent is paused."
            ),
            "{page}"
        );
        assert!(page.contains("2 accounts, 1 suspended."), "{page}");
        assert!(!page.contains("admin@example.com</th>"), "{page}");
        let line = row(&page, "ada@example.com");
        assert!(
            line.contains(r#"<span class="state suspended">Suspended</span> since "#),
            "{line}"
        );
        assert!(line.contains("Reason: Payment is overdue."), "{line}");
        assert!(line.contains(r#"<td data-label="Agents">1</td>"#), "{line}");
        assert_eq!((count(line, &reactivate), count(line, &suspend)), (1, 0));
        assert!(
            line.contains(r#"<input type="hidden" name="q" value="ada">"#),
            "{line}"
        );
        let stored = reload(&state, ada.id).await;
        assert!(stored.suspended_at.is_some());
        assert_eq!(
            stored.suspension_reason.as_deref(),
            Some("Payment is overdue.")
        );
        // ADM-002, ADM-003: the service paused the agent, and the
        // Administrator suspended the account. Binance was asked nothing.
        let paused = agent::Entity::find_by_id(agent.id)
            .one(&state.db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(paused.state, agent::State::Paused);
        let recorded = [
            ("agent_paused".to_owned(), None),
            ("account_suspended".to_owned(), Some(grace.id)),
        ];
        assert_eq!(audited(&state).await, recorded);
        assert_eq!(fakes.asked(), asked);
        // The list of the suspended ones holds it, and the other does too.
        let suspended_only = "/administration/accounts?show=suspended";
        let (_, _, page) = get(&state, suspended_only, token).await;
        assert!(page.contains("ada@example.com</th>"), "{page}");
        assert!(!page.contains("admin@example.com</th>"), "{page}");
        let (status, _, page) = post(&state, &suspend, token, &[]).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(page.contains("The account is suspended already."), "{page}");

        // The holder is signed out, and is told why by the sign-in page,
        // once the password is right.
        let (status, headers, _) = get(&state, "/agents", Some(&ada_token)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        assert_eq!(headers[header::LOCATION], "/sign-in");
        let fields = [("email", "ada@example.com"), ("password", PASSWORD)];
        let (status, headers, page) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(testutil::session_token(&headers).is_none());
        assert!(
            page.contains("This account is suspended. Reason: Payment is overdue."),
            "{page}"
        );
        let fields = [("email", "ada@example.com"), ("password", "wrong horse")];
        let (status, _, page) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(!page.contains("suspended"), "{page}");
        assert!(!page.contains("overdue"), "{page}");

        // Reactivated, from the list of the suspended ones.
        let fields = [("show", "suspended")];
        let (status, headers, _) = post(&state, &reactivate, token, &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let back = "/administration/accounts?show=suspended&done=reactivated";
        assert_eq!(headers[header::LOCATION], back);
        let (_, _, page) = get(&state, back, token).await;
        assert!(page.contains("The account is active again."), "{page}");
        assert!(page.contains("No account is suspended."), "{page}");
        let stored = reload(&state, ada.id).await;
        assert_eq!(
            (stored.suspended_at, &stored.suspension_reason),
            (None, &None)
        );
        let recorded = [
            ("agent_paused".to_owned(), None),
            ("account_suspended".to_owned(), Some(grace.id)),
            ("account_reactivated".to_owned(), Some(grace.id)),
        ];
        assert_eq!(audited(&state).await, recorded);

        // The holder signs in again, finds the agent paused and why, and
        // resumes it.
        let (status, ..) = get(&state, "/agents", Some(&ada_token)).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let fields = [("email", "ada@example.com"), ("password", PASSWORD)];
        let (status, headers, _) = post(&state, "/sign-in", None, &fields).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let ada_token = testutil::session_token(&headers).unwrap();
        let ada_token = Some(ada_token.as_str());
        let history = format!("/agents/{}?tab=settings", agent.id);
        let (_, _, page) = get(&state, &history, ada_token).await;
        assert!(
            page.contains("Paused: your account was suspended. It runs again when you resume it"),
            "{page}"
        );
        let (_, _, page) = get(&state, "/notifications", ada_token).await;
        assert!(
            page.contains("is paused: your account was suspended."),
            "{page}"
        );
        let resume = format!("/agents/{}/resume", agent.id);
        let (status, ..) = post(&state, &resume, ada_token, &[]).await;
        assert_eq!(status, StatusCode::SEE_OTHER);
        let running = agent::Entity::find_by_id(agent.id)
            .one(&state.db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(running.state, agent::State::Running);
    }

    /// ADM-001: the accounts are listed a page at a time, the newest first.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_accounts_are_listed_by_page() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (token, _grace) = signed_up(&state, "admin@example.com", true).await;
        let token = Some(token.as_str());
        let mut last = None;
        for number in 1..=PAGE + 1 {
            let name = format!("user-{number:02}");
            last = Some(testing::account(&state.db, &name, now()).await);
        }
        let newest = last.expect("accounts were stored");
        // One of them was deleted since.
        let gone = testing::account(&state.db, "gone", now()).await;
        let mut deleted: user::ActiveModel = gone.into();
        deleted.email = Set("deleted-99".to_owned());
        deleted.deleted_at = Set(Some(now()));
        deleted.update(&state.db).await.unwrap();

        let (_, _, page) = get(&state, ACCOUNTS, token).await;
        assert!(page.contains("52 accounts, 0 suspended."), "{page}");
        assert_eq!(count(&page, "<th scope=\"row\">"), PAGE as usize, "{page}");
        assert!(page.contains("user-51@example.com</th>"), "{page}");
        assert!(page.contains("user-02@example.com</th>"), "{page}");
        assert!(!page.contains("user-01@example.com</th>"), "{page}");
        assert!(!page.contains("deleted-99"), "{page}");
        assert!(!page.contains(">Latest</a>"), "{page}");
        let oldest_shown = newest.id - (PAGE as i64 - 1);
        let older = format!("/administration/accounts?before={oldest_shown}");
        assert!(
            page.contains(&format!(r#"<a href="{older}">Older</a>"#)),
            "{page}"
        );

        let (status, _, page) = get(&state, &older, token).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count(&page, "<th scope=\"row\">"), 2, "{page}");
        assert!(page.contains("user-01@example.com</th>"), "{page}");
        assert!(page.contains("admin@example.com <small>You</small></th>"));
        assert!(
            page.contains(r#"<a href="/administration/accounts">Latest</a>"#),
            "{page}"
        );
        assert!(!page.contains(">Older</a>"), "{page}");

        // By what the address holds.
        let (_, _, page) = get(&state, "/administration/accounts?q=USER-1", token).await;
        assert_eq!(count(&page, "<th scope=\"row\">"), 10, "{page}");
        assert!(page.contains(r#"type="search" value="user-1""#), "{page}");
        let (_, _, page) = get(&state, "/administration/accounts?q=nobody", token).await;
        assert!(
            page.contains("No account has an address that holds this."),
            "{page}"
        );
    }
}
