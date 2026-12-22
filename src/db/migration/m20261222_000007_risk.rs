//! Aggressive profile and safeguards (issue #13): what the loss limits keep
//! of an agent (RSK-006), and the halts of new positions (RSK-008).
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
                    // Until when the daily loss limit keeps the agent
                    // paused, and since when its drawdown is measured.
                    .add_column(timestamp_with_time_zone_null("paused_until"))
                    .add_column(timestamp_with_time_zone_null("drawdown_from"))
                    .take(),
            )
            .await?;

        // One row for each halt and each resume. The last one tells whether
        // new positions are halted.
        manager
            .create_table(
                Table::create()
                    .table("halts")
                    .col(big_pk_auto("id"))
                    .col(boolean("halted"))
                    .col(big_integer_null("actor_user_id"))
                    .col(text_null("reason"))
                    .col(timestamp_with_time_zone("changed_at"))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_halts_actor_user_id")
                            .from("halts", "actor_user_id")
                            .to("users", "id")
                            .on_delete(ForeignKeyAction::SetNull),
                    )
                    .take(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_halts_actor_user_id")
                    .table("halts")
                    .col("actor_user_id")
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("halts").take())
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("agents")
                    .drop_column("paused_until")
                    .drop_column("drawdown_from")
                    .take(),
            )
            .await
    }
}
