//! General interface (issue #20): whether a user is shown times in their
//! local time zone or in UTC (UI-003), and the mode that the agent of a
//! notification was in when its event happened (UI-004).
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
                    // The rows that exist get the default. It is then
                    // dropped: the application supplies every value.
                    .add_column(text("times").default("local"))
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE users ALTER COLUMN times DROP DEFAULT")
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table("notifications")
                    // Null: the event concerns no agent, or it was written
                    // before the mode was recorded.
                    .add_column(text_null("mode"))
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("notifications")
                    .drop_column("mode")
                    .take(),
            )
            .await?;
        manager
            .alter_table(Table::alter().table("users").drop_column("times").take())
            .await
    }
}
