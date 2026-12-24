//! The two loss limits of an agent (RSK-006): its daily loss limit and its
//! maximum drawdown.
//!
//! Both are measured on the trades that have closed, by their result after
//! fees and funding, as a share of the allocated capital:
//!
//! - **Loss of the day**: what the trades that closed in the UTC day lost
//!   together. Nothing, if they won.
//! - **Drawdown**: how far the sum of the results has fallen from its
//!   highest point. The sum starts at nothing, so an agent that only lost
//!   has fallen by all it lost.
//!
//! An open position counts once it has closed. Until then its stop-loss
//! bounds what it can lose (RSK-004).
//!
//! An agent's own value of a limit is held to the limit of the service: an
//! agent that was saved within a limit that is lowered later is measured by
//! the lower one.
//!
//! What reaching a limit does to an agent is in `agents`: it pauses the
//! agent until the next UTC day, or stops it.

use chrono::{DateTime, TimeDelta, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, QuerySelect,
    prelude::Decimal,
};

use crate::{
    config::RiskSettings,
    db::entity::{agent, trade},
};

/// When the UTC day of `now` began.
pub fn day_start(now: DateTime<Utc>) -> DateTime<Utc> {
    now.date_naive().and_time(chrono::NaiveTime::MIN).and_utc()
}

/// When the UTC day after that of `now` begins.
pub fn next_day(now: DateTime<Utc>) -> DateTime<Utc> {
    day_start(now) + TimeDelta::days(1)
}

/// The daily loss limit that holds for `agent`, as a percentage: its own,
/// and no more than the limit of the service.
pub fn daily_loss_limit(agent: &agent::Model, limits: &RiskSettings) -> Decimal {
    agent.daily_loss_percent.min(limits.daily_loss_percent.max)
}

/// The maximum drawdown that holds for `agent`, as a percentage: its own,
/// and no more than the limit of the service.
pub fn max_drawdown_limit(agent: &agent::Model, limits: &RiskSettings) -> Decimal {
    agent
        .max_drawdown_percent
        .min(limits.max_drawdown_percent.max)
}

/// Where an agent stands against its two loss limits, by the trades that
/// have closed. Amounts are in the pair's quote asset.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Standing {
    /// What the trades that closed in the UTC day lost together, after fees
    /// and funding. Nothing if they won.
    pub loss_today: Decimal,
    /// How far the sum of the results has fallen from its highest point.
    pub drawdown: Decimal,
}

impl Standing {
    /// The standing at `now` of an agent whose trades closed as `closed`
    /// tells: when each closed and its result after fees and funding, the
    /// oldest first.
    ///
    /// The drawdown is measured over the trades that closed at
    /// `drawdown_from` or later, or over all of them.
    pub fn of(
        closed: impl IntoIterator<Item = (DateTime<Utc>, Decimal)>,
        now: DateTime<Utc>,
        drawdown_from: Option<DateTime<Utc>>,
    ) -> Self {
        let today = day_start(now);
        let mut result_today = Decimal::ZERO;
        let (mut sum, mut highest) = (Decimal::ZERO, Decimal::ZERO);
        for (closed_at, result) in closed {
            if closed_at >= today {
                result_today += result;
            }
            if drawdown_from.is_none_or(|from| closed_at >= from) {
                sum += result;
                highest = highest.max(sum);
            }
        }
        Self {
            loss_today: (-result_today).max(Decimal::ZERO),
            drawdown: highest - sum,
        }
    }

    /// The standing of `agent` at `now`, by the service's own records.
    pub async fn read(
        db: &impl ConnectionTrait,
        agent: &agent::Model,
        now: DateTime<Utc>,
    ) -> Result<Self, DbErr> {
        type Row = (Option<DateTime<Utc>>, Option<Decimal>, Decimal, Decimal);
        let closed: Vec<Row> = trade::Entity::find()
            .select_only()
            .column(trade::Column::ClosedAt)
            .column(trade::Column::Result)
            .column(trade::Column::Fees)
            .column(trade::Column::Funding)
            .filter(trade::Column::AgentId.eq(agent.id))
            .filter(trade::Column::ClosedAt.is_not_null())
            .order_by_asc(trade::Column::ClosedAt)
            .order_by_asc(trade::Column::Id)
            .into_tuple()
            .all(db)
            .await?;
        let closed = closed
            .into_iter()
            .filter_map(|(closed_at, result, fees, funding)| {
                Some((closed_at?, result.unwrap_or_default() - fees - funding))
            });
        Ok(Self::of(closed, now, agent.drawdown_from))
    }

