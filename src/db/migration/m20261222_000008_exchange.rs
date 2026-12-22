//! Binance integration (issue #14): what following an order needs to know
//! of it (EXC-007, EXC-008, EXC-011), what a fee was worth (EXC-010), what
//! a position keeps of its protective orders and of the exchange's own
//! figures (RSK-004, DEC-002), and the position mode of a Futures account
//! (EXC-006).
//!
//! This file is a record of what was applied and never changes.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("orders")
                    // The orders that exist were ended by nothing outside the
                    // service. The default is then dropped: the application
                    // supplies every value.
                    .add_column(boolean("external").default(false))
                    .add_column(timestamp_with_time_zone_null("cancel_requested_at"))
                    .add_column(timestamp_with_time_zone_null("followed_until"))
                    // Of an entry: the levels of the position that it opens.
                    .add_column(decimal_null("stop_loss"))
                    .add_column(decimal_null("take_profit"))
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE orders ALTER COLUMN external DROP DEFAULT")
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table("order_fills")
                    // What the fee was worth in the pair's quote asset. Null
                    // where that is not known.
                    .add_column(decimal_null("fee_in_quote"))
                    .take(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table("trades")
                    .add_column(decimal_null("stop_loss"))
                    .add_column(decimal_null("take_profit"))
                    .add_column(decimal_null("margin"))
                    .add_column(decimal_null("liquidation_price"))
                    .add_column(text_null("exit_reason"))
                    .take(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table("credentials")
                    // Null for a provider's key, and for a key that may not
                    // trade on Futures.
                    .add_column(boolean_null("one_way"))
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("credentials")
                    .drop_column("one_way")
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("trades")
                    .drop_column("stop_loss")
                    .drop_column("take_profit")
                    .drop_column("margin")
                    .drop_column("liquidation_price")
                    .drop_column("exit_reason")
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("order_fills")
                    .drop_column("fee_in_quote")
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("orders")
                    .drop_column("external")
                    .drop_column("cancel_requested_at")
                    .drop_column("followed_until")
                    .drop_column("stop_loss")
                    .drop_column("take_profit")
                    .take(),
            )
            .await
    }
}
