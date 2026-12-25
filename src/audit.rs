//! The audit trail (SEC-009, ADM-003): who did what, and when.
//!
//! The trail belongs to the service and outlives the account it tells of
//! (ACC-007): an event keeps the number of its actor when the account is
//! gone, and the number names nobody by then. An event without an actor is
//! the service's own doing.
//!
//! Nothing changes or removes an event: this module writes them, and no
//! other code touches the table.
//!
//! An Administrator reads what Administrators did ([`administrative`]), and
//! no more of the trail than that: what users do with their agents and their
//! keys is theirs (ADM-002). A user finds the events of an agent on its
//! page.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, Set,
};
use serde_json::Value;

use crate::db::entity::{audit_event, user};

/// What Administrators do, as the trail names it (ADM-001).
pub const ADMINISTRATIVE: [&str; 8] = [
    "account_suspended",
    "account_reactivated",
    "new_positions_halted",
    "new_positions_resumed",
    "prompt_version_published",
    "catalog_synchronized",
    "model_price_set",
    "administrator_claimed",
];

/// What Administrators did, the newest first and at most `limit`: what was
/// before the event `before`, or the latest. Each with the address of who
/// did it, while the account exists. What the service does by itself, such
/// as the synchronizations on schedule, is not among it.
pub async fn administrative(
    db: &impl ConnectionTrait,
    before: Option<i64>,
    limit: u64,
) -> Result<Vec<(audit_event::Model, Option<String>)>, DbErr> {
    let mut events = audit_event::Entity::find()
        .filter(audit_event::Column::Action.is_in(ADMINISTRATIVE))
        .filter(audit_event::Column::ActorUserId.is_not_null())
        .order_by_desc(audit_event::Column::Id)
        .limit(limit);
    if let Some(before) = before {
        events = events.filter(audit_event::Column::Id.lt(before));
    }
    let events = events.all(db).await?;
    let actors = events.iter().filter_map(|event| event.actor_user_id);
    let actors: HashMap<i64, String> = user::Entity::find()
        .select_only()
        .columns([user::Column::Id, user::Column::Email])
        .filter(user::Column::Id.is_in(actors))
        .into_tuple::<(i64, String)>()
        .all(db)
        .await?
        .into_iter()
        .collect();
    let named = |event: audit_event::Model| {
        let actor = event.actor_user_id.and_then(|id| actors.get(&id).cloned());
        (event, actor)
    };
    Ok(events.into_iter().map(named).collect())
}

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

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone};
    use serde_json::json;

    use super::*;
    use crate::db::testing;

    /// ADM-002, ADM-003: what Administrators did is read, a page at a time
    /// and the newest first. What a user did is not among it, and an account
    /// that is gone leaves its events without a name.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn an_administrator_reads_what_administrators_did() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let now = Utc.with_ymd_and_hms(2026, 12, 25, 9, 0, 0).unwrap();
        let ada = testing::account(&db, "ada", now).await;
        let gone = ada.id + 1_000;
        let does = async |actor: Option<i64>, action: &'static str, minutes: i64| {
            let details = json!({ "user": 7 });
            let at = now + TimeDelta::minutes(minutes);
            record(&db, actor, action, Some(details), at).await.unwrap();
        };
        does(Some(ada.id), "account_suspended", 1).await;
        does(Some(ada.id), "agent_created", 2).await;
        does(Some(ada.id), "sign_in", 3).await;
        does(None, "agent_error", 4).await;
        does(None, "catalog_synchronized", 4).await;
        does(Some(gone), "account_reactivated", 5).await;

        let read = administrative(&db, None, 10).await.unwrap();
        let told: Vec<(&str, Option<&str>)> = read
            .iter()
            .map(|(event, actor)| (event.action.as_str(), actor.as_deref()))
            .collect();
        let expected = [
            ("account_reactivated", None),
            ("account_suspended", Some(ada.email.as_str())),
        ];
        assert_eq!(told, expected);
        // A page at a time.
        let first = administrative(&db, None, 1).await.unwrap();
        assert_eq!(first, read[..1]);
        let next = administrative(&db, Some(first[0].0.id), 1).await.unwrap();
        assert_eq!(next, read[1..]);
    }

    /// ADM-003: the actions that an Administrator reads are ones that the
    /// service writes, by the same names.
    #[test]
    fn an_action_is_read_by_the_name_it_is_written_by() {
        let files = [
            ("suspension", include_str!("accounts/suspension.rs")),
            ("halt", include_str!("risk/halt.rs")),
            ("prompts", include_str!("prompts.rs")),
            ("catalog", include_str!("catalog.rs")),
            ("accounts", include_str!("accounts.rs")),
        ];
        for action in ADMINISTRATIVE {
            let written = format!("\"{action}\"");
            let mut files = files.iter();
            assert!(files.any(|(_, code)| code.contains(&written)), "{action}");
        }
    }
}
