//! One execution of an order, with its fee (EXC-010).

use sea_orm::entity::prelude::*;

#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "order_fills")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    pub order_id: i64,
    /// The exchange's identifier of the execution. Null in Paper mode.
    pub exchange_trade_id: Option<String>,
    pub price: Decimal,
    pub quantity: Decimal,
    pub fee: Decimal,
    /// The asset the fee was charged in.
    pub fee_asset: String,
    /// What the fee was worth in the pair's quote asset when the fill was
    /// recorded: the fees of a trade are their sum (EXC-010). Null where a
    /// fee in a third asset could not be valued.
    pub fee_in_quote: Option<Decimal>,
    pub filled_at: DateTimeUtc,
    #[sea_orm(belongs_to, from = "user_id", to = "id", on_delete = "Cascade")]
    pub user: BelongsTo<super::user::Entity>,
    #[sea_orm(belongs_to, from = "order_id", to = "id", on_delete = "Cascade")]
    pub order: BelongsTo<super::order::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
