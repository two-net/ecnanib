//! The dashboard (UI-005): what the agents of a user are worth, each of them
//! with its market, its position, what it made and spent and how far its team
//! is, what each provider costs, and what was decided last.
//!
//! Paper is told from Live by a badge, which Live has not, wherever an
//! agent or an amount is shown, and are never added up (UI-004). Neither are
//! amounts of two assets, unless the configuration file counts both as US
//! dollars. An amount that is not known is not told as nothing: a cost
//! without a price is unknown (COST-003), and so is what an agent is worth
//! that holds a position whose price has not been told.
//!
//! No price is written into the page. The script of the page puts the live
//! ones in, and counts what they make of a position: what the server knows
//! of it is in the `data-` attributes of its line.
//!
//! The dashboard leads a new user to an agent that runs on paper, without
//! any documentation (USE-001): it shows the three steps until an agent of
//! the account has been started.
//!
//! The programming interface tells the same of the agents, in JSON
//! (API-004): [`told`] reads what the page reads.

use std::collections::HashMap;

use askama::Template;
use axum::{http::StatusCode, response::Response};
use chrono::Utc;
use sea_orm::{DbErr, QueryOrder, prelude::Decimal};
use serde_json::{Value, json};

use super::{
    agents::{allowed, halted_by},
    costs::{Bar, Cell, bars, cost_alone},
    cycle::{self, Assets, Cycle, Station},
    decisions::{Line, Working},
    experience::{counted, made},
    minute, page,
    session::{Account, CurrentUser},
};
use crate::{
    AppState,
    agents::{Action, team},
    amounts::{Shown, grouped, money, places_of, signed_to, to_places, tone},
    catalog::in_words,
    costs::{self, Period, Spend},
    db::entity::{
        agent::{self, Mode, State as AgentState},
        credential::Service,
        trade::Direction,
    },
    decisions,
    equity::{self, Equity},
    exchange::MarketType,
    experience::trading::{self, Figures},
    provider::ProviderId,
    risk,
    scheduler::Timeframe,
};

/// How many of the latest decisions of all agents are listed.
const LATEST: u64 = 7;

/// The periods that the AI cost of an agent is shown for.
const SHOWN: [Period; 2] = [Period::ThirtyDays, Period::Today];

#[derive(Template)]
#[template(path = "agents.html")]
struct DashboardPage<'a> {
    account: Option<Account<'a>>,
    notice: Option<String>,
    error: Option<String>,
    /// What the agents are worth, for each mode and each asset apart.
    worth: Vec<Together>,
    /// The agents whose worth is in no asset that is known yet.
    unlisted: Vec<String>,
    agents: Vec<Row>,
    archived: Vec<Archived>,
    /// How many agents the user has and may have, and how many of them run
    /// and may run (AGT-011).
    in_use: (usize, u32),
    running: (usize, u32),
    /// Whether an agent runs, is paused or is in error: one that "Stop all
    /// agents" stops (AGT-008).
    any_to_stop: bool,
    /// Whether new positions are halted for the whole service (RSK-008).
    halted: bool,
    /// What the calls for all of the agents ever cost, and those to each
    /// provider.
    spent: Cell,
    by_provider: Vec<Bar>,
    /// The latest decisions, each with the agent that made it.
    latest: Vec<(i64, String, Line)>,
    /// The way to a first agent, while no agent of the account has ever
    /// been started (USE-001).
    guide: Option<Guide>,
}

/// The three steps that lead a new user to an agent that runs on paper
/// (USE-001): a key of an AI provider, an agent, and its start. The
/// dashboard shows them until an agent of the account has been started.
struct Guide {
    /// The providers that the user holds a valid key for, in words. None
    /// while they hold none: an agent decides with the user's own keys
    /// (KEY-001), so a key comes first.
    keys: Option<String>,
    /// The agent to start: the first draft of the account, by its
    /// identifier and its name. None while there is none.
    draft: Option<(i64, String)>,
}

impl Guide {
    /// The step to take now, from 1 to 3: the first that is not done.
    fn next(&self) -> u8 {
        match (&self.keys, &self.draft) {
            (None, _) => 1,
            (Some(_), None) => 2,
            (Some(_), Some(_)) => 3,
        }
    }

    /// Whether `step` is done. The third never is: once an agent has been
    /// started, there is no guide.
    fn done(&self, step: u8) -> bool {
        match step {
            1 => self.keys.is_some(),
            2 => self.draft.is_some(),
            _ => false,
        }
    }

