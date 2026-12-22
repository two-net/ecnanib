//! The provider experience pages (DXP-003 to DXP-006, DXP-008): how the
//! models that decide for a user's agents have done in their roles.
//!
//! - **Provider experience**, for every signed-in user: the report across
//!   all of their agents.
//! - **The experience of an agent**, for its owner: the same report of one
//!   agent. Another user's agent does not exist here (ACC-004), for an
//!   Administrator either (ADM-002).
//!
//! A report is of Paper or of Live, and never of both (DXP-008): the two
//! are tabs, told apart by word, color and shape (UI-004). The address
//! narrows it by role, market type, timeframe, pair and period (DXP-005).
//! An address that names a mode, a role, a market type, a timeframe, a pair
//! or a period that there is none of does not exist.
//!
//! Every rate is shown with the sample that it is taken from, and marked as
//! not yet reliable below `experience.min_sample` (DXP-006).
//!
//! The rules are in [`experience`].

use std::{fmt::Write as _, num::NonZeroU32};

use askama::Template;
use axum::{
    Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{DbErr, prelude::Decimal, sea_query::prelude::rust_decimal::RoundingStrategy};
use serde::Deserialize;

use super::{
    agents::owned,
    decisions::{identifier, seconds},
    page,
    session::CurrentUser,
};
use crate::{
    AppState,
    agents::settings::written,
    db::entity::{agent::Mode, credential::Service},
    exchange::MarketType,
    experience::{
        self,
        report::{self, Calibration, Cost, Filter, Line, Rate},
    },
    provider::Role,
    scheduler::Timeframe,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/experience", get(experience_page))
        .route("/agents/{id}/experience", get(agent_experience_page))
}

/// The periods that a report can be narrowed to, in days.
const PERIODS: [u32; 3] = [7, 30, 90];

/// What the address of a report asks for. What the form left open is empty.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Asked {
    mode: String,
    role: String,
    market: String,
    timeframe: String,
    pair: String,
    period: String,
}

/// What a report counts, as its address chose it. All of them where it
/// chose none.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Chosen {
    mode: Option<Mode>,
    role: Option<Role>,
    market: Option<MarketType>,
    timeframe: Option<Timeframe>,
    pair: Option<String>,
    /// The cycles that decided in the last so many days.
    days: Option<u32>,
}

impl Chosen {
    /// What `asked` chose. None where a field names nothing: such a page
    /// does not exist.
    fn of(asked: &Asked) -> Option<Self> {
        fn chosen<T>(text: &str, named: impl Fn(&str) -> Option<T>) -> Option<Option<T>> {
            match text {
                "" => Some(None),
                text => named(text).map(Some),
            }
        }
        let mode = |text: &str| {
            [Mode::Paper, Mode::Live]
                .into_iter()
                .find(|mode| mode.slug() == text)
        };
        // A pair as the exchange writes it. Whether there is experience of
        // it is for the page to find out.
        let pair = |text: &str| {
            let shaped = text.len() <= 30 && text.bytes().all(|byte| byte.is_ascii_alphanumeric());
            shaped.then(|| text.to_owned())
        };
        let days = |text: &str| PERIODS.into_iter().find(|days| days.to_string() == text);
        Some(Self {
            mode: chosen(&asked.mode, mode)?,
            role: chosen(&asked.role, Role::named)?,
            market: chosen(&asked.market, MarketType::named)?,
            timeframe: chosen(&asked.timeframe, Timeframe::named)?,
            pair: chosen(&asked.pair, pair)?,
            days: chosen(&asked.period, days)?,
        })
    }

    /// Whether the report is narrowed by anything but its mode.
    fn narrows(&self) -> bool {
        let Self {
            mode: _,
            role,
            market,
            timeframe,
            pair,
            days,
        } = self;
        role.is_some()
            || market.is_some()
            || timeframe.is_some()
            || pair.is_some()
            || days.is_some()
    }

    /// What the report of `mode` counts at `now`: of the agent `agent`, or
    /// of all.
    fn filter(&self, agent: Option<i64>, mode: Mode, now: DateTime<Utc>) -> Filter {
        Filter {
            agent,
            role: self.role,
            market: self.market,
            timeframe: self.timeframe,
            pair: self.pair.clone(),
            since: self.days.map(|days| now - TimeDelta::days(days.into())),
            ..Filter::of(mode)
        }
    }

    /// The address of the same report in `mode`, at the page `base`. Every
    /// value is one that an address holds as it is written.
    fn address(&self, base: &str, mode: Mode) -> String {
        let mut address = format!("{base}?mode={}", mode.slug());
        let mut add = |name: &str, value: Option<String>| {
            if let Some(value) = value {
                let _ = write!(address, "&{name}={value}");
            }
        };
        add("role", self.role.map(|role| role.slug().to_owned()));
        add("market", self.market.map(|market| market.slug().to_owned()));
        add(
            "timeframe",
            self.timeframe.map(|timeframe| timeframe.to_string()),
        );
        add("pair", self.pair.clone());
        add("period", self.days.map(|days| days.to_string()));
        address
    }
}

