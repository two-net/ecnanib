//! Agents (issue #9): an agent can be archived, and the changes of state of
//! one agent are found in the audit trail.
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
                    .add_column(timestamp_with_time_zone_null("archived_at"))
                    .take(),
            )
            .await?;
        // The audit trail holds every change of state of an agent (AGT-004),
        // with the agent in its details. A page reads them by the agent.
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX idx_audit_events_agent ON audit_events ((details -> 'agent'))",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP INDEX idx_audit_events_agent")
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    .drop_column("archived_at")
                    .take(),
            )
            .await
    }
}
