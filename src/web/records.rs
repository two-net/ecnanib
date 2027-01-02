//! The records of an agent under the terminal of its page (UI-005), one tab
//! at a time: its position, the orders that rest, its decisions, its closed
//! trades, its AI cost, what is measured of its team, the prompts that it
//! decides with, and its settings.
//!
//! A tab is a link to the same page with another `tab` in its address, so
//! it works without the script and can be kept. Only what the open tab
//! shows is read. With the script, `data-swap` puts it in place.
//!
//! The programming interface tells five of them (API-005), each as the page
//! shows it: [`Tab::TOLD`], by [`Records::told`].

use chrono::{DateTime, Utc};
use sea_orm::{DbErr, prelude::Decimal};
use serde_json::{Value, json};

use super::{
    agents::{Member, Told, members, told},
    costs::InShort,
    cycle::Assets,
    decisions::Line,
    experience::{self, Cell, OF_TEAM},
    orders::{OrderRow, PositionView, TradeRow, holders},
    prompts::{self, RolePrompt},
};
use crate::{
    AppState,
    agents::{self, settings::written, team},
    db::entity::{agent, credential::Service, order, trade},
    decisions,
    experience::lessons,
    orders,
    provider::Role,
};

/// How many events of its history the page of an agent shows.
const HISTORY: u64 = 50;

/// How many of its latest decisions the page of an agent shows.
const LATEST_DECISIONS: u64 = 12;

/// How many of its last closed trades the page of an agent shows.
const LAST_TRADES: u64 = 12;

/// One of the records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    Positions,
    Orders,
    Decisions,
    Trades,
    Cost,
    Experience,
    Prompts,
    Settings,
}

impl Tab {
    pub(super) const ALL: [Self; 8] = [
        Self::Positions,
        Self::Orders,
        Self::Decisions,
        Self::Trades,
        Self::Cost,
        Self::Experience,
        Self::Prompts,
        Self::Settings,
    ];

    /// What the address of a page calls it.
    pub(super) fn slug(self) -> &'static str {
        match self {
            Self::Positions => "positions",
            Self::Orders => "orders",
            Self::Decisions => "decisions",
            Self::Trades => "trades",
            Self::Cost => "cost",
            Self::Experience => "experience",
            Self::Prompts => "prompts",
            Self::Settings => "settings",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Positions => "Positions",
            Self::Orders => "Open orders",
            Self::Decisions => "Decisions",
            Self::Trades => "Trade history",
            Self::Cost => "AI cost",
            Self::Experience => "Experience",
            Self::Prompts => "Prompts",
            Self::Settings => "Settings",
        }
    }

    /// The tab that an address names. One that names none that there is
    /// shows the first.
    pub(super) fn named(slug: Option<&str>) -> Self {
        let mut tabs = Self::ALL.into_iter();
        tabs.find(|tab| Some(tab.slug()) == slug)
            .unwrap_or(Self::Positions)
    }

    /// The records that the programming interface tells (API-005): those of
    /// the Agent detail of Table 4. The orders that rest are told with the
    /// position, and the prompts and the settings are in the pages alone.
    pub(super) const TOLD: [Self; 5] = [
        Self::Positions,
        Self::Decisions,
        Self::Trades,
        Self::Cost,
        Self::Experience,
    ];

    /// The records that a request of the interface names. One that names
    /// none that are told is told the first, as a page is shown it.
    pub(super) fn told(slug: Option<&str>) -> Self {
        let mut tabs = Self::TOLD.into_iter();
        tabs.find(|tab| Some(tab.slug()) == slug)
            .unwrap_or(Self::Positions)
    }
}

/// What the open tab shows.
pub(super) enum Records {
    Positions(Option<Box<PositionView>>),
    Orders(Vec<OrderRow>),
    /// The latest decisions (DEC-014).
    Decisions(Vec<Line>),
    /// The last closed trades, the newest first.
    Trades(Vec<TradeRow>),
    Cost(InShort),
    Experience(TeamView),
    Prompts(Vec<RolePrompt>),
    Settings(SettingsView),
}