#[derive(Template)]
#[template(path = "experience.html")]
struct ExperiencePage<'a> {
    account: Option<&'a str>,
    /// The agent that the report is of, where it is of one: its identifier
    /// and its name.
    agent: Option<(i64, &'a str)>,
    /// Where the form is sent.
    address: String,
    mode: Mode,
    tabs: Vec<Tab>,
    selects: Vec<Select>,
    /// Whether the report is narrowed by anything but its mode.
    narrowed: bool,
    tables: Vec<Table>,
    /// The scoring rule, as the settings make it.
    rule: String,
    rule_version: i32,
    min_sample: u32,
    /// How long a call is kept, in days.
    calls_days: u32,
}

/// Paper or Live: the same report of the other mode.
struct Tab {
    mode: Mode,
    address: String,
    current: bool,
}

/// One thing that the form narrows a report by.
struct Select {
    name: &'static str,
    label: &'static str,
    options: Vec<Choice>,
}

struct Choice {
    value: String,
    label: String,
    selected: bool,
}

/// What is measured of the models that held one role.
struct Table {
    role: Role,
    /// What the cells of a row tell, after the model and its decisions.
    columns: Vec<&'static str>,
    rows: Vec<Row>,
}

struct Row {
    model: String,
    provider: Service,
    decisions: u64,
    cells: Vec<Cell>,
}

/// One figure of a model, with what it is taken from.
#[derive(Debug, PartialEq, Eq)]
struct Cell {
    figure: String,
    /// The sample: how many of how many.
    sample: Option<String>,
    /// What else there is to say of it.
    note: Option<String>,
    /// Whether the sample is below the minimum (DXP-006).
    unreliable: bool,
}

impl Cell {
    /// Nothing is measured.
    fn none() -> Self {
        Self {
            figure: "—".to_owned(),
            sample: None,
            note: None,
            unreliable: false,
        }
    }
}

/// A share, which is from 0 to 1, in whole points of a hundred.
fn points(share: Decimal) -> Decimal {
    (share * Decimal::ONE_HUNDRED)
        .round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero)
        .normalize()
}

/// "1 call", "5 calls".
fn counted(count: u64, what: &str) -> String {
    match count {
        1 => format!("1 {what}"),
        count => format!("{count} {what}s"),
    }
}

/// A rate with its sample (DXP-006).
fn rate(rate: Rate, min_sample: NonZeroU32) -> Cell {
    let Some(share) = rate.share() else {
        return Cell::none();
    };
    Cell {
        figure: format!("{}%", points(share)),
        sample: Some(format!("{} of {}", rate.part, rate.of)),
        note: None,
        unreliable: !rate.is_reliable(min_sample),
    }
}

/// How well stated confidence matched outcomes (DXP-003).
fn confidence(calibration: Option<Calibration>, min_sample: NonZeroU32) -> Cell {
    let measured = calibration.and_then(|calibration| {
        Some((calibration, calibration.right.share()?, calibration.gap()?))
    });
    let Some((calibration, right, gap)) = measured else {
        return Cell::none();
    };
    let apart = points(gap);
    let unit = if apart.abs() == Decimal::ONE {
        "point"
    } else {
        "points"
    };
    let note = if apart > Decimal::ZERO {
        format!("{apart} {unit} too sure")
    } else if apart < Decimal::ZERO {
        format!("{} {unit} too cautious", apart.abs())
    } else {
        "As sure as it was right".to_owned()
    };
    Cell {
        figure: format!(
            "{}% stated, {}% correct",
            points(calibration.stated),
            points(right)
        ),
        sample: Some(format!(
            "{} of {}",
            calibration.right.part, calibration.right.of
        )),
        note: Some(note),
        unreliable: !calibration.right.is_reliable(min_sample),
    }
}

/// The response time that half of the calls stayed within. `calls` is how
/// many there are.
fn median(milliseconds: Option<i32>, calls: u64) -> Cell {
    let Some(milliseconds) = milliseconds else {
        return Cell::none();
    };
    Cell {
        figure: seconds(milliseconds.into()),
        sample: Some(counted(calls, "call")),
        note: None,
        unreliable: false,
    }
}

/// What a decision cost. A cost that is not known is said to be unknown,
/// and is never shown as nothing (COST-003).
fn cost(cost: &Cost) -> Cell {
    if cost.decisions == 0 {
        return Cell::none();
    }
    let left_out = (cost.unpriced_calls > 0).then(|| {
        format!(
            "{} of unknown cost left out",
            counted(cost.unpriced_calls, "call")
        )
    });
    Cell {
        figure: match cost.per_decision() {
            Some(each) => format!("${}", written(each.round_dp(4))),
            None => "Unknown".to_owned(),
        },
        sample: Some(counted(cost.decisions, "decision")),
        note: left_out,
        unreliable: false,
    }
}

