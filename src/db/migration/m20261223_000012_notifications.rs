//! Notifications (issue #18): the indexes that the unread notifications of
//! a user are counted by, on every page (NTF-001), and that the list is read
//! by, a page at a time (NTF-002).
//!
//! This file is a record of what was applied and never changes.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Every page tells how many notifications of its user are unread,
        // and they are few among all that are kept: nothing removes a
        // notification. The same index reads the list of the unread ones.
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE INDEX idx_notifications_unread ON notifications (user_id, id) \
                 WHERE read_at IS NULL",
            )
            .await?;

        // The list holds the newest of a user first, a page at a time. The
        // index takes the place of the one on the user alone.
        manager
            .drop_index(Index::drop().name("idx_notifications_user_id").to_owned())
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_notifications_user_id_id")
                    .table("notifications")
                    .col("user_id")
                    .col("id")
                    .take(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .name("idx_notifications_user_id_id")
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_notifications_user_id")
                    .table("notifications")
                    .col("user_id")
                    .take(),
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared("DROP INDEX idx_notifications_unread")
            .await?;
        Ok(())
    }
}
