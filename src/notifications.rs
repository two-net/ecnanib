//! Notifications (NTF-001, NTF-002): what the service tells a user in the
//! interface, and whether the user has read it.
//!
//! A notification is written where its event happens, in the transaction
//! that the event is part of. It is unread until its user opens the list:
//! that marks all of them as read. Nothing else changes it, and nothing
//! removes it while the account lasts.
//!
//! The list still tells its user which ones they had not read when they
//! opened it: [`unread_at`].
//!
//! Every page tells how many are unread, and `web::notifications` shows the
//! list.

use chrono::{DateTime, Utc};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait,
    QueryFilter, QueryOrder, QuerySelect, Set, prelude::Expr,
};

use crate::db::entity::{Owned, agent::Mode, notification};

/// How many notifications a page of the list holds.
pub const PAGE: u64 = 50;

/// Writes a notification for the user `user_id`, unread. `agent` is the
/// agent that the event concerns, if it concerns one, with the mode that it
/// was in when the event happened: the list tells Paper and Live apart
/// (UI-004).
pub async fn notify(
    db: &impl ConnectionTrait,
    user_id: i64,
    agent: Option<(i64, Mode)>,
    event: notification::Event,
    message: String,
    now: DateTime<Utc>,
) -> Result<(), DbErr> {
    notification::ActiveModel {
        user_id: Set(user_id),
        agent_id: Set(agent.map(|(id, _)| id)),
        mode: Set(agent.map(|(_, mode)| mode)),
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

/// How many notifications of the user `user_id` are unread (NTF-002).
pub async fn unread(db: &impl ConnectionTrait, user_id: i64) -> Result<u64, DbErr> {
    notification::Entity::owned_by(user_id)
        .filter(notification::Column::ReadAt.is_null())
        .count(db)
        .await
}

/// Whether a notification that was read at `read_at`, if it was, is unread
/// to the user who opened the list at `since` (NTF-002).
///
/// Opening the list marks all as read, and what it marks is still told as
/// unread while the user stays: so is one that was read at `since` or
/// later. Without `since`, one that is unread.
pub fn unread_at(read_at: Option<DateTime<Utc>>, since: Option<DateTime<Utc>>) -> bool {
    read_at.is_none_or(|read_at| since.is_some_and(|since| read_at >= since))
}

/// The notifications of the user `user_id`, the newest first and at most
/// `limit`: those before the notification `before`, or the latest. With
/// `only_unread`, the ones among them that are unread to the user who
/// opened the list at `since`: [`unread_at`].
pub async fn list(
    db: &impl ConnectionTrait,
    user_id: i64,
    only_unread: bool,
    since: Option<DateTime<Utc>>,
    before: Option<i64>,
    limit: u64,
) -> Result<Vec<notification::Model>, DbErr> {
    let mut notifications = notification::Entity::owned_by(user_id)
        .order_by_desc(notification::Column::Id)
        .limit(limit);
    if only_unread {
        let mut unread = Condition::any().add(notification::Column::ReadAt.is_null());
        if let Some(since) = since {
            unread = unread.add(notification::Column::ReadAt.gte(since));
        }
        notifications = notifications.filter(unread);
    }
    if let Some(before) = before {
        notifications = notifications.filter(notification::Column::Id.lt(before));
    }
    notifications.all(db).await
}

/// Marks the unread notifications of the user `user_id` as read (NTF-002).
/// Returns how many.
///
/// The list is read after this, so what is marked is in it: nothing is
/// marked as read that the list does not hold. One that is read already
/// keeps the time it was first read at.
pub async fn mark_all_read(
    db: &impl ConnectionTrait,
    user_id: i64,
    now: DateTime<Utc>,
) -> Result<u64, DbErr> {
    let marked = notification::Entity::update_many()
        .col_expr(notification::Column::ReadAt, Expr::value(Some(now)))
        .filter(notification::Entity::OWNER.eq(user_id))
        .filter(notification::Column::ReadAt.is_null())
        .exec(db)
        .await?;
    Ok(marked.rows_affected)
}

#[cfg(test)]
pub mod tests {
    use chrono::TimeDelta;
    use sea_orm::DatabaseConnection;

    use super::*;
    use crate::{db::testing, testutil};

    /// Writes `count` notifications for the user `user_id`, a minute apart
    /// from `from`, and returns their identifiers, oldest first.
    pub async fn written(
        db: &DatabaseConnection,
        user_id: i64,
        count: i64,
        from: DateTime<Utc>,
    ) -> Vec<i64> {
        for nth in 0..count {
            let event = notification::Event::PositionOpened;
            let message = format!("Notification {nth} of user {user_id}.");
            let at = from + TimeDelta::minutes(nth);
            notify(db, user_id, None, event, message, at).await.unwrap();
        }
        let mut ids: Vec<i64> = notification::Entity::owned_by(user_id)
            .select_only()
            .column(notification::Column::Id)
            .order_by_asc(notification::Column::Id)
            .into_tuple()
            .all(db)
            .await
            .unwrap();
        ids.split_off(ids.len() - usize::try_from(count).unwrap())
    }

    /// When the notification `id` was read, if it was.
    async fn read_at(db: &DatabaseConnection, id: i64) -> Option<DateTime<Utc>> {
        let found = notification::Entity::find_by_id(id).one(db).await;
        found.unwrap().expect("the notification exists").read_at
    }

    /// The identifiers of what `list` finds.
    async fn listed(
        db: &DatabaseConnection,
        user_id: i64,
        only_unread: bool,
        since: Option<DateTime<Utc>>,
        before: Option<i64>,
        limit: u64,
    ) -> Vec<i64> {
        let found = list(db, user_id, only_unread, since, before, limit).await;
        found.unwrap().into_iter().map(|found| found.id).collect()
    }

    /// NTF-002: the list tells as unread what is unread, and what its user
    /// read by opening it.
    #[test]
    fn what_opening_the_list_marked_is_still_told_as_unread() {
        let opened = testutil::exchange_time();
        let earlier = opened - TimeDelta::seconds(1);
        let later = opened + TimeDelta::seconds(1);
        // Unread, whenever the list was opened.
        assert!(unread_at(None, None));
        assert!(unread_at(None, Some(opened)));
        // Read when the list was opened, or while it stayed open.
        assert!(unread_at(Some(opened), Some(opened)));
        assert!(unread_at(Some(later), Some(opened)));
        // Read before that, and read at any time to who opens it anew.
        assert!(!unread_at(Some(earlier), Some(opened)));
        assert!(!unread_at(Some(earlier), None));
        assert!(!unread_at(Some(later), None));
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// NTF-002: a notification is unread until all are marked, which
    /// opening the list does, and the list holds the newest first, by page.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn notifications_are_listed_and_marked_as_read() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let at = testutil::exchange_time();
        let ada = testing::account(&db, "ada", at).await.id;
        assert_eq!(unread(&db, ada).await.unwrap(), 0);
        assert_eq!(listed(&db, ada, false, None, None, 10).await, [0i64; 0]);

        let ids = written(&db, ada, 5, at).await;
        assert_eq!(unread(&db, ada).await.unwrap(), 5);
        // The newest first, and no more than asked for.
        let newest_first: Vec<i64> = ids.iter().rev().copied().collect();
        assert_eq!(listed(&db, ada, false, None, None, 10).await, newest_first);
        assert_eq!(
            listed(&db, ada, false, None, None, 2).await,
            newest_first[..2]
        );
        // The page before a notification.
        assert_eq!(
            listed(&db, ada, false, None, Some(ids[3]), 2).await,
            [ids[2], ids[1]]
        );
        assert_eq!(
            listed(&db, ada, false, None, Some(ids[0]), 2).await,
            [0i64; 0]
        );
        // The unread ones: all of them so far, also by page.
        assert_eq!(listed(&db, ada, true, None, None, 10).await, newest_first);
        assert_eq!(
            listed(&db, ada, true, None, Some(ids[2]), 10).await,
            [ids[1], ids[0]]
        );

        // All are marked, at the time they were marked.
        let later = at + TimeDelta::hours(1);
        assert_eq!(mark_all_read(&db, ada, later).await.unwrap(), 5);
        assert_eq!(unread(&db, ada).await.unwrap(), 0);
        assert_eq!(read_at(&db, ids[1]).await, Some(later));
        // Read, they are all still in the list, and none is unread: but to
        // the user who opened the list then, they all are, also by page.
        assert_eq!(listed(&db, ada, false, None, None, 10).await, newest_first);
        assert_eq!(listed(&db, ada, true, None, None, 10).await, [0i64; 0]);
        assert_eq!(
            listed(&db, ada, true, Some(later), None, 10).await,
            newest_first
        );
        assert_eq!(
            listed(&db, ada, true, Some(later), Some(ids[2]), 10).await,
            [ids[1], ids[0]]
        );

        // What is written since is unread, and is marked alone: what was
        // read keeps its time.
        let newer = written(&db, ada, 2, later).await;
        let again = later + TimeDelta::hours(1);
        assert_eq!(unread(&db, ada).await.unwrap(), 2);
        assert_eq!(
            listed(&db, ada, true, None, None, 10).await,
            [newer[1], newer[0]]
        );
        assert_eq!(mark_all_read(&db, ada, again).await.unwrap(), 2);
        assert_eq!(mark_all_read(&db, ada, again).await.unwrap(), 0);
        assert_eq!(unread(&db, ada).await.unwrap(), 0);
        assert_eq!(read_at(&db, ids[1]).await, Some(later));
        assert_eq!(read_at(&db, newer[0]).await, Some(again));
        // To the user who stayed, all are unread. To one who opened the
        // list when the two were marked, those two.
        let all: Vec<i64> = ids.iter().chain(&newer).rev().copied().collect();
        assert_eq!(listed(&db, ada, false, None, None, 10).await, all);
        assert_eq!(listed(&db, ada, true, Some(later), None, 10).await, all);
        assert_eq!(
            listed(&db, ada, true, Some(again), None, 10).await,
            [newer[1], newer[0]]
        );
        assert_eq!(listed(&db, ada, true, None, None, 10).await, [0i64; 0]);
    }

    /// UI-004: a notification about an agent keeps the mode that it was
    /// written in, whatever mode the agent is switched to afterwards. One
    /// that is about no agent has none.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_notification_keeps_the_mode_of_its_agent() {
        use crate::db::entity::agent::Mode;

        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let at = testutil::exchange_time();
        let seed = testing::seed(&db, "ada", at).await;
        let (user, agent) = (seed.user.id, seed.agent.id);
        // What the seed wrote is of the mode of its agent.
        let seeded = list(&db, user, false, None, None, 10).await.unwrap();
        assert!(!seeded.is_empty());
        for told in &seeded {
            assert_eq!(told.mode, Some(seed.agent.mode), "{told:?}");
        }

        let event = notification::Event::PositionClosed;
        for (about, text) in [
            (Some((agent, Mode::Paper)), "On paper."),
            (Some((agent, Mode::Live)), "With real funds."),
            (None, "About no agent."),
        ] {
            notify(&db, user, about, event, text.to_owned(), at)
                .await
                .unwrap();
        }
        let newest = list(&db, user, false, None, None, 3).await.unwrap();
        let kept: Vec<(Option<i64>, Option<Mode>, &str)> = newest
            .iter()
            .rev()
            .map(|told| (told.agent_id, told.mode, told.message.as_str()))
            .collect();
        assert_eq!(
            kept,
            [
                (Some(agent), Some(Mode::Paper), "On paper."),
                (Some(agent), Some(Mode::Live), "With real funds."),
                (None, None, "About no agent."),
            ]
        );
    }

    /// ACC-004, SEC-003: a user counts, lists and marks only their own
    /// notifications.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_user_reaches_only_their_own_notifications() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let at = testutil::exchange_time();
        let ada = testing::account(&db, "ada", at).await.id;
        let bob = testing::account(&db, "bob", at).await.id;
        let of_ada = written(&db, ada, 2, at).await;
        let of_bob = written(&db, bob, 3, at).await;

        assert_eq!(unread(&db, ada).await.unwrap(), 2);
        assert_eq!(unread(&db, bob).await.unwrap(), 3);
        assert_eq!(
            listed(&db, ada, false, None, None, 10).await,
            [of_ada[1], of_ada[0]]
        );

        // Nothing of another user is marked, and what was marked is told
        // to its own user alone.
        assert_eq!(mark_all_read(&db, ada, at).await.unwrap(), 2);
        assert_eq!(unread(&db, ada).await.unwrap(), 0);
        assert_eq!(unread(&db, bob).await.unwrap(), 3);
        assert_eq!(
            listed(&db, ada, true, Some(at), None, 10).await,
            [of_ada[1], of_ada[0]]
        );
        assert_eq!(
            listed(&db, bob, true, Some(at), None, 10).await,
            [of_bob[2], of_bob[1], of_bob[0]]
        );
    }
}
