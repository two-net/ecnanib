//! Spreading the calls to the AI providers (PRF-003).
//!
//! A provider limits how often one key may ask, in requests and in tokens a
//! minute, and holds a key to that in much shorter spans: what a key may
//! send in a minute is refused when it arrives in one instant. A provider
//! publishes no limit of a key, which depends on the plan of its user. The
//! agents of one user ask with the same keys, and those that share a candle
//! close would all ask at the same moment. So the service spreads what it
//! sends with each key:
//!
//! - **Spaced.** The calls with one key start one after the other, with the
//!   same time between them: `decision.key_calls_per_minute` says how
//!   many start in a minute.
//! - **Slower after a refusal.** When a provider refuses a key for asking
//!   too often (429), nothing is sent with that key for [`FIRST_PAUSE`], and
//!   for twice as long after each refusal in a row, up to
//!   [`LONGEST_PAUSE`]. An answer ends the row.
//!
//! A key is a stored credential: one user's key for one provider. The keys
//! of two users share nothing at a provider, so nothing is spread between
//! them.
//!
//! A call waits for its turn as long as its caller lets it: a decision
//! cycle within its deadline (PRF-002). No turn is kept for a call that
//! waits, so one that stops waiting leaves nothing behind that later calls
//! would wait for. The turns are kept in memory: one
//! instance is active at a time (ARC-003), and a restart begins anew. The
//! rules are in [`Turns`], which does nothing but count, so that they are
//! tested without waiting.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use tokio::time::Instant;

use super::ProviderError;

/// How long nothing is sent with a key after its provider first refused it
/// for asking too often. It doubles with each refusal in a row, up to
/// [`LONGEST_PAUSE`].
pub const FIRST_PAUSE: Duration = Duration::from_secs(10);
const LONGEST_PAUSE: Duration = Duration::from_secs(60);

/// How many keys have turns before those that rest are looked for.
const SWEEP_AT: usize = 1_024;

/// When the calls with one key start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Turns {
    /// No call with the key starts before this.
    next: Instant,
    /// Nothing is sent with the key before this: its provider refused it.
    paused_until: Option<Instant>,
    /// Refusals in a row.
    refusals: u32,
}

impl Turns {
    /// Of a key that nothing was sent with before `now`.
    pub fn new(now: Instant) -> Self {
        Self {
            next: now,
            paused_until: None,
            refusals: 0,
        }
    }

    /// Takes a turn of the key at `now`, if it has one: a call with the key
    /// then starts now, and the next one `spacing` later at the earliest.
    ///
    /// Otherwise says when to ask again: `spacing` after the turn before,
    /// and not while the key is paused. Nothing is kept for whoever is told
    /// to ask again, so a caller that gives up holds no other call back.
    pub fn take(&mut self, now: Instant, spacing: Duration) -> Result<(), Instant> {
        let free = self
            .paused_until(now)
            .map_or(self.next, |until| until.max(self.next));
        if now < free {
            return Err(free);
        }
        self.next = now + spacing;
        Ok(())
    }

    /// Until when nothing is sent with the key, if it is paused at `now`.
    pub fn paused_until(&self, now: Instant) -> Option<Instant> {
        self.paused_until.filter(|until| now < *until)
    }

    /// The provider refused the key at `now` for asking too often. Says for
    /// how long nothing is sent with it from now.
    ///
    /// None: the key is paused already. The call that was refused left
    /// before the pause, and its refusal tells nothing new.
    pub fn refused(&mut self, now: Instant) -> Option<Duration> {
        if self.paused_until(now).is_some() {
            return None;
        }
        let doubled = FIRST_PAUSE.saturating_mul(2_u32.pow(self.refusals.min(8)));
        let pause = doubled.min(LONGEST_PAUSE);
        self.refusals += 1;
        self.paused_until = Some(now + pause);
        Some(pause)
    }

    /// The provider answered a call with the key.
    pub fn answered(&mut self) {
        self.refusals = 0;
    }

    /// Whether nothing holds a call with the key back at `now`, so that its
    /// turns need not be kept.
    fn rests(&self, now: Instant) -> bool {
        self.next <= now && self.paused_until(now).is_none() && self.refusals == 0
    }
}

/// The turns of every key that a call was made with of late.
#[derive(Debug)]
pub struct Keys {
    /// How long lies between the starts of two calls with one key.
    spacing: Duration,
    turns: Mutex<HashMap<i64, Turns>>,
}

impl Keys {
    /// `spacing` lies between the starts of two calls with one key.
    pub fn new(spacing: Duration) -> Self {
        Self {
            spacing,
            turns: Mutex::default(),
        }
    }

