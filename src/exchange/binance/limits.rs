//! Binance's request limits (EXC-009, PRF-003).
//!
//! Binance counts the weight of every request an address sends in a minute
//! and publishes how much it allows. It tells in a header of each answer how
//! much of the minute is used. A request too many is answered with 429, and
//! an address that goes on regardless is banned with 418.
//!
//! One [`Gate`] stands before each host and every request passes it:
//!
//! - **Within the published limit.** A routine read is held back once 80% of
//!   the minute is used, so that what is left serves the orders. An order,
//!   and what cancels one, goes until 95%.
//! - **Slower after a breach.** After a 429 nothing is sent until the time
//!   Binance names, or for a time that doubles with each breach in a row.
//! - **Nothing during a ban.** After a 418 every call fails at once until
//!   the ban has ended.
//! - **Spread.** No more than [`AT_ONCE`] reads are on their way to a host
//!   at a time, so that many agents sharing a candle close do not send
//!   everything in the same instant. Orders have as many places of their
//!   own: a stop-loss does not wait in line behind the market data of a
//!   close.
//!
//! A request takes its place in line first, and is counted when its turn
//! has come. So a breach holds back what waits in line as well, and the
//! minute is counted as it is used. What is on its way is counted beside
//! what Binance says is used, which may not hold it yet: an answer to one
//! request does not make room for those that left after it.
//!
//! A request that would wait longer than [`LONGEST_WAIT`] for the minute to
//! have room is not sent: its caller is told that the limit is reached and
//! tries again in its own time. A decision cycle reads its market data
//! again until its deadline, so the pairs of a candle close that one minute
//! has no room for are read in the next (PRF-003).
//! The rules are in [`Usage`], which does nothing but count, so that they
//! are tested without a clock and without a network.

use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use chrono::{DateTime, TimeDelta, Utc};
use reqwest::{StatusCode, header::HeaderMap};
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::exchange::{ExchangeError, RequestStanding};

/// How many reads are on their way to one host at a time, and how many
/// orders beside them.
const AT_ONCE: usize = 8;

/// The longest that a request waits for the minute to have room before its
/// caller is told that the limit is reached.
const LONGEST_WAIT: Duration = Duration::from_secs(5);

/// The share of the published limit that routine reads may use, and the
/// share that everything may use, in percent.
const READS_UNTIL_PERCENT: u32 = 80;
const ALL_UNTIL_PERCENT: u32 = 95;

/// How long nothing is sent after a first breach for which Binance names no
/// time. It doubles with each breach in a row, up to [`LONGEST_PAUSE`].
const FIRST_PAUSE: TimeDelta = TimeDelta::seconds(10);
const LONGEST_PAUSE: TimeDelta = TimeDelta::minutes(5);

/// How long a ban is taken to last if Binance names no time: its shortest.
const SHORTEST_BAN: TimeDelta = TimeDelta::minutes(2);

/// What a request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// A routine read: market data, the state of an order, an account.
    Read,
    /// An order, its cancellation, and what an entry needs set before it.
    Order,
}

/// What the gate says to a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Go,
    /// Not before this long has passed.
    Wait(TimeDelta),
    /// Not at all: the address is banned.
    Banned,
}

/// What one host has been sent in the current minute, and what it said
/// about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    /// The weight that the exchange allows in a minute.
    limit: u32,
    /// The minute that `used` is of, counted from 1970.
    minute: i64,
    used: u32,
    /// The weight of what is on its way: let through, and not answered yet.
    /// What the exchange says is used may not hold it yet, so it is counted
    /// beside that.
    on_the_way: u32,
    /// Nothing is sent before this.
    paused_until: Option<DateTime<Utc>>,
    banned_until: Option<DateTime<Utc>>,
    /// Breaches in a row.
    breaches: u32,
}

impl Usage {
    /// `limit` is what is assumed until the exchange has published its own:
    /// less than any it has published.
    pub fn new(limit: u32) -> Self {
        Self {
            limit,
            minute: 0,
            used: 0,
            on_the_way: 0,
            paused_until: None,
            banned_until: None,
            breaches: 0,
        }
    }

    /// The exchange publishes that it allows a weight of `limit` in a
    /// minute.
    pub fn learn(&mut self, limit: u32) {
        if limit > 0 {
            self.limit = limit;
        }
    }

