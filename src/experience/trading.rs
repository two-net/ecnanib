//! The reports of trading experience (TXP-002, TXP-003, TXP-006).
//!
//! [`report`] gives one [`Line`] for each model in each role that it held
//! when a trade was opened: of one user, in one mode, for one agent or for
//! all of them, and for the market type, the timeframe, the pair and the
//! period that a [`Filter`](report::Filter) names (TXP-003). A trade counts
//! by the time that it closed at. Asked [`By::Provider`], the report gives
//! one line for each provider in each role instead (TXP-006).
//!
//! A trade is attributed when it opens (TXP-001): it names the cycle that
//! opened it, and the stances of that cycle say which model held which role.
//! So a trade counts for each of the four roles of that cycle: for the
//! Strategist that proposed it, for the Risk Reviewer that approved it, and
//! for the two analysts whose stances it was entered on. Every closed trade
//! counts, whatever closed it.
//!
//! | Reported | Is |
//! |---|---|
//! | Trades | The closed trades |
//! | Won | The trades whose net result is above 0, of all of them |
//! | Net result | The results of the trades, after their fees and their funding |
//! | Average win, average loss | The net result of a trade that won, and of one that lost |
//! | Profit factor | What the winning trades made for each unit that the losing ones lost. None while none has lost |
//! | Maximum drawdown | The furthest that the net result fell from its highest point, as the trades closed. It starts at 0 |
//! | Average holding time | How long a position was held |
//! | After AI cost | The net result less what the calls to the model cost, where the result is in US dollars |
//!
//! # Money
//!
//! A result is an amount of the quote asset of the pair of its trade, and
//! amounts of different assets are never added up: every figure in money is
//! a [`Money`] of one [`Unit`]. A trade that was opened before the service
//! recorded its asset is counted under its pair, apart from every asset.
//!
//! AI cost is in US dollars, and `experience.usd_quote_assets` names the
//! assets that count as US dollars, one for one. The cost of a model in a
//! role is that of its calls in the decision cycles that the filter counts,
//! whether a trade followed or not, and of its post-trade reviews of the
//! trades that the filter counts. It is of the calls whose cost is known,
//! and a line says how many have none: an unknown cost is never counted as
//! nothing (COST-003). It covers the calls that are still kept (DB-005).
//!
//! The net result after AI cost is told where every trade of a line is in
//! an asset that counts as US dollars. Only then do the results add up to
//! one amount of US dollars, and only then are that amount and the cost of
//! the same cycles. Where a trade is in another asset, the line tells its
//! AI cost and takes it from nothing: the cost of the cycles behind that
//! trade is not set against the results of the others.
//!
//! Paper and Live are never counted together (TXP-003, DXP-008). What is
//! counted is the user's own (ACC-004).

use std::{
    collections::{BTreeMap, HashMap},
    fmt,
};

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, FromQueryResult, QueryFilter, QueryOrder,
    QuerySelect, QueryTrait,
    prelude::{Decimal, Expr},
    sea_query::{ExprTrait, SubQueryStatement},
};

use super::report::{self, By, CallGroup, Filter, Key, Rate, Subject};
use crate::{
    config::ExperienceSettings,
    db::entity::{
        agent::Mode,
        ai_call, experience_score, order,
        trade::{self, Direction},
    },
    provider::{ProviderId, Role},
};

/// What an amount of money is an amount of.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unit {
    /// An asset, such as `USDT`: the quote asset of the pair of a trade.
    Asset(String),
    /// The quote asset of this pair, whatever it is: of a trade that
    /// recorded none. It is apart from every asset, so that nothing is added
    /// up that may not be.
    QuoteOf(String),
}

impl Unit {
    /// What the amounts of a trade of `pair` are of.
    pub fn of(quote_asset: Option<String>, pair: &str) -> Self {
        match quote_asset {
            Some(asset) => Self::Asset(asset),
            None => Self::QuoteOf(pair.to_owned()),
        }
    }
}

impl fmt::Display for Unit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Asset(asset) => formatter.write_str(asset),
            Self::QuoteOf(pair) => write!(formatter, "quote asset of {pair}"),
        }
    }
}

/// A closed trade, as a report counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    pub unit: Unit,
    /// Its result after its fees and its funding.
    pub net: Decimal,
    /// What its position was worth when it was opened.
    pub worth: Decimal,
    /// What it stood to lose then, at its first stop-loss: see [`risked`].
    /// None where that is not known, or not asked for.
    pub risked: Option<Decimal>,
    /// How long its position was held.
    pub held: TimeDelta,
}

/// What a trade came to: its result after its fees and its funding.
pub fn net(result: Decimal, fees: Decimal, funding: Decimal) -> Decimal {
    result - fees - funding
}

/// What a position of `quantity` that was opened at `entry` stood to lose at
/// the stop-loss `stop`, before fees: one risk unit of its trade. None where
/// the entry was filled at the stop-loss or beyond it: then nothing was at
/// risk that a result could be measured by.
pub fn risked(
    direction: Direction,
    quantity: Decimal,
    entry: Decimal,
    stop: Decimal,
) -> Option<Decimal> {
    let lost = match direction {
        Direction::Long => entry - stop,
        Direction::Short => stop - entry,
    };
    Some(quantity * lost).filter(|risked| *risked > Decimal::ZERO)
}

/// What the trades of one unit came to (TXP-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Money {
    pub unit: Unit,
    pub trades: u64,
    /// What a position was worth when it was opened, on average. What the
    /// trades came to is written as finely as that asks for.
    pub worth: Decimal,
    /// The trades that won: whose net result is above 0.
    pub won: u64,
    /// The trades that lost: whose net result is below 0.
    pub lost: u64,
    /// The net results of the trades, added up.
    pub net: Decimal,
    /// The net result of a winning trade, on average. None while none won.
    pub average_win: Option<Decimal>,
    /// The net result of a losing trade, on average: below 0. None while
    /// none lost.
    pub average_loss: Option<Decimal>,
    /// What the winning trades made for each unit that the losing ones
    /// lost. None while none lost.
    pub profit_factor: Option<Decimal>,
    /// The furthest that the net result fell from its highest point, which
    /// is 0 before the first trade. 0 if it never fell.
    pub max_drawdown: Decimal,
}