    fn turns(&self) -> MutexGuard<'_, HashMap<i64, Turns>> {
        // A turn is still a turn after a panic elsewhere.
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for the turn of a call with the key `credential`: the stored
    /// credential of one user for one provider. The call is made when this
    /// returns.
    ///
    /// Whoever stops waiting leaves nothing behind: a turn is taken when it
    /// has come, and none is kept for a call that waits.
    pub async fn turn(&self, credential: i64) {
        loop {
            let free = {
                let now = Instant::now();
                let mut turns = self.turns();
                if turns.len() >= SWEEP_AT {
                    turns.retain(|_, of_key| !of_key.rests(now));
                }
                let of_key = turns.entry(credential).or_insert_with(|| Turns::new(now));
                match of_key.take(now, self.spacing) {
                    Ok(()) => return,
                    Err(free) => free,
                }
            };
            // Another call may take that turn first, and the provider may
            // refuse the key meanwhile: then this one asks again.
            tokio::time::sleep_until(free).await;
        }
    }

    /// What became of a call with the key `credential`. A refusal for
    /// asking too often holds the calls with the key back, and an answer
    /// ends a row of refusals.
    pub fn told<T>(&self, credential: i64, replied: &Result<T, ProviderError>) {
        let now = Instant::now();
        let mut turns = self.turns();
        let of_key = turns.entry(credential).or_insert_with(|| Turns::new(now));
        match replied {
            Ok(_) => of_key.answered(),
            Err(ProviderError::RateLimited) => {
                if let Some(pause) = of_key.refused(now) {
                    // LOG-005. The span of the call names the user, the
                    // provider and the model.
                    tracing::warn!(
                        pause_seconds = pause.as_secs(),
                        "a provider refuses a key for asking too often: calls with it wait"
                    );
                }
            }
            Err(_) => {}
        }
    }

