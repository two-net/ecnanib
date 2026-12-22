//! The model catalog (issue #8): what a provider's list does not tell of a
//! model is unknown, and the outcome of every synchronization is kept.
//!
//! This file is a record of what was applied and never changes.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Null where the provider's list does not say whether a model has
        // the capability (CAT-001).
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE provider_models \
                 ALTER COLUMN structured_output DROP NOT NULL, \
                 ALTER COLUMN live_search DROP NOT NULL",
            )
            .await?;

        // One row for each synchronization of a provider (CAT-006).
        manager
            .create_table(
                Table::create()
                    .table("catalog_syncs")
                    .col(big_pk_auto("id"))
                    .col(text("provider"))
                    .col(text("outcome"))
                    .col(text_null("error"))
                    .col(timestamp_with_time_zone("finished_at"))
                    .take(),
            )
            .await?;
        // The last synchronization of a provider is found by its time.
        manager
            .create_index(
                Index::create()
                    .name("idx_catalog_syncs_provider_finished_at")
                    .table("catalog_syncs")
                    .col("provider")
                    .col("finished_at")
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("catalog_syncs").take())
            .await?;
        // A capability that was not told is taken as one the model has not.
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE provider_models SET structured_output = false \
                 WHERE structured_output IS NULL; \
                 UPDATE provider_models SET live_search = false WHERE live_search IS NULL; \
                 ALTER TABLE provider_models \
                 ALTER COLUMN structured_output SET NOT NULL, \
                 ALTER COLUMN live_search SET NOT NULL",
            )
            .await?;
        Ok(())
    }
}
