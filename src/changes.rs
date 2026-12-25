//! Whose data changed, told to the pages that are open (UI-002).
//!
//! What a user is shown changes while nobody presses anything: a decision
//! cycle takes its next step, an order is filled, an agent is paused. The
//! code that wrote it tells so here, once its transaction is committed, and
//! the pages that the user has open are asked to read again (`web::live`).
//!
//! It is a hint and nothing more. It names a user and carries no data, so
//! whoever reads again is authorized as ever (SEC-003). One that is lost
//! costs nothing but time: an open page reads again by itself every few
//! seconds.

use tokio::sync::broadcast;

/// How many hints wait for a page that is slow to take them. One that finds
/// some missing takes it that its user is among them.
const HELD: usize = 1_024;

pub struct Changes(broadcast::Sender<i64>);

impl Default for Changes {
    fn default() -> Self {
        Self(broadcast::Sender::new(HELD))
    }
}

impl Changes {
    /// Something of the user `user_id` changed, and is stored.
    pub fn of(&self, user_id: i64) {
        // Nobody listens while no page is open.
        let _ = self.0.send(user_id);
    }

    /// The hints from now on, about every user.
    pub fn listen(&self) -> broadcast::Receiver<i64> {
        self.0.subscribe()
    }
}