/// What every role is measured by (DXP-003).
const COLUMNS: [&str; 7] = [
    "Correct",
    "Confidence",
    "Agreement",
    "Failures",
    "Timeouts",
    "Median response",
    "Cost per decision",
];

/// What the Risk Reviewer is measured by beside (DXP-004).
const REJECTED: [&str; 2] = ["Rejected, would have lost", "Rejected, would have won"];

fn row(line: &Line, min_sample: NonZeroU32) -> Row {
    let mut cells = vec![
        rate(line.correct, min_sample),
        confidence(line.calibration, min_sample),
        rate(line.agreement, min_sample),
        rate(line.failures, min_sample),
        rate(line.timeouts, min_sample),
        median(line.median_response_ms, line.failures.of),
        cost(&line.cost),
    ];
    if line.role == Role::RiskReviewer {
        cells.push(rate(line.rejected_lost, min_sample));
        cells.push(rate(line.rejected_won, min_sample));
    }
    Row {
        model: line.model.display_name.clone(),
        provider: line.model.provider.into(),
        decisions: line.decisions,
        cells,
    }
}

/// The tables of a report: one for each role that a line is of, in the
/// order a decision consults them.
fn tables(lines: &[Line], min_sample: NonZeroU32) -> Vec<Table> {
    Role::ALL
        .into_iter()
        .filter_map(|role| {
            let rows: Vec<Row> = lines
                .iter()
                .filter(|line| line.role == role)
                .map(|line| row(line, min_sample))
                .collect();
            let mut columns = COLUMNS.to_vec();
            if role == Role::RiskReviewer {
                columns.extend(REJECTED);
            }
            (!rows.is_empty()).then_some(Table {
                role,
                columns,
                rows,
            })
        })
        .collect()
}

/// What the form narrows a report by, with what `chosen` holds selected.
/// `pairs` are the pairs that there is experience of.
fn selects(chosen: &Chosen, pairs: &[String]) -> Vec<Select> {
    fn select<T: PartialEq>(
        name: &'static str,
        label: &'static str,
        all: &str,
        chosen: Option<&T>,
        options: impl IntoIterator<Item = (T, String, String)>,
    ) -> Select {
        let mut choices = vec![Choice {
            value: String::new(),
            label: all.to_owned(),
            selected: chosen.is_none(),
        }];
        choices.extend(options.into_iter().map(|(option, value, label)| Choice {
            value,
            label,
            selected: chosen == Some(&option),
        }));
        Select {
            name,
            label,
            options: choices,
        }
    }
    let roles = Role::ALL.map(|role| (role, role.slug().to_owned(), role.to_string()));
    let markets =
        MarketType::ALL.map(|market| (market, market.slug().to_owned(), market.to_string()));
    let timeframes =
        Timeframe::ALL.map(|timeframe| (timeframe, timeframe.to_string(), timeframe.to_string()));
    let pairs = pairs
        .iter()
        .map(|pair| (pair.clone(), pair.clone(), pair.clone()));
    let periods = PERIODS.map(|days| (days, days.to_string(), format!("Last {days} days")));
    vec![
        select("role", "Role", "All roles", chosen.role.as_ref(), roles),
        select(
            "market",
            "Market",
            "Spot and Futures",
            chosen.market.as_ref(),
            markets,
        ),
        select(
            "timeframe",
            "Timeframe",
            "All timeframes",
            chosen.timeframe.as_ref(),
            timeframes,
        ),
        select("pair", "Pair", "All pairs", chosen.pair.as_ref(), pairs),
        select(
            "period",
            "Period",
            "All time",
            chosen.days.as_ref(),
            periods,
        ),
    ]
}

/// The page of a report.
#[allow(clippy::too_many_arguments)]
fn view<'a>(
    settings: &crate::config::Settings,
    account: &'a str,
    agent: Option<(i64, &'a str)>,
    mode: Mode,
    chosen: &Chosen,
    pairs: &[String],
    lines: &[Line],
) -> ExperiencePage<'a> {
    let address = match agent {
        Some((id, _)) => format!("/agents/{id}/experience"),
        None => "/experience".to_owned(),
    };
    let tabs = [Mode::Paper, Mode::Live]
        .into_iter()
        .map(|tab| Tab {
            mode: tab,
            address: chosen.address(&address, tab),
            current: tab == mode,
        })
        .collect();
    let min_sample = settings.experience.min_sample;
    ExperiencePage {
        account: Some(account),
        agent,
        address,
        mode,
        tabs,
        selects: selects(chosen, pairs),
        narrowed: chosen.narrows(),
        tables: tables(lines, min_sample),
        rule: experience::scoring::in_words(&settings.experience),
        rule_version: experience::scoring::RULE_VERSION,
        min_sample: min_sample.get(),
        calls_days: settings.retention.ai_calls_days.get(),
    }
}

