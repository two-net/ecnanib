//! Whether a model can be told how much effort to put into an answer, as
//! its provider's list tells it (CAT-001): a cycle with little time tells
//! the models that can be told (PRF-002).
//!
//! It is null where the list does not say, and for every model until the
//! catalog is synchronized next.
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
                    .table("provider_models")
                    .add_column(boolean_null("effort"))
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("provider_models")
                    .drop_column("effort")
                    .take(),
            )
            .await
    }
}