    /// Where `step` stands, as the page marks it and as it says it: in a
    /// word, never by a color alone.
    fn stands(&self, step: u8) -> (&'static str, &'static str) {
        if self.done(step) {
            ("done", "Done")
        } else if step == self.next() {
            ("next", "Next")
        } else {
            ("later", "Then")
        }
    }
}

/// An archived agent, in the list of those.
struct Archived {
    id: i64,
    name: String,
    market: MarketType,
    pair: String,
    timeframe: Timeframe,
    mode: Mode,
}

/// The agents of one mode whose capital is in one asset, or in any that
/// counts as US dollars: what they are worth together.
struct Together {
    mode: Mode,
    /// What the lines of its agents name it by.
    key: String,
    unit: String,
    agents: usize,
    allocated: Decimal,
    /// What the agents made for good, as long as none holds a position.
    /// None while one does: its price is what the script of the page knows.
    made: Option<Decimal>,
    /// What their AI calls in this mode cost, where that can be taken from
    /// what they made: it is known, and they are paid in US dollars.
    cost: Option<Decimal>,
    /// Why nothing is told of what is left after it.
    without: Option<&'static str>,
}

impl Together {
    fn allocated(&self) -> String {
        money(self.allocated)
    }

    /// How many decimal places what they made takes.
    fn places(&self) -> u32 {
        places_of(self.allocated)
    }

    fn worth(&self) -> Option<String> {
        Some(to_places(self.allocated + self.made?, self.places()))
    }

    /// What they made, with how much of what is allocated that is.
    fn made(&self) -> Option<String> {
        let made = self.made?;
        let share = (made * Decimal::ONE_HUNDRED).checked_div(self.allocated);
        let share = share.map(|share| format!(" ({}%)", signed_to(share, 2)));
        Some(signed_to(made, self.places()) + &share.unwrap_or_default())
    }

    fn tone(&self) -> &'static str {
        self.made.map_or("", tone)
    }

    fn after(&self) -> Option<String> {
        Some(signed_to(self.made? - self.cost?, self.places()))
    }

    /// The total as the programming interface tells it (API-004).
    fn told(&self) -> Value {
        json!({
            "mode": self.mode.slug(),
            "unit": self.unit,
            "agents": self.agents,
            "allocated": self.allocated(),
            "worth": self.worth(),
            "made": self.made(),
            "tone": self.tone(),
            "after": self.after(),
            "without": self.without,
        })
    }
}

/// An open position, as the line of its agent tells it.
struct Holding {
    long: bool,
    /// The quantity as a person reads it, and exactly.
    quantity: (String, Decimal),
    entry: Decimal,
}

/// How the worth of an agent went: a line of what it had made at its last
/// cycles. The script of the page adds what it has made now.
struct Trend {
    /// What it had made each time, for the script.
    points: String,
    line: String,
    under: String,
    /// Where the line ends.
    now: (String, String),
    falls: bool,
}

impl Trend {
    /// The size that it is drawn in.
    const WIDTH: i32 = 132;
    const HEIGHT: i32 = 32;

    /// None of fewer than two points: they make no line yet.
    fn of(made: &[Decimal]) -> Self {
        let points: Vec<String> = made
            .iter()
            .map(|made| made.normalize().to_string())
            .collect();
        let points = points.join(" ");
        let (Some(low), Some(high), Some(last)) =
            (made.iter().min(), made.iter().max(), made.last())
        else {
            return Self::empty(points);
        };
        if made.len() < 2 {
            return Self::empty(points);
        }
        let between = Decimal::from(made.len() - 1);
        let across = |nth: usize| {
            let part = Decimal::from(nth) * Decimal::from(Self::WIDTH - 8) / between;
            (Decimal::TWO + part).round_dp(1).normalize().to_string()
        };
        let up = |made: &Decimal| {
            let part = (*high - *made).checked_div(*high - *low);
            let part = part.unwrap_or(Decimal::ONE_HUNDRED / Decimal::from(200));
            let at = Decimal::from(5) + part * Decimal::from(Self::HEIGHT - 10);
            at.round_dp(1).normalize().to_string()
        };
        let line: Vec<String> = made
            .iter()
            .enumerate()
            .map(|(nth, made)| format!("{},{}", across(nth), up(made)))
            .collect();
        let line = line.join(" ");
        let end = across(made.len() - 1);
        let bottom = Self::HEIGHT;
        Self {
            points,
            under: format!("2,{bottom} {line} {end},{bottom}"),
            line,
            now: (end, up(last)),
            falls: *last < Decimal::ZERO,
        }
    }