impl Records {
    /// What `tab` shows, as the programming interface tells it (API-005),
    /// under the name of the tab. `resting` are the orders that rest for the
    /// agent: they are told with its position, which they protect.
    pub(super) fn told(&self, tab: Tab, resting: &[OrderRow]) -> Value {
        let mut told = match self {
            Self::Positions(position) => json!({
                "position": position.as_ref().map(|position| position.told()),
                "orders": resting.iter().map(OrderRow::told).collect::<Vec<_>>(),
            }),
            Self::Decisions(lines) => json!({
                "decisions": lines.iter().map(Line::told).collect::<Vec<_>>(),
            }),
            Self::Trades(trades) => json!({
                "trades": trades.iter().map(TradeRow::told).collect::<Vec<_>>(),
            }),
            Self::Cost(cost) => cost.told(),
            Self::Experience(team) => team.told(),
            // The interface asks for none of these: see [`Tab::TOLD`].
            Self::Orders(_) | Self::Prompts(_) | Self::Settings(_) => json!({}),
        };
        told["of"] = json!(tab.slug());
        told
    }
}

/// The team of an agent, with what is measured of each model in its role
/// and with the team that this recommends (TEAM-006).
pub(super) struct TeamView {
    pub(super) members: Vec<Member>,
    /// What the figures of a member are, in the order that it has them.
    pub(super) columns: [&'static str; 6],
    /// The roles that the measurements would give to another model, as a
    /// form names them, each with that model. The form that applies the
    /// recommendation sends them back (TEAM-007).
    pub(super) moves: Vec<(&'static str, i64)>,
    /// The provider that holds more than one role (TEAM-008).
    pub(super) shared: Option<Service>,
    /// Whether a recommendation is applied without the user (TEAM-007).
    pub(super) automatic: bool,
    /// How many scored decisions a model needs in a role to be measured.
    pub(super) min_scored: u32,
}

impl TeamView {
    /// The team as the programming interface tells it (API-005). The team
    /// that is recommended is told in words, and not as a form applies it:
    /// the interface changes nothing.
    fn told(&self) -> Value {
        let members = self.members.iter();
        json!({
            "members": members.map(|member| member.told(&self.columns)).collect::<Vec<_>>(),
            "shared": self.shared.map(|provider| provider.to_string()),
            "automatic": self.automatic,
            "min_scored": self.min_scored,
        })
    }
}

pub(super) struct SettingsView {
    pub(super) settings: Vec<(&'static str, String)>,
    /// Whether its mode can change as it is now.
    pub(super) mode_changeable: bool,
    pub(super) can_archive: bool,
    pub(super) history: Vec<Told>,
}

/// What is read of an agent whichever tab is open.
pub(super) struct Held<'a> {
    /// The open position, and what is left of it.
    pub(super) position: Option<&'a (trade::Model, Decimal)>,
    /// The orders that rest or are on their way.
    pub(super) open: &'a [order::Model],
    /// How the prices of its pair are told.
    pub(super) assets: &'a Assets,
}

/// What `tab` shows of `agent`.
pub(super) async fn read(
    state: &AppState,
    agent: &agent::Model,
    tab: Tab,
    held: Held<'_>,
    now: DateTime<Utc>,
) -> Result<Records, DbErr> {
    let db = &state.db;
    let archived = agent.archived_at.is_some();
    Ok(match tab {
        Tab::Positions => Records::Positions(match held.position {
            Some((position, left)) => {
                let models = holders(db, [position]).await?;
                let first_stop = orders::first_stops(db, [position.id]).await?;
                let first_stop = first_stop.get(&position.id).copied();
                let (open, assets) = (held.open, held.assets);
                let view =
                    PositionView::of(agent, position, *left, first_stop, open, &models, assets);
                Some(Box::new(view))
            }
            None => None,
        }),
        Tab::Orders => Records::Orders(
            held.open
                .iter()
                .map(|order| OrderRow::of(order, held.assets))
                .collect(),
        ),
        Tab::Decisions => {
            let decided = decisions::timeline(db, agent.id, None, LATEST_DECISIONS).await?;
            Records::Decisions(decided.iter().map(Line::of).collect())
        }
        Tab::Trades => {
            let trades = orders::closed_trades(db, agent.id, LAST_TRADES).await?;
            let models = holders(db, &trades).await?;
            // TXP-004: what was learned from each.
            let ids = || trades.iter().map(|trade| trade.id);
            let mut lessons = lessons::of_trades(db, ids()).await?;
            let first_stops = orders::first_stops(db, ids()).await?;
            let row = |trade: &trade::Model| {
                let first_stop = first_stops.get(&trade.id).copied();
                let lesson = lessons.remove(&trade.id);
                TradeRow::of(trade, first_stop, lesson, &models, held.assets)
            };
            Records::Trades(trades.iter().map(row).collect())
        }
        Tab::Cost => Records::Cost(InShort::read(state, agent, now).await?),
        Tab::Experience => {
            let review = team::review(db, &state.settings, agent).await?;
            // An archived agent takes no further action: nothing is
            // recommended.
            let moves = match archived {
                true => Vec::new(),
                false => review.moves(),
            };
            let models = review.members.iter().filter_map(|member| {
                let model = member.model.as_ref()?;
                Some((member.role, model.id, model.provider))
            });
            let models: Vec<_> = models.collect();
            let held: Vec<(Role, i64)> = models.iter().map(|(role, id, _)| (*role, *id)).collect();
            let figures = experience::of_team(state, agent, &held).await?;
            let providers = models.iter().map(|(.., provider)| *provider);
            Records::Experience(TeamView {
                shared: team::shared_provider(providers).map(Service::from),
                members: members(state, review, figures, archived, now).await?,
                columns: OF_TEAM,
                moves: moves
                    .into_iter()
                    .map(|(role, model)| (role.slug(), model))
                    .collect(),
                automatic: agent.automatic_roles,
                min_scored: state.settings.team.min_scored_decisions.get(),
            })
        }
        Tab::Prompts => Records::Prompts(prompts::of_agent(state, agent).await?),
        Tab::Settings => {
            let holds = held.position.is_some();
            let changeable = agents::Changeable::of(agent.state, holds);
            let history = agents::history(db, agent.id, HISTORY).await?;
            Records::Settings(SettingsView {
                settings: shown_settings(agent, held.assets),
                mode_changeable: !archived && changeable.market,
                can_archive: !archived && agent.state.is_at_rest() && !holds,
                history: history.iter().filter_map(told).collect(),
            })
        }
    })
}

/// The figures of a member of a team, in the order of [`OF_TEAM`].
pub(super) type Measured = Vec<Cell>;

/// The settings of `agent` as its page lists them (AGT-002).
fn shown_settings(agent: &agent::Model, assets: &Assets) -> Vec<(&'static str, String)> {
    let percent = |value| format!("{}%", written(value));
    // An amount of money, to the cent.
    let budget = |budget: Option<Decimal>| match budget {
        Some(budget) => format!("${budget:.2}"),
        None => "None".to_owned(),
    };
    vec![
        ("Market", agent.market_type.to_string()),
        ("Pair", agent.pair.clone()),
        ("Timeframe", agent.timeframe.to_string()),
        ("Allocated capital", assets.paid(agent.allocated_capital)),
        ("Risk per trade", percent(agent.risk_per_trade_percent)),
        ("Leverage", format!("{}×", agent.leverage)),
        ("Daily loss limit", percent(agent.daily_loss_percent)),
        ("Maximum drawdown", percent(agent.max_drawdown_percent)),
        ("Minimum reward-to-risk", written(agent.min_reward_to_risk)),
        ("Minimum confidence", written(agent.min_confidence)),
        ("Daily AI budget", budget(agent.daily_ai_budget)),
        ("Monthly AI budget", budget(agent.monthly_ai_budget)),
        // DXP-007.
        (
            "Record in prompts",
            if agent.experience_in_prompts {
                "On"
            } else {
                "Off"
            }
            .to_owned(),
        ),
        // TXP-005.
        (
            "Trades and lessons in prompts",
            if agent.lessons_in_prompts {
                "On"
            } else {
                "Off"
            }
            .to_owned(),
        ),
        // ENX-011.
        (
            "Entry experience in prompts",
            if agent.entries_in_prompts {
                "On"
            } else {
                "Off"
            }
            .to_owned(),
        ),
        // SLX-010.
        (
            "Stop-loss experience in prompts",
            if agent.stop_losses_in_prompts {
                "On"
            } else {
                "Off"
            }
            .to_owned(),
        ),
        // TPX-010.
        (
            "Take-profit experience in prompts",
            if agent.take_profits_in_prompts {
                "On"
            } else {
                "Off"
            }
            .to_owned(),
        ),
        // ACX-014.
        (
            "Action experience in prompts",
            if agent.actions_in_prompts {
                "On"
            } else {
                "Off"
            }
            .to_owned(),
        ),
    ]
}
