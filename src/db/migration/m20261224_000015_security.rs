//! Security (issue #23): an audit event keeps the number of its actor after
//! the account is gone (SEC-009, ADM-003).
//!
//! `audit_events.actor_user_id` referred to a user, and was emptied when the
//! account of a deleted user was removed (ACC-007). An event then read as
//! done by nobody, which is how the trail tells what the service did by
//! itself: who had done it could no longer be told, not even that it was a
//! person, nor that two events were the doing of the same one.
//!
//! The reference goes and the column stays. So an event keeps the number of
//! its actor, and an event without one is the service's own. The number is
//! all that is left of the account by then: the row that held its address is
//! gone, and the number names nobody.
//!
//! This file is a record of what was applied and never changes.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const KEY: &str = "fk_audit_events_actor_user_id";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_foreign_key(
                ForeignKey::drop()
                    .table("audit_events")
                    .name(KEY)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // An account that is gone cannot be referred to: its events are
        // again without their actor, as the reference left them.
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE audit_events SET actor_user_id = NULL
                 WHERE actor_user_id IS NOT NULL AND NOT EXISTS (
                     SELECT FROM users WHERE users.id = audit_events.actor_user_id)",
            )
            .await?;
        manager
            .create_foreign_key(
                ForeignKey::create()
                    .name(KEY)
                    .from("audit_events", "actor_user_id")
                    .to("users", "id")
                    .on_delete(ForeignKeyAction::SetNull)
                    .to_owned(),
            )
            .await
    }
}
