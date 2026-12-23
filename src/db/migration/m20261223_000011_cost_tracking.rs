//! AI cost tracking (issue #17): when a user was last told that an agent had
//! reached 80% of an AI budget (COST-006), the mode that the summarized AI
//! calls of a day were made in (COST-005), and the index that the calls of
//! an agent in a period are read by (COST-004, COST-006).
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
                    // Null: the user was not told, or not since the budget
                    // changed.
                    .add_column(timestamp_with_time_zone_null("daily_budget_warned_at"))
                    .add_column(timestamp_with_time_zone_null("monthly_budget_warned_at"))
                    .take(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table("ai_call_summaries")
                    // Null for calls that belong to no cycle.
                    .add_column(text_null("mode"))
                    .take(),
            )
            .await?;
        // The summaries that exist are of calls that are gone. They get the
        // mode of the first cycle of their agent in their day: an agent
        // changes its mode only while it is stopped, so a day has two modes
        // only when its user switched it then. A day without a cycle stays
        // without a mode.
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE ai_call_summaries AS summary SET mode = ( \
                     SELECT decision.mode FROM decisions AS decision \
                     WHERE decision.agent_id = summary.agent_id \
                       AND decision.candle_close_at >= summary.day::timestamp AT TIME ZONE 'UTC' \
                       AND decision.candle_close_at \
                           < (summary.day + 1)::timestamp AT TIME ZONE 'UTC' \
                     ORDER BY decision.candle_close_at, decision.id \
                     LIMIT 1) \
                 WHERE summary.agent_id IS NOT NULL",
            )
            .await?;

        // What an agent spent in a day or in a month is read after every
        // call (COST-006). The index takes the place of the one on the agent
        // alone.
        manager
            .drop_index(Index::drop().name("idx_ai_calls_agent_id").to_owned())
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_ai_calls_agent_id_called_at")
                    .table("ai_calls")
                    .col("agent_id")
                    .col("called_at")
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .name("idx_ai_calls_agent_id_called_at")
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_ai_calls_agent_id")
                    .table("ai_calls")
                    .col("agent_id")
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("ai_call_summaries")
                    .drop_column("mode")
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    .drop_column("daily_budget_warned_at")
                    .drop_column("monthly_budget_warned_at")
                    .take(),
            )
            .await
    }
}