    pub fn limit(&self) -> u32 {
        self.limit
    }

    /// Binance counts by the minute of the clock.
    fn turn(&mut self, now: DateTime<Utc>) {
        let minute = now.timestamp().div_euclid(60);
        if minute != self.minute {
            self.minute = minute;
            self.used = 0;
        }
    }

    /// Whether a request of `weight` may be sent at `now`. One that may is
    /// counted as on its way, until [`Self::observe`] or [`Self::lost`]
    /// tells what became of it.
    pub fn admit(&mut self, now: DateTime<Utc>, class: Class, weight: u32) -> Admission {
        if self.banned_until.is_some_and(|until| now < until) {
            return Admission::Banned;
        }
        if let Some(until) = self.paused_until
            && now < until
        {
            return Admission::Wait(until - now);
        }
        self.turn(now);
        let share = match class {
            Class::Read => READS_UNTIL_PERCENT,
            Class::Order => ALL_UNTIL_PERCENT,
        };
        let allowed = u64::from(self.limit) * u64::from(share) / 100;
        let counted = u64::from(self.used) + u64::from(self.on_the_way);
        if counted + u64::from(weight) > allowed {
            let next_minute = (self.minute + 1) * 60;
            let wait = TimeDelta::seconds(next_minute - now.timestamp());
            return Admission::Wait(wait.max(TimeDelta::seconds(1)));
        }
        self.on_the_way = self.on_the_way.saturating_add(weight);
        Admission::Go
    }

    /// What the exchange answered at `now` to a request of `weight`: the
    /// status, the weight it says is used in this minute, and the time it
    /// asks to wait.
    pub fn observe(
        &mut self,
        now: DateTime<Utc>,
        weight: u32,
        status: u16,
        used: Option<u32>,
        retry_after: Option<TimeDelta>,
    ) {
        self.turn(now);
        self.on_the_way = self.on_the_way.saturating_sub(weight);
        match used {
            // The exchange counts for the whole address. Its count stands,
            // and holds the request that it answers.
            Some(used) => self.used = used,
            // It told none: the request is counted here.
            None => self.used = self.used.saturating_add(weight),
        }
        match status {
            // Banned for going on after a breach.
            418 => {
                let ban = retry_after.unwrap_or(SHORTEST_BAN).max(SHORTEST_BAN);
                self.banned_until = Some(now + ban);
                self.breaches += 1;
            }
            // 429: a limit is breached. 403: the limit of the firewall in
            // front of the API is.
            403 | 429 => {
                let doubled = FIRST_PAUSE * 2_i32.pow(self.breaches.min(8));
                let pause = retry_after
                    .unwrap_or(doubled)
                    .max(doubled)
                    .min(LONGEST_PAUSE.max(retry_after.unwrap_or(LONGEST_PAUSE)));
                self.paused_until = Some(now + pause);
                self.breaches += 1;
                // The minute is spent, whatever was counted here.
                self.used = self.used.max(self.limit);
            }
            200..=299 => self.breaches = 0,
            _ => {}
        }
    }

    /// A request of `weight` got no answer by `now`. The exchange may have
    /// counted it all the same, so it is counted here.
    pub fn lost(&mut self, now: DateTime<Utc>, weight: u32) {
        self.turn(now);
        self.on_the_way = self.on_the_way.saturating_sub(weight);
        self.used = self.used.saturating_add(weight);
    }

    /// Until when the address is banned, if it is at `now`.
    pub fn banned_until(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.banned_until.filter(|until| now < *until)
    }

    /// How the host stands at `now`, as it was counted so far. Reading it
    /// counts nothing.
    pub fn standing(&self, now: DateTime<Utc>) -> RequestStanding {
        // Binance counts by the minute of the clock: what a minute that has
        // passed was used for is not used of this one.
        let this_minute = now.timestamp().div_euclid(60) == self.minute;
        let answered = if this_minute { self.used } else { 0 };
        RequestStanding {
            limit: self.limit,
            // What is on its way is used of the minute it arrives in.
            used: answered.saturating_add(self.on_the_way),
            paused_until: self.paused_until.filter(|until| now < *until),
            banned_until: self.banned_until(now),
        }
    }
}

/// The gate before one host.
pub struct Gate {
    /// The host as the log names it.
    name: &'static str,
    usage: Mutex<Usage>,
    /// The places of the reads that are on their way, and those of the
    /// orders.
    reads: Semaphore,
    orders: Semaphore,
}