    fn empty(points: String) -> Self {
        Self {
            points,
            line: String::new(),
            under: String::new(),
            now: (String::new(), String::new()),
            falls: false,
        }
    }
}

/// An agent on the dashboard.
struct Row {
    id: i64,
    name: String,
    market: MarketType,
    pair: String,
    timeframe: Timeframe,
    leverage: i32,
    mode: Mode,
    state: AgentState,
    /// Why it does not run, in a few words, where that is known.
    halted_by: Option<String>,
    /// The assets of its pair that it trades in, once they are known.
    assets: Assets,
    /// The [`Together`] that it is of.
    of: Option<String>,
    allocated: Decimal,
    realized: Decimal,
    holding: Option<Holding>,
    /// What it made in the mode that it is in, as long as it holds nothing.
    made: Option<Decimal>,
    trend: Trend,
    /// What its closed trades came to, in each mode that it closed one in.
    results: Vec<Came>,
    /// What its AI calls cost in each of [`SHOWN`]: an estimate (COST-004,
    /// COST-007).
    cost: [Cell; 2],
    steps: Vec<Station>,
    /// What its team is at.
    stage: String,
    /// When the next cycle begins: in milliseconds, and in words.
    next: Option<(i64, String)>,
    /// What its state allows.
    actions: Vec<Action>,
}

impl Row {
    /// How many decimal places what it made takes.
    fn places(&self) -> u32 {
        places_of(self.allocated)
    }

    fn made(&self) -> Option<String> {
        Some(signed_to(self.made?, self.places()))
    }

    fn tone(&self) -> &'static str {
        self.made.map_or("", tone)
    }

    fn share(&self) -> Option<String> {
        let share = (self.made? * Decimal::ONE_HUNDRED).checked_div(self.allocated)?;
        Some(format!("{}%", signed_to(share, 2)))
    }

    /// The agent as the programming interface tells it (API-004).
    fn told(&self) -> Value {
        let [thirty_days, today] = &self.cost;
        json!({
            "id": self.id,
            "name": self.name,
            "pair": self.pair,
            "market": self.market.slug(),
            "leverage": self.leverage,
            "timeframe": self.timeframe.to_string(),
            "mode": self.mode.slug(),
            "state": self.state.slug(),
            "halted_by": self.halted_by,
            "unit": self.assets.quote,
            "allocated": money(self.allocated),
            "realized": signed_to(self.realized, self.places()),
            "made": self.made(),
            "share": self.share(),
            "tone": self.tone(),
            "holding": self.holding.as_ref().map(|holding| json!({
                "long": holding.long,
                "quantity": holding.quantity.0,
                "asset": self.assets.base,
                "entry": grouped(holding.entry),
            })),
            "cost": {
                "thirty_days": thirty_days.figure.text,
                "today": today.figure.text,
                "notes": thirty_days.notes,
            },
            "stage": self.stage,
            "next": self.next.as_ref().map(|(at, _)| at),
        })
    }
}

/// What the closed trades of an agent came to in one mode, after their fees
/// and their funding (UI-005). Paper and Live are never added up (UI-004).
struct Came {
    mode: Mode,
    /// An amount of each asset that the trades are in.
    amounts: Vec<Shown>,
    /// How many trades they are.
    trades: String,
}

impl Came {
    fn of(mode: Mode, figures: &Figures) -> Self {
        Self {
            mode,
            amounts: figures
                .money
                .iter()
                .map(|money| made(money, money.net))
                .collect(),
            trades: counted(figures.trades, "trade"),
        }
    }
}