    /// How many keys have turns kept.
    #[cfg(test)]
    fn kept(&self) -> usize {
        self.turns().len()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn seconds(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    /// PRF-003: the calls with one key start one after the other, with the
    /// same time between them, however many ask at once.
    #[test]
    fn the_calls_with_one_key_are_spaced() {
        let start = Instant::now();
        let at = |count: u64| start + seconds(count);
        let mut turns = Turns::new(start);
        // Agents of one user ask at the same moment: one goes, and the
        // others are told when to ask again.
        assert_eq!(turns.take(at(0), SECOND), Ok(()));
        assert_eq!(turns.take(at(0), SECOND), Err(at(1)));
        assert_eq!(turns.take(at(0), SECOND), Err(at(1)));
        let too_early = at(0) + Duration::from_millis(999);
        assert_eq!(turns.take(too_early, SECOND), Err(at(1)));
        // Then the next goes, and the others wait for a turn more.
        assert_eq!(turns.take(at(1), SECOND), Ok(()));
        assert_eq!(turns.take(at(1), SECOND), Err(at(2)));
        // One that asks when the key has rested goes at once.
        assert_eq!(turns.take(at(60), SECOND), Ok(()));
        assert_eq!(turns.take(at(60), SECOND), Err(at(61)));
        // The spacing is what the configuration file says.
        let mut faster = Turns::new(start);
        let spacing = Duration::from_millis(100);
        assert_eq!(faster.take(start, spacing), Ok(()));
        assert_eq!(faster.take(start, spacing), Err(start + spacing));
        assert_eq!(faster.take(start + spacing, spacing), Ok(()));
    }

    /// PRF-003: after a provider refused a key for asking too often,
    /// nothing is sent with the key for a while, and for longer with each
    /// refusal in a row.
    #[test]
    fn a_refusal_holds_the_calls_with_the_key_back() {
        let start = Instant::now();
        let at = |count: u64| start + seconds(count);
        let mut turns = Turns::new(start);
        assert_eq!(turns.take(at(0), SECOND), Ok(()));
        assert_eq!(turns.take(at(0), SECOND), Err(at(1)));
        assert_eq!(turns.paused_until(at(0)), None);

        assert_eq!(turns.refused(at(0)), Some(seconds(10)));
        assert_eq!(turns.paused_until(at(9)), Some(at(10)));
        assert_eq!(turns.paused_until(at(10)), None);
        // The calls that were on their way are refused too: nothing new.
        assert_eq!(turns.refused(at(1)), None);
        assert_eq!(turns.refused(at(2)), None);
        assert_eq!(turns.paused_until(at(9)), Some(at(10)));
        // The next turn is after the pause, and the turns are spaced as
        // before.
        assert_eq!(turns.take(at(3), SECOND), Err(at(10)));
        assert_eq!(turns.take(at(10), SECOND), Ok(()));
        assert_eq!(turns.take(at(10), SECOND), Err(at(11)));

        // Refused again after the pause: twice as long, and so on, up to a
        // minute.
        let mut now = 10;
        let mut pauses = Vec::new();
        for _ in 0..5 {
            let pause = turns.refused(at(now)).unwrap();
            pauses.push(pause.as_secs());
            now += pause.as_secs();
        }
        assert_eq!(pauses, [20, 40, 60, 60, 60]);

        // An answer ends the row.
        turns.answered();
        assert_eq!(turns.refused(at(now)), Some(seconds(10)));
    }

    /// The turns of a key that nothing holds back are not kept for ever.
    #[test]
    fn the_turns_of_a_key_that_rests_need_not_be_kept() {
        let start = Instant::now();
        let at = |count: u64| start + seconds(count);
        let mut turns = Turns::new(start);
        assert!(turns.rests(at(0)));
        assert_eq!(turns.take(at(0), SECOND), Ok(()));
        assert!(!turns.rests(at(0)));
        assert!(turns.rests(at(1)));
        // While it is paused, and while it stands in a row of refusals.
        turns.refused(at(1));
        assert!(!turns.rests(at(5)));
        assert!(!turns.rests(at(30)));
        turns.answered();
        assert!(turns.rests(at(30)));
    }

    /// PRF-003: calls with one key wait for each other, and calls with
    /// another key do not wait for them.
    #[tokio::test(start_paused = true)]
    async fn a_call_waits_for_its_turn_with_its_key() {
        let keys = Arc::new(Keys::new(SECOND));
        let start = Instant::now();
        let mut waiting = tokio::task::JoinSet::new();
        for credential in [1, 1, 1, 2] {
            let keys = keys.clone();
            waiting.spawn(async move {
                keys.turn(credential).await;
                (credential, start.elapsed())
            });
        }
        let mut went = waiting.join_all().await;
        went.sort();
        assert_eq!(
            went,
            [
                (1, seconds(0)),
                (1, seconds(1)),
                (1, seconds(2)),
                (2, seconds(0)),
            ]
        );
    }

    /// PRF-002, PRF-003: a call that stops waiting for its turn, as one does
    /// whose cycle has reached its deadline, keeps no turn. Calls that give
    /// up do not push the turns of a key ever further away.
    #[tokio::test(start_paused = true)]
    async fn a_call_that_stops_waiting_leaves_no_turn_behind() {
        let keys = Arc::new(Keys::new(seconds(10)));
        let start = Instant::now();
        keys.turn(1).await;
        // Five calls wait with the key, and give up after a second.
        let mut waiting = tokio::task::JoinSet::new();
        for _ in 0..5 {
            let keys = keys.clone();
            waiting.spawn(async move {
                let turn = tokio::time::timeout(SECOND, keys.turn(1));
                turn.await.is_ok()
            });
        }
        assert_eq!(waiting.join_all().await, [false; 5]);
        assert_eq!(start.elapsed(), SECOND);
        // The next call goes a turn after the first, and not five turns
        // later.
        keys.turn(1).await;
        assert_eq!(start.elapsed(), seconds(10));
        // And the one after it a turn later.
        keys.turn(1).await;
        assert_eq!(start.elapsed(), seconds(20));
    }

    /// PRF-003: a call that waits for its turn when the provider refuses
    /// the key waits for the pause as well, and is not sent into it.
    #[tokio::test(start_paused = true)]
    async fn a_call_that_waits_is_held_back_by_a_refusal() {
        let keys = Arc::new(Keys::new(SECOND));
        let start = Instant::now();
        keys.turn(7).await;
        let later = {
            let keys = keys.clone();
            tokio::spawn(async move {
                keys.turn(7).await;
                start.elapsed()
            })
        };
        // The first call is refused while the second waits for its turn.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let refused: Result<(), ProviderError> = Err(ProviderError::RateLimited);
        keys.told(7, &refused);
        assert_eq!(later.await.unwrap(), Duration::from_millis(10_500));

        // Another failure is no refusal, and an answer ends the row.
        keys.told(7, &Err::<(), _>(ProviderError::Timeout));
        keys.turn(7).await;
        assert_eq!(start.elapsed(), Duration::from_millis(11_500));
        keys.told(7, &Ok(()));
        keys.told(7, &refused);
        let before = Instant::now();
        keys.turn(7).await;
        assert_eq!(before.elapsed(), seconds(10));
    }

    /// Past [`SWEEP_AT`] keys, the turns of those that rest are dropped.
    #[tokio::test(start_paused = true)]
    async fn the_keys_that_rest_are_dropped() {
        let keys = Keys::new(Duration::from_millis(1));
        let many = i64::try_from(SWEEP_AT).unwrap();
        for credential in 0..many {
            keys.turn(credential).await;
        }
        assert_eq!(keys.kept(), SWEEP_AT);
        // One of them is paused, and stays.
        keys.told(3, &Err::<(), _>(ProviderError::RateLimited));
        tokio::time::sleep(SECOND).await;
        keys.turn(many).await;
        assert_eq!(keys.kept(), 2);
    }
}
