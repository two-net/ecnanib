//! The models that a provider offers to a key, as it told them when the key
//! was last checked: the API keys page tells from them whether the models
//! that the agents of the user have are within reach of the key.
//!
//! It is null for the Binance key, and for a key that was last checked
//! before this.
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
                    .table("credentials")
                    .add_column(json_binary_null("models"))
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table("credentials")
                    .drop_column("models")
                    .take(),
            )
            .await
    }
}
