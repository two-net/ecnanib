//! The AI budgets of an agent (COST-006): how they are measured.
//!
//! An agent has a daily budget, a monthly one, both or neither, in US
//! dollars.
//!
//! - **A day and a month.** A daily budget is of the UTC day, and a monthly
//!   one of the UTC calendar month. What was spent before does not count
//!   against the next one.
//! - **What counts.** Every call that was made for the agent: those of its
//!   decision cycles and its post-trade reviews, whatever came of a call.
//! - **Known cost only.** A call whose cost is not known cannot be added to
//!   an amount: an unknown cost is never taken as nothing (COST-003), and
//!   never as anything else either. A [`Budget`] says how many such calls
//!   there are, so that the user is told what it does not cover.
//! - **80% and 100%.** At [`WARN_AT_PERCENT`] of a budget the user is told,
//!   and at all of it the budget is used up. Both are compared as amounts:
//!   nothing is rounded.
//!
//! What reaching a budget does to an agent is in `agents`: it tells the
//! user, and pauses the agent.

use std::fmt;

use chrono::{DateTime, Datelike, Months, NaiveDate, Utc};
use sea_orm::{ConnectionTrait, DbErr, prelude::Decimal};

use super::{Spend, midnight, spent};
use crate::{db::entity::agent, risk::limits};

/// The share of a budget at which the user is told, as a percentage
/// (COST-006).
pub const WARN_AT_PERCENT: u32 = 80;

/// The first day of the UTC month of `now`.
fn month_of(now: DateTime<Utc>) -> NaiveDate {
    let today = now.date_naive();
    today.with_day(1).unwrap_or(today)
}

/// When the UTC month of `now` began.
pub fn month_start(now: DateTime<Utc>) -> DateTime<Utc> {
    midnight(month_of(now))
}

/// When the UTC month after that of `now` begins.
pub fn next_month(now: DateTime<Utc>) -> DateTime<Utc> {
    midnight(month_of(now) + Months::new(1))
}

/// Which of the two budgets of an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Daily,
    Monthly,
}

impl Kind {
    pub const ALL: [Self; 2] = [Self::Daily, Self::Monthly];

    /// The budget as the audit trail writes it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Monthly => "monthly",
        }
    }

    /// The budget that `slug` names, if it names one.
    pub fn named(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.slug() == slug)
    }

    /// The period of the budget, in a sentence.
    pub fn period(self) -> &'static str {
        match self {
            Self::Daily => "this UTC day",
            Self::Monthly => "this UTC month",
        }
    }

    /// When the period of `now` began.
    pub fn since(self, now: DateTime<Utc>) -> DateTime<Utc> {
        match self {
            Self::Daily => limits::day_start(now),
            Self::Monthly => month_start(now),
        }
    }

    /// When the period after that of `now` begins: the budget has room
    /// again then.
    pub fn until(self, now: DateTime<Utc>) -> DateTime<Utc> {
        match self {
            Self::Daily => limits::next_day(now),
            Self::Monthly => next_month(now),
        }
    }

    /// The budget of `agent`, if it has one.
    pub fn limit_of(self, agent: &agent::Model) -> Option<Decimal> {
        match self {
            Self::Daily => agent.daily_ai_budget,
            Self::Monthly => agent.monthly_ai_budget,
        }
    }

    /// Whether the user was told in the period of `now` that `agent` had
    /// reached [`WARN_AT_PERCENT`] of the budget.
    pub fn was_told(self, agent: &agent::Model, now: DateTime<Utc>) -> bool {
        let told = match self {
            Self::Daily => agent.daily_budget_warned_at,
            Self::Monthly => agent.monthly_budget_warned_at,
        };
        told.is_some_and(|told| told >= self.since(now))
    }
}

/// The budget as a sentence names it: "its daily AI budget".
impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

/// Whether an agent has an AI budget.
pub fn has_any(agent: &agent::Model) -> bool {
    Kind::ALL
        .into_iter()
        .any(|kind| kind.limit_of(agent).is_some())
}

/// Where what was spent stands against a budget. In the order of how much
/// of the budget is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Less than [`WARN_AT_PERCENT`] of it is used.
    Within,
    /// That much is used, and not all of it.
    Warned,
    /// All of it is used, or more.
    UsedUp,
}

/// A budget of an agent, with what was spent in its period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub kind: Kind,
    /// The budget, in US dollars.
    pub limit: Decimal,
    /// What the calls of the period cost.
    pub spent: Spend,
    /// When the next period begins.
    pub until: DateTime<Utc>,
}

impl Budget {
    /// What counts against the budget: the cost that is known.
    pub fn used(&self) -> Decimal {
        self.spent.known.unwrap_or_default()
    }

    pub fn level(&self) -> Level {
        let used = self.used();
        if used >= self.limit {
            Level::UsedUp
        } else if used * Decimal::ONE_HUNDRED >= self.limit * Decimal::from(WARN_AT_PERCENT) {
            Level::Warned
        } else {
            Level::Within
        }
    }

    /// How much of the budget is used, as a whole percentage. Rounded down,
    /// so that it says 80 and 100 only once they are reached.
    pub fn percent(&self) -> Decimal {
        if self.limit <= Decimal::ZERO {
            return Decimal::ONE_HUNDRED;
        }
        (self.used() * Decimal::ONE_HUNDRED / self.limit).floor()
    }
}

/// Where an agent stands against the budgets that it has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    /// The daily one first.
    pub budgets: Vec<Budget>,
}

