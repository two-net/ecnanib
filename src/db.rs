//! The one database (ARC-002) and the lock that keeps one instance active
//! (ARC-003). Issue #3 adds the schema and its migrations.

use std::time::Duration;

use anyhow::{anyhow, bail};
use sea_orm::{
    DatabaseConnection, SqlxPostgresConnector,
    sqlx::{
        self, Connection, PgConnection,
        postgres::{PgConnectOptions, PgPoolOptions},
    },
};
use tokio_util::sync::CancellationToken;

use crate::config::DatabaseSettings;

const APPLICATION_NAME: &str = "ecnanib";

/// How long start-up waits for the database to accept a connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// "ECNANIB" in ASCII. Every instance asks PostgreSQL for the same advisory lock.
const INSTANCE_LOCK_KEY: i64 = 0x45_43_4E_41_4E_49_42;

const LOCK_CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// A lock session that does not answer within this time counts as lost.
const LOCK_CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// Variables that the PostgreSQL driver applies on top of the options it is
/// given, with no way to override them. Settings come from the configuration
/// file only (CFG-002), so the application does not start while one is set.
const DRIVER_ENVIRONMENT: [&str; 5] = [
    "PGHOSTADDR",
    "PGOPTIONS",
    "PGSSLROOTCERT",
    "PGSSLCERT",
    "PGSSLKEY",
];

fn conflicting_variable(is_set: impl Fn(&str) -> bool) -> Option<&'static str> {
    DRIVER_ENVIRONMENT.into_iter().find(|name| is_set(name))
}

pub async fn connect(settings: &DatabaseSettings) -> anyhow::Result<DatabaseConnection> {
    if let Some(name) = conflicting_variable(|name| std::env::var_os(name).is_some()) {
        bail!(
            "environment variable {name} is set and would change the database connection; \
             settings come from the configuration file only, so unset it"
        );
    }
    // The connection is built from separate settings, not from a URL: the
    // driver quotes a URL it cannot parse in its error, password included.
    // The driver's other PG* defaults (host, port, user, password, database,
    // TLS mode, application name) are all replaced here.
    let options = PgConnectOptions::new_without_pgpass()
        .host(&settings.host)
        .port(settings.port)
        .database(&settings.name)
        .username(&settings.user)
        .password(settings.password.expose())
        .ssl_mode(settings.ssl_mode)
        .application_name(APPLICATION_NAME);
    let pool = PgPoolOptions::new()
        .acquire_timeout(CONNECT_TIMEOUT)
        .connect_with(options)
        .await
        // The driver's errors already include their cause, so they are
        // formatted into one message instead of being chained.
        .map_err(|error| {
            anyhow!(
                "cannot connect to database `{}` at {}:{}: {error}",
                settings.name,
                settings.host,
                settings.port
            )
        })?;
    Ok(SqlxPostgresConnector::from_sqlx_postgres_pool(pool))
}

/// The session that holds the instance lock. PostgreSQL releases the lock
/// when the session ends, however the process stops.
pub struct InstanceLock {
    session: PgConnection,
}

/// Returns `None` if another instance holds the lock.
pub async fn acquire_instance_lock(
    db: &DatabaseConnection,
) -> anyhow::Result<Option<InstanceLock>> {
    // Detached from the pool: the session lives as long as the instance, and
    // the pool must neither recycle it nor hand it to a query.
    let mut session = db
        .get_postgres_connection_pool()
        .acquire()
        .await
        .map_err(|error| anyhow!("cannot open the instance lock session: {error}"))?
        .detach();
    let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(INSTANCE_LOCK_KEY)
        .fetch_one(&mut session)
        .await
        .map_err(|error| anyhow!("cannot request the instance lock: {error}"))?;
    Ok(acquired.then_some(InstanceLock { session }))
}

impl InstanceLock {
    /// Holds the lock until `release`. The caller cancels `release` only when
    /// this instance's work has stopped, so that the next instance never runs
    /// beside it.
    ///
    /// If the session is lost, the lock is lost with it and another instance
    /// may start. This one must then stop: `shutdown` is cancelled and the
    /// error is returned.
    pub async fn hold(
        mut self,
        shutdown: CancellationToken,
        release: CancellationToken,
    ) -> anyhow::Result<()> {
        loop {
            tokio::select! {
                () = release.cancelled() => break,
                () = tokio::time::sleep(LOCK_CHECK_INTERVAL) => {}
            }
            let answer = tokio::time::timeout(LOCK_CHECK_TIMEOUT, self.session.ping()).await;
            let failure = match answer {
                Ok(Ok(())) => continue,
                Ok(Err(error)) => error.to_string(),
                Err(_) => "the database did not answer in time".to_owned(),
            };
            tracing::error!(error = %failure, "instance lock session lost; shutting down");
            shutdown.cancel();
            return Err(anyhow!("instance lock session lost: {failure}"));
        }
        match tokio::time::timeout(LOCK_CHECK_TIMEOUT, self.session.close()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(%error, "closing the instance lock session"),
            Err(_) => tracing::warn!("closing the instance lock session timed out"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Settings;

    #[test]
    fn driver_variables_are_detected() {
        assert_eq!(conflicting_variable(|_| false), None);
        assert_eq!(
            conflicting_variable(|name| name == "PGOPTIONS"),
            Some("PGOPTIONS")
        );
        // Overridden by `connect`, so harmless.
        assert_eq!(conflicting_variable(|name| name == "PGPASSWORD"), None);
    }

    // The tests below need the database of `config.toml`, with no
    // instance running on it: `cargo test -- --ignored`

    /// The tests share one lock, so they take turns.
    static DATABASE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    async fn database() -> DatabaseConnection {
        let settings = Settings::load("config.toml".as_ref()).unwrap();
        connect(&settings.database).await.unwrap()
    }

    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn instance_lock_admits_one_holder() {
        let _turn = DATABASE.lock().await;
        let first = database().await;
        let second = database().await;

        let lock = acquire_instance_lock(&first).await.unwrap();
        assert!(lock.is_some(), "is an instance running on this database?");
        assert!(acquire_instance_lock(&second).await.unwrap().is_none());

        // Releasing ends the holder's session, which frees the lock.
        let shutdown = CancellationToken::new();
        let release = CancellationToken::new();
        release.cancel();
        lock.unwrap().hold(shutdown.clone(), release).await.unwrap();
        assert!(!shutdown.is_cancelled());
        assert!(acquire_instance_lock(&second).await.unwrap().is_some());
    }

    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_lost_lock_session_requests_shutdown() {
        let _turn = DATABASE.lock().await;
        let db = database().await;
        let mut lock = acquire_instance_lock(&db)
            .await
            .unwrap()
            .expect("is an instance running on this database?");
        let session_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut lock.session)
            .await
            .unwrap();

        let shutdown = CancellationToken::new();
        let holder = tokio::spawn(lock.hold(shutdown.clone(), CancellationToken::new()));
        let terminated: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1)")
            .bind(session_pid)
            .fetch_one(db.get_postgres_connection_pool())
            .await
            .unwrap();
        assert!(terminated);

        assert!(holder.await.unwrap().is_err());
        assert!(shutdown.is_cancelled());
    }
}