/// The turn of one request. The request is on its way while this is held,
/// and [`Turn::answered`] tells the gate what came back. A turn that ends
/// without that got no answer.
pub struct Turn<'a> {
    gate: &'a Gate,
    weight: u32,
    answered: bool,
    _place: SemaphorePermit<'a>,
}

impl Turn<'_> {
    /// Notes what the exchange answered.
    pub fn answered(mut self, status: StatusCode, headers: &HeaderMap) {
        self.answered = true;
        self.gate.observe(self.weight, status, headers);
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        if !self.answered {
            self.gate.usage().lost(Utc::now(), self.weight);
        }
    }
}

impl Gate {
    pub fn new(name: &'static str, limit: u32) -> Self {
        Self {
            name,
            usage: Mutex::new(Usage::new(limit)),
            reads: Semaphore::new(AT_ONCE),
            orders: Semaphore::new(AT_ONCE),
        }
    }

    fn usage(&self) -> MutexGuard<'_, Usage> {
        // A count is still a count after a panic elsewhere.
        self.usage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The exchange publishes that it allows a weight of `limit` in a
    /// minute.
    pub fn learn(&self, limit: u32) {
        let mut usage = self.usage();
        if usage.limit() != limit && limit > 0 {
            tracing::info!(
                host = self.name,
                limit,
                "learned the request limit of the exchange"
            );
        }
        usage.learn(limit);
    }