/// What the agents of `rows` are worth, for each mode and each asset apart,
/// Live first. `spent` is what their calls cost in each mode.
fn together(
    state: &AppState,
    rows: &mut [Row],
    spent: &HashMap<(i64, Mode), Spend>,
) -> Vec<Together> {
    let mut all: Vec<Together> = Vec::new();
    for mode in [Mode::Live, Mode::Paper] {
        for row in rows.iter_mut().filter(|row| row.mode == mode) {
            // Nothing is allocated to an agent that has never been started.
            if row.state == AgentState::Draft || row.assets.quote.is_empty() {
                continue;
            }
            let asset = row.assets.quote.clone();
            let dollars = state.settings.experience.counts_as_dollars(&asset);
            let key = format!("{} {}", mode.slug(), if dollars { "USD" } else { &asset });
            let place = all.iter().position(|one| one.key == key);
            let place = place.unwrap_or_else(|| {
                all.push(Together {
                    mode,
                    key: key.clone(),
                    unit: asset.clone(),
                    agents: 0,
                    allocated: Decimal::ZERO,
                    made: Some(Decimal::ZERO),
                    cost: dollars.then_some(Decimal::ZERO),
                    without: (!dollars).then_some("AI cost is in US dollars, and is not taken off"),
                });
                all.len() - 1
            });
            let one = &mut all[place];
            if one.unit != asset {
                "US dollars".clone_into(&mut one.unit);
            }
            one.agents += 1;
            one.allocated += row.allocated;
            one.made = one.made.zip(row.made).map(|(sum, made)| sum + made);
            let cost = spent.get(&(row.id, mode)).copied().unwrap_or_default();
            // COST-003: what is left after a cost is not known while a part
            // of the cost is not.
            if cost.unpriced_calls > 0 && dollars {
                one.cost = None;
                one.without = Some("The cost of some AI calls is not known");
            }
            one.cost = one
                .cost
                .zip(cost.amount().or(Some(Decimal::ZERO)))
                .map(|(sum, cost)| sum + cost);
            row.of = Some(key);
        }
    }
    all
}

/// The dashboard of `current`, after an action that was carried out
/// (`notice`), one that was not (`error`), or neither.
pub(super) async fn dashboard(
    state: &AppState,
    current: &CurrentUser,
    status: StatusCode,
    notice: Option<String>,
    error: Option<String>,
) -> Result<Response, DbErr> {
    let view = DashboardPage {
        notice,
        error,
        ..read(state, current).await?
    };
    Ok(page(status, &view))
}

/// The dashboard of `current` as the programming interface tells it
/// (API-004): the agents, and what they are worth together.
///
/// An amount is told as the page words it, so that the app counts nothing
/// and words nothing of its own. It is told of no live price: what an agent
/// that holds a position has made is not known here, and is told as nothing
/// known, never as zero. A market, a mode and a state are told as the
/// database writes them, for the app to word, and a time in milliseconds,
/// for it to tell in the time zone of the device (UI-003).
pub(super) async fn told(state: &AppState, current: &CurrentUser) -> Result<Value, DbErr> {
    let view = read(state, current).await?;
    let account = current.account();
    let (agents, may_have) = view.in_use;
    let (running, may_run) = view.running;
    Ok(json!({
        "account": {
            "email": account.email,
            "administrator": account.administrator,
            "unread": account.unread,
        },
        "agents": view.agents.iter().map(Row::told).collect::<Vec<_>>(),
        "worth": view.worth.iter().map(Together::told).collect::<Vec<_>>(),
        "unlisted": view.unlisted,
        "archived": view.archived.len(),
        "in_use": { "agents": agents, "of": may_have },
        "running": { "agents": running, "of": may_run },
        "halted": view.halted,
        "spent": { "figure": view.spent.figure.text, "notes": view.spent.notes },
    }))
}

