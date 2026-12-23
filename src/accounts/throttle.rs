//! How often one client may try (SEC-004): the rate limit of the sign-in,
//! sign-up and password-reset forms.
//!
//! The lockout of [`super`] counts the failures of one account. It does not
//! hold who tries one password on many accounts, who asks for addresses that
//! have no account, or who registers accounts without end. So the forms that
//! one client address sends are counted too, whatever they hold and whether
//! they succeed: `accounts.rate_limits` says how many of each kind the
//! service takes within a window. One more is refused until the window has
//! passed.
//!
//! - **A client** is an IPv4 address, or the /64 network of an IPv6 address:
//!   a provider gives a subscriber a network of that size, and the addresses
//!   in it are the subscriber's to choose.
//! - **A window** opens with the first form of a kind from a client and
//!   lasts `window_minutes`. The next one opens with the first form after it.
//! - **In memory.** One instance is active at a time (ARC-003), so the
//!   counts need no table. A restart forgets them, which gives a client a new
//!   window and nothing else.
//! - **Bounded.** Windows that have passed are dropped as the others grow in
//!   number. Past [`MOST_WINDOWS`] open ones, all are dropped and the counts
//!   start over: whoever sends from that many addresses is not held by a
//!   count for each of them anyway, and the service keeps its memory.
//!
//! Like the rest of [`super`], this takes the time it happens at, so that a
//! test decides it.

use std::{
    collections::HashMap,
    net::{IpAddr, Ipv6Addr},
    sync::{Mutex, PoisonError},
};

use chrono::{DateTime, TimeDelta, Utc};

use super::Refusal;
use crate::config::RateLimitSettings;

/// A form that is rate-limited: each of those that a visitor sends without a
/// session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Form {
    SignIn,
    SignUp,
    ResetPassword,
}

impl Form {
    /// The form as a log entry names it.
    pub fn slug(self) -> &'static str {
        match self {
            Self::SignIn => "sign_in",
            Self::SignUp => "sign_up",
            Self::ResetPassword => "password_reset",
        }
    }

    /// How many of this form one client may send within a window.
    fn most(self, limits: &RateLimitSettings) -> u32 {
        match self {
            Self::SignIn => limits.sign_in.get(),
            Self::SignUp => limits.sign_up.get(),
            Self::ResetPassword => limits.password_reset.get(),
        }
    }
}

/// How many windows are open before those that have passed are looked for.
const SWEEP_AT: usize = 4_096;

/// The most windows that are kept open at a time.
pub const MOST_WINDOWS: usize = 262_144;

/// The forms that each client has sent in its open window.
#[derive(Debug, Default)]
pub struct Throttle(Mutex<Windows>);

#[derive(Debug, Default)]
struct Windows {
    open: HashMap<(Form, IpAddr), Window>,
    /// How many windows are open when the ones that have passed are next
    /// looked for. It grows with those that are still open, so that looking
    /// for them stays cheap however many clients there are.
    sweep_at: usize,
}

#[derive(Debug, Clone, Copy)]
struct Window {
    opened: DateTime<Utc>,
    taken: u32,
    /// A form was refused in this window, and the log says so already.
    refused: bool,
}

impl Throttle {
    /// Counts a `form` that `client` sends at `now`, or refuses it: the
    /// client has sent as many as `limits` allows within the window.
    pub fn admit(
        &self,
        form: Form,
        client: IpAddr,
        limits: &RateLimitSettings,
        now: DateTime<Utc>,
    ) -> Result<(), Refusal> {
        let length = TimeDelta::minutes(limits.window_minutes.get().into());
        // A count is still a count after a panic elsewhere.
        let mut windows = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        windows.sweep(length, now);
        let fresh = Window {
            opened: now,
            taken: 0,
            refused: false,
        };
        let window = windows.open.entry((form, network(client))).or_insert(fresh);
        // A window that has passed, or one from a clock that was set back.
        if now - window.opened >= length || now < window.opened {
            *window = fresh;
        }
        if window.taken >= form.most(limits) {
            if !window.refused {
                window.refused = true;
                // Once for a window, whatever the client goes on to send,
                // and without its address: a log names no visitor.
                tracing::warn!(
                    form = form.slug(),
                    "a client has sent as many forms as it may; more are refused until its \
                     window has passed"
                );
            }
            let left = window.opened + length - now;
            // Rounded up: "in 0 minutes" would be an invitation.
            return Err(Refusal::TooMany((left.num_seconds() + 59) / 60));
        }
        window.taken += 1;
        Ok(())
    }