async fn experience_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Query(asked): Query<Asked>,
) -> Response {
    show(&state, &current, None, &asked).await
}

async fn agent_experience_page(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    Query(asked): Query<Asked>,
) -> Response {
    match identifier(&id) {
        Some(id) => show(&state, &current, Some(id), &asked).await,
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The report of the agent `agent_id` of `current`, or of all their agents.
async fn show(
    state: &AppState,
    current: &CurrentUser,
    agent_id: Option<i64>,
    asked: &Asked,
) -> Response {
    let Some(chosen) = Chosen::of(asked) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let now = Utc::now();
    let user = current.user.id;
    let read = async {
        let agent = match agent_id {
            Some(id) => match owned(state, current, id).await? {
                Some(agent) => Some(agent),
                None => return Ok(None),
            },
            None => None,
        };
        let pairs = report::pairs(&state.db, user, agent_id).await?;
        // Where the address names no mode: the one that the agent is in, or
        // Paper.
        let mode = chosen
            .mode
            .or(agent.as_ref().map(|agent| agent.mode))
            .unwrap_or(Mode::Paper);
        let filter = chosen.filter(agent_id, mode, now);
        let lines = report::report(&state.db, user, &filter).await?;
        Ok::<_, DbErr>(Some((agent, pairs, mode, lines)))
    };
    match read.await {
        Ok(Some((agent, pairs, mode, lines))) => {
            // A pair that there is no experience of names nothing.
            if chosen
                .pair
                .as_ref()
                .is_some_and(|pair| !pairs.contains(pair))
            {
                return StatusCode::NOT_FOUND.into_response();
            }
            let agent = agent.as_ref().map(|agent| (agent.id, agent.name.as_str()));
            let view = view(
                &state.settings,
                &current.user.email,
                agent,
                mode,
                &chosen,
                &pairs,
                &lines,
            );
            page(StatusCode::OK, &view)
        }
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%error, "reading the experience of an account");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, header};
    use chrono::TimeZone;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    use super::*;
    use crate::{
        agents::tests::service,
        db::{entity::user, testing},
        experience::report::tests::{Seeded, seeded_for},
        testutil,
    };

    const PASSWORD: &str = "correct horse battery";

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    fn asked(fields: &[(&str, &str)]) -> Asked {
        let mut asked = Asked::default();
        for (name, value) in fields {
            let field = match *name {
                "mode" => &mut asked.mode,
                "role" => &mut asked.role,
                "market" => &mut asked.market,
                "timeframe" => &mut asked.timeframe,
                "pair" => &mut asked.pair,
                "period" => &mut asked.period,
                other => panic!("no field `{other}`"),
            };
            *field = (*value).to_owned();
        }
        asked
    }

    fn min_sample() -> NonZeroU32 {
        testutil::settings().experience.min_sample
    }

    fn cell(figure: &str, sample: Option<&str>, note: Option<&str>, unreliable: bool) -> Cell {
        Cell {
            figure: figure.to_owned(),
            sample: sample.map(str::to_owned),
            note: note.map(str::to_owned),
            unreliable,
        }
    }

    /// DXP-005: the address of a report narrows it by role, market type,
    /// timeframe, pair and period, in one mode. What names nothing does not
    /// exist.
    #[test]
    fn an_address_narrows_a_report_by_what_it_names() {
        // Nothing is named, or the form left everything open.
        let open = Chosen::of(&Asked::default()).unwrap();
        assert_eq!(open, Chosen::default());
        assert!(!open.narrows());
        assert_eq!(
            open.address("/experience", Mode::Paper),
            "/experience?mode=paper"
        );
        let only_mode = Chosen::of(&asked(&[("mode", "live")])).unwrap();
        assert_eq!(only_mode.mode, Some(Mode::Live));
        assert!(!only_mode.narrows());

        let all = [
            ("mode", "paper"),
            ("role", "risk_reviewer"),
            ("market", "futures"),
            ("timeframe", "4H"),
            ("pair", "ETHUSDT"),
            ("period", "30"),
        ];
        let chosen = Chosen::of(&asked(&all)).unwrap();
        assert_eq!(
            chosen,
            Chosen {
                mode: Some(Mode::Paper),
                role: Some(Role::RiskReviewer),
                market: Some(MarketType::Futures),
                timeframe: Some(Timeframe::H4),
                pair: Some("ETHUSDT".to_owned()),
                days: Some(30),
            }
        );
        assert!(chosen.narrows());
        // The other tab is the same report of the other mode.
        assert_eq!(
            chosen.address("/agents/12/experience", Mode::Live),
            "/agents/12/experience?mode=live&role=risk_reviewer&market=futures&timeframe=4H\
             &pair=ETHUSDT&period=30"
        );
        // A period counts back from now, by the candle close of a cycle.
        let now = Utc.with_ymd_and_hms(2026, 12, 23, 9, 0, 0).unwrap();
        let filter = chosen.filter(Some(12), Mode::Live, now);
        assert_eq!(
            filter,
            Filter {
                agent: Some(12),
                mode: Mode::Live,
                role: Some(Role::RiskReviewer),
                market: Some(MarketType::Futures),
                timeframe: Some(Timeframe::H4),
                pair: Some("ETHUSDT".to_owned()),
                since: Some(Utc.with_ymd_and_hms(2026, 11, 23, 9, 0, 0).unwrap()),
            }
        );
        assert_eq!(open.filter(None, Mode::Paper, now), Filter::of(Mode::Paper));
        for days in ["7", "30", "90"] {
            assert!(Chosen::of(&asked(&[("period", days)])).is_some(), "{days}");
        }

        for named_nothing in [
            ("mode", "both"),
            ("mode", "Paper"),
            ("role", "trader"),
            ("market", "margin"),
            ("timeframe", "2H"),
            ("timeframe", "1h"),
            ("pair", "BTC-USDT"),
            ("pair", "BTC USDT"),
            ("pair", "ABCDEFGHIJKLMNOPQRSTUVWXYZ01234"),
            ("period", "14"),
            ("period", "0"),
            ("period", "all"),
            ("period", "-7"),
        ] {
            assert_eq!(
                Chosen::of(&asked(&[named_nothing])),
                None,
                "{named_nothing:?}"
            );
        }
    }

    /// DXP-006: a rate is shown with the sample that it is taken from, and
    /// marked while the sample is below the minimum.
    #[test]
    fn a_rate_is_shown_with_its_sample_and_marked_below_the_minimum() {
        let shown = |part, of| rate(Rate { part, of }, min_sample());
        assert_eq!(shown(28, 45), cell("62%", Some("28 of 45"), None, false));
        assert_eq!(shown(0, 30), cell("0%", Some("0 of 30"), None, false));
        assert_eq!(shown(2, 3), cell("67%", Some("2 of 3"), None, true));
        assert_eq!(shown(29, 29), cell("100%", Some("29 of 29"), None, true));
        // A half is rounded up.
        assert_eq!(shown(1, 8).figure, "13%");
        // Nothing is said of an empty sample: it is not a rate of 0.
        assert_eq!(shown(0, 0), cell("—", None, None, false));
    }

    /// DXP-003: stated confidence is set against outcomes.
    #[test]
    fn confidence_is_set_against_what_was_right() {
        let shown = |stated: &str, part, of| {
            let calibration = Calibration {
                stated: decimal(stated),
                right: Rate { part, of },
            };
            confidence(Some(calibration), min_sample())
        };
        assert_eq!(
            shown("0.8", 2, 3),
            cell(
                "80% stated, 67% correct",
                Some("2 of 3"),
                Some("13 points too sure"),
                true
            )
        );
        assert_eq!(
            shown("0.65", 30, 40),
            cell(
                "65% stated, 75% correct",
                Some("30 of 40"),
                Some("10 points too cautious"),
                false
            )
        );
        let note = |stated: &str, part, of| shown(stated, part, of).note.unwrap();
        assert_eq!(note("0.75", 3, 4), "As sure as it was right");
        assert_eq!(note("0.76", 3, 4), "1 point too sure");
        assert_eq!(note("0.74", 3, 4), "1 point too cautious");
        assert_eq!(confidence(None, min_sample()), Cell::none());
    }

    /// DXP-003: a response time and a cost come with what they are of. A
    /// cost that is not known is never shown as nothing (COST-003).
    #[test]
    fn a_response_time_and_a_cost_tell_what_they_are_of() {
        assert_eq!(
            median(Some(1500), 9),
            cell("1.5 s", Some("9 calls"), None, false)
        );
        assert_eq!(median(Some(800), 1).sample.unwrap(), "1 call");
        assert_eq!(median(None, 0), Cell::none());

        let priced = Cost {
            known: Some(decimal("0.12")),
            unpriced_calls: 3,
            decisions: 6,
        };
        assert_eq!(
            cost(&priced),
            cell(
                "$0.02",
                Some("6 decisions"),
                Some("3 calls of unknown cost left out"),
                false
            )
        );
        let unpriced = Cost {
            known: None,
            unpriced_calls: 1,
            decisions: 1,
        };
        assert_eq!(
            cost(&unpriced),
            cell(
                "Unknown",
                Some("1 decision"),
                Some("1 call of unknown cost left out"),
                false
            )
        );
        let whole = Cost {
            known: Some(decimal("0.123456")),
            unpriced_calls: 0,
            decisions: 2,
        };
        assert_eq!(
            cost(&whole),
            cell("$0.0617", Some("2 decisions"), None, false)
        );
        assert_eq!(cost(&Cost::default()), Cell::none());
    }

    /// DXP-008, UI-004: a report without a record says so, in the mode that
    /// it is of. Paper and Live are two tabs.
    #[test]
    fn a_report_without_a_record_says_so() {
        let settings = testutil::settings();
        let open = Chosen::default();
        let empty = view(
            &settings,
            "ada@example.com",
            None,
            Mode::Paper,
            &open,
            &[],
            &[],
        );
        let page = empty.render().unwrap();
        assert!(page.contains("<h1>Provider experience</h1>"), "{page}");
        assert!(
            page.contains(r#"<a href="/experience?mode=paper" aria-current="page">Paper</a>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<a href="/experience?mode=live">Live</a>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<span class="mode paper">Paper</span>"#),
            "{page}"
        );
        assert!(
            page.contains("Nothing is recorded in Paper mode yet."),
            "{page}"
        );
        assert_eq!(count(&page, "<table"), 0, "{page}");
        // The form keeps the mode, and leaves everything else open.
        assert!(page.contains(r#"<form method="get" action="/experience" class="filters">"#));
        assert!(page.contains(r#"<input type="hidden" name="mode" value="paper">"#));
        for all in [
            "All roles",
            "Spot and Futures",
            "All timeframes",
            "All pairs",
            "All time",
        ] {
            let option = format!(r#"<option value="" selected>{all}</option>"#);
            assert_eq!(count(&page, &option), 1, "{all}: {page}");
        }
        assert_eq!(count(&page, " selected>"), 5, "{page}");
        // The rule, with the settings that make it.
        let rule = experience::scoring::in_words(&settings.experience);
        assert!(page.contains(&format!("<p>{rule} This is version 1 of the rule")));
        assert!(page.contains("A rate from fewer than 30 is marked as not yet reliable."));
        assert!(
            page.contains("the calls that are still kept: 365 days."),
            "{page}"
        );

        // Narrowed, and of an agent with real funds.
        let chosen = Chosen {
            role: Some(Role::Strategist),
            days: Some(7),
            ..Chosen::default()
        };
        let agent = Some((12, "Scalper <1>"));
        let pairs = ["BTCUSDT".to_owned()];
        let narrowed = view(
            &settings,
            "ada@example.com",
            agent,
            Mode::Live,
            &chosen,
            &pairs,
            &[],
        );
        let page = narrowed.render().unwrap();
        assert!(page.contains("<h1>Provider experience of Scalper &#60;1&#62;</h1>"));
        assert!(
            page.contains(r#"<p class="back"><a href="/agents/12">Scalper &#60;1&#62;</a></p>"#)
        );
        assert!(
            page.contains(r#"<span class="mode live">Live</span>"#),
            "{page}"
        );
        assert!(
            page.contains(
                r#"<a href="/agents/12/experience?mode=live&#38;role=strategist&#38;period=7" aria-current="page">Live</a>"#
            ),
            "{page}"
        );
        assert!(page.contains("Nothing is recorded in Live mode for this choice."));
        assert!(page.contains(r#"<a href="/agents/12/experience?mode=live">Show everything</a>"#));
        assert!(page.contains(r#"<option value="strategist" selected>Strategist</option>"#));
        assert!(page.contains(r#"<option value="7" selected>Last 7 days</option>"#));
        assert!(page.contains(r#"<option value="BTCUSDT">BTCUSDT</option>"#));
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

    /// Signs up at the page. Returns the session token and the account.
    async fn signed_up(state: &AppState, email: &str) -> (String, user::Model) {
        let fields = [("email", email), ("password", PASSWORD)];
        let request = testutil::form("/sign-up", None, &fields);
        let (status, headers, body) = testutil::send(state.clone(), request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let user = user::Entity::find()
            .filter(user::Column::Email.eq(email))
            .one(&state.db)
            .await
            .unwrap();
        (
            testutil::session_token(&headers).unwrap(),
            user.expect("the account exists"),
        )
    }

    /// The part of a page under the heading with `id`.
    fn section<'a>(page: &'a str, id: &str) -> &'a str {
        let labelled = format!(r#"<section aria-labelledby="{id}">"#);
        let from = page
            .find(&labelled)
            .unwrap_or_else(|| panic!("{id}: {page}"));
        let length = page[from..].find("</section>").expect("the section ends");
        &page[from..from + length]
    }

    /// The row of the model named `model` in `section`.
    fn row<'a>(section: &'a str, model: &str) -> &'a str {
        let head = format!(r#"<th scope="row">{model} "#);
        let from = section
            .find(&head)
            .unwrap_or_else(|| panic!("{model}: {section}"));
        let length = section[from..].find("</tr>").expect("the row ends");
        &section[from..from + length]
    }

    /// DXP-003 to DXP-006, DXP-008: a user reads the report of all their
    /// agents and of one, in Paper and in Live, narrowed as the address
    /// says. Another user's experience is not theirs (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reads_the_experience_of_their_own_agents() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let (ada, account) = signed_up(&state, "ada@example.com").await;
        let (grace, other) = signed_up(&state, "grace@example.com").await;
        let Seeded {
            state,
            agent,
            second,
            graces,
            team,
            ..
        } = seeded_for(state, account, other).await;
        let [gemini, _, gpt, claude] = &team;
        let of_agent = format!("/agents/{}/experience", agent.id);
        const UNRELIABLE: &str = r#"<span class="unreliable">Not yet reliable</span>"#;
        let figure = |figure: &str, under: &[&str], unreliable: bool| {
            let under: String = under
                .iter()
                .map(|line| format!(r#"<span class="measured">{line}</span>"#))
                .collect();
            let mark = if unreliable { UNRELIABLE } else { "" };
            format!(r#"<td class="number">{figure}{under}{mark}</td>"#)
        };

        // Nobody reads it without a session.
        for path in ["/experience", of_agent.as_str()] {
            let (status, headers, _) = get(&state, path, None).await;
            assert_eq!(status, StatusCode::SEE_OTHER, "{path}");
            assert_eq!(headers[header::LOCATION], "/sign-in");
        }

        // All of Ada's agents, on paper.
        let (status, headers, page) = get(&state, "/experience", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(
            page.contains(r#"<a href="/experience">Experience</a>"#),
            "{page}"
        );
        assert!(
            page.contains(r#"<span class="mode paper">Paper</span>"#),
            "{page}"
        );
        // A table for each role that was asked, in the order of the roles.
        let at = |id: &str| page.find(&format!(r#"<h2 id="{id}">"#));
        assert!(at("market_analyst") < at("strategist"));
        assert!(at("strategist") < at("risk_reviewer"));
        assert_eq!(at("sentiment_news_analyst"), None);
        assert_eq!(count(&page, r#"<table class="experience">"#), 3, "{page}");
        // The Strategist was held by two models. DXP-004: only the Risk
        // Reviewer is measured by what it rejected.
        let strategist = section(&page, "strategist");
        assert_eq!(count(strategist, r#"<th scope="row">"#), 2, "{strategist}");
        assert!(strategist.find(&claude.display_name) < strategist.find(&gpt.display_name));
        assert!(!strategist.contains("would have"), "{strategist}");
        let shared = row(strategist, &gpt.display_name);
        assert!(shared.contains("<small>GPT</small>"), "{shared}");
        assert!(shared.contains(r#"<td class="number">8</td>"#), "{shared}");
        assert!(
            shared.contains(&figure("60%", &["3 of 5"], true)),
            "{shared}"
        );
        // Nothing of Grace's agent is in it.
        assert!(!page.contains("SOLUSDT"), "{page}");
        for pair in ["BTCUSDT", "ETHUSDT"] {
            let option = format!(r#"<option value="{pair}">{pair}</option>"#);
            assert_eq!(count(&page, &option), 1, "{page}");
        }

        // One agent. The page of the agent leads here.
        let (status, _, page) = get(&state, &of_agent, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("<h1>Provider experience of Scalper</h1>"),
            "{page}"
        );
        let tab = format!(r#"<a href="{of_agent}?mode=paper" aria-current="page">Paper</a>"#);
        assert!(page.contains(&tab), "{page}");
        let strategist = section(&page, "strategist");
        assert_eq!(count(strategist, r#"<th scope="row">"#), 1, "{strategist}");
        let measured = row(strategist, &gpt.display_name);
        for cell in [
            r#"<td class="number">7</td>"#.to_owned(),
            figure("50%", &["2 of 4"], true),
            figure(
                "80% stated, 67% correct",
                &["2 of 3", "13 points too sure"],
                true,
            ),
            figure("40%", &["2 of 5"], true),
            figure("33%", &["3 of 9"], true),
            figure("11%", &["1 of 9"], true),
            figure("1.5 s", &["9 calls"], false),
            figure(
                "$0.02",
                &["6 decisions", "3 calls of unknown cost left out"],
                false,
            ),
        ] {
            assert_eq!(count(measured, &cell), 1, "{cell}: {measured}");
        }
        assert_eq!(count(measured, "<td"), 8, "{measured}");
        // A model whose calls are no longer kept.
        let analyst = row(section(&page, "market_analyst"), &gemini.display_name);
        assert!(
            analyst.contains(&figure("100%", &["1 of 1"], true)),
            "{analyst}"
        );
        assert_eq!(
            count(analyst, r#"<td class="number">—</td>"#),
            4,
            "{analyst}"
        );
        // DXP-004: what the Risk Reviewer rejected.
        let reviewer = section(&page, "risk_reviewer");
        for column in ["Rejected, would have lost", "Rejected, would have won"] {
            let heading = format!(r#"<th scope="col" class="number">{column}</th>"#);
            assert_eq!(count(reviewer, &heading), 1, "{reviewer}");
        }
        let judged = row(reviewer, &claude.display_name);
        assert_eq!(count(judged, "<td"), 10, "{judged}");
        assert_eq!(
            count(judged, &figure("33%", &["1 of 3"], true)),
            2,
            "{judged}"
        );
        assert!(
            judged.contains(&figure("75%", &["3 of 4"], true)),
            "{judged}"
        );
        assert!(judged.contains("10 points too cautious"), "{judged}");

        // DXP-008: Live is another report.
        let live = format!("{of_agent}?mode=live");
        let (status, _, page) = get(&state, &live, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains(r#"<span class="mode live">Live</span>"#),
            "{page}"
        );
        let tab = format!(r#"<a href="{live}" aria-current="page">Live</a>"#);
        assert!(page.contains(&tab), "{page}");
        assert_eq!(count(&page, r#"<table class="experience">"#), 1, "{page}");
        let measured = row(section(&page, "strategist"), &gpt.display_name);
        assert!(
            measured.contains(r#"<td class="number">1</td>"#),
            "{measured}"
        );
        assert!(measured.contains(&figure("$0.5", &["1 decision"], false)));
        let (_, _, page) = get(&state, "/experience?mode=live", Some(&grace)).await;
        assert!(
            page.contains("Nothing is recorded in Live mode yet."),
            "{page}"
        );

        // DXP-005: narrowed by what the address names.
        let narrowed = "/experience?mode=paper&role=risk_reviewer&market=spot&timeframe=1H\
                        &pair=BTCUSDT&period=";
        let (status, _, page) = get(&state, narrowed, Some(&ada)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(count(&page, r#"<table class="experience">"#), 1, "{page}");
        assert!(page.contains(r#"<h2 id="risk_reviewer">Risk Reviewer</h2>"#));
        for option in [
            r#"<option value="risk_reviewer" selected>Risk Reviewer</option>"#,
            r#"<option value="spot" selected>Spot</option>"#,
            r#"<option value="1H" selected>1H</option>"#,
            r#"<option value="BTCUSDT" selected>BTCUSDT</option>"#,
            r#"<option value="" selected>All time</option>"#,
        ] {
            assert_eq!(count(&page, option), 1, "{option}: {page}");
        }
        // The other tab is the same choice in the other mode.
        let other_tab = "<a href=\"/experience?mode=live&#38;role=risk_reviewer&#38;market=spot\
                         &#38;timeframe=1H&#38;pair=BTCUSDT\">Live</a>";
        assert!(page.contains(other_tab), "{page}");
        let elsewhere = "/experience?market=futures&timeframe=4H&pair=ETHUSDT";
        let (_, _, page) = get(&state, elsewhere, Some(&ada)).await;
        assert_eq!(count(&page, r#"<table class="experience">"#), 1, "{page}");
        let moved = row(section(&page, "strategist"), &gpt.display_name);
        assert!(moved.contains(r#"<td class="number">1</td>"#), "{moved}");
        let (status, _, page) = get(&state, "/experience?period=90", Some(&ada)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains(r#"<option value="90" selected>Last 90 days</option>"#));
        let of_second = format!("/agents/{}/experience?pair=ETHUSDT", second.id);

        // What names nothing does not exist: a value that is none, a pair
        // that there is no experience of, and an agent that is not theirs.
        let of_graces = format!("/agents/{}/experience", graces.id);
        for path in [
            "/experience?mode=both",
            "/experience?role=trader",
            "/experience?market=margin",
            "/experience?timeframe=2H",
            "/experience?period=14",
            "/experience?pair=BTC-USDT",
            "/experience?pair=SOLUSDT",
            of_second.as_str(),
            of_graces.as_str(),
            "/agents/0/experience",
            "/agents/first/experience",
        ] {
            let (status, _, page) = get(&state, path, Some(&ada)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {page}");
        }

        // Grace reads her own, and nothing of Ada's.
        let (status, _, page) = get(&state, &of_graces, Some(&grace)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert!(
            page.contains("<h1>Provider experience of Hers</h1>"),
            "{page}"
        );
        assert_eq!(count(&page, r#"<table class="experience">"#), 1, "{page}");
        assert!(page.contains(r#"<option value="SOLUSDT">SOLUSDT</option>"#));
        assert!(!page.contains("BTCUSDT"), "{page}");
        let (status, _, _) = get(&state, &of_agent, Some(&grace)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