/// What a set of closed trades came to (TXP-002).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Figures {
    pub trades: u64,
    /// The trades that won, of all of them.
    pub wins: Rate,
    /// How long a position was held on average, to the second. None of no
    /// trade.
    pub average_holding: Option<TimeDelta>,
    /// The net result of a trade in risk units, on average, and how many
    /// trades that is of: those that it is known of what they risked. None
    /// if it is of none. It has no unit, so it is of the trades in every
    /// asset.
    pub in_risk_units: Option<(Decimal, u64)>,
    /// What the trades came to in each unit, in the order of the units.
    pub money: Vec<Money>,
}

/// What `trades` came to. They are in the order that they closed in: a
/// drawdown is of that order.
pub fn figures(trades: &[Closed]) -> Figures {
    /// The trades of one unit, as they are added up.
    #[derive(Default)]
    struct Sum {
        trades: u64,
        worth: Decimal,
        net: Decimal,
        won: (u64, Decimal),
        lost: (u64, Decimal),
        highest: Decimal,
        max_drawdown: Decimal,
    }

    let mut sums: BTreeMap<&Unit, Sum> = BTreeMap::new();
    let (mut wins, mut held) = (0, TimeDelta::zero());
    let mut in_risk_units = (0, Decimal::ZERO);
    for trade in trades {
        held += trade.held;
        if let Some(risked) = trade.risked {
            in_risk_units = (in_risk_units.0 + 1, in_risk_units.1 + trade.net / risked);
        }
        let sum = sums.entry(&trade.unit).or_default();
        sum.trades += 1;
        sum.worth += trade.worth;
        sum.net += trade.net;
        if trade.net > Decimal::ZERO {
            wins += 1;
            sum.won = (sum.won.0 + 1, sum.won.1 + trade.net);
        } else if trade.net < Decimal::ZERO {
            sum.lost = (sum.lost.0 + 1, sum.lost.1 + trade.net);
        }
        sum.highest = sum.highest.max(sum.net);
        sum.max_drawdown = sum.max_drawdown.max(sum.highest - sum.net);
    }
    let count = u64::try_from(trades.len()).unwrap_or(u64::MAX);
    let average = |(count, sum): (u64, Decimal)| (count > 0).then(|| sum / Decimal::from(count));
    let money = sums
        .into_iter()
        .map(|(unit, sum)| Money {
            unit: unit.clone(),
            trades: sum.trades,
            worth: average((sum.trades, sum.worth)).unwrap_or_default(),
            won: sum.won.0,
            lost: sum.lost.0,
            net: sum.net,
            average_win: average(sum.won),
            average_loss: average(sum.lost),
            profit_factor: (sum.lost.0 > 0).then(|| sum.won.1 / -sum.lost.1),
            max_drawdown: sum.max_drawdown,
        })
        .collect();
    Figures {
        trades: count,
        wins: Rate {
            part: wins,
            of: count,
        },
        average_holding: i32::try_from(trades.len())
            .ok()
            .filter(|count| *count > 0)
            .map(|count| TimeDelta::seconds((held / count).num_seconds())),
        in_risk_units: average(in_risk_units).map(|average| (average, in_risk_units.0)),
        money,
    }
}

/// What the calls to a model in a role cost (TXP-002), in US dollars: its
/// calls in the decision cycles that a filter counts, and its post-trade
/// reviews of the trades that the filter counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AiCost {
    /// The cost of the calls whose cost is known. None if that of none is.
    pub known: Option<Decimal>,
    /// The calls whose cost is not known. `known` leaves them out.
    pub unpriced_calls: u64,
}

impl AiCost {
    /// The cost of the calls of `groups`, taken together.
    fn of(groups: [Option<&CallGroup>; 2]) -> Self {
        let mut cost = Self::default();
        for group in groups.into_iter().flatten() {
            cost.unpriced_calls += report::count(group.calls - group.priced);
            if let Some(known) = group.cost {
                cost.known = Some(cost.known.unwrap_or_default() + known);
            }
        }
        cost
    }
}

/// The trades of a line whose unit counts as US dollars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dollars {
    /// Their net results, added up.
    pub net: Decimal,
    pub trades: u64,
}

/// What is measured of the trades that one model held one role for when
/// they were opened (TXP-002), or one provider (TXP-006).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub role: Role,
    pub subject: Subject,
    pub figures: Figures,
    pub ai_cost: AiCost,
    /// None if no trade is in an asset that counts as US dollars.
    pub dollars: Option<Dollars>,
}

impl Line {
    /// How many trades are in an asset that does not count as US dollars.
    pub fn in_other_assets(&self) -> u64 {
        self.figures.trades - self.dollars.map_or(0, |dollars| dollars.trades)
    }

    /// The net result after AI cost, in US dollars. None where a trade is
    /// in an asset that does not count as US dollars: the results then add
    /// up to no amount of US dollars, and the cost, which is of every cycle
    /// that the line counts, is taken from no part of them. None too where
    /// no cost is known: an unknown cost is not taken as nothing
    /// (COST-003).
    pub fn after_ai_cost(&self) -> Option<Decimal> {
        if self.in_other_assets() > 0 {
            return None;
        }
        Some(self.dollars?.net - self.ai_cost.known?)
    }
}

/// The stance at entry of one closed trade, with the trade.
#[derive(FromQueryResult)]
struct Entry {
    role: Role,
    provider: ProviderId,
    provider_model_id: i64,
    pair: String,
    quote_asset: Option<String>,
    direction: Direction,
    quantity: Decimal,
    entry_price: Decimal,
    /// The stop-loss that it was opened with.
    first_stop: Option<Decimal>,
    result: Decimal,
    fees: Decimal,
    funding: Decimal,
    opened_at: DateTime<Utc>,
    closed_at: DateTime<Utc>,
}

