//! Passwords (SEC-002): an account stores only a salted Argon2id hash.
//!
//! A hash takes tens of milliseconds and megabytes of memory on purpose, so
//! it is computed off the threads that serve requests.

use std::sync::LazyLock;

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};

use super::{Error, Refusal};

/// The fewest and the most characters of a password. Length is the only
/// rule: no kind of character is demanded.
pub const SHORTEST: usize = 12;
pub const LONGEST: usize = 128;

/// Whether `password` may become an account's password.
pub fn check(password: &str) -> Result<(), Refusal> {
    if (SHORTEST..=LONGEST).contains(&password.chars().count()) {
        Ok(())
    } else {
        Err(Refusal::PasswordLength)
    }
}

/// The hash to store for `password`: Argon2id with a salt of its own, as a
/// PHC string that also holds the cost it was made with.
pub async fn hash(password: &str) -> Result<String, Error> {
    let password = password.to_owned();
    blocking(move || hash_now(&password)).await?
}

/// Whether `password` is the one that `hash` was made from. A `hash` that is
/// no hash matches nothing.
pub async fn verify(password: &str, hash: &str) -> Result<bool, Error> {
    let (password, hash) = (password.to_owned(), hash.to_owned());
    blocking(move || verify_now(&password, &hash)).await
}

/// Takes as long as [`verify`] and finds nothing. For an address that has no
/// account, so that the time an answer takes does not tell the two apart.
pub async fn verify_nothing(password: &str) -> Result<(), Error> {
    /// The hash of a password that nobody has.
    static NOBODY: LazyLock<Option<String>> = LazyLock::new(|| hash_now("").ok());

    let password = password.to_owned();
    blocking(move || {
        if let Some(hash) = NOBODY.as_deref() {
            verify_now(&password, hash);
        }
    })
    .await
}

fn hash_now(password: &str) -> Result<String, Error> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|error| Error::Internal(format!("hashing a password: {error}")))
}

fn verify_now(password: &str, hash: &str) -> bool {
    // Longer than any password that was ever accepted: not worth the work.
    if password.chars().count() > LONGEST {
        return false;
    }
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    })
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| Error::Internal(format!("hashing a password: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "correct horse battery";

    #[test]
    fn a_password_has_12_to_128_characters() {
        for wrong in ["", "hunter2", "eleven-char", &"x".repeat(129)] {
            assert!(matches!(check(wrong), Err(Refusal::PasswordLength)));
        }
        for right in ["twelve-chars", PASSWORD, &"x".repeat(128)] {
            check(right).unwrap();
        }
        // Characters, not bytes: no kind of character is at a disadvantage.
        check("пароль-пароль").unwrap();
        check(&"ü".repeat(128)).unwrap();
    }

    /// SEC-002: a salted hash from a deliberately slow algorithm.
    #[tokio::test]
    async fn a_password_is_stored_as_a_salted_argon2id_hash() {
        let first = hash(PASSWORD).await.unwrap();
        let second = hash(PASSWORD).await.unwrap();
        // 19 MiB of memory and two passes.
        assert!(
            first.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"),
            "{first}"
        );
        assert!(!first.contains(PASSWORD));
        // Each hash has a salt of its own.
        assert_ne!(first, second);

        assert!(verify(PASSWORD, &first).await.unwrap());
        assert!(verify(PASSWORD, &second).await.unwrap());
        assert!(!verify("correct horse batterz", &first).await.unwrap());
        assert!(!verify("", &first).await.unwrap());
    }

    #[tokio::test]
    async fn what_is_no_hash_matches_nothing() {
        for hash in ["", "hunter2", PASSWORD, "$argon2id$not-a-real-hash"] {
            assert!(!verify(PASSWORD, hash).await.unwrap(), "{hash}");
            assert!(!verify("", hash).await.unwrap(), "{hash}");
        }
        verify_nothing(PASSWORD).await.unwrap();
    }

    #[tokio::test]
    async fn an_overlong_password_is_not_hashed() {
        let long = "x".repeat(LONGEST + 1);
        // Even a hash made from it would not match.
        let hash = hash_now(&long).unwrap();
        assert!(!verify(&long, &hash).await.unwrap());
    }
}
