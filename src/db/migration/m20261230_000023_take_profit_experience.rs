//! Provider take-profit experience (issue #31): how far the price went in
//! favor of a position since its take-profit was moved last, which tells
//! whether a take-profit that was moved stood too far (TPX-005), and whether
//! the Strategist and the Risk Reviewer of an agent are told their model's
//! own take-profit experience (TPX-010).
//!
//! The rest of take-profit experience is counted from what the migrations
//! of entry experience and of stop-loss experience added: a proposal holds
//! its take-profit as proposed and as placed, and a move of a take-profit is
//! a protective order change (TPX-001).
//!
//! Nothing is filled in for the past: a position that was measured before
//! this keeps what it was measured as.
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
                    // The agents that exist get the default: their Strategist
                    // and their Risk Reviewer are told their take-profit
                    // experience until the user switches that off. The
                    // default is then dropped: the application supplies
                    // every value.
                    .add_column(boolean("take_profits_in_prompts").default(true))
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE agents ALTER COLUMN take_profits_in_prompts DROP DEFAULT",
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table("trade_measurements")
                    .add_column(decimal_null("favorable_since_move"))
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("trade_measurements")
                    .drop_column("favorable_since_move")
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    .drop_column("take_profits_in_prompts")
                    .take(),
            )
            .await
    }
}