    /// The loss of the day as a percentage of the allocated capital.
    pub fn loss_today_percent(&self, agent: &agent::Model) -> Decimal {
        share(self.loss_today, agent)
    }

    /// The drawdown as a percentage of the allocated capital.
    pub fn drawdown_percent(&self, agent: &agent::Model) -> Decimal {
        share(self.drawdown, agent)
    }

    /// Whether `agent` has reached its daily loss limit: it has lost that
    /// share of its allocated capital in the UTC day, or more.
    pub fn daily_loss_reached(&self, agent: &agent::Model, limits: &RiskSettings) -> bool {
        reached(self.loss_today, daily_loss_limit(agent, limits), agent)
    }

    /// Whether `agent` has reached its maximum drawdown.
    pub fn max_drawdown_reached(&self, agent: &agent::Model, limits: &RiskSettings) -> bool {
        reached(self.drawdown, max_drawdown_limit(agent, limits), agent)
    }
}

/// `amount` as a percentage of the allocated capital of `agent`, to four
/// decimal places. An agent without capital has lost all of it.
fn share(amount: Decimal, agent: &agent::Model) -> Decimal {
    if agent.allocated_capital <= Decimal::ZERO {
        return Decimal::ONE_HUNDRED;
    }
    (amount * Decimal::ONE_HUNDRED / agent.allocated_capital)
        .round_dp(4)
        .normalize()
}

