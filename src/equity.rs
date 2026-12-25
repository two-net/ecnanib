//! What an agent is worth (UI-005): the capital that is allocated to it, and
//! what it has made with it.
//!
//! Paper and Live are never taken together (UI-004). What an agent has made
//! is what it made in the mode that it is in: an agent that was switched to
//! Live starts there with what is allocated to it, whatever it made on
//! paper.
//!
//! What is made is counted after fees and funding, in the quote asset of the
//! pair. An open position counts at the price that somebody names: a cycle
//! at the one it decides on ([`note`]), and a page at the last one it knows,
//! which it goes on counting with as the price moves. Amounts of two assets
//! are never added up here: which of them count as US dollars is in the
//! configuration file.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, FromQueryResult, QueryFilter, QueryOrder,
    QuerySelect,
    prelude::{Decimal, Expr},
};

use crate::{
    db::entity::{
        agent::{self, Mode},
        decision, order,
        trade::{self, Direction},
    },
    orders,
};

/// How many cycles of an agent its curve is drawn of, at most.
pub const POINTS: u64 = 60;

/// What an agent is worth, for as far as the records tell it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Equity {
    /// What the agent has made for good: its closed trades, and what the
    /// exits of an open position have made so far, less every fee and all
    /// funding that is paid.
    pub realized: Decimal,
    /// What is left of the open position.
    pub open: Option<Open>,
    /// What the agent had made at its last cycles, the oldest first.
    pub curve: Vec<(DateTime<Utc>, Decimal)>,
}

/// An open position, as it counts for what an agent is worth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Open {
    pub direction: Direction,
    pub quantity: Decimal,
    pub entry_price: Decimal,
}

impl Open {
    /// What the position makes at `price`, before the fee of its exit.
    pub fn at(&self, price: Decimal) -> Decimal {
        self.quantity * gained(self.direction, self.entry_price, price)
    }
}

/// What one unit makes that is bought or sold at `entry` and is worth
/// `price`.
fn gained(direction: Direction, entry: Decimal, price: Decimal) -> Decimal {
    match direction {
        Direction::Long => price - entry,
        Direction::Short => entry - price,
    }
}

impl Equity {
    /// What the agent has made at `price`. None while it holds a position
    /// and the price is not known: an amount without it would be wrong.
    pub fn made(&self, price: Option<Decimal>) -> Option<Decimal> {
        match &self.open {
            Some(open) => Some(self.realized + open.at(price?)),
            None => Some(self.realized),
        }
    }
}

/// What the closed trades of an agent came to in a mode, with the fees and
/// the funding of its open position.
#[derive(FromQueryResult)]
struct Sum {
    agent_id: i64,
    mode: Mode,
    realized: Decimal,
}

/// A cycle, as a point of the curve of its agent.
#[derive(FromQueryResult)]
struct Point {
    candle_close_at: DateTime<Utc>,
    made: Decimal,
}

/// What each of `agents` is worth, in the mode that it is in.
///
/// Whose the agents are is for the caller to see to.
pub async fn of_agents(
    db: &impl ConnectionTrait,
    agents: &[agent::Model],
) -> Result<HashMap<i64, Equity>, DbErr> {
    let mut of_agents = without_curves(db, agents).await?;
    for agent in agents {
        let points: Vec<Point> = decision::Entity::find()
            .select_only()
            .columns([decision::Column::CandleCloseAt, decision::Column::Made])
            .filter(decision::Column::AgentId.eq(agent.id))
            .filter(decision::Column::Mode.eq(agent.mode))
            .filter(decision::Column::Made.is_not_null())
            // By the index of the candles of an agent.
            .order_by_desc(decision::Column::CandleCloseAt)
            .limit(POINTS)
            .into_model()
            .all(db)
            .await?;
        if let Some(equity) = of_agents.get_mut(&agent.id) {
            let points = points.into_iter().rev();
            equity.curve = points
                .map(|point| (point.candle_close_at, point.made))
                .collect();
        }
    }
    Ok(of_agents)
}

