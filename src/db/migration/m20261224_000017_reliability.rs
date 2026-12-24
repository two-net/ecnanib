//! Reliability (issue #25): the runs of the service, from which it tells
//! how much of a month it was available (REL-004).
//!
//! One row for each start. There are few: no index beside the key.
//!
//! This file is a record of what was applied and never changes.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("service_runs")
                    .col(big_pk_auto("id"))
                    .col(timestamp_with_time_zone("started_at"))
                    .col(timestamp_with_time_zone("seen_at"))
                    // Null: the run goes on, or it broke off.
                    .col(timestamp_with_time_zone_null("stopped_at"))
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("service_runs").take())
            .await
    }
}
