//! Credentials (issue #7): one credential for each service of a user, and
//! what Binance tells about a key.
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
                    // Null for a provider's key, which has no such thing.
                    .add_column(boolean_null("spot_trading"))
                    .add_column(boolean_null("futures_trading"))
                    .add_column(boolean_null("ip_restricted"))
                    .take(),
            )
            .await?;

        // A user has one credential for each service (KEY-009: saving again
        // replaces it). The key starts with the owner, so the index on the
        // owner alone is no longer needed.
        manager
            .create_index(
                Index::create()
                    .name("idx_credentials_user_id_service")
                    .table("credentials")
                    .col("user_id")
                    .col("service")
                    .unique()
                    .take(),
            )
            .await?;
        manager
            .drop_index(Index::drop().name("idx_credentials_user_id").to_owned())
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_index(
                Index::create()
                    .name("idx_credentials_user_id")
                    .table("credentials")
                    .col("user_id")
                    .take(),
            )
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .name("idx_credentials_user_id_service")
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("credentials")
                    .drop_column("spot_trading")
                    .drop_column("futures_trading")
                    .drop_column("ip_restricted")
                    .take(),
            )
            .await
    }
}