impl Standing {
    /// The standing of `agent` at `now`, by the records of its calls. An
    /// agent without a budget is asked nothing about.
    pub async fn read(
        db: &impl ConnectionTrait,
        agent: &agent::Model,
        now: DateTime<Utc>,
    ) -> Result<Self, DbErr> {
        let mut budgets = Vec::new();
        for kind in Kind::ALL {
            let Some(limit) = kind.limit_of(agent) else {
                continue;
            };
            let from = kind.since(now).date_naive();
            budgets.push(Budget {
                kind,
                limit,
                spent: spent(db, agent.id, Some(from)).await?,
                until: kind.until(now),
            });
        }
        Ok(Self { budgets })
    }

    /// The furthest that a budget is used. Within, for an agent without
    /// one.
    pub fn level(&self) -> Level {
        let levels = self.budgets.iter().map(Budget::level);
        levels.max().unwrap_or(Level::Within)
    }

    /// The budgets that are used up.
    pub fn used_up(&self) -> impl Iterator<Item = &Budget> {
        let used_up = |budget: &&Budget| budget.level() == Level::UsedUp;
        self.budgets.iter().filter(used_up)
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn at(month: u32, day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, month, day, hour, 30, 0).unwrap()
    }

    fn midnight_of(year: i32, month: u32, day: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, 0, 0, 0).unwrap()
    }

    fn budget(limit: &str, known: Option<&str>) -> Budget {
        Budget {
            kind: Kind::Daily,
            limit: decimal(limit),
            spent: Spend {
                calls: 8,
                unpriced_calls: 0,
                known: known.map(decimal),
            },
            until: midnight_of(2026, 12, 24),
        }
    }

    /// COST-006: a daily budget is of the UTC day and a monthly one of the
    /// UTC calendar month, whatever the hour and however long the month.
    #[test]
    fn a_budget_is_of_a_utc_day_or_a_utc_month() {
        let now = at(12, 23, 14);
        assert_eq!(Kind::Daily.since(now), midnight_of(2026, 12, 23));
        assert_eq!(Kind::Daily.until(now), midnight_of(2026, 12, 24));
        assert_eq!(Kind::Monthly.since(now), midnight_of(2026, 12, 1));
        // The month after December is of the next year.
        assert_eq!(Kind::Monthly.until(now), midnight_of(2027, 1, 1));

        // The first and the last moment of a month are in it.
        assert_eq!(
            month_start(midnight_of(2026, 2, 1)),
            midnight_of(2026, 2, 1)
        );
        let last = Utc.with_ymd_and_hms(2026, 2, 28, 23, 59, 59).unwrap();
        assert_eq!(month_start(last), midnight_of(2026, 2, 1));
        assert_eq!(next_month(last), midnight_of(2026, 3, 1));
        assert_eq!(next_month(at(1, 31, 9)), midnight_of(2026, 2, 1));
    }

    /// COST-006: the user is told at 80% of a budget, and at 100% it is
    /// used up. Both are reached exactly at the amount.
    #[test]
    fn a_budget_is_warned_of_at_80_percent_and_used_up_at_100() {
        for (spent, level, percent) in [
            ("0", Level::Within, "0"),
            ("2.7999", Level::Within, "79"),
            ("2.8", Level::Warned, "80"),
            ("3.4999", Level::Warned, "99"),
            ("3.5", Level::UsedUp, "100"),
            ("3.64", Level::UsedUp, "104"),
        ] {
            let budget = budget("3.50", Some(spent));
            assert_eq!(budget.level(), level, "{spent}");
            assert_eq!(budget.percent(), decimal(percent), "{spent}");
        }
        // A budget of one cent.
        assert_eq!(budget("0.01", Some("0.0079")).level(), Level::Within);
        assert_eq!(budget("0.01", Some("0.008")).level(), Level::Warned);
        assert_eq!(budget("0.01", Some("0.01")).level(), Level::UsedUp);
        assert!(Level::Within < Level::Warned && Level::Warned < Level::UsedUp);
    }

    /// COST-003, COST-006: a call of unknown cost adds nothing to what
    /// counts against a budget, and the budget says that there are such
    /// calls.
    #[test]
    fn a_budget_counts_the_cost_that_is_known() {
        let mut unknown = budget("3.50", None);
        unknown.spent.unpriced_calls = 8;
        assert_eq!(unknown.used(), Decimal::ZERO);
        assert_eq!(unknown.level(), Level::Within);

        let mut partly = budget("3.50", Some("2.8"));
        partly.spent.unpriced_calls = 3;
        assert_eq!(partly.used(), decimal("2.8"));
        assert_eq!(partly.level(), Level::Warned);
        assert_eq!(partly.spent.unpriced_calls, 3);
    }

    /// COST-006: an agent stands where its furthest budget stands, and one
    /// without a budget is within it.
    #[test]
    fn an_agent_stands_where_its_furthest_budget_stands() {
        assert_eq!(Standing::default().level(), Level::Within);
        assert_eq!(Standing::default().used_up().count(), 0);

        let monthly = Budget {
            kind: Kind::Monthly,
            ..budget("40", Some("40.01"))
        };
        let standing = Standing {
            budgets: vec![budget("3.50", Some("2.9")), monthly],
        };
        assert_eq!(standing.level(), Level::UsedUp);
        let used_up: Vec<Kind> = standing.used_up().map(|budget| budget.kind).collect();
        assert_eq!(used_up, [Kind::Monthly]);
    }

    #[test]
    fn a_budget_is_named_one_way() {
        for kind in Kind::ALL {
            assert_eq!(Kind::named(kind.slug()), Some(kind));
            assert_eq!(kind.to_string(), kind.slug());
        }
        assert_eq!(Kind::named("weekly"), None);
    }
}
