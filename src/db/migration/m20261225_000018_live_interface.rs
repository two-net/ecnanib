//! The live interface: what the system computed of a proposal, which a
//! decision record shows while its cycle still runs, and what the agent had
//! made when the cycle began, of which its pages draw a curve.
//!
//! The first is null until the Strategist has answered, and the second
//! until the cycle has its snapshot. Both are null for every cycle before
//! this.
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
                    .table("decisions")
                    .add_column(json_binary_null("computed"))
                    .add_column(decimal_null("made"))
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("decisions")
                    .drop_column("computed")
                    .drop_column("made")
                    .take(),
            )
            .await
    }
}