async fn without_curves(
    db: &impl ConnectionTrait,
    agents: &[agent::Model],
) -> Result<HashMap<i64, Equity>, DbErr> {
    let ids: Vec<i64> = agents.iter().map(|agent| agent.id).collect();
    // Summed by the database, exactly.
    let sums: Vec<Sum> = trade::Entity::find()
        .select_only()
        .columns([trade::Column::AgentId, trade::Column::Mode])
        .column_as(
            Expr::cust("SUM(COALESCE(result, 0) - fees - funding)"),
            "realized",
        )
        .filter(trade::Column::AgentId.is_in(ids.iter().copied()))
        .group_by(trade::Column::AgentId)
        .group_by(trade::Column::Mode)
        .into_model()
        .all(db)
        .await?;
    let positions = trade::Entity::find()
        .filter(trade::Column::AgentId.is_in(ids))
        .filter(trade::Column::ClosedAt.is_null())
        .order_by_asc(trade::Column::Id)
        .all(db)
        .await?;
    let held: Vec<i64> = positions.iter().map(|position| position.id).collect();
    let mut exits: HashMap<i64, Vec<order::Model>> = HashMap::new();
    if !held.is_empty() {
        let found = order::Entity::find()
            .filter(order::Column::TradeId.is_in(held))
            .all(db)
            .await?;
        for order in found {
            if let Some(trade) = order.trade_id {
                exits.entry(trade).or_default().push(order);
            }
        }
    }

    let of_agent = |agent: &agent::Model| {
        let sum = sums
            .iter()
            .find(|sum| sum.agent_id == agent.id && sum.mode == agent.mode);
        let mut realized = sum.map_or(Decimal::ZERO, |sum| sum.realized);
        let position = positions
            .iter()
            .rfind(|position| position.agent_id == agent.id && position.mode == agent.mode);
        let open = position.map(|position| {
            let orders = exits.get(&position.id).map_or(&[][..], Vec::as_slice);
            let exits = orders
                .iter()
                .filter(|order| orders::is_exit(order, position));
            // A trade has its result once it is closed. Until then, what a
            // part of it was sold for is in its orders.
            for exit in exits {
                if let Some(price) = exit.average_price {
                    let gained = gained(position.direction, position.entry_price, price);
                    realized += exit.filled_quantity * gained;
                }
            }
            Open {
                direction: position.direction,
                quantity: orders::remaining(position, orders),
                entry_price: position.entry_price,
            }
        });
        Equity {
            realized,
            open,
            curve: Vec::new(),
        }
    };
    Ok(agents
        .iter()
        .map(|agent| (agent.id, of_agent(agent)))
        .collect())
}

