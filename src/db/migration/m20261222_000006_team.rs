//! Provider team and roles (issue #11): an agent can have its roles
//! reassigned automatically (TEAM-007).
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
                    // The agents that exist get the default: automatic
                    // assignment is off until its user switches it on. The
                    // default is then dropped: the application supplies
                    // every value.
                    .add_column(boolean("automatic_roles").default(false))
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE agents ALTER COLUMN automatic_roles DROP DEFAULT")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    .drop_column("automatic_roles")
                    .take(),
            )
            .await
    }
}
