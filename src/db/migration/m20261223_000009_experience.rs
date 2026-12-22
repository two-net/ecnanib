//! Provider decision experience (issue #15): what a stance was scored
//! against (DXP-002), what a rejected proposal would have come to
//! (DXP-004), and whether the roles of an agent are told their own record
//! (DXP-007).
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
                    // The agents that exist get the default: their roles are
                    // told their record until the user switches that off.
                    // The default is then dropped: the application supplies
                    // every value.
                    .add_column(boolean("experience_in_prompts").default(true))
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE agents ALTER COLUMN experience_in_prompts DROP DEFAULT",
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table("experience_scores")
                    // The two closes that a stance was scored against, and
                    // the least difference of them that counted as a move.
                    .add_column(decimal_null("reference_price"))
                    .add_column(decimal_null("horizon_price"))
                    .add_column(decimal_null("min_move"))
                    .add_column(text_null("rejected_would_have"))
                    .take(),
            )
            .await?;
        // The scorer reads the stances that are not scored yet, and they are
        // few among all that are kept.
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX idx_experience_scores_unscored ON experience_scores (decision_id) \
                 WHERE outcome IS NULL AND stance IS NOT NULL",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP INDEX idx_experience_scores_unscored")
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("experience_scores")
                    .drop_column("reference_price")
                    .drop_column("horizon_price")
                    .drop_column("min_move")
                    .drop_column("rejected_would_have")
                    .take(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    .drop_column("experience_in_prompts")
                    .take(),
            )
            .await
    }
}