/// Notes in the record of the cycle `decision_id` of `agent` what the agent
/// has made at `price`, the one that the cycle decides on.
pub async fn note(
    db: &impl ConnectionTrait,
    agent: &agent::Model,
    decision_id: i64,
    price: Decimal,
) -> Result<(), DbErr> {
    let of_agent = without_curves(db, std::slice::from_ref(agent)).await?;
    let made = of_agent
        .get(&agent.id)
        .and_then(|equity| equity.made(Some(price)));
    decision::Entity::update_many()
        .col_expr(decision::Column::Made, Expr::value(made))
        .filter(decision::Column::Id.eq(decision_id))
        .exec(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use sea_orm::{ActiveModelTrait, Set};

    use super::*;
    use crate::{
        agents::tests::{closed_trade, now, open_trade, ready, service},
        db::testing,
        decisions::tests::running,
    };

    fn decimal(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    /// UI-005: an amount that needs a price is not told without one, and a
    /// short position makes what its price falls by.
    #[test]
    fn a_position_counts_at_the_price_that_is_named() {
        let mut equity = Equity {
            realized: decimal("-12.5"),
            open: None,
            curve: Vec::new(),
        };
        assert_eq!(equity.made(None), Some(decimal("-12.5")));
        equity.open = Some(Open {
            direction: Direction::Long,
            quantity: decimal("0.02"),
            entry_price: decimal("50000"),
        });
        assert_eq!(equity.made(None), None);
        assert_eq!(equity.made(Some(decimal("51000"))), Some(decimal("7.5")));
        equity.open = equity.open.map(|open| Open {
            direction: Direction::Short,
            ..open
        });
        assert_eq!(equity.made(Some(decimal("51000"))), Some(decimal("-32.5")));
    }

    /// UI-004, UI-005: what an agent has made is counted in the mode that it
    /// is in, after fees and funding, and with what a part of its open
    /// position was sold for.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_agent_is_worth_what_it_made_in_its_mode() {
        let _turn = testing::TURN.lock().await;
        let (state, _) = service().await;
        let db = &state.db;
        let mut agent = ready(&state).await.agent;
        let of = async |agent: &agent::Model| {
            let found = of_agents(db, std::slice::from_ref(agent)).await.unwrap();
            found[&agent.id].clone()
        };
        // Nothing traded: nothing made, and no curve.
        let equity = of(&agent).await;
        assert_eq!(equity.made(None), Some(Decimal::ZERO));
        assert!(equity.open.is_none() && equity.curve.is_empty());

        // 40 less a fee of 0.4 and funding of 0.1, and a loss of 10 in the
        // same way.
        closed_trade(db, &agent, now(), "40").await;
        closed_trade(db, &agent, now(), "-10").await;
        assert_eq!(of(&agent).await.realized, decimal("29"));

        // An open position: its fee is paid already.
        let held = open_trade(db, &agent).await;
        let equity = of(&agent).await;
        assert_eq!(equity.realized, decimal("28.6"));
        let open = equity.open.unwrap();
        assert_eq!(
            (open.quantity, open.entry_price),
            (held.quantity, held.entry_price)
        );
        assert_eq!(equity.made(None), None);
        // 0.015 of it, at 100 above the entry.
        let price = held.entry_price + decimal("100");
        assert_eq!(equity.made(Some(price)), Some(decimal("30.1")));

        // The other mode has made nothing, and holds nothing.
        agent.mode = Mode::Live;
        let live = of(&agent).await;
        assert_eq!((live.realized, live.open), (Decimal::ZERO, None));
    }

    /// UI-005: the curve is of the cycles that knew what the agent had made,
    /// in the mode that it is in, the oldest first and the newest at most.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_curve_is_drawn_of_the_last_cycles() {
        use chrono::TimeDelta;

        let _turn = testing::TURN.lock().await;
        let desk = crate::decisions::tests::desk().await;
        let db = &desk.state.db;
        let count = i64::try_from(POINTS).unwrap() + 3;
        for nth in 0..count {
            let cycle = running(&desk, now() + TimeDelta::hours(nth)).await;
            let mut cycle: decision::ActiveModel = cycle.into();
            cycle.made = Set((nth != count - 2).then(|| Decimal::from(nth)));
            if nth == count - 1 {
                cycle.mode = Set(Mode::Live);
            }
            cycle.update(db).await.unwrap();
        }
        let found = of_agents(db, std::slice::from_ref(&desk.ready.agent))
            .await
            .unwrap();
        let curve = &found[&desk.ready.agent.id].curve;
        assert_eq!(curve.len(), usize::try_from(POINTS).unwrap());
        // The last is of Live, and the one before it knew nothing.
        let last = curve.last().unwrap();
        assert_eq!(last.1, Decimal::from(count - 3));
        assert!(curve.is_sorted());

        // A cycle that takes its snapshot notes it.
        let cycle = running(&desk, now() + TimeDelta::hours(count)).await;
        closed_trade(db, &desk.ready.agent, now(), "40").await;
        note(db, &desk.ready.agent, cycle.id, Decimal::ONE)
            .await
            .unwrap();
        let noted = decision::Entity::find_by_id(cycle.id)
            .one(db)
            .await
            .unwrap();
        assert_eq!(noted.unwrap().made, Some(decimal("39.5")));
    }
}