    /// Waits for the turn of a request of `weight`. The request is made and
    /// sent while the turn is held: what it says of the time it was made at
    /// is of the moment it leaves.
    ///
    /// The request takes its place in line first, among the reads or among
    /// the orders, and is counted when its place has come. So a breach, a
    /// ban and a minute that is used up hold back what waits in line too.
    pub async fn admit(&self, class: Class, weight: u32) -> Result<Turn<'_>, ExchangeError> {
        let line = match class {
            Class::Read => &self.reads,
            Class::Order => &self.orders,
        };
        let place = line.acquire().await.expect("the gate is never closed");
        let mut waited = Duration::ZERO;
        loop {
            let admission = self.usage().admit(Utc::now(), class, weight);
            let wait = match admission {
                Admission::Go => break,
                Admission::Banned => return Err(ExchangeError::Banned),
                Admission::Wait(wait) => wait.to_std().unwrap_or(Duration::ZERO),
            };
            if waited + wait > LONGEST_WAIT {
                return Err(ExchangeError::RateLimited);
            }
            tokio::time::sleep(wait).await;
            waited += wait;
        }
        Ok(Turn {
            gate: self,
            weight,
            answered: false,
            _place: place,
        })
    }

    /// How the host stands at `now` (EXC-009), for whoever watches the
    /// service.
    pub fn standing(&self, now: DateTime<Utc>) -> RequestStanding {
        self.usage().standing(now)
    }

    /// The weight that the host is taken to allow in a minute.
    #[cfg(test)]
    pub fn limit(&self) -> u32 {
        self.usage().limit()
    }

    /// The weight of what is on its way to the host.
    #[cfg(test)]
    fn on_the_way(&self) -> u32 {
        self.usage().on_the_way
    }

    /// Notes what the exchange answered to a request of `weight`.
    fn observe(&self, weight: u32, status: StatusCode, headers: &HeaderMap) {
        let number =
            |name: &str| -> Option<u32> { headers.get(name)?.to_str().ok()?.trim().parse().ok() };
        let used = number("x-mbx-used-weight-1m");
        let retry_after = number("retry-after").map(|seconds| TimeDelta::seconds(seconds.into()));
        let now = Utc::now();
        let mut usage = self.usage();
        usage.observe(now, weight, status.as_u16(), used, retry_after);
        match status.as_u16() {
            418 => tracing::error!(
                host = self.name,
                until = ?usage.banned_until(now),
                "the exchange has banned this address: nothing is sent to it until the ban ends"
            ),
            403 | 429 => tracing::warn!(
                host = self.name,
                "the exchange signals a breach of its request limit: slowing down"
            ),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 12:00:00 on 2026-12-22, and `seconds` after it.
    fn at(seconds: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_797_940_800 + seconds, 0).unwrap()
    }

    /// EXC-009: the service stays within the published limit. Routine reads
    /// stop at 80% of it, so that what is left serves the orders.
    #[test]
    fn reads_leave_room_for_orders() {
        let mut usage = Usage::new(1200);
        usage.learn(2400);
        assert_eq!(usage.limit(), 2400);

        // 1900 of 2400 is used: a read of 20 fits under 1920, and not one
        // more.
        usage.observe(at(10), 0, 200, Some(1900), None);
        assert_eq!(usage.admit(at(10), Class::Read, 20), Admission::Go);
        assert_eq!(
            usage.admit(at(10), Class::Read, 1),
            Admission::Wait(TimeDelta::seconds(50))
        );
        // An order goes until 95%, which is 2280.
        assert_eq!(usage.admit(at(10), Class::Order, 300), Admission::Go);
        assert_eq!(usage.admit(at(10), Class::Order, 60), Admission::Go);
        assert_eq!(
            usage.admit(at(30), Class::Order, 1),
            Admission::Wait(TimeDelta::seconds(30))
        );

        // The next minute starts empty.
        assert_eq!(usage.admit(at(60), Class::Read, 1), Admission::Go);
    }

    /// What is sent is counted here until the exchange tells its own count,
    /// which is of the whole address and stands.
    #[test]
    fn the_count_of_the_exchange_stands() {
        let mut usage = Usage::new(100);
        for _ in 0..8 {
            assert_eq!(usage.admit(at(0), Class::Read, 10), Admission::Go);
        }
        assert!(matches!(
            usage.admit(at(0), Class::Read, 10),
            Admission::Wait(_)
        ));
        // The exchange answered them all, and counted less: there is room
        // again.
        for answered in 1..=8 {
            usage.observe(at(1), 10, 200, Some(answered * 5), None);
        }
        assert_eq!(usage.standing(at(1)).used, 40);
        assert_eq!(usage.admit(at(1), Class::Read, 10), Admission::Go);
        // It counted more, as another program at this address also asks.
        usage.observe(at(2), 10, 200, Some(99), None);
        assert!(matches!(
            usage.admit(at(2), Class::Order, 1),
            Admission::Wait(_)
        ));
        // Nothing published is nothing learned.
        usage.learn(0);
        assert_eq!(usage.limit(), 100);
    }

    /// PRF-003: what is on its way is counted beside what the exchange says
    /// is used, which does not hold it yet. So the answer to one request of
    /// a burst makes no room for those that left after it.
    #[test]
    fn what_is_on_its_way_is_counted_beside_the_count_of_the_exchange() {
        let mut usage = Usage::new(100);
        // Four reads of 20 leave: the share of the reads is used.
        for _ in 0..4 {
            assert_eq!(usage.admit(at(0), Class::Read, 20), Admission::Go);
        }
        let held = Admission::Wait(TimeDelta::seconds(59));
        assert_eq!(usage.admit(at(1), Class::Read, 1), held);
        assert_eq!(usage.standing(at(1)).used, 80);

        // The first is answered. The exchange had counted that one only:
        // the three that are still on their way are not forgotten.
        usage.observe(at(1), 20, 200, Some(20), None);
        assert_eq!(usage.standing(at(1)).used, 80);
        assert_eq!(usage.admit(at(1), Class::Read, 1), held);
        // One gets no answer. It is counted as the exchange may have.
        usage.lost(at(1), 20);
        assert_eq!(usage.standing(at(1)).used, 80);
        // One is answered without a count: it is counted here.
        usage.observe(at(1), 20, 503, None, None);
        assert_eq!(usage.standing(at(1)).used, 80);
        // The last is answered with the count of the exchange, which
        // stands: it had not counted the one that was lost.
        usage.observe(at(1), 20, 200, Some(60), None);
        assert_eq!(usage.standing(at(1)).used, 60);
        assert_eq!(usage.admit(at(1), Class::Read, 20), Admission::Go);
        assert_eq!(usage.admit(at(1), Class::Read, 1), held);

        // A request that is on its way when the minute turns is used of the
        // next one.
        assert_eq!(usage.standing(at(60)).used, 20);
        assert_eq!(usage.admit(at(60), Class::Read, 60), Admission::Go);
        assert!(matches!(
            usage.admit(at(60), Class::Read, 1),
            Admission::Wait(_)
        ));
    }

    /// EXC-009: the service slows down when the exchange signals a breach,
    /// for as long as it asks, and longer with each breach in a row.
    #[test]
    fn a_breach_pauses_everything() {
        let mut usage = Usage::new(1200);
        usage.observe(at(0), 0, 429, Some(1201), Some(TimeDelta::seconds(37)));
        for class in [Class::Read, Class::Order] {
            assert_eq!(
                usage.admit(at(1), class, 1),
                Admission::Wait(TimeDelta::seconds(36))
            );
        }
        // After the pause the minute has turned too.
        assert_eq!(usage.admit(at(60), Class::Read, 1), Admission::Go);

        // No time named: 10 seconds, then 20, then 40, and never more than
        // five minutes.
        let mut usage = Usage::new(1200);
        let mut pauses = Vec::new();
        for breach in 0..7 {
            let now = at(breach * 1000);
            usage.observe(now, 0, 429, None, None);
            let Admission::Wait(wait) = usage.admit(now, Class::Order, 1) else {
                panic!("the request is held");
            };
            pauses.push(wait.num_seconds());
        }
        assert_eq!(pauses, [10, 20, 40, 80, 160, 300, 300]);
        // An answer that is none of that ends the row.
        usage.observe(at(8000), 0, 200, Some(5), None);
        usage.observe(at(8001), 0, 403, None, None);
        assert_eq!(
            usage.admit(at(8001), Class::Read, 1),
            Admission::Wait(TimeDelta::seconds(10))
        );
        // A failure that is no breach changes nothing.
        let mut calm = Usage::new(1200);
        calm.observe(at(0), 0, 503, None, None);
        calm.observe(at(0), 0, 400, Some(3), None);
        assert_eq!(calm.admit(at(0), Class::Read, 1), Admission::Go);
    }

    /// EXC-009: the service stops sending requests when the exchange
    /// signals a ban, until the ban has ended.
    #[test]
    fn a_ban_stops_everything() {
        let mut usage = Usage::new(1200);
        usage.observe(at(0), 0, 418, None, Some(TimeDelta::seconds(600)));
        for class in [Class::Read, Class::Order] {
            assert_eq!(usage.admit(at(599), class, 1), Admission::Banned);
        }
        assert_eq!(usage.banned_until(at(599)), Some(at(600)));
        assert_eq!(usage.admit(at(600), Class::Order, 1), Admission::Go);
        assert_eq!(usage.banned_until(at(600)), None);

        // No time named: the shortest ban that Binance gives.
        let mut usage = Usage::new(1200);
        usage.observe(at(0), 0, 418, None, None);
        assert_eq!(usage.admit(at(119), Class::Read, 1), Admission::Banned);
        assert_eq!(usage.admit(at(120), Class::Read, 1), Admission::Go);
    }

    /// ADM-001: how a host stands is read without counting anything: what
    /// is used of this minute, and a pause or a ban while it lasts.
    #[test]
    fn the_standing_is_what_was_counted() {
        let mut usage = Usage::new(1200);
        let fresh = RequestStanding {
            limit: 1200,
            used: 0,
            paused_until: None,
            banned_until: None,
        };
        assert_eq!(usage.standing(at(0)), fresh);
        usage.learn(2400);
        assert_eq!(usage.admit(at(10), Class::Read, 20), Admission::Go);
        usage.observe(at(11), 20, 200, Some(340), None);
        let used = RequestStanding {
            limit: 2400,
            used: 340,
            ..fresh
        };
        assert_eq!(usage.standing(at(59)), used);
        // Reading changed nothing, and the next minute starts empty.
        assert_eq!(usage.standing(at(59)), used);
        let next_minute = RequestStanding { used: 0, ..used };
        assert_eq!(usage.standing(at(60)), next_minute);
        assert_eq!(usage.standing(at(59)), used);

        // A pause and a ban are told while they last.
        usage.observe(at(70), 0, 429, Some(2401), Some(TimeDelta::seconds(37)));
        let paused = RequestStanding {
            used: 2401,
            paused_until: Some(at(107)),
            ..used
        };
        assert_eq!(usage.standing(at(106)), paused);
        assert_eq!(usage.standing(at(107)).paused_until, None);
        usage.observe(at(130), 0, 418, None, Some(TimeDelta::seconds(600)));
        let banned = usage.standing(at(729));
        assert_eq!(banned.banned_until, Some(at(730)));
        assert_eq!(banned.used, 0);
        assert_eq!(usage.standing(at(730)).banned_until, None);
    }

    /// A request that would wait long is not sent, and one during a ban
    /// fails at once.
    #[tokio::test]
    async fn the_gate_tells_its_caller_when_it_does_not_send() {
        let gate = Gate::new("test", 10);
        let mut headers = HeaderMap::new();
        headers.insert("X-MBX-USED-WEIGHT-1M", "7".parse().unwrap());
        gate.observe(0, StatusCode::OK, &headers);
        let turn = gate.admit(Class::Read, 1).await.unwrap();

        // The minute is used up for reads, and the next is far.
        headers.insert("X-MBX-USED-WEIGHT-1M", "8".parse().unwrap());
        turn.answered(StatusCode::OK, &headers);
        let seconds_left = 60 - Utc::now().timestamp().rem_euclid(60);
        if seconds_left > 6 {
            let refused = gate.admit(Class::Read, 1).await;
            assert!(matches!(refused, Err(ExchangeError::RateLimited)));
        }

        headers.insert("Retry-After", "120".parse().unwrap());
        gate.observe(0, StatusCode::IM_A_TEAPOT, &headers);
        let refused = gate.admit(Class::Order, 1).await;
        assert!(matches!(refused, Err(ExchangeError::Banned)));
    }

    /// How long a request that cannot go yet is given to show that it
    /// waits.
    const A_MOMENT: Duration = Duration::from_millis(50);

    /// PRF-003: a request takes its place in line before it is counted, and
    /// the orders have places of their own.
    #[tokio::test]
    async fn a_request_waits_in_line_and_an_order_does_not_wait_behind_reads() {
        let gate = Gate::new("test", 100_000);
        let mut on_their_way = Vec::new();
        for _ in 0..AT_ONCE {
            on_their_way.push(gate.admit(Class::Read, 5).await.unwrap());
        }
        assert_eq!(gate.on_the_way(), 40);

        // One more read waits for a place, and is not counted while it does.
        let waiting = tokio::time::timeout(A_MOMENT, gate.admit(Class::Read, 5)).await;
        assert!(waiting.is_err());
        assert_eq!(gate.on_the_way(), 40);
        // An order goes at once.
        let order = tokio::time::timeout(A_MOMENT, gate.admit(Class::Order, 1)).await;
        let order = order.expect("an order does not wait behind the reads");
        assert!(order.is_ok());
        assert_eq!(gate.on_the_way(), 41);

        // A read that is answered makes room for the next.
        let first = on_their_way.remove(0);
        first.answered(StatusCode::OK, &HeaderMap::new());
        assert_eq!(gate.on_the_way(), 36);
        let next = tokio::time::timeout(A_MOMENT, gate.admit(Class::Read, 5)).await;
        let next = next.expect("a place is free");
        assert!(next.is_ok());
        assert_eq!(gate.on_the_way(), 41);
        // One that ends without an answer is on its way no longer.
        drop(next);
        drop(order);
        assert_eq!(gate.on_the_way(), 35);
    }

    /// PRF-003, EXC-009: a breach holds back what waits in line as well. It
    /// is counted when its place has come, and not before.
    #[tokio::test]
    async fn a_breach_holds_back_what_waits_in_line() {
        let gate = std::sync::Arc::new(Gate::new("test", 100_000));
        let mut on_their_way = Vec::new();
        for _ in 0..AT_ONCE {
            on_their_way.push(gate.admit(Class::Read, 5).await.unwrap());
        }
        let waiting = {
            let gate = gate.clone();
            tokio::spawn(async move { gate.admit(Class::Read, 5).await.map(|_| ()) })
        };
        tokio::time::sleep(A_MOMENT).await;
        assert!(!waiting.is_finished());

        // The exchange answers one of those on their way with a breach.
        let mut headers = HeaderMap::new();
        headers.insert("Retry-After", "120".parse().unwrap());
        let first = on_their_way.remove(0);
        first.answered(StatusCode::TOO_MANY_REQUESTS, &headers);
        // The place is free, and what waited for it is not sent.
        let refused = waiting.await.unwrap();
        assert!(matches!(refused, Err(ExchangeError::RateLimited)));
        let refused = gate.admit(Class::Order, 1).await;
        assert!(matches!(refused, Err(ExchangeError::RateLimited)));
    }
}
