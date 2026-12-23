//! Administration (issue #19): since when an Administrator has an account
//! suspended, and why (ADM-001), and the indexes that the Administration
//! pages read by: the suspended accounts, and the decision cycles of the
//! last day.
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
                    .table("users")
                    // Null: the account is not suspended.
                    .add_column(timestamp_with_time_zone_null("suspended_at"))
                    .add_column(text_null("suspension_reason"))
                    .take(),
            )
            .await?;
        // An Administrator reads the suspended accounts alone, the newest
        // first, and they are few among all.
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX idx_users_suspended ON users (id) \
                 WHERE suspended_at IS NOT NULL",
            )
            .await?;

        // Service health counts the cycles of the last day, of every user.
        // Nothing removes a decision, and no index led to one by its time.
        manager
            .create_index(
                Index::create()
                    .name("idx_decisions_started_at")
                    .table("decisions")
                    .col("started_at")
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(Index::drop().name("idx_decisions_started_at").to_owned())
            .await?;
        manager
            .get_connection()
            .execute_unprepared("DROP INDEX idx_users_suspended")
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("users")
                    .drop_column("suspended_at")
                    .drop_column("suspension_reason")
                    .take(),
            )
            .await
    }
}
