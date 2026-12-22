//! Accounts and access (issue #6): what `users` needs for the recovery code,
//! the lockout and deletion, and the `sessions` table.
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
                    .add_column(blob_null("recovery_code_hash"))
                    // The rows that exist get the default. It is then
                    // dropped: the application supplies every value.
                    .add_column(integer("failed_attempts").default(0))
                    .add_column(timestamp_with_time_zone_null("locked_until"))
                    .add_column(timestamp_with_time_zone_null("deleted_at"))
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE users ALTER COLUMN failed_attempts DROP DEFAULT")
            .await?;

        manager
            .create_table(
                Table::create()
                    .table("sessions")
                    .col(big_pk_auto("id"))
                    .col(big_integer("user_id"))
                    .col(blob_uniq("token_hash"))
                    .col(timestamp_with_time_zone("created_at"))
                    .col(timestamp_with_time_zone("expires_at"))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_sessions_user_id")
                            .from("sessions", "user_id")
                            .to("users", "id")
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .take(),
            )
            .await?;

        // The foreign key, and the times that the retention job filters by.
        for (table, column) in [
            ("sessions", "user_id"),
            ("sessions", "expires_at"),
            ("users", "deleted_at"),
        ] {
            let index = Index::create()
                .name(format!("idx_{table}_{column}"))
                .table(table)
                .col(column)
                .take();
            manager.create_index(index).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table("sessions").take())
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table("users")
                    .drop_column("recovery_code_hash")
                    .drop_column("failed_attempts")
                    .drop_column("locked_until")
                    .drop_column("deleted_at")
                    .take(),
            )
            .await
    }
}