/// What is measured of the closed trades of the user `user_id`, as `filter`
/// counts them: a line for each role and model, or for each role and
/// provider, in the order of the roles and then of the providers.
/// `settings` name the assets that count as US dollars.
pub async fn report(
    db: &impl ConnectionTrait,
    user_id: i64,
    filter: &Filter,
    by: By,
    settings: &ExperienceSettings,
) -> Result<Vec<Line>, DbErr> {
    use experience_score::Column as Score;
    use trade::Column as Trade;

    let of_trade = |column: Trade| Expr::col((trade::Entity, column));
    // As the order that opened it asked for it: the one of the trade is the
    // one in force, which may have been moved.
    let first_stop: SubQueryStatement = order::Entity::find()
        .select_only()
        .column(order::Column::StopLoss)
        .filter(Expr::col((order::Entity, order::Column::TradeId)).eq(of_trade(Trade::Id)))
        .filter(order::Column::StopLoss.is_not_null())
        .limit(1)
        .into_query()
        .into();
    let entries: Vec<Entry> = filter
        .entries(user_id)
        .select_only()
        .column(Score::Role)
        .column(Score::Provider)
        .column(Score::ProviderModelId)
        .column_as(of_trade(Trade::Pair), "pair")
        .column_as(of_trade(Trade::QuoteAsset), "quote_asset")
        .column_as(of_trade(Trade::Direction), "direction")
        .column_as(of_trade(Trade::Quantity), "quantity")
        .column_as(of_trade(Trade::EntryPrice), "entry_price")
        .column_as(Expr::from(first_stop), "first_stop")
        .column_as(of_trade(Trade::Result), "result")
        .column_as(of_trade(Trade::Fees), "fees")
        .column_as(of_trade(Trade::Funding), "funding")
        .column_as(of_trade(Trade::OpenedAt), "opened_at")
        .column_as(of_trade(Trade::ClosedAt), "closed_at")
        // In the order that they closed in: see `figures`.
        .order_by_asc(of_trade(Trade::ClosedAt))
        .order_by_asc(of_trade(Trade::Id))
        .into_model()
        .all(db)
        .await?;
    let mut closed: HashMap<Key, Vec<Closed>> = HashMap::new();
    for entry in entries {
        let model = match by {
            By::Model => entry.provider_model_id,
            By::Provider => 0,
        };
        let (quantity, price) = (entry.quantity, entry.entry_price);
        let trade = Closed {
            unit: Unit::of(entry.quote_asset, &entry.pair),
            net: net(entry.result, entry.fees, entry.funding),
            worth: quantity * price,
            risked: entry
                .first_stop
                .and_then(|stop| risked(entry.direction, quantity, price, stop)),
            held: entry.closed_at - entry.opened_at,
        };
        let key = (entry.role, entry.provider, model);
        closed.entry(key).or_default().push(trade);
    }

    let (decision, review) = (
        ai_call::Purpose::Decision,
        ai_call::Purpose::PostTradeReview,
    );
    let decisions = report::calls(db, user_id, filter.stances(user_id), decision, by).await?;
    let reviews = report::calls(db, user_id, filter.entered(user_id), review, by).await?;
    let mut subjects = report::subjects(db, by, closed.keys().copied()).await?;

    let mut lines: Vec<Line> = closed
        .into_iter()
        .filter_map(|(key, trades)| {
            let figures = figures(&trades);
            Some(Line {
                role: key.0,
                subject: subjects.remove(&key)?,
                dollars: dollars(&figures.money, settings),
                figures,
                ai_cost: AiCost::of([decisions.get(&key), reviews.get(&key)]),
            })
        })
        .collect();
    lines.sort_by_key(|line| report::place(line.role, &line.subject));
    Ok(lines)
}

/// A closed trade of an agent, as the dashboard counts it.
#[derive(FromQueryResult)]
struct OfAgent {
    agent_id: i64,
    mode: Mode,
    pair: String,
    quote_asset: Option<String>,
    quantity: Decimal,
    entry_price: Decimal,
    result: Decimal,
    fees: Decimal,
    funding: Decimal,
    opened_at: DateTime<Utc>,
    closed_at: DateTime<Utc>,
}

/// What the closed trades of each of `agents` came to, ever: for each mode
/// that the agent closed a trade in, Paper before Live. The two are never
/// taken together (TXP-003). An agent that has closed no trade is not in
/// it.
///
/// The dashboard shows it (UI-005). Whose the agents are is for the caller
/// to see to.
pub async fn of_agents(
    db: &impl ConnectionTrait,
    agents: &[i64],
) -> Result<HashMap<i64, Vec<(Mode, Figures)>>, DbErr> {
    let traded: Vec<OfAgent> = trade::Entity::find()
        .select_only()
        .columns([
            trade::Column::AgentId,
            trade::Column::Mode,
            trade::Column::Pair,
            trade::Column::QuoteAsset,
            trade::Column::Quantity,
            trade::Column::EntryPrice,
            trade::Column::Result,
            trade::Column::Fees,
            trade::Column::Funding,
            trade::Column::OpenedAt,
            trade::Column::ClosedAt,
        ])
        .filter(trade::Column::AgentId.is_in(agents.iter().copied()))
        .filter(trade::Column::ClosedAt.is_not_null())
        .filter(trade::Column::Result.is_not_null())
        // In the order that they closed in: see `figures`.
        .order_by_asc(trade::Column::ClosedAt)
        .order_by_asc(trade::Column::Id)
        .into_model()
        .all(db)
        .await?;
    let mut closed: HashMap<(i64, Mode), Vec<Closed>> = HashMap::new();
    for trade in traded {
        let counted = Closed {
            unit: Unit::of(trade.quote_asset, &trade.pair),
            net: net(trade.result, trade.fees, trade.funding),
            worth: trade.quantity * trade.entry_price,
            risked: None,
            held: trade.closed_at - trade.opened_at,
        };
        let key = (trade.agent_id, trade.mode);
        closed.entry(key).or_default().push(counted);
    }
    let mut of_agents: HashMap<i64, Vec<(Mode, Figures)>> = HashMap::new();
    for mode in [Mode::Paper, Mode::Live] {
        for ((agent, _), trades) in closed.iter().filter(|((_, of), _)| *of == mode) {
            let came_to = (mode, figures(trades));
            of_agents.entry(*agent).or_default().push(came_to);
        }
    }
    Ok(of_agents)
}