/// What the dashboard of `current` shows, as it stands now, with nothing to
/// say of an action.
async fn read<'a>(state: &AppState, current: &'a CurrentUser) -> Result<DashboardPage<'a>, DbErr> {
    let (db, now) = (&state.db, Utc::now());
    let all = current
        .find::<agent::Entity>()
        .order_by_asc(agent::Column::Id)
        .all(db)
        .await?;
    // USE-001: a draft has never been started, so an account that has only
    // drafts, or no agent, is shown the way to its first agent.
    let never_started = all.iter().all(|agent| agent.state == AgentState::Draft);
    let (archived, agents): (Vec<_>, Vec<_>) = all
        .into_iter()
        .partition(|agent| agent.archived_at.is_some());
    let guide = if never_started {
        let held = team::valid_keys(db, current.user.id).await?;
        let keys: Vec<String> = ProviderId::ALL
            .into_iter()
            .filter(|provider| held.contains(provider))
            .map(|provider| Service::from(provider).to_string())
            .collect();
        Some(Guide {
            keys: (!keys.is_empty()).then(|| in_words(&keys)),
            draft: agents.first().map(|agent| (agent.id, agent.name.clone())),
        })
    } else {
        None
    };
    let running = agents
        .iter()
        .filter(|agent| agent.state == AgentState::Running)
        .count();
    let any_to_stop = agents
        .iter()
        .any(|agent| Action::Stop.from(agent.state).is_some());
    let limits = &state.settings.limits;
    let listed: Vec<i64> = agents.iter().map(|agent| agent.id).collect();
    // COST-004: what the calls for each agent cost.
    let spent = costs::of_agents(db, &listed, SHOWN, now).await?;
    // UI-005: what the trades of each agent came to.
    let came_to = trading::of_agents(db, &listed).await?;
    let mut worth = equity::of_agents(db, &agents).await?;
    let latest = decisions::latest(db, &listed, LATEST).await?;
    let latest = latest
        .iter()
        .filter_map(|decision| {
            let agent = agents.iter().find(|agent| agent.id == decision.agent_id)?;
            Some((agent.id, agent.name.clone(), Line::of(decision)))
        })
        .collect();
    let by_provider = costs::of_providers(db, &listed, Period::Lifetime, now).await?;
    let mut spent_in_all = Spend::default();
    for (_, spend) in &by_provider {
        spent_in_all.add(spend);
    }

    let mut rows = Vec::new();
    for agent in agents {
        let assets = Assets::read(state, &agent).await;
        let equity = worth.remove(&agent.id);
        let working = Working::read(db, &agent).await?;
        let nothing = [Spend::default(); 2];
        let spent = spent.get(&agent.id).unwrap_or(&nothing);
        let came_to = came_to.get(&agent.id).map_or(&[][..], Vec::as_slice);
        let halted_by = halted_by(db, &agent).await?;
        let row = row(agent, assets, equity, &working, spent, came_to);
        rows.push(Row { halted_by, ..row });
    }
    let in_modes = costs::of_modes(db, &listed).await?;
    let worth = together(state, &mut rows, &in_modes);
    Ok(DashboardPage {
        account: Some(current.account()),
        notice: None,
        error: None,
        worth,
        unlisted: rows
            .iter()
            .filter(|row| row.of.is_none() && row.state != AgentState::Draft)
            .map(|row| row.name.clone())
            .collect(),
        in_use: (rows.len(), limits.agents_per_user.get()),
        running: (running, limits.running_agents_per_user.get()),
        any_to_stop,
        halted: risk::halt::current(db).await?.is_some(),
        spent: cost_alone(&spent_in_all),
        by_provider: bars(
            by_provider
                .into_iter()
                .map(|(provider, spend)| {
                    (Service::from(provider).to_string(), Some(provider), spend)
                })
                .collect(),
        ),
        latest,
        guide,
        agents: rows,
        // Its page tells what an archived agent cost and came to.
        archived: archived
            .into_iter()
            .map(|agent| Archived {
                id: agent.id,
                name: agent.name,
                market: agent.market_type,
                pair: agent.pair,
                timeframe: agent.timeframe,
                mode: agent.mode,
            })
            .collect(),
    })
}

