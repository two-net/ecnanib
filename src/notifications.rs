//! Notifications (NTF-001): what the service tells a user in the interface.
//!
//! A notification is written where its event happens, in the transaction
//! that the event is part of. Issue #18 shows them.

use chrono::{DateTime, Utc};
use sea_orm::{ActiveModelTrait, ConnectionTrait, DbErr, Set};

use crate::db::entity::notification;

/// Writes a notification for the user `user_id`, unread. `agent_id` is the
/// agent that the event concerns, if it concerns one.
pub async fn notify(
    db: &impl ConnectionTrait,
    user_id: i64,
    agent_id: Option<i64>,
    event: notification::Event,
    message: String,
    now: DateTime<Utc>,
) -> Result<(), DbErr> {
    notification::ActiveModel {
        user_id: Set(user_id),
        agent_id: Set(agent_id),
        event: Set(event),
        message: Set(message),
        read_at: Set(None),
        created_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(())
}
