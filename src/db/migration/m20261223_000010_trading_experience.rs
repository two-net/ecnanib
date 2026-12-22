//! Provider trading experience (issue #16): the asset that the result of a
//! trade is in (TXP-002), one lesson for a trade (TXP-004), and whether the
//! Strategist and the Risk Reviewer of an agent are told its latest trades
//! and lessons (TXP-005).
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
                    .table("agents")
                    // The agents that exist get the default: their prompts
                    // tell the trades and the lessons until the user
                    // switches that off. The default is then dropped: the
                    // application supplies every value.
                    .add_column(boolean("lessons_in_prompts").default(true))
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE agents ALTER COLUMN lessons_in_prompts DROP DEFAULT")
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table("trades")
                    // Null for a trade that was opened before the service
                    // recorded it.
                    .add_column(string_null("quote_asset"))
                    .take(),
            )
            .await?;
        // The reviewer reads the trades that closed lately, and they are few
        // among all that are kept.
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX idx_trades_closed_at ON trades (closed_at) \
                 WHERE closed_at IS NOT NULL",
            )
            .await?;

        // A trade has one lesson. The key takes the place of the index on
        // the trade alone.
        manager
            .drop_index(Index::drop().name("idx_lessons_trade_id").to_owned())
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_lessons_trade_id")
                    .table("lessons")
                    .col("trade_id")
                    .unique()
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(Index::drop().name("idx_lessons_trade_id").to_owned())
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_lessons_trade_id")
                    .table("lessons")
                    .col("trade_id")
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared("DROP INDEX idx_trades_closed_at")
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("trades")
                    .drop_column("quote_asset")
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    .drop_column("lessons_in_prompts")
                    .take(),
            )
            .await
    }
}