    /// How many windows are kept.
    #[cfg(test)]
    fn kept(&self) -> usize {
        self.0.lock().unwrap().open.len()
    }
}

impl Windows {
    /// Drops the windows that have passed, once enough are open to be worth
    /// looking through.
    fn sweep(&mut self, length: TimeDelta, now: DateTime<Utc>) {
        if self.open.len() < self.sweep_at.max(SWEEP_AT) {
            return;
        }
        self.open
            .retain(|_, window| now >= window.opened && now - window.opened < length);
        if self.open.len() >= MOST_WINDOWS {
            tracing::warn!(
                windows = self.open.len(),
                "too many clients to count the forms of each: the counts start over"
            );
            self.open.clear();
        }
        self.sweep_at = self.open.len() * 2;
    }
}

/// What counts as one client: an IPv4 address, or the /64 network of an IPv6
/// address. An IPv4 address that is written as an IPv6 one is the IPv4
/// address.
fn network(client: IpAddr) -> IpAddr {
    match client {
        IpAddr::V4(_) => client,
        IpAddr::V6(address) => match address.to_ipv4_mapped() {
            Some(mapped) => IpAddr::V4(mapped),
            None => {
                let network = u128::from(address) & !u128::from(u64::MAX);
                IpAddr::V6(Ipv6Addr::from(network))
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;

    fn limits() -> RateLimitSettings {
        testutil::settings().accounts.rate_limits
    }

    fn client(address: &str) -> IpAddr {
        address.parse().unwrap()
    }

    /// How many of `form` the throttle takes from `client` at `now` before
    /// it refuses one, and the refusal.
    fn taken(throttle: &Throttle, form: Form, from: &str, now: DateTime<Utc>) -> (u32, Refusal) {
        let mut taken = 0;
        loop {
            match throttle.admit(form, client(from), &limits(), now) {
                Ok(()) => taken += 1,
                Err(refusal) => return (taken, refusal),
            }
        }
    }

    /// SEC-004: sign-in, registration and password reset are rate-limited,
    /// each by its own count.
    #[test]
    fn a_client_sends_so_many_forms_of_a_kind_in_a_window() {
        let throttle = Throttle::default();
        let now = testutil::exchange_time();
        for (form, most) in [
            (Form::SignIn, 30),
            (Form::SignUp, 5),
            (Form::ResetPassword, 10),
        ] {
            let (count, refusal) = taken(&throttle, form, "203.0.113.7", now);
            assert_eq!(count, most, "{form:?}");
            assert_eq!(refusal, Refusal::TooMany(15), "{form:?}");
        }
        assert_eq!(
            Refusal::TooMany(15).to_string(),
            "Too many attempts from your network. Try again in 15 minutes."
        );
        assert_eq!(
            Refusal::TooMany(1).to_string(),
            "Too many attempts from your network. Try again in 1 minute."
        );

        // Another client is not held by what this one sent.
        let other = throttle.admit(Form::SignUp, client("203.0.113.8"), &limits(), now);
        assert_eq!(other, Ok(()));
    }

    #[test]
    fn a_window_passes() {
        let throttle = Throttle::default();
        let opened = testutil::exchange_time();
        let at = |minutes: i64, seconds: i64| {
            opened + TimeDelta::minutes(minutes) + TimeDelta::seconds(seconds)
        };
        let try_at = |now| throttle.admit(Form::SignUp, client("203.0.113.7"), &limits(), now);

        for _ in 0..5 {
            assert_eq!(try_at(opened), Ok(()));
        }
        // The time that is left is rounded up.
        assert_eq!(try_at(at(0, 1)), Err(Refusal::TooMany(15)));
        assert_eq!(try_at(at(14, 0)), Err(Refusal::TooMany(1)));
        assert_eq!(try_at(at(14, 59)), Err(Refusal::TooMany(1)));
        // A refused form opens no window and extends none.
        assert_eq!(try_at(at(15, 0)), Ok(()));
        for _ in 0..4 {
            assert_eq!(try_at(at(20, 0)), Ok(()));
        }
        assert_eq!(try_at(at(29, 30)), Err(Refusal::TooMany(1)));
        assert_eq!(try_at(at(30, 0)), Ok(()));

        // A clock that was set back holds nobody for longer than a window.
        assert_eq!(try_at(at(-60, 0)), Ok(()));
    }

    /// The limits are those of the configuration file.
    #[test]
    fn the_limits_are_the_configured_ones() {
        let text = testutil::config_text()
            .replace("sign_in = 30", "sign_in = 2")
            .replace("window_minutes = 15", "window_minutes = 60");
        let limits = crate::config::Settings::parse(&text)
            .unwrap()
            .accounts
            .rate_limits;
        let throttle = Throttle::default();
        let now = testutil::exchange_time();
        let try_now = || throttle.admit(Form::SignIn, client("203.0.113.7"), &limits, now);
        assert_eq!(try_now(), Ok(()));
        assert_eq!(try_now(), Ok(()));
        assert_eq!(try_now(), Err(Refusal::TooMany(60)));
    }

    #[test]
    fn an_ipv6_client_is_its_network() {
        for (one, other, same) in [
            ("2001:db8:1:2::1", "2001:db8:1:2:ffff:ffff:ffff:ffff", true),
            ("2001:db8:1:2::1", "2001:db8:1:3::1", false),
            ("203.0.113.7", "203.0.113.8", false),
            // An IPv4 address, however it is written.
            ("::ffff:203.0.113.7", "203.0.113.7", true),
            ("::1", "::2", true),
        ] {
            assert_eq!(
                network(client(one)) == network(client(other)),
                same,
                "{one} {other}"
            );
        }

        let throttle = Throttle::default();
        let now = testutil::exchange_time();
        let (taken_first, _) = taken(&throttle, Form::SignUp, "2001:db8:1:2::1", now);
        assert_eq!(taken_first, 5);
        // Another address of the network is the same client.
        let (taken_there, _) = taken(&throttle, Form::SignUp, "2001:db8:1:2::2", now);
        assert_eq!(taken_there, 0);
        let (taken_elsewhere, _) = taken(&throttle, Form::SignUp, "2001:db8:1:3::2", now);
        assert_eq!(taken_elsewhere, 5);
    }

    /// The windows that have passed are dropped, and the memory that the
    /// counts take is bounded.
    #[test]
    fn the_windows_that_are_kept_are_bounded() {
        let throttle = Throttle::default();
        let opened = testutil::exchange_time();
        let from = |number: u32| IpAddr::V4(number.into());
        let limits = limits();

        let first = u32::try_from(SWEEP_AT).unwrap();
        for number in 0..first {
            throttle
                .admit(Form::SignIn, from(number), &limits, opened)
                .unwrap();
        }
        assert_eq!(throttle.kept(), SWEEP_AT);
        // None has passed yet: all are kept, and one more.
        throttle
            .admit(Form::SignIn, from(first), &limits, opened)
            .unwrap();
        assert_eq!(throttle.kept(), SWEEP_AT + 1);

        // After the window, those are dropped once enough are open again.
        let later = opened + TimeDelta::minutes(15);
        let more = u32::try_from(SWEEP_AT * 2).unwrap();
        for number in first + 1..first + 1 + more {
            throttle
                .admit(Form::SignIn, from(number), &limits, later)
                .unwrap();
        }
        assert!(throttle.kept() <= SWEEP_AT * 2, "{}", throttle.kept());

        // Past the most that are kept, the counts start over.
        let throttle = Throttle::default();
        let most = u32::try_from(MOST_WINDOWS).unwrap();
        for number in 0..most + 1 {
            throttle
                .admit(Form::SignIn, from(number), &limits, opened)
                .unwrap();
        }
        assert!(throttle.kept() < MOST_WINDOWS, "{}", throttle.kept());
    }
}
