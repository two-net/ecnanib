//! Order: exchange and client identifiers, state, fills and fees.
//!
//! The fills, with their fees, are in [`order_fill`](super::order_fill).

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

/// EXC-004.
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum Kind {
    Market,
    Limit,
    StopLoss,
    TakeProfit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text", rename_all = "snake_case")]
pub enum State {
    New,
    PartiallyFilled,
    Filled,
    Canceled,
    Rejected,
    Expired,
}
