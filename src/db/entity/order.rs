//! Order: exchange and client identifiers, state, fills and fees.
//!
//! The fills, with their fees, are in [`order_fill`](super::order_fill). The
//! rules are in [`crate::orders`].

use sea_orm::entity::prelude::*;

use crate::exchange::MarketType;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub agent_id: i64,
    /// The cycle that produced the order. Null for an order no cycle
    /// produced, such as a close the user asked for (AGT-008).
    pub decision_id: Option<i64>,
    /// The position the order opens, protects or closes.
    pub trade_id: Option<i64>,
    pub mode: super::agent::Mode,
    pub market_type: MarketType,
    pub pair: String,
    /// Ours, and unique, so that a retry cannot create a duplicate (EXC-005).
    #[sea_orm(unique)]
    pub client_order_id: String,
    /// The exchange's. Null until the exchange has accepted the order, and
    /// always in Paper mode.
    pub exchange_order_id: Option<String>,
    pub side: Side,
    pub kind: Kind,
    /// On Futures, an exit that can only reduce the position (EXC-004).
    pub reduce_only: bool,
    pub quantity: Decimal,
    /// The limit price.
    pub price: Option<Decimal>,
    /// The trigger price of a stop-loss or take-profit order.
    pub stop_price: Option<Decimal>,
    pub state: State,
    pub filled_quantity: Decimal,
    pub average_price: Option<Decimal>,
    /// Whether something other than the service ended the order, such as
    /// its user on the exchange itself (EXC-008).
    pub external: bool,
    /// When the service asked for the order to be cancelled. A cancellation
    /// that it did not ask for is external.
    pub cancel_requested_at: Option<DateTimeUtc>,
    /// Up to when a resting Paper order was checked against the candles of
    /// the pair (EXC-011). Null in Live mode.
    pub followed_until: Option<DateTimeUtc>,
    /// Of an entry: the stop-loss and the take-profit of the position that
    /// it opens, which are placed as soon as it is filled (RSK-004).
    pub stop_loss: Option<Decimal>,
    pub take_profit: Option<Decimal>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "agent_id", to = "id")]
    pub agent: BelongsTo<super::agent::Entity>,
    #[sea_orm(belongs_to, from = "decision_id", to = "id")]
    pub decision: BelongsTo<Option<super::decision::Entity>>,
    #[sea_orm(belongs_to, from = "trade_id", to = "id")]
    pub trade: BelongsTo<Option<super::trade::Entity>>,
}

impl ActiveModelBehavior for ActiveModel {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    /// The side that undoes this one.
    pub fn opposite(self) -> Self {
        match self {
            Self::Buy => Self::Sell,
            Self::Sell => Self::Buy,
        }
    }

    /// The side as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Buy => "Buy",
            Self::Sell => "Sell",
        }
    }
}

/// EXC-004.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Kind {
    Market,
    Limit,
    StopLoss,
    TakeProfit,
}

impl Kind {
    /// Whether the order protects a position: its stop-loss or its
    /// take-profit.
    pub fn protects(self) -> bool {
        matches!(self, Self::StopLoss | Self::TakeProfit)
    }

    /// The kind as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Market => "Market",
            Self::Limit => "Limit",
            Self::StopLoss => "Stop-loss",
            Self::TakeProfit => "Take-profit",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum State {
    /// Recorded, and not yet known to be accepted: the order is being sent,
    /// or the answer to it was lost. It is asked after by its client
    /// identifier (EXC-005, REL-003).
    Pending,
    New,
    PartiallyFilled,
    Filled,
    Canceled,
    Rejected,
    Expired,
}

impl State {
    /// The states of an order that may still be filled.
    pub const OPEN: [Self; 3] = [Self::Pending, Self::New, Self::PartiallyFilled];

    /// Whether the order may still be filled.
    pub fn is_open(self) -> bool {
        Self::OPEN.contains(&self)
    }

    /// The state as a person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::New => "Resting",
            Self::PartiallyFilled => "Partially filled",
            Self::Filled => "Filled",
            Self::Canceled => "Cancelled",
            Self::Rejected => "Rejected",
            Self::Expired => "Expired",
        }
    }
}