/// The line of `agent`, whose AI calls cost `spent` in each of [`SHOWN`] and
/// whose closed trades `came_to` this in each mode.
fn row(
    agent: agent::Model,
    assets: Assets,
    equity: Option<Equity>,
    working: &Working,
    spent: &[Spend; 2],
    came_to: &[(Mode, Figures)],
) -> Row {
    let open = equity.as_ref().and_then(|equity| equity.open);
    let steps = match &working.cycle {
        Some(latest) => Cycle {
            agent: &agent,
            decision: &latest.decision,
            seated: &latest.seated,
            work: &latest.work,
            snapshot: latest.snapshot.as_ref(),
            orders: &latest.orders,
            held: open.map(|open| (open.direction, open.quantity)),
            assets: &assets,
        }
        .stations(),
        None => cycle::idle(agent.mode, &working.holders),
    };
    let at_work: Vec<String> = steps
        .iter()
        .filter(|step| step.state == "running")
        .map(|step| step.name.clone())
        .collect();
    let (stage, next) = match agent.state {
        _ if !at_work.is_empty() => (format!("{} at work", in_words(&at_work)), None),
        AgentState::Running => {
            let next = agent.timeframe.next_close(Utc::now());
            let next = (next.timestamp_millis(), minute(next));
            ("Next cycle".to_owned(), Some(next))
        }
        AgentState::Paused => ("No cycles while it is paused".to_owned(), None),
        AgentState::Draft => ("Not started yet".to_owned(), None),
        _ => ("Not running".to_owned(), None),
    };
    let points = equity.iter().flat_map(|equity| &equity.curve);
    let points: Vec<Decimal> = points.map(|(_, made)| *made).collect();
    Row {
        id: agent.id,
        market: agent.market_type,
        timeframe: agent.timeframe,
        leverage: agent.leverage,
        mode: agent.mode,
        state: agent.state,
        halted_by: None,
        of: None,
        allocated: agent.allocated_capital,
        realized: equity
            .as_ref()
            .map_or(Decimal::ZERO, |equity| equity.realized),
        holding: open.map(|open| Holding {
            long: open.direction == Direction::Long,
            quantity: (grouped(open.quantity), open.quantity.normalize()),
            entry: open.entry_price.normalize(),
        }),
        made: equity.as_ref().and_then(|equity| equity.made(None)),
        trend: Trend::of(&points),
        results: came_to
            .iter()
            .map(|(mode, figures)| Came::of(*mode, figures))
            .collect(),
        cost: spent.each_ref().map(cost_alone),
        steps,
        stage,
        next,
        actions: allowed(agent.state),
        assets,
        name: agent.name,
        pair: agent.pair,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        decisions::snapshot,
        testutil::{self, leads},
    };

    const GUIDE: &str = r#"<h2 id="start">Getting started</h2>"#;

    fn count(page: &str, part: &str) -> usize {
        page.matches(part).count()
    }

    /// The dashboard of a user who has nothing yet.
    fn empty() -> DashboardPage<'static> {
        DashboardPage {
            account: Some(testutil::account("ada@example.com")),
            notice: None,
            error: None,
            worth: Vec::new(),
            unlisted: Vec::new(),
            agents: Vec::new(),
            archived: Vec::new(),
            in_use: (0, 10),
            running: (0, 5),
            any_to_stop: false,
            halted: false,
            spent: cost_alone(&Spend::default()),
            by_provider: Vec::new(),
            latest: Vec::new(),
            guide: None,
        }
    }

    fn decimals(numbers: &[&str]) -> Vec<Decimal> {
        numbers
            .iter()
            .map(|number| number.parse().unwrap())
            .collect()
    }

    /// UI-005: the line starts at the left and ends where the agent is now,
    /// with the highest amount at the top.
    #[test]
    fn a_trend_is_drawn_from_its_oldest_point_to_its_newest() {
        let trend = Trend::of(&decimals(&["0", "10", "-10"]));
        assert_eq!(trend.points, "0 10 -10");
        assert_eq!(trend.line, "2,16 64,5 126,27");
        assert_eq!(trend.under, "2,32 2,16 64,5 126,27 126,32");
        assert_eq!(trend.now, ("126".to_owned(), "27".to_owned()));
        assert!(trend.falls);

        // One that never moved is a line through the middle.
        assert_eq!(Trend::of(&decimals(&["3", "3"])).line, "2,16 126,16");
        // One point is no line yet, and is kept for the script to go on from.
        let alone = Trend::of(&decimals(&["1.50"]));
        assert_eq!((alone.line.as_str(), alone.points.as_str()), ("", "1.5"));
    }

    /// The line of an agent that has `made` this with what is allocated to
    /// it, in a pair that is paid in `quote`. None of an open position.
    fn line(id: i64, mode: Mode, quote: &str, allocated: &str, made: Option<&str>) -> Row {
        let decimal = |text: &str| text.parse::<Decimal>().unwrap();
        let agent = agent::Model {
            id,
            mode,
            allocated_capital: decimal(allocated),
            ..snapshot::tests::agent(MarketType::Futures, Timeframe::H1)
        };
        let assets = Assets {
            base: "BTC".to_owned(),
            quote: quote.to_owned(),
            places: Some((1, 3)),
        };
        let open = equity::Open {
            direction: Direction::Long,
            quantity: decimal("0.01"),
            entry_price: decimal("50000"),
        };
        let equity = Equity {
            realized: decimal(made.unwrap_or("5")),
            open: made.is_none().then_some(open),
            curve: Vec::new(),
        };
        let working = Working {
            holders: HashMap::new(),
            cycle: None,
        };
        let spent = [Spend::default(); 2];
        row(agent, assets, Some(equity), &working, &spent, &[])
    }

    fn spend(calls: u64, unpriced_calls: u64, known: Option<&str>) -> Spend {
        Spend {
            calls,
            unpriced_calls,
            known: known.map(|known| known.parse().unwrap()),
        }
    }

    /// UI-004, UI-005: Paper and Live are never added up, and neither are
    /// two assets, unless both count as US dollars.
    #[test]
    fn what_agents_are_worth_is_added_up_within_a_mode_and_an_asset() {
        let state = testutil::state();
        let mut rows = [
            line(1, Mode::Paper, "USDT", "1000", Some("-20")),
            line(2, Mode::Live, "USDT", "300", Some("12.5")),
            line(3, Mode::Paper, "USDC", "500", Some("35")),
            line(4, Mode::Paper, "BTC", "0.5", Some("0.01")),
            line(5, Mode::Paper, "USDT", "9000", Some("0")),
            line(6, Mode::Paper, "", "700", Some("0")),
        ];
        // One was never started, and of another the asset is not known.
        rows[4].state = AgentState::Draft;
        let spent = HashMap::from([
            ((1, Mode::Paper), spend(4, 0, Some("1.25"))),
            // What it cost on Live is not of what it made on paper.
            ((1, Mode::Live), spend(9, 0, Some("80"))),
            ((4, Mode::Paper), spend(2, 0, Some("0.40"))),
        ]);
        let all = together(&state, &mut rows, &spent);
        let told: Vec<_> = all
            .iter()
            .map(|one| {
                let named = (one.mode, one.key.as_str(), one.unit.as_str(), one.agents);
                (named, one.allocated(), one.worth(), one.made(), one.after())
            })
            .collect();
        let some = |text: &str| Some(text.to_owned());
        assert_eq!(
            told,
            [
                (
                    (Mode::Live, "live USD", "USDT", 1),
                    "300.00".to_owned(),
                    some("312.50"),
                    some("+12.50 (+4.17%)"),
                    // No call was made: it cost nothing.
                    some("+12.50"),
                ),
                (
                    (Mode::Paper, "paper USD", "US dollars", 2),
                    "1,500.00".to_owned(),
                    some("1,515.00"),
                    some("+15.00 (+1.00%)"),
                    some("+13.75"),
                ),
                (
                    (Mode::Paper, "paper BTC", "BTC", 1),
                    "0.50".to_owned(),
                    some("0.51000"),
                    some("+0.01000 (+2.00%)"),
                    None,
                ),
            ]
        );
        let not_dollars = "AI cost is in US dollars, and is not taken off";
        assert_eq!(all[2].without, Some(not_dollars));
        assert_eq!((all[0].without, all[1].without), (None, None));
        // The lines name what they are counted in, for the script.
        let of: Vec<Option<&str>> = rows.iter().map(|row| row.of.as_deref()).collect();
        assert_eq!(
            of,
            [
                Some("paper USD"),
                Some("live USD"),
                Some("paper USD"),
                Some("paper BTC"),
                None,
                None
            ]
        );
    }

    /// COST-003: what is left after the cost of AI is not told while a part
    /// of the cost is unknown. Nor is what agents are worth, as long as one
    /// of them holds a position whose price the page has yet to be told.
    #[test]
    fn what_is_not_known_is_not_added_up() {
        let state = testutil::state();
        let worth = |second: Option<&str>, cost: Spend| {
            let mut rows = [
                line(1, Mode::Paper, "USDT", "1000", Some("20")),
                line(2, Mode::Paper, "USDT", "1000", second),
            ];
            let spent = HashMap::from([
                ((1, Mode::Paper), spend(4, 0, Some("1.25"))),
                ((2, Mode::Paper), cost),
            ]);
            let mut all = together(&state, &mut rows, &spent);
            assert_eq!(all.len(), 1);
            all.remove(0)
        };
        let whole = worth(Some("-30"), spend(1, 0, Some("0.75")));
        assert_eq!(whole.after().as_deref(), Some("\u{2212}12.00"));
        assert_eq!((whole.tone(), whole.without), ("fall", None));

        // The cost of one call of two, or of the only one, is not known.
        for cost in [spend(2, 1, Some("0.75")), spend(1, 1, None)] {
            let one = worth(Some("-30"), cost);
            assert_eq!(one.after(), None);
            assert_eq!(one.without, Some("The cost of some AI calls is not known"));
            assert_eq!(one.worth().as_deref(), Some("1,990.00"));
        }

        let holds = worth(None, spend(1, 0, Some("0.75")));
        assert_eq!(
            (holds.worth(), holds.made(), holds.after()),
            (None, None, None)
        );
        assert_eq!(holds.allocated(), "2,000.00");
        // The script counts on from what was made for good.
        let row = line(2, Mode::Paper, "USDT", "1000", None);
        assert_eq!((row.made(), row.share()), (None, None));
        assert_eq!(row.realized, "5".parse().unwrap());
        assert_eq!(row.holding.unwrap().quantity.0, "0.01");
    }

    /// USE-001: the dashboard shows a user who has never started an agent
    /// the three steps to one that runs on paper, and where each stands: in
    /// a word, and the next one is marked for what reads the page aloud.
    #[test]
    fn the_dashboard_shows_the_way_to_a_first_agent() {
        let shown = |guide: Option<Guide>| {
            let page = DashboardPage { guide, ..empty() };
            page.render().unwrap()
        };
        let step = |next: bool, title: &str, class: &str, word: &str| {
            let current = if next { r#" aria-current="step""# } else { "" };
            format!(
                "<li{current}>\n              <strong>{title}</strong> <span class=\"state \
                 {class}\">{word}</span>"
            )
        };
        const KEY: &str = "Store a key of an AI provider.";
        const AGENT: &str = "Create an agent.";
        const START: &str = "Start it.";
        const TO_EDITOR: &str = r#"<a href="/agents/new">Create an agent</a>"#;
        let scout = || Some((7, "Scout".to_owned()));

        // A new account: a key comes first, and nothing leads past it.
        let page = shown(Some(Guide {
            keys: None,
            draft: None,
        }));
        assert!(page.contains(GUIDE), "{page}");
        assert!(page.contains(&step(true, KEY, "next", "Next")), "{page}");
        assert!(
            page.contains(&step(false, AGENT, "later", "Then")),
            "{page}"
        );
        assert!(
            page.contains(&step(false, START, "later", "Then")),
            "{page}"
        );
        assert_eq!(leads(&page, "Store a key"), "/credentials");
        assert!(!page.contains(TO_EDITOR), "{page}");
        // The providers, as their list names them.
        let keys = "<p>An agent decides with your own keys for Claude, Gemini, GPT and Grok. One \
                    key is enough to begin.";
        assert!(page.contains(keys), "{page}");
        assert!(page.contains("needs no Binance key"), "{page}");
        assert_eq!(count(&page, r#" aria-current="step""#), 1, "{page}");

        // With a key: the agent is next.
        let page = shown(Some(Guide {
            keys: Some("Claude and GPT".to_owned()),
            draft: None,
        }));
        assert!(page.contains(&step(false, KEY, "done", "Done")), "{page}");
        assert!(page.contains(&step(true, AGENT, "next", "Next")), "{page}");
        assert!(
            page.contains(&step(false, START, "later", "Then")),
            "{page}"
        );
        assert!(
            page.contains("You hold a valid key for Claude and GPT."),
            "{page}"
        );
        assert_eq!(leads(&page, "Store another key"), "/credentials");
        assert!(page.contains(TO_EDITOR), "{page}");
        assert_eq!(count(&page, r#" aria-current="step""#), 1, "{page}");

        // With a draft: its start is next, on its page.
        let page = shown(Some(Guide {
            keys: Some("Claude".to_owned()),
            draft: scout(),
        }));
        assert!(page.contains(&step(false, KEY, "done", "Done")), "{page}");
        assert!(page.contains(&step(false, AGENT, "done", "Done")), "{page}");
        assert!(page.contains(&step(true, START, "next", "Next")), "{page}");
        assert_eq!(leads(&page, "Open Scout"), "/agents/7");
        assert!(!page.contains(TO_EDITOR), "{page}");

        // A draft whose key was deleted since: the key is next again.
        let page = shown(Some(Guide {
            keys: None,
            draft: scout(),
        }));
        assert!(page.contains(&step(true, KEY, "next", "Next")), "{page}");
        assert!(page.contains(&step(false, AGENT, "done", "Done")), "{page}");
        assert!(
            page.contains(&step(false, START, "later", "Then")),
            "{page}"
        );

        // Once an agent has been started there is no guide.
        let page = shown(None);
        assert!(!page.contains(GUIDE), "{page}");
        assert!(!page.contains(r#"class="steps""#), "{page}");
        assert!(page.contains("<b>You have no agent yet</b>"), "{page}");
    }
}
