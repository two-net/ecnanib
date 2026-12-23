//! The audit trail (SEC-009, ADM-003): who did what, and when.
//!
//! The trail belongs to the service and outlives the account it tells of
//! (ACC-007): an event keeps the number of its actor when the account is
//! gone, and the number names nobody by then. An event without an actor is
//! the service's own doing.
//!
//! Nothing changes or removes an event: this module writes them, and no
//! other code touches the table.

use chrono::{DateTime, Utc};
use sea_orm::{ActiveModelTrait, ConnectionTrait, DbErr, Set};
use serde_json::Value;

use crate::db::entity::audit_event;

/// Writes an event to the trail, and to the log.
///
/// `actor` is the user who did it, or nobody for the service itself.
/// `details` holds identifiers and counts, never an address or a secret.
pub async fn record(
    db: &impl ConnectionTrait,
    actor: Option<i64>,
    action: &'static str,
    details: Option<Value>,
    now: DateTime<Utc>,
) -> Result<(), DbErr> {
    audit_event::ActiveModel {
        actor_user_id: Set(actor),
        action: Set(action.to_owned()),
        details: Set(details),
        occurred_at: Set(now),
        ..Default::default()
    }
    .insert(db)
    .await?;
    tracing::info!(user = actor, action, "audit event");
    Ok(())
}