/// The trades of `money` whose unit counts as US dollars, taken together.
pub(crate) fn dollars(money: &[Money], settings: &ExperienceSettings) -> Option<Dollars> {
    let counted = |money: &&Money| match &money.unit {
        Unit::Asset(asset) => settings.counts_as_dollars(asset),
        Unit::QuoteOf(_) => false,
    };
    let mut counted = money.iter().filter(counted).peekable();
    counted.peek()?;
    Some(counted.fold(
        Dollars {
            net: Decimal::ZERO,
            trades: 0,
        },
        |sum, money| Dollars {
            net: sum.net + money.net,
            trades: sum.trades + money.trades,
        },
    ))
}

#[cfg(test)]
pub mod tests {
    use sea_orm::{
        ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set,
    };

    use super::*;
    use crate::{
        agents::tests::now,
        db::{
            entity::{
                agent::{self, Mode},
                decision,
            },
            testing,
        },
        experience::report::tests::{Seeded, seeded},
        testutil,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn usdt() -> Unit {
        Unit::Asset("USDT".to_owned())
    }

    /// Trades of `unit` that came to `nets`, each held for an hour.
    fn trades(unit: &Unit, nets: &[&str]) -> Vec<Closed> {
        let trade = |net: &&str| Closed {
            unit: unit.clone(),
            net: decimal(net),
            worth: decimal("1000"),
            risked: None,
            held: TimeDelta::hours(1),
        };
        nets.iter().map(trade).collect()
    }

    /// TXP-002: the trades, the share that won, the net result, the average
    /// win and loss, the profit factor and the maximum drawdown.
    #[test]
    fn closed_trades_are_added_up() {
        let figures = figures(&trades(&usdt(), &["10", "-4", "6", "-8", "-3", "2"]));
        assert_eq!(figures.trades, 6);
        assert_eq!(figures.wins, Rate { part: 3, of: 6 });
        assert_eq!(figures.average_holding, Some(TimeDelta::hours(1)));
        // The net result stood at 10, 6, 12, 4, 1 and 3: it fell furthest
        // from 12 to 1.
        assert_eq!(
            figures.money,
            [Money {
                unit: usdt(),
                trades: 6,
                worth: decimal("1000"),
                won: 3,
                lost: 3,
                net: decimal("3"),
                average_win: Some(decimal("6")),
                average_loss: Some(decimal("-5")),
                profit_factor: Some(decimal("1.2")),
                max_drawdown: decimal("11"),
            }]
        );
    }

    /// A trade is measured by what it stood to lose at its first stop-loss,
    /// whichever way it went. A position that was filled at its stop-loss or
    /// beyond it risked nothing that can be measured by.
    #[test]
    fn a_result_is_measured_by_what_was_risked() {
        let risked = |direction, entry: &str, stop: &str| {
            risked(direction, decimal("0.02"), decimal(entry), decimal(stop))
        };
        let long = risked(Direction::Long, "50000", "49000");
        assert_eq!(long, Some(decimal("20")));
        let short = risked(Direction::Short, "50000", "50400");
        assert_eq!(short, Some(decimal("8")));
        assert_eq!(risked(Direction::Long, "49000", "49000"), None);
        assert_eq!(risked(Direction::Short, "50500", "50400"), None);

        // On average, of the trades that it is known of: +1.25, -1 and -0.5.
        let mut closed = trades(&usdt(), &["25", "-8", "-10", "40"]);
        closed[0].risked = long;
        closed[1].risked = short;
        closed[2].risked = long;
        let average = figures(&closed).in_risk_units.unwrap();
        assert_eq!((average.0.round_dp(4), average.1), (decimal("-0.0833"), 3));
        assert_eq!(figures(&closed[3..]).in_risk_units, None);
        assert_eq!(figures(&[]).in_risk_units, None);
    }

    /// The highest point of a net result is 0 before the first trade: what
    /// is lost from the start is a drawdown.
    #[test]
    fn a_drawdown_is_measured_from_the_highest_point() {
        let of = |nets: &[&str]| figures(&trades(&usdt(), nets)).money.remove(0);
        let lost = of(&["-5", "-5", "3"]);
        assert_eq!(
            (lost.net, lost.max_drawdown),
            (decimal("-7"), decimal("10"))
        );
        // It never fell.
        let rose = of(&["1", "2", "0", "4"]);
        assert_eq!(rose.max_drawdown, Decimal::ZERO);
        // The furthest fall counts, and a later, smaller one does not.
        let twice = of(&["8", "-6", "9", "-2", "1"]);
        assert_eq!(twice.max_drawdown, decimal("6"));
        // The order of the trades decides it.
        let sooner = of(&["-6", "8", "-2", "9", "1"]);
        assert_eq!(sooner.max_drawdown, decimal("6"));
        let later = of(&["8", "9", "1", "-6", "-2"]);
        assert_eq!(later.max_drawdown, decimal("8"));
    }

    /// A profit factor is of what was lost: while nothing was, there is
    /// none. A trade that came to nothing neither won nor lost.
    #[test]
    fn a_profit_factor_needs_a_loss() {
        let of = |nets: &[&str]| figures(&trades(&usdt(), nets));
        let won = of(&["3", "5"]);
        assert_eq!(won.wins, Rate { part: 2, of: 2 });
        let money = &won.money[0];
        assert_eq!(
            (money.average_win, money.average_loss, money.profit_factor),
            (Some(decimal("4")), None, None)
        );

        let lost = of(&["-3", "-5"]);
        assert_eq!(lost.wins, Rate { part: 0, of: 2 });
        let money = &lost.money[0];
        assert_eq!(
            (money.average_win, money.average_loss, money.profit_factor),
            (None, Some(decimal("-4")), Some(Decimal::ZERO))
        );
        assert_eq!(money.max_drawdown, decimal("8"));

        let even = of(&["0", "4", "-2"]);
        assert_eq!(even.wins, Rate { part: 1, of: 3 });
        let money = &even.money[0];
        assert_eq!((money.trades, money.won, money.lost), (3, 1, 1));
        assert_eq!(
            (money.average_win, money.average_loss, money.profit_factor),
            (Some(decimal("4")), Some(decimal("-2")), Some(decimal("2")))
        );

        let none = of(&[]);
        assert_eq!((none.trades, none.wins), (0, Rate::default()));
        assert_eq!(none.average_holding, None);
        assert!(none.money.is_empty());
    }

    /// Amounts of different assets are never added up, and a trade that
    /// recorded no asset is apart from every asset. What has no unit is of
    /// all the trades: how many won, and how long they were held.
    #[test]
    fn each_unit_is_added_up_apart() {
        let (btc, unknown) = (
            Unit::Asset("BTC".to_owned()),
            Unit::QuoteOf("ETHUSDT".to_owned()),
        );
        assert_eq!(Unit::of(Some("BTC".to_owned()), "ETHBTC"), btc);
        assert_eq!(Unit::of(None, "ETHUSDT"), unknown);
        assert_eq!(
            (usdt().to_string(), unknown.to_string()),
            ("USDT".to_owned(), "quote asset of ETHUSDT".to_owned())
        );

        let mut mixed = trades(&usdt(), &["10", "-4"]);
        mixed.insert(1, trades(&btc, &["-0.002"]).remove(0));
        mixed.extend(trades(&unknown, &["7"]));
        mixed.extend(trades(&btc, &["0.001"]));
        mixed[0].held = TimeDelta::seconds(30);
        mixed[4].held = TimeDelta::seconds(61);
        let figures = figures(&mixed);
        assert_eq!(figures.trades, 5);
        assert_eq!(figures.wins, Rate { part: 3, of: 5 });
        // Three hours and 91 seconds over five trades, to the second.
        assert_eq!(figures.average_holding, Some(TimeDelta::seconds(2178)));
        let told: Vec<(&Unit, u64, Decimal, Decimal)> = figures
            .money
            .iter()
            .map(|money| (&money.unit, money.trades, money.net, money.max_drawdown))
            .collect();
        assert_eq!(
            told,
            [
                (&btc, 2, decimal("-0.001"), decimal("0.002")),
                (&usdt(), 2, decimal("6"), decimal("4")),
                (&unknown, 1, decimal("7"), Decimal::ZERO),
            ]
        );

        // TXP-002: what counts as US dollars, one for one.
        let settings = testutil::settings().experience;
        let counted = dollars(&figures.money, &settings).unwrap();
        assert_eq!((counted.net, counted.trades), (decimal("6"), 2));
        let usdc = trades(&Unit::Asset("USDC".to_owned()), &["1.5"]);
        mixed.extend(usdc);
        let counted = dollars(&super::figures(&mixed).money, &settings).unwrap();
        assert_eq!((counted.net, counted.trades), (decimal("7.5"), 3));
        let others = super::figures(&trades(&btc, &["1"]));
        assert_eq!(dollars(&others.money, &settings), None);
        // A pair that ends in the name of a dollar asset is no dollar asset.
        let unrecorded = super::figures(&trades(&Unit::QuoteOf("USDT".to_owned()), &["1"]));
        assert_eq!(dollars(&unrecorded.money, &settings), None);
    }

    /// TXP-002, COST-003: the result after AI cost is of a known cost, and
    /// of trades that are all in US dollars. The cost is of every cycle
    /// that a line counts: it is not taken from the results of some of its
    /// trades.
    #[test]
    fn the_result_after_ai_cost_needs_dollars_and_a_known_cost() {
        let settings = testutil::settings().experience;
        let line = |trades: &[Closed], known: Option<&str>| {
            let figures = figures(trades);
            Line {
                role: Role::Strategist,
                subject: Subject::Provider(ProviderId::Gpt),
                dollars: dollars(&figures.money, &settings),
                figures,
                ai_cost: AiCost {
                    known: known.map(decimal),
                    unpriced_calls: 2,
                },
            }
        };
        let after = |trades: &[Closed], known| line(trades, known).after_ai_cost();
        let usdc = Unit::Asset("USDC".to_owned());
        let btc = Unit::Asset("BTC".to_owned());
        let won = trades(&usdt(), &["28.5", "-11"]);
        assert_eq!(after(&won, Some("9.12")), Some(decimal("8.38")));
        assert_eq!(
            after(&trades(&usdt(), &["-2"]), Some("0.5")),
            Some(decimal("-2.5"))
        );
        // Two assets that both count as US dollars, one for one.
        let both = [won.clone(), trades(&usdc, &["1.5"])].concat();
        assert_eq!(line(&both, None).in_other_assets(), 0);
        assert_eq!(after(&both, Some("9")), Some(decimal("10")));
        // No cost is known.
        assert_eq!(after(&won, None), None);
        // A trade in another asset, or in none that was recorded.
        let mixed = [won.clone(), trades(&btc, &["0.001"])].concat();
        assert_eq!(line(&mixed, None).in_other_assets(), 1);
        assert_eq!(after(&mixed, Some("9.12")), None);
        let unrecorded = trades(&Unit::QuoteOf("BTCUSDT".to_owned()), &["6", "1"]);
        assert_eq!(line(&unrecorded, None).in_other_assets(), 2);
        assert_eq!(after(&unrecorded, Some("9.12")), None);
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// The cycle of `agent` in `mode` that decided `hour` hours after
    /// [`now`].
    pub async fn cycle(
        db: &DatabaseConnection,
        agent: &agent::Model,
        mode: Mode,
        hour: i64,
    ) -> decision::Model {
        decision::Entity::find()
            .filter(decision::Column::AgentId.eq(agent.id))
            .filter(decision::Column::Mode.eq(mode))
            .filter(decision::Column::CandleCloseAt.eq(now() + TimeDelta::hours(hour)))
            .one(db)
            .await
            .unwrap()
            .expect("the cycle is seeded")
    }

    /// Records the trade that `cycle` opened, on BTCUSDT. It closed at
    /// `closed` hours after [`now`], with `result` before fees of 1 and
    /// funding of 0.5, or is still open. `asset` is the quote asset that it
    /// recorded.
    pub async fn traded(
        db: &DatabaseConnection,
        cycle: &decision::Model,
        asset: Option<&str>,
        closed: Option<(i64, &str)>,
    ) -> trade::Model {
        let closed_at = closed.map(|(hour, _)| now() + TimeDelta::hours(hour));
        trade::ActiveModel {
            user_id: Set(cycle.user_id),
            agent_id: Set(cycle.agent_id),
            mode: Set(cycle.mode),
            market_type: Set(crate::exchange::MarketType::Spot),
            pair: Set("BTCUSDT".to_owned()),
            quote_asset: Set(asset.map(str::to_owned)),
            direction: Set(trade::Direction::Long),
            entry_decision_id: Set(Some(cycle.id)),
            strategist_model_id: Set(None),
            risk_reviewer_model_id: Set(None),
            quantity: Set(decimal("0.015")),
            entry_price: Set(decimal("67123.4")),
            exit_price: Set(closed.map(|_| decimal("67500"))),
            result: Set(closed.map(|(_, result)| decimal(result))),
            fees: Set(decimal("1")),
            funding: Set(decimal("0.5")),
            opened_at: Set(cycle.candle_close_at),
            closed_at: Set(closed_at),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap()
    }

    /// The trades of the experience that [`seeded`] holds. Hours count from
    /// [`now`].
    ///
    /// | Opened by the cycle of | Closed at hour | Net result |
    /// |---|---|---|
    /// | Ada's first agent at hour 0, on paper | 2 | 28.5 USDT |
    /// | the same at hour 4 | 5 | -11 USDT |
    /// | the same at hour 2 | still open | |
    /// | the same at hour 6, with real funds | 7 | 4 USDT |
    /// | Ada's second agent at hour 8 | 12 | 6, of an asset that is not recorded |
    /// | Grace's agent at hour 0 | 1 | -100 USDT |
    pub async fn seeded_trades() -> Seeded {
        let seeded = seeded().await;
        seed_trades(&seeded).await;
        seeded
    }

    /// Records those trades for the experience that `seeded` holds.
    pub async fn seed_trades(seeded: &Seeded) {
        let db = &seeded.state.db;
        let (paper, live) = (Mode::Paper, Mode::Live);
        let usdt = Some("USDT");
        for (agent, mode, hour, asset, closed) in [
            (&seeded.agent, paper, 0, usdt, Some((2, "30"))),
            (&seeded.agent, paper, 4, usdt, Some((5, "-9.5"))),
            (&seeded.agent, paper, 2, usdt, None),
            (&seeded.agent, live, 6, usdt, Some((7, "5.5"))),
            (&seeded.second, paper, 8, None, Some((12, "7.5"))),
            (&seeded.graces, paper, 0, usdt, Some((1, "-98.5"))),
        ] {
            let cycle = cycle(db, agent, mode, hour).await;
            traded(db, &cycle, asset, closed).await;
        }
    }

    /// Records that `opened` was entered with the stop-loss `stop`, which
    /// was moved to 67,200 since.
    async fn entered_with(
        db: &DatabaseConnection,
        opened: trade::Model,
        stop: &str,
    ) -> trade::Model {
        order::ActiveModel {
            user_id: Set(opened.user_id),
            agent_id: Set(opened.agent_id),
            decision_id: Set(opened.entry_decision_id),
            trade_id: Set(Some(opened.id)),
            mode: Set(opened.mode),
            market_type: Set(opened.market_type),
            pair: Set(opened.pair.clone()),
            client_order_id: Set(format!("entry-of-{}", opened.id)),
            side: Set(order::Side::Buy),
            kind: Set(order::Kind::Market),
            reduce_only: Set(false),
            quantity: Set(opened.quantity),
            state: Set(order::State::Filled),
            filled_quantity: Set(opened.quantity),
            average_price: Set(Some(opened.entry_price)),
            external: Set(false),
            stop_loss: Set(Some(decimal(stop))),
            created_at: Set(opened.opened_at),
            updated_at: Set(opened.opened_at),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap();
        let mut moved: trade::ActiveModel = opened.into();
        moved.stop_loss = Set(Some(decimal("67200")));
        moved.update(db).await.unwrap()
    }

    /// The role and the provider of each line, in their order.
    fn of(lines: &[Line]) -> Vec<(Role, ProviderId)> {
        lines
            .iter()
            .map(|line| (line.role, line.subject.provider()))
            .collect()
    }

    /// TXP-001, TXP-002: a closed trade counts for each model that held a
    /// role in the cycle that opened it, with what it came to and what the
    /// model cost.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_report_measures_the_trades_of_each_model_in_each_role() {
        use ProviderId::{Claude, Gemini, Gpt};
        use Role::{MarketAnalyst, RiskReviewer, Strategist};

        let _turn = testing::TURN.lock().await;
        let seeded = seeded_trades().await;
        let db = &seeded.state.db;
        let settings = &seeded.state.settings.experience;
        let [gemini, _, gpt, claude] = &seeded.team;
        let filter = Filter {
            agent: Some(seeded.agent.id),
            ..Filter::of(Mode::Paper)
        };
        // The first of its trades was entered with a stop-loss 1,000 below
        // its entry: it stood to lose 15, and made 28.5.
        let first = trade::Entity::find()
            .filter(trade::Column::Result.eq(decimal("30")))
            .one(db)
            .await
            .unwrap()
            .unwrap();
        let first = entered_with(db, first, "66123.4").await;
        // The stop-loss was moved up later. That changes nothing of what was
        // risked.
        assert_eq!(first.stop_loss, Some(decimal("67200")));
        let in_risk_units = Some((decimal("1.9"), 1));
        let lines = report(db, seeded.ada.id, &filter, By::Model, settings)
            .await
            .unwrap();
        assert_eq!(
            of(&lines),
            [
                (MarketAnalyst, Gemini),
                (Strategist, Gpt),
                (RiskReviewer, Claude)
            ],
            "{lines:?}"
        );
        let of_model = |model| Subject::Model(Box::new(Clone::clone(model)));

        // The Market Analyst was asked at hour 0 alone: the one trade of
        // that cycle is its own. None of its calls is kept, so that nothing
        // is known of its cost.
        let one = Money {
            unit: usdt(),
            trades: 1,
            worth: decimal("1006.851"),
            won: 1,
            lost: 0,
            net: decimal("28.5"),
            average_win: Some(decimal("28.5")),
            average_loss: None,
            profit_factor: None,
            max_drawdown: Decimal::ZERO,
        };
        assert_eq!(
            lines[0],
            Line {
                role: MarketAnalyst,
                subject: of_model(gemini),
                figures: Figures {
                    trades: 1,
                    wins: Rate { part: 1, of: 1 },
                    average_holding: Some(TimeDelta::hours(2)),
                    in_risk_units,
                    money: vec![one],
                },
                ai_cost: AiCost::default(),
                dollars: Some(Dollars {
                    net: decimal("28.5"),
                    trades: 1,
                }),
            }
        );
        assert_eq!(lines[0].after_ai_cost(), None);

        // The Strategist proposed both trades that closed. The one that is
        // still open is not counted.
        let both = Money {
            unit: usdt(),
            trades: 2,
            worth: decimal("1006.851"),
            won: 1,
            lost: 1,
            net: decimal("17.5"),
            average_win: Some(decimal("28.5")),
            average_loss: Some(decimal("-11")),
            profit_factor: Some(decimal("28.5") / decimal("11")),
            max_drawdown: decimal("11"),
        };
        let figures = Figures {
            trades: 2,
            wins: Rate { part: 1, of: 2 },
            average_holding: Some(TimeDelta::minutes(90)),
            // That of the first alone: the other holds no entry order.
            in_risk_units,
            money: vec![both],
        };
        let strategist = &lines[1];
        assert_eq!(strategist.subject, of_model(gpt));
        assert_eq!(strategist.figures, figures);
        // What it cost: 0.12 for its calls in six cycles, whether a trade
        // followed or not, and 9 for the review of the first trade. Its
        // three calls without a cost are left out, and told (COST-003).
        assert_eq!(
            strategist.ai_cost,
            AiCost {
                known: Some(decimal("9.12")),
                unpriced_calls: 3,
            }
        );
        assert_eq!(strategist.after_ai_cost(), Some(decimal("8.38")));

        // The Risk Reviewer approved both: the same trades, and its own
        // cost.
        let reviewer = &lines[2];
        assert_eq!(reviewer.subject, of_model(claude));
        assert_eq!(reviewer.figures, figures);
        assert_eq!(
            reviewer.ai_cost,
            AiCost {
                known: Some(decimal("0.025")),
                unpriced_calls: 0,
            }
        );
        assert_eq!(reviewer.after_ai_cost(), Some(decimal("17.475")));
    }

    /// TXP-003, TXP-006: a report is of one agent or of all, of Paper or of
    /// Live, narrowed by role, market type, timeframe, pair and period, and
    /// by model or by provider. It holds nothing of another user (ACC-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_report_counts_the_trades_that_its_filter_names() {
        use ProviderId::{Claude, Gemini, Gpt};
        use Role::{MarketAnalyst, RiskReviewer, Strategist};

        let _turn = testing::TURN.lock().await;
        let seeded = seeded_trades().await;
        let db = &seeded.state.db;
        let settings = &seeded.state.settings.experience;
        let ada = seeded.ada.id;
        let paper = Filter::of(Mode::Paper);
        let counted = async |user: i64, filter: Filter, by: By| {
            report(db, user, &filter, by, settings).await.unwrap()
        };
        // The one line that a filter leaves.
        let strategist = async |filter: Filter| {
            let lines = counted(ada, filter, By::Model).await;
            assert_eq!(of(&lines), [(Strategist, Gpt)], "{lines:?}");
            lines[0].clone()
        };

        // All of Ada's agents. The trade of the second agent recorded no
        // asset: it is counted, and added to nothing.
        let all = counted(ada, paper.clone(), By::Model).await;
        assert_eq!(
            of(&all),
            [
                (MarketAnalyst, Gemini),
                (Strategist, Gpt),
                (RiskReviewer, Claude)
            ]
        );
        let gpt = &all[1];
        assert_eq!(gpt.figures.trades, 3);
        assert_eq!(gpt.figures.wins, Rate { part: 2, of: 3 });
        // Two hours, one hour and four hours.
        assert_eq!(gpt.figures.average_holding, Some(TimeDelta::minutes(140)));
        let told: Vec<(String, u64, Decimal)> = gpt
            .figures
            .money
            .iter()
            .map(|money| (money.unit.to_string(), money.trades, money.net))
            .collect();
        assert_eq!(
            told,
            [
                ("USDT".to_owned(), 2, decimal("17.5")),
                ("quote asset of BTCUSDT".to_owned(), 1, decimal("6")),
            ]
        );
        // The cost is of every cycle that the line counts: 0.14 for the
        // calls of seven cycles, and 9 for the review. One of the trades is
        // in no asset that counts as US dollars, so the cost is told, and
        // taken from nothing: it is not all of the two trades in USDT.
        let dollars = gpt.dollars.unwrap();
        assert_eq!((dollars.net, dollars.trades), (decimal("17.5"), 2));
        assert_eq!(gpt.ai_cost.known, Some(decimal("9.14")));
        assert_eq!(gpt.in_other_assets(), 1);
        assert_eq!(gpt.after_ai_cost(), None);

        // TXP-006: by provider, a line is of the provider.
        let providers = counted(ada, paper.clone(), By::Provider).await;
        assert_eq!(of(&providers), of(&all));
        assert_eq!(providers[1].subject, Subject::Provider(Gpt));
        assert_eq!(providers[1].figures, gpt.figures);
        assert_eq!(providers[1].ai_cost, gpt.ai_cost);

        // One agent.
        let second = Filter {
            agent: Some(seeded.second.id),
            ..paper.clone()
        };
        let line = strategist(second).await;
        assert_eq!(line.figures.trades, 1);
        assert_eq!((line.dollars, line.after_ai_cost()), (None, None));
        assert_eq!(line.ai_cost.known, Some(decimal("0.02")));

        // TXP-003: Live apart from Paper.
        let live = strategist(Filter::of(Mode::Live)).await;
        assert_eq!(live.figures.trades, 1);
        assert_eq!(live.figures.money[0].net, decimal("4"));
        assert_eq!(live.after_ai_cost(), Some(decimal("3.5")));

        // A role.
        let role = Filter {
            role: Some(RiskReviewer),
            ..paper.clone()
        };
        let lines = counted(ada, role, By::Model).await;
        assert_eq!(of(&lines), [(RiskReviewer, Claude)]);

        // A market type, a timeframe and a pair, as the cycle traded them.
        for filter in [
            Filter {
                market: Some(crate::exchange::MarketType::Futures),
                ..paper.clone()
            },
            Filter {
                timeframe: Some(crate::scheduler::Timeframe::H4),
                ..paper.clone()
            },
            Filter {
                pair: Some("ETHUSDT".to_owned()),
                ..paper.clone()
            },
        ] {
            let lines = counted(ada, filter.clone(), By::Model).await;
            assert!(lines.is_empty(), "{filter:?}: {lines:?}");
        }

        // A period: the trades that closed from hour 3 on, and what the
        // model cost from then on. The review was of a trade that closed
        // before.
        let lately = Filter {
            agent: Some(seeded.agent.id),
            role: Some(Strategist),
            since: Some(now() + TimeDelta::hours(3)),
            ..paper.clone()
        };
        let line = strategist(lately).await;
        assert_eq!(line.figures.trades, 1);
        assert_eq!(line.figures.money[0].net, decimal("-11"));
        assert_eq!(
            line.ai_cost,
            AiCost {
                known: Some(decimal("0.05")),
                unpriced_calls: 2,
            }
        );
        assert_eq!(line.after_ai_cost(), Some(decimal("-11.05")));
        let never = Filter {
            since: Some(now() + TimeDelta::hours(13)),
            ..paper.clone()
        };
        assert!(counted(ada, never, By::Model).await.is_empty());

        // ACC-004: Grace's trades are hers, and Ada's are not.
        let hers = counted(seeded.grace.id, paper.clone(), By::Model).await;
        assert_eq!(of(&hers), [(Strategist, Gpt)]);
        assert_eq!(hers[0].figures.money[0].net, decimal("-100"));
        assert_eq!(hers[0].after_ai_cost(), Some(decimal("-101")));
        let not_hers = Filter {
            agent: Some(seeded.agent.id),
            ..paper
        };
        assert!(
            counted(seeded.grace.id, not_hers, By::Model)
                .await
                .is_empty()
        );
    }

    /// UI-005, UI-004: the dashboard tells what the closed trades of each
    /// agent came to, after fees and funding, for Paper and for Live
    /// apart. A trade that is still open counts for nothing.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_trades_of_each_agent_are_added_up_for_each_mode_apart() {
        let _turn = testing::TURN.lock().await;
        let seeded = seeded_trades().await;
        let db = &seeded.state.db;
        let (first, second) = (seeded.agent.id, seeded.second.id);

        let came_to = of_agents(db, &[first, second]).await.unwrap();
        assert_eq!(came_to.len(), 2);
        // The mode, the number of trades, and the amount of each unit.
        type Told = (Mode, u64, Vec<(Unit, Decimal)>);
        let told = |agent: i64| -> Vec<Told> {
            let amounts = |figures: &Figures| {
                let amount = |money: &Money| (money.unit.clone(), money.net);
                figures.money.iter().map(amount).collect()
            };
            came_to[&agent]
                .iter()
                .map(|(mode, figures)| (*mode, figures.trades, amounts(figures)))
                .collect()
        };
        // Paper before Live, and never the two together. The trade that is
        // open is in neither.
        assert_eq!(
            told(first),
            [
                (Mode::Paper, 2, vec![(usdt(), decimal("17.5"))]),
                (Mode::Live, 1, vec![(usdt(), decimal("4"))]),
            ]
        );
        // A trade that recorded no asset is in the quote asset of its pair.
        let unrecorded = Unit::QuoteOf("BTCUSDT".to_owned());
        assert_eq!(
            told(second),
            [(Mode::Paper, 1, vec![(unrecorded, decimal("6"))])]
        );

        // Only the agents that are asked for: Grace's is not among Ada's.
        let hers = of_agents(db, &[seeded.graces.id]).await.unwrap();
        assert_eq!(hers.len(), 1);
        assert_eq!(hers[&seeded.graces.id][0].1.money[0].net, decimal("-100"));
        assert!(!came_to.contains_key(&seeded.graces.id));

        // An agent that has closed no trade is not in it, and neither is
        // anything where no agent is asked for.
        assert!(of_agents(db, &[i64::MAX]).await.unwrap().is_empty());
        assert!(of_agents(db, &[]).await.unwrap().is_empty());
    }
}