/// Whether a loss of `amount` is `limit` percent of the allocated capital
/// of `agent`, or more. Compared as amounts, so that nothing is rounded.
fn reached(amount: Decimal, limit: Decimal, agent: &agent::Model) -> bool {
    amount > Decimal::ZERO && amount * Decimal::ONE_HUNDRED >= agent.allocated_capital * limit
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::{
        decisions::snapshot::tests::agent, exchange::MarketType, scheduler::Timeframe, testutil,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn at(day: u32, hour: u32, minute: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, hour, minute, 0)
            .unwrap()
    }

    fn closed(trades: &[(DateTime<Utc>, &str)]) -> Vec<(DateTime<Utc>, Decimal)> {
        trades
            .iter()
            .map(|(closed_at, result)| (*closed_at, decimal(result)))
            .collect()
    }

    /// An agent with 1000 of capital, a daily loss limit of 6% and a
    /// maximum drawdown of 25%.
    fn futures() -> agent::Model {
        agent(MarketType::Futures, Timeframe::H1)
    }

    /// RSK-006: a day is a UTC day, whatever the hour.
    #[test]
    fn a_day_begins_and_ends_at_midnight_utc() {
        assert_eq!(day_start(at(22, 14, 30)), at(22, 0, 0));
        assert_eq!(day_start(at(22, 0, 0)), at(22, 0, 0));
        assert_eq!(next_day(at(22, 14, 30)), at(23, 0, 0));
        assert_eq!(next_day(at(22, 0, 0)), at(23, 0, 0));
        assert_eq!(next_day(at(22, 23, 59)), at(23, 0, 0));
        // The last day of the year.
        let new_year = Utc.with_ymd_and_hms(2027, 1, 1, 0, 0, 0).unwrap();
        assert_eq!(next_day(at(31, 12, 0)), new_year);
    }

    /// RSK-006, MNT-001: the loss of the day is what the trades that closed
    /// in the UTC day lost together.
    #[test]
    fn the_loss_of_the_day_counts_the_trades_that_closed_in_it() {
        let limits = testutil::settings().risk;
        let agent = futures();
        let now = at(22, 14, 30);
        let nothing = Standing::of(closed(&[]), now, None);
        assert_eq!(nothing, Standing::default());
        assert!(!nothing.daily_loss_reached(&agent, &limits));
        assert!(!nothing.max_drawdown_reached(&agent, &limits));

        // Yesterday's loss is not today's. A trade that closed at midnight
        // is of the new day.
        let trades = closed(&[
            (at(21, 23, 59), "-45"),
            (at(22, 0, 0), "-20"),
            (at(22, 9, 0), "12.5"),
            (at(22, 14, 0), "-30"),
        ]);
        let standing = Standing::of(trades.clone(), now, None);
        assert_eq!(standing.loss_today, decimal("37.5"));
        assert_eq!(standing.loss_today_percent(&agent), decimal("3.75"));
        assert!(!standing.daily_loss_reached(&agent, &limits));

        // The day after, nothing is lost yet.
        let tomorrow = Standing::of(trades, at(23, 0, 0), None);
        assert_eq!(tomorrow.loss_today, Decimal::ZERO);
        assert_eq!(tomorrow.drawdown, standing.drawdown);

        // A day that won has lost nothing.
        let won = Standing::of(
            closed(&[(at(22, 9, 0), "40"), (at(22, 10, 0), "-15")]),
            now,
            None,
        );
        assert_eq!(won.loss_today, Decimal::ZERO);
        assert_eq!(won.loss_today_percent(&agent), Decimal::ZERO);
    }

    /// RSK-006: the limit is reached at the limit, not only beyond it.
    #[test]
    fn a_limit_is_reached_at_the_limit() {
        let limits = testutil::settings().risk;
        let agent = futures();
        let now = at(22, 14, 30);
        // 6% of 1000 is 60.
        for (lost, reached) in [
            ("-59.99999999", false),
            ("-60", true),
            ("-60.00000001", true),
        ] {
            let standing = Standing::of(closed(&[(at(22, 9, 0), lost)]), now, None);
            assert_eq!(
                standing.daily_loss_reached(&agent, &limits),
                reached,
                "{lost}"
            );
        }
        // 25% of 1000 is 250.
        for (lost, reached) in [("-249.99", false), ("-250", true), ("-400", true)] {
            let standing = Standing::of(closed(&[(at(20, 9, 0), lost)]), now, None);
            assert_eq!(
                standing.max_drawdown_reached(&agent, &limits),
                reached,
                "{lost}"
            );
            assert_eq!(standing.loss_today, Decimal::ZERO);
        }

        // The agent's own limit, held to the limit of the service: 15% and
        // 50% in the template.
        let wide = agent::Model {
            daily_loss_percent: decimal("40"),
            max_drawdown_percent: decimal("90"),
            ..agent.clone()
        };
        assert_eq!(daily_loss_limit(&wide, &limits), decimal("15"));
        assert_eq!(max_drawdown_limit(&wide, &limits), decimal("50"));
        assert_eq!(daily_loss_limit(&agent, &limits), decimal("6"));
        assert_eq!(max_drawdown_limit(&agent, &limits), decimal("25"));
        let standing = Standing::of(closed(&[(at(22, 9, 0), "-150")]), now, None);
        assert!(standing.daily_loss_reached(&wide, &limits));
        let standing = Standing::of(closed(&[(at(22, 9, 0), "-149")]), now, None);
        assert!(!standing.daily_loss_reached(&wide, &limits));
        let standing = Standing::of(closed(&[(at(20, 9, 0), "-500")]), now, None);
        assert!(standing.max_drawdown_reached(&wide, &limits));

        // An agent without capital has nothing left to lose.
        let broke = agent::Model {
            allocated_capital: Decimal::ZERO,
            ..agent
        };
        let standing = Standing::of(closed(&[(at(22, 9, 0), "-1")]), now, None);
        assert!(standing.daily_loss_reached(&broke, &limits));
        assert_eq!(standing.drawdown_percent(&broke), Decimal::ONE_HUNDRED);
    }

    /// RSK-006, MNT-001: an agent that has lost nothing has reached no
    /// limit, though it has no capital. And a share is told to four decimal
    /// places, while a limit is compared as an amount: what reads as the
    /// limit is not yet the limit.
    #[test]
    fn nothing_lost_reaches_no_limit_and_a_share_is_told_rounded() {
        let limits = testutil::settings().risk;
        let now = at(22, 14, 30);
        for capital in ["0", "-100"] {
            let broke = agent::Model {
                allocated_capital: decimal(capital),
                ..futures()
            };
            let nothing = Standing::default();
            assert!(!nothing.daily_loss_reached(&broke, &limits), "{capital}");
            assert!(!nothing.max_drawdown_reached(&broke, &limits), "{capital}");
            let won = Standing::of(closed(&[(at(22, 9, 0), "5")]), now, None);
            assert!(!won.daily_loss_reached(&broke, &limits), "{capital}");
            assert!(!won.max_drawdown_reached(&broke, &limits), "{capital}");
            // Whatever it lost is all it had.
            let lost = Standing::of(closed(&[(at(22, 9, 0), "-0.01")]), now, None);
            assert!(lost.daily_loss_reached(&broke, &limits), "{capital}");
            assert!(lost.max_drawdown_reached(&broke, &limits), "{capital}");
            assert_eq!(lost.loss_today_percent(&broke), Decimal::ONE_HUNDRED);
        }

        // Of 1000.
        let agent = futures();
        let standing = Standing {
            loss_today: decimal("1.23456"),
            drawdown: decimal("1.23444"),
        };
        assert_eq!(standing.loss_today_percent(&agent), decimal("0.1235"));
        assert_eq!(standing.drawdown_percent(&agent), decimal("0.1234"));
        // A zero that ends a share is not written.
        let half = Standing {
            loss_today: decimal("5.000"),
            drawdown: decimal("12.5"),
        };
        assert_eq!(half.loss_today_percent(&agent).to_string(), "0.5");
        assert_eq!(half.drawdown_percent(&agent).to_string(), "1.25");
        // 59.999999 of 1000 reads as 6%, and is less than the 60 of the
        // limit.
        let nearly = Standing::of(closed(&[(at(22, 9, 0), "-59.999999")]), now, None);
        assert_eq!(nearly.loss_today_percent(&agent), decimal("6"));
        assert!(!nearly.daily_loss_reached(&agent, &limits));
    }

    /// RSK-006, MNT-001: the drawdown is the fall from the highest point of
    /// the results so far.
    #[test]
    fn the_drawdown_is_the_fall_from_the_highest_point() {
        let agent = futures();
        let now = at(22, 14, 30);
        let trades = closed(&[
            (at(10, 9, 0), "100"),
            (at(11, 9, 0), "50"),
            (at(12, 9, 0), "-120"),
            (at(13, 9, 0), "40"),
            (at(14, 9, 0), "-90"),
        ]);
        // The highest point is 150, and the sum is -20.
        let standing = Standing::of(trades.clone(), now, None);
        assert_eq!(standing.drawdown, decimal("170"));
        assert_eq!(standing.drawdown_percent(&agent), decimal("17"));

        // An agent that only lost has fallen from where it began.
        let lost = Standing::of(
            closed(&[(at(10, 9, 0), "-30"), (at(11, 9, 0), "-45")]),
            now,
            None,
        );
        assert_eq!(lost.drawdown, decimal("75"));
        // One at its highest point has not fallen.
        let won = Standing::of(
            closed(&[(at(10, 9, 0), "-30"), (at(11, 9, 0), "45")]),
            now,
            None,
        );
        assert_eq!(won.drawdown, Decimal::ZERO);

        // Measured anew: what closed before counts no longer, also not as a
        // highest point.
        let anew = Standing::of(trades.clone(), now, Some(at(12, 9, 1)));
        assert_eq!(anew.drawdown, decimal("90"));
        let at_the_close = Standing::of(trades.clone(), now, Some(at(14, 9, 0)));
        assert_eq!(at_the_close.drawdown, decimal("90"));
        let after_all = Standing::of(trades.clone(), now, Some(at(14, 9, 1)));
        assert_eq!(after_all.drawdown, Decimal::ZERO);
        // The loss of the day is not measured anew.
        let today = closed(&[(at(22, 9, 0), "-70")]);
        let standing = Standing::of(today, now, Some(at(22, 10, 0)));
        assert_eq!(standing.loss_today, decimal("70"));
        assert_eq!(standing.drawdown, Decimal::ZERO);
    }
}
