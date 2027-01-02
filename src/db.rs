//! The one database (ARC-002, DB-001): the connection, which creates the
//! database if the server does not have it (DB-003), the lock that keeps one
//! instance active (ARC-003), the schema and its migrations (DB-002, DB-003)
//! and the retention job (DB-005).

use std::time::Duration;

use anyhow::anyhow;
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbErr, SqlxPostgresConnector,
    sqlx::{
        self, Connection, PgConnection,
        postgres::{PgConnectOptions, PgPool, PgPoolOptions},
    },
};
use sea_orm_migration::MigratorTrait;
use tokio_util::sync::CancellationToken;

use crate::config::DatabaseSettings;

// The data model is defined ahead of the issues that use it.
#[allow(dead_code)]
pub mod entity;
pub mod migration;
pub mod retention;
#[cfg(test)]
pub mod testing;

const APPLICATION_NAME: &str = "ecnanib";

/// The database that a PostgreSQL server has from the start. The one of the
/// settings is created from a session in it, as `createdb` does.
const MAINTENANCE_DATABASE: &str = "postgres";

/// SQLSTATE `invalid_catalog_name`: the server has no database of that name.
const UNDEFINED_DATABASE: &str = "3D000";

/// SQLSTATE `duplicate_database`: the server has a database of that name.
const DUPLICATE_DATABASE: &str = "42P04";

/// SQLSTATE `unique_violation`: what the later of two `CREATE DATABASE` of
/// one name gets when they run at the same time.
const UNIQUE_VIOLATION: &str = "23505";

/// "ECNANIB" in ASCII. Every instance asks PostgreSQL for the same advisory lock.
const INSTANCE_LOCK_KEY: i64 = 0x45_43_4E_41_4E_49_42;

/// The advisory lock that a transaction takes before it lets an agent run,
/// so that the running agents are counted by one at a time (PRF-005). It is
/// another than the lock of the instance, which the service holds for as
/// long as it runs.
pub const RUNNING_AGENTS_LOCK_KEY: i64 = INSTANCE_LOCK_KEY + 1;

const LOCK_CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// A lock session that does not answer within this time counts as lost.
const LOCK_CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// Connects to the database of the settings. One that the server does not
/// have yet is created first, empty: the migrations then give it its schema,
/// so a first start takes no manual step (DB-003).
pub async fn connect(settings: &DatabaseSettings) -> anyhow::Result<DatabaseConnection> {
    let options = connect_options(settings);
    match pool(options.clone(), settings).await {
        Ok(pool) => Ok(SqlxPostgresConnector::from_sqlx_postgres_pool(pool)),
        Err(error) if has_code(&error, UNDEFINED_DATABASE) => {
            create_database(&options, settings).await?;
            connect_with(options, settings).await
        }
        Err(error) => Err(cannot_connect(settings, &error)),
    }
}

/// Creates the database of the settings, owned by their user, who needs the
/// `CREATEDB` attribute for it.
async fn create_database(
    options: &PgConnectOptions,
    settings: &DatabaseSettings,
) -> anyhow::Result<()> {
    let failed = |error: sqlx::Error| {
        anyhow!(
            "database `{}` does not exist at {}:{} and cannot be created: {error}",
            settings.name,
            settings.host,
            settings.port
        )
    };
    // A database is created from a session in another one.
    let maintenance = pool(options.clone().database(MAINTENANCE_DATABASE), settings)
        .await
        .map_err(failed)?;
    // The statement takes no parameter, so the name is written into it.
    let create = format!("CREATE DATABASE {}", quoted(&settings.name));
    let created = sqlx::query(sqlx::AssertSqlSafe(create))
        .execute(&maintenance)
        .await;
    maintenance.close().await;
    match created {
        Ok(_) => tracing::info!(database = %settings.name, "database created"),
        // Another instance that starts at the same time has created it. The
        // instance lock then admits one of the two.
        Err(error)
            if has_code(&error, DUPLICATE_DATABASE) || has_code(&error, UNIQUE_VIOLATION) => {}
        Err(error) => return Err(failed(error)),
    }
    Ok(())
}

/// `name` as PostgreSQL reads it in a statement: exactly as it is written.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Whether PostgreSQL refused with this SQLSTATE.
fn has_code(error: &sqlx::Error, code: &str) -> bool {
    error
        .as_database_error()
        .and_then(|error| error.code())
        .is_some_and(|found| found == code)
}

fn connect_options(settings: &DatabaseSettings) -> PgConnectOptions {
    // The connection is built from separate settings, not from a URL: the
    // driver quotes a URL it cannot parse in its error, password included.
    // The driver's PG* defaults (host, port, user, password, database, TLS
    // mode, application name) are all replaced here. The PG* variables it
    // would apply regardless stop the application at start-up
    // (`config::check_environment`).
    PgConnectOptions::new_without_pgpass()
        .host(&settings.host)
        .port(settings.port)
        .database(&settings.name)
        .username(&settings.user)
        .password(settings.password.expose())
        .ssl_mode(settings.ssl_mode)
        .application_name(APPLICATION_NAME)
        .options([
            // Times are stored as instants, which no time zone changes. This
            // makes the dates and hours that SQL derives from them UTC as
            // well, whatever the server's own time zone is (DB-006).
            ("TimeZone", "UTC"),
            // A notice tells what a statement skipped, such as a table that
            // already exists. The driver would log each one.
            ("client_min_messages", "warning"),
        ])
}

async fn connect_with(
    options: PgConnectOptions,
    settings: &DatabaseSettings,
) -> anyhow::Result<DatabaseConnection> {
    let pool = pool(options, settings)
        .await
        .map_err(|error| cannot_connect(settings, &error))?;
    Ok(SqlxPostgresConnector::from_sqlx_postgres_pool(pool))
}

/// A pool that has opened its first connection.
async fn pool(
    options: PgConnectOptions,
    settings: &DatabaseSettings,
) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        // PRF-004: as many as the configuration file says. The driver's own
        // number is 10, whatever the service has to carry.
        .max_connections(settings.max_connections.get())
        .acquire_timeout(settings.connect_timeout)
        .connect_with(options)
        .await
}

fn cannot_connect(settings: &DatabaseSettings, error: &sqlx::Error) -> anyhow::Error {
    // The driver's errors already include their cause, so they are formatted
    // into one message instead of being chained.
    anyhow!(
        "cannot connect to database `{}` at {}:{}: {error}",
        settings.name,
        settings.host,
        settings.port
    )
}

/// Applies the pending migrations (DB-003). On an error the caller must not
/// start serving.
///
/// PostgreSQL applies each migration in one transaction, so a migration that
/// fails leaves nothing behind. A database that holds a migration this build
/// does not know was migrated by a newer build, and is refused.
pub async fn migrate(db: &DatabaseConnection) -> anyhow::Result<()> {
    migrate_with::<migration::Migrator>(db).await
}

/// The migration that was applied last: it names the schema that the
/// database has. None for a database that no migration was applied to.
pub async fn last_migration(db: &impl ConnectionTrait) -> Result<Option<String>, DbErr> {
    let applied = migration::Migrator::get_applied_migrations_read_only(db).await?;
    Ok(applied.last().map(|applied| applied.name().to_owned()))
}

async fn migrate_with<M: MigratorTrait>(db: &DatabaseConnection) -> anyhow::Result<()> {
    let failed = |error| anyhow!("database migration failed: {error}");
    // Only looked up: a start on a current database changes nothing in it.
    let pending = M::get_pending_migrations_read_only(db)
        .await
        .map_err(failed)?;
    if pending.is_empty() {
        tracing::info!("database schema is up to date");
        return Ok(());
    }
    // The migrator logs each migration as it applies it.
    M::up(db, None).await.map_err(failed)?;
    tracing::info!(applied = pending.len(), "database schema migrated");
    Ok(())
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
    use chrono::{TimeZone, Utc};
    use sea_orm::{ActiveModelTrait, ConnectionTrait, EntityTrait, Set};
    use sea_orm_migration::{
        MigrationName, MigrationTrait, SchemaManager, schema::big_pk_auto, sea_orm::DbErr,
        sea_query::Table,
    };

    use super::{entity::agent, *};
    use crate::config::Settings;

    // These tests need the database of `config.toml`, with no
    // instance running on it: `cargo test -- --ignored`

    async fn database() -> DatabaseConnection {
        let settings = Settings::load("config.toml".as_ref()).unwrap();
        connect(&settings.database).await.unwrap()
    }

    /// A migration that creates a table and then fails.
    struct Broken;

    impl MigrationName for Broken {
        fn name(&self) -> &str {
            "m29990101_000001_broken"
        }
    }

    #[async_trait::async_trait]
    impl MigrationTrait for Broken {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            let table = Table::create()
                .table("half_done")
                .col(big_pk_auto("id"))
                .take();
            manager.create_table(table).await?;
            Err(DbErr::Migration("deliberately broken".to_owned()))
        }
    }

    /// The real migrations, followed by one that fails.
    struct BrokenMigrator;

    impl MigratorTrait for BrokenMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            let mut migrations = migration::Migrator::migrations();
            migrations.push(Box::new(Broken));
            migrations
        }
    }

    /// A migration of a later build.
    struct Later;

    impl MigrationName for Later {
        fn name(&self) -> &str {
            "m29990101_000002_later"
        }
    }

    #[async_trait::async_trait]
    impl MigrationTrait for Later {
        async fn up(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
            Ok(())
        }
    }

    struct LaterMigrator;

    impl MigratorTrait for LaterMigrator {
        fn migrations() -> Vec<Box<dyn MigrationTrait>> {
            let mut migrations = migration::Migrator::migrations();
            migrations.push(Box::new(Later));
            migrations
        }
    }

    async fn applied(db: &DatabaseConnection) -> Vec<String> {
        testing::lines(db, "SELECT version::text FROM seaql_migrations ORDER BY 1").await
    }

    #[test]
    fn a_database_name_is_quoted_as_it_is_written() {
        assert_eq!(quoted("ecnanib"), r#""ecnanib""#);
        assert_eq!(quoted("Ecnanib-2"), r#""Ecnanib-2""#);
        assert_eq!(
            quoted(r#"a"; DROP DATABASE "b"#),
            r#""a""; DROP DATABASE ""b""#
        );
    }

    /// DB-003: a database that the server does not have is created at
    /// start-up and gets the whole schema, with no manual step, also when two
    /// instances start at once. One that is there is connected to as it is.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_missing_database_is_created_and_migrated() {
        let _turn = testing::TURN.lock().await;
        let mut settings = Settings::load("config.toml".as_ref()).unwrap();
        let setup = connect(&settings.database).await.unwrap();
        settings.database.name = testing::DATABASE.to_owned();
        let drop = format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            quoted(testing::DATABASE)
        );
        setup.execute_unprepared(&drop).await.unwrap();

        // Two instances that start at the same time both find it.
        let (db, other) = tokio::join!(connect(&settings.database), connect(&settings.database));
        other.unwrap().close().await.unwrap();
        let db = db.unwrap();
        let current = "SELECT current_database()::text";
        assert_eq!(testing::lines(&db, current).await, [testing::DATABASE]);
        assert!(testing::tables(&db).await.is_empty());
        migrate(&db).await.unwrap();
        let tables = testing::tables(&db).await;
        assert!(tables.contains(&"users".to_owned()), "{tables:?}");
        db.close().await.unwrap();

        let again = connect(&settings.database).await.unwrap();
        assert_eq!(testing::tables(&again).await, tables);
        again.close().await.unwrap();

        setup.execute_unprepared(&drop).await.unwrap();
    }

    /// DB-003: an empty database gets the whole schema with no manual step,
    /// and a start on a current database changes nothing.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn pending_migrations_are_applied_once() {
        let _turn = testing::TURN.lock().await;
        let db = testing::empty_schema(testing::SCHEMA).await;

        migrate(&db).await.unwrap();
        assert_eq!(
            testing::tables(&db).await,
            [
                "action_records",
                "agents",
                "ai_call_summaries",
                "ai_call_tokens",
                "ai_calls",
                "audit_events",
                "catalog_syncs",
                "credentials",
                "decisions",
                "entry_proposals",
                "experience_scores",
                "halts",
                "lessons",
                "model_prices",
                "notifications",
                "order_fills",
                "orders",
                "prompt_versions",
                "protective_order_changes",
                "provider_models",
                "provider_outputs",
                "role_assignments",
                "service_runs",
                "sessions",
                "snapshots",
                "trade_measurements",
                "trades",
                "users",
            ]
        );
        let names: Vec<String> = migration::Migrator::migrations()
            .iter()
            .map(|migration| migration.name().to_owned())
            .collect();
        assert_eq!(applied(&db).await, names);

        migrate(&db).await.unwrap();
        assert_eq!(applied(&db).await, names);
    }

    /// The migration of issue #14 is taken back whole, and applied again.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_exchange_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s.%s', table_name, column_name) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() AND column_name IN ( \
                           'external', 'cancel_requested_at', 'followed_until', 'stop_loss', \
                           'take_profit', 'margin', 'liquidation_price', 'exit_reason', \
                           'one_way', 'fee_in_quote') \
                       ORDER BY 1";
        let added = [
            "credentials.one_way",
            "order_fills.fee_in_quote",
            "orders.cancel_requested_at",
            "orders.external",
            "orders.followed_until",
            "orders.stop_loss",
            "orders.take_profit",
            "trades.exit_reason",
            "trades.liquidation_price",
            "trades.margin",
            "trades.stop_loss",
            "trades.take_profit",
        ];
        assert_eq!(testing::lines(&db, columns).await, added);
        // It is taken back with the migrations that came after it.
        let all = applied(&db).await;
        let exchange = "m20261222_000008_exchange".to_owned();
        let at = all.iter().position(|name| *name == exchange).unwrap();
        let from_it_on = u32::try_from(all.len() - at).unwrap();

        migration::Migrator::down(&db, Some(from_it_on))
            .await
            .unwrap();
        assert!(testing::lines(&db, columns).await.is_empty());
        assert_eq!(applied(&db).await, all[..at]);
        // The tables of the issues before are as they were.
        assert!(testing::tables(&db).await.contains(&"halts".to_owned()));
        assert!(testing::tables(&db).await.contains(&"orders".to_owned()));

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(applied(&db).await, all);
    }

    /// The migration of issue #15 is taken back whole, and applied again.
    /// An agent that was there before it is told its record (DXP-007).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_experience_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s.%s', table_name, column_name) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() AND column_name IN ( \
                           'experience_in_prompts', 'reference_price', 'horizon_price', \
                           'min_move') \
                       ORDER BY 1";
        let added = [
            "agents.experience_in_prompts",
            "experience_scores.horizon_price",
            "experience_scores.min_move",
            "experience_scores.reference_price",
        ];
        let index = "SELECT indexdef FROM pg_indexes \
                     WHERE schemaname = current_schema() \
                       AND indexname = 'idx_experience_scores_unscored'";
        let told = "SELECT experience_in_prompts::text FROM agents";
        assert_eq!(testing::lines(&db, columns).await, added);
        // The scorer finds what is due by an index of what is not scored.
        let indexed = testing::lines(&db, index).await;
        assert_eq!(indexed.len(), 1, "{indexed:?}");
        assert!(
            indexed[0].ends_with("WHERE ((outcome IS NULL) AND (stance IS NOT NULL))"),
            "{indexed:?}"
        );
        // It is taken back with the migrations that came after it.
        let all = applied(&db).await;
        let last = "m20261223_000009_experience".to_owned();
        let place = all.iter().position(|name| *name == last).unwrap();
        let from_it_on = u32::try_from(all.len() - place).unwrap();

        // An agent whose roles are not told their record.
        let at = Utc.with_ymd_and_hms(2026, 12, 23, 9, 0, 0).unwrap();
        let seed = testing::seed(&db, "ada", at).await;
        let mut agent: agent::ActiveModel = seed.agent.into();
        agent.experience_in_prompts = Set(false);
        agent.update(&db).await.unwrap();
        assert_eq!(testing::lines(&db, told).await, ["false"]);

        migration::Migrator::down(&db, Some(from_it_on))
            .await
            .unwrap();
        assert!(testing::lines(&db, columns).await.is_empty());
        assert!(testing::lines(&db, index).await.is_empty());
        assert_eq!(applied(&db).await, all[..place]);
        // The stances that were recorded are as they were.
        let stances = "SELECT stance FROM experience_scores";
        assert_eq!(testing::lines(&db, stances).await, ["bullish"]);

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(testing::lines(&db, index).await.len(), 1);
        assert_eq!(applied(&db).await, all);
        // What an agent had before the migration: its roles are told.
        assert_eq!(testing::lines(&db, told).await, ["true"]);
        // The application gives every value: the column has no default.
        let default = "SELECT coalesce(column_default, 'none') \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() \
                         AND column_name = 'experience_in_prompts'";
        assert_eq!(testing::lines(&db, default).await, ["none"]);
    }

    /// The migration of issue #16 is taken back whole, and applied again.
    /// An agent that was there before it is told its trades and lessons
    /// (TXP-005), a trade that was there has no asset recorded (TXP-002),
    /// and a trade has one lesson (TXP-004).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_trading_experience_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s.%s', table_name, column_name) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() \
                         AND column_name IN ('lessons_in_prompts', 'quote_asset') \
                       ORDER BY 1";
        let added = ["agents.lessons_in_prompts", "trades.quote_asset"];
        let index = |name: &str| {
            format!(
                "SELECT indexdef FROM pg_indexes \
                 WHERE schemaname = current_schema() AND indexname = '{name}'"
            )
        };
        let (closed, one_lesson) = (index("idx_trades_closed_at"), index("idx_lessons_trade_id"));
        let told = "SELECT lessons_in_prompts::text FROM agents";
        let asset = "SELECT coalesce(quote_asset, 'none') FROM trades";
        assert_eq!(testing::lines(&db, columns).await, added);
        // The reviewer finds what closed lately by an index of what closed.
        let indexed = testing::lines(&db, &closed).await;
        assert_eq!(indexed.len(), 1, "{indexed:?}");
        assert!(
            indexed[0].ends_with("WHERE (closed_at IS NOT NULL)"),
            "{indexed:?}"
        );
        let unique = testing::lines(&db, &one_lesson).await;
        assert_eq!(unique.len(), 1, "{unique:?}");
        assert!(unique[0].starts_with("CREATE UNIQUE INDEX"), "{unique:?}");
        // It is taken back with the migrations that came after it.
        let all = applied(&db).await;
        let last = "m20261223_000010_trading_experience".to_owned();
        let place = all.iter().position(|name| *name == last).unwrap();
        let from_it_on = u32::try_from(all.len() - place).unwrap();

        // An agent whose prompts tell no trades, and a trade with its asset
        // and its lesson.
        let at = Utc.with_ymd_and_hms(2026, 12, 23, 9, 0, 0).unwrap();
        let seed = testing::seed(&db, "ada", at).await;
        let mut agent: agent::ActiveModel = seed.agent.into();
        agent.lessons_in_prompts = Set(false);
        agent.update(&db).await.unwrap();
        assert_eq!(testing::lines(&db, told).await, ["false"]);
        assert_eq!(testing::lines(&db, asset).await, ["USDT"]);
        // A second lesson of the trade is refused.
        let second = "INSERT INTO lessons \
                          (user_id, agent_id, trade_id, provider_model_id, text, created_at) \
                      SELECT user_id, agent_id, trade_id, provider_model_id, 'Another.', created_at \
                      FROM lessons";
        let refused = db.execute_unprepared(second).await.unwrap_err();
        assert!(
            refused.to_string().contains("idx_lessons_trade_id"),
            "{refused}"
        );

        migration::Migrator::down(&db, Some(from_it_on))
            .await
            .unwrap();
        assert!(testing::lines(&db, columns).await.is_empty());
        assert!(testing::lines(&db, &closed).await.is_empty());
        let plain = testing::lines(&db, &one_lesson).await;
        assert!(plain[0].starts_with("CREATE INDEX"), "{plain:?}");
        assert!(!applied(&db).await.contains(&last));
        // The lesson that was kept is as it was.
        let lessons = "SELECT text FROM lessons";
        assert_eq!(
            testing::lines(&db, lessons).await,
            ["The stop was too tight for this volatility."]
        );

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(testing::lines(&db, &closed).await.len(), 1);
        assert_eq!(applied(&db).await, all);
        // What an agent had before the migration: its prompts tell the
        // trades. What a trade had: no asset that was recorded.
        assert_eq!(testing::lines(&db, told).await, ["true"]);
        assert_eq!(testing::lines(&db, asset).await, ["none"]);
        // The application gives every value: the column has no default.
        let default = "SELECT coalesce(column_default, 'none') \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() \
                         AND column_name = 'lessons_in_prompts'";
        assert_eq!(testing::lines(&db, default).await, ["none"]);
    }

    /// The migration of issue #17 is taken back whole, and applied again.
    /// A summary of AI calls that was there before it gets the mode of its
    /// agent's cycles of that day (COST-005), and no user was told of a
    /// budget yet (COST-006).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_cost_tracking_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s.%s', table_name, column_name) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() \
                         AND (table_name, column_name) IN ( \
                             ('agents', 'daily_budget_warned_at'), \
                             ('agents', 'monthly_budget_warned_at'), \
                             ('ai_call_summaries', 'mode')) \
                       ORDER BY 1";
        let added = [
            "agents.daily_budget_warned_at",
            "agents.monthly_budget_warned_at",
            "ai_call_summaries.mode",
        ];
        let indexes = "SELECT indexname::text FROM pg_indexes \
                       WHERE schemaname = current_schema() \
                         AND indexname LIKE 'idx_ai_calls_agent_id%'";
        let modes = "SELECT coalesce(mode, 'none') FROM ai_call_summaries ORDER BY day";
        let warned = "SELECT coalesce(daily_budget_warned_at::text, 'none') FROM agents";
        assert_eq!(testing::lines(&db, columns).await, added);
        // What an agent spent in a period is read by an index of both.
        assert_eq!(
            testing::lines(&db, indexes).await,
            ["idx_ai_calls_agent_id_called_at"]
        );
        // It is taken back with the migrations that came after it.
        let all = applied(&db).await;
        let last = "m20261223_000011_cost_tracking".to_owned();
        let place = all.iter().position(|name| *name == last).unwrap();
        let from_it_on = u32::try_from(all.len() - place).unwrap();

        // An agent whose cycle of the day ran in Live mode, with the summary
        // of that day and one of a day on which it did not decide.
        let at = Utc.with_ymd_and_hms(2026, 12, 23, 9, 0, 0).unwrap();
        let seed = testing::seed(&db, "ada", at).await;
        let mut cycle: entity::decision::ActiveModel = seed.decision.into();
        cycle.mode = Set(agent::Mode::Live);
        cycle.update(&db).await.unwrap();
        let mut earlier: entity::ai_call_summary::ActiveModel = seed.ai_call_summary.into();
        earlier.id = sea_orm::NotSet;
        earlier.day = Set(at.date_naive() - chrono::Days::new(1));
        earlier.insert(&db).await.unwrap();
        assert_eq!(testing::lines(&db, modes).await, ["paper", "paper"]);
        assert_ne!(testing::lines(&db, warned).await, ["none"]);

        migration::Migrator::down(&db, Some(from_it_on))
            .await
            .unwrap();
        assert!(testing::lines(&db, columns).await.is_empty());
        assert_eq!(
            testing::lines(&db, indexes).await,
            ["idx_ai_calls_agent_id"]
        );
        assert!(!applied(&db).await.contains(&last));
        // What was summarized is as it was.
        let costs = "SELECT cost::text FROM ai_call_summaries";
        assert_eq!(testing::lines(&db, costs).await, ["1.1808", "1.1808"]);

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(
            testing::lines(&db, indexes).await,
            ["idx_ai_calls_agent_id_called_at"]
        );
        assert_eq!(applied(&db).await, all);
        // The mode of the cycle of the day, and none where there was none.
        assert_eq!(testing::lines(&db, modes).await, ["none", "live"]);
        assert_eq!(testing::lines(&db, warned).await, ["none"]);
    }

    /// The migration of issue #18 is taken back whole, and applied again.
    /// The unread notifications of a user are counted by an index of what
    /// is unread (NTF-001), and the list is read by an index of a user's
    /// notifications in their order (NTF-002).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_notifications_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        // Those that start with the user: the one on the agent stays.
        let indexes = "SELECT indexdef FROM pg_indexes \
                       WHERE schemaname = current_schema() \
                         AND indexname LIKE 'idx_notifications_u%' \
                       ORDER BY indexname";
        let indexed = testing::lines(&db, indexes).await;
        assert_eq!(indexed.len(), 2, "{indexed:?}");
        assert!(
            indexed[0].starts_with("CREATE INDEX idx_notifications_unread ")
                && indexed[0].ends_with("(user_id, id) WHERE (read_at IS NULL)"),
            "{indexed:?}"
        );
        assert!(
            indexed[1].starts_with("CREATE INDEX idx_notifications_user_id_id ")
                && indexed[1].ends_with("(user_id, id)"),
            "{indexed:?}"
        );
        // It is taken back with the migrations that came after it.
        let all = applied(&db).await;
        let last = "m20261223_000012_notifications".to_owned();
        let place = all.iter().position(|name| *name == last).unwrap();
        let from_it_on = u32::try_from(all.len() - place).unwrap();

        // A notification that a user was not shown yet.
        let at = Utc.with_ymd_and_hms(2026, 12, 23, 9, 0, 0).unwrap();
        testing::seed(&db, "ada", at).await;
        let unread = "SELECT message FROM notifications WHERE read_at IS NULL";
        let told = ["Scalper opened a long position on BTCUSDT."];
        assert_eq!(testing::lines(&db, unread).await, told);

        migration::Migrator::down(&db, Some(from_it_on))
            .await
            .unwrap();
        let before = testing::lines(&db, indexes).await;
        assert_eq!(before.len(), 1, "{before:?}");
        assert!(
            before[0].starts_with("CREATE INDEX idx_notifications_user_id ")
                && before[0].ends_with("(user_id)"),
            "{before:?}"
        );
        assert!(!applied(&db).await.contains(&last));
        // What was written is as it was.
        assert_eq!(testing::lines(&db, unread).await, told);

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, indexes).await, indexed);
        assert_eq!(applied(&db).await, all);
        assert_eq!(testing::lines(&db, unread).await, told);
    }

    /// The migration of issue #19 is taken back whole, and applied again.
    /// An account tells since when it is suspended, and why (ADM-001). The
    /// suspended accounts are read by an index of them alone, and the
    /// decision cycles of the last day by an index of when they started.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_administration_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s.%s %s', table_name, column_name, data_type) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() \
                         AND table_name = 'users' AND column_name LIKE 'suspen%' \
                       ORDER BY 1";
        let added = [
            "users.suspended_at timestamp with time zone",
            "users.suspension_reason text",
        ];
        assert_eq!(testing::lines(&db, columns).await, added);
        let indexes = "SELECT indexdef FROM pg_indexes \
                       WHERE schemaname = current_schema() \
                         AND indexname IN ('idx_users_suspended', 'idx_decisions_started_at') \
                       ORDER BY indexname";
        let indexed = testing::lines(&db, indexes).await;
        assert_eq!(indexed.len(), 2, "{indexed:?}");
        assert!(
            indexed[0].starts_with("CREATE INDEX idx_decisions_started_at ")
                && indexed[0].ends_with("(started_at)"),
            "{indexed:?}"
        );
        assert!(
            indexed[1].starts_with("CREATE INDEX idx_users_suspended ")
                && indexed[1].ends_with("(id) WHERE (suspended_at IS NOT NULL)"),
            "{indexed:?}"
        );
        // It is taken back with the migrations that came after it.
        let all = applied(&db).await;
        let last = "m20261223_000013_administration".to_owned();
        assert_eq!(last_migration(&db).await.unwrap(), all.last().cloned());
        let place = all.iter().position(|name| *name == last).unwrap();
        let from_it_on = u32::try_from(all.len() - place).unwrap();

        // An account that is suspended, and one that is not.
        let at = Utc.with_ymd_and_hms(2026, 12, 23, 9, 0, 0).unwrap();
        let seed = testing::seed(&db, "ada", at).await;
        testing::account(&db, "linus", at).await;
        let mut suspended: entity::user::ActiveModel = seed.user.into();
        suspended.suspended_at = Set(Some(at));
        suspended.suspension_reason = Set(Some("Payment is overdue.".to_owned()));
        suspended.update(&db).await.unwrap();
        let reasons = "SELECT coalesce(suspension_reason, 'none') FROM users ORDER BY id";
        let told = ["Payment is overdue.", "none"];
        assert_eq!(testing::lines(&db, reasons).await, told);

        migration::Migrator::down(&db, Some(from_it_on))
            .await
            .unwrap();
        assert!(testing::lines(&db, columns).await.is_empty());
        assert!(testing::lines(&db, indexes).await.is_empty());
        assert!(!applied(&db).await.contains(&last));
        assert_ne!(last_migration(&db).await.unwrap(), Some(last));
        // The accounts are as they were, but for what the migration added.
        let accounts = "SELECT email FROM users ORDER BY id";
        let both = ["ada@example.com", "linus@example.com"];
        assert_eq!(testing::lines(&db, accounts).await, both);

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(testing::lines(&db, indexes).await, indexed);
        assert_eq!(applied(&db).await, all);
        // No account is suspended by the migration.
        assert_eq!(testing::lines(&db, reasons).await, ["none", "none"]);
        assert_eq!(testing::lines(&db, accounts).await, both);
    }

    /// The migration of issue #23 is taken back whole, and applied again.
    /// No key refers the actor of an audit event to a user, so an event
    /// keeps the number of its actor when the account is gone (SEC-009).
    /// Taken back, the key is there again, and the event of an account that
    /// is gone is without its actor, as the key would have left it.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_security_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        // The keys of the audit trail, and what each does when the row it
        // refers to goes: `n` empties the column.
        let keys = "SELECT format('%s %s', c.conname, c.confdeltype) FROM pg_constraint c \
                    JOIN pg_namespace n ON n.oid = c.connamespace \
                    JOIN pg_class t ON t.oid = c.conrelid \
                    WHERE n.nspname = current_schema() AND c.contype = 'f' \
                      AND t.relname = 'audit_events'";
        let none: [&str; 0] = [];
        assert_eq!(testing::lines(&db, keys).await, none);
        // It is taken back with the migrations that came after it.
        let all = applied(&db).await;
        let last = "m20261224_000015_security".to_owned();
        assert_eq!(last_migration(&db).await.unwrap(), all.last().cloned());
        let place = all.iter().position(|name| *name == last).unwrap();
        let from_it_on = u32::try_from(all.len() - place).unwrap();

        // An event of an account that is gone, one of an account that is
        // there, and one of the service itself.
        let at = Utc.with_ymd_and_hms(2026, 12, 24, 9, 0, 0).unwrap();
        let gone = testing::seed(&db, "ada", at).await.user.id;
        let there = testing::seed(&db, "linus", at).await.user.id;
        crate::audit::record(&db, None, "catalog_synchronized", None, at)
            .await
            .unwrap();
        entity::user::Entity::delete_by_id(gone)
            .exec(&db)
            .await
            .unwrap();
        let actors = "SELECT format('%s by %s', action, coalesce(actor_user_id::text, 'nobody')) \
                      FROM audit_events ORDER BY id";
        let kept = [
            format!("sign_in by {gone}"),
            format!("sign_in by {there}"),
            "catalog_synchronized by nobody".to_owned(),
        ];
        assert_eq!(testing::lines(&db, actors).await, kept);

        migration::Migrator::down(&db, Some(from_it_on))
            .await
            .unwrap();
        assert_eq!(
            testing::lines(&db, keys).await,
            ["fk_audit_events_actor_user_id n"]
        );
        assert!(!applied(&db).await.contains(&last));
        // Every event is still there. A key cannot refer to an account that
        // is gone.
        let emptied = [
            "sign_in by nobody".to_owned(),
            format!("sign_in by {there}"),
            "catalog_synchronized by nobody".to_owned(),
        ];
        assert_eq!(testing::lines(&db, actors).await, emptied);

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, keys).await, none);
        assert_eq!(applied(&db).await, all);
        // What was emptied is not known any more, and nothing else changed.
        assert_eq!(testing::lines(&db, actors).await, emptied);
        // From here on an event keeps its actor.
        entity::user::Entity::delete_by_id(there)
            .exec(&db)
            .await
            .unwrap();
        assert_eq!(testing::lines(&db, actors).await, emptied);
    }

    /// The migration of issue #24 is taken back whole, and applied again.
    /// It adds the indexes that a page and the work of a candle close read
    /// by (PRF-001, PRF-004): the decisions of an agent in the order of the
    /// timeline, the one of them that still runs, the open positions and
    /// the orders by their state. No row changes.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_performance_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let indexes = "SELECT indexdef FROM pg_indexes \
                       WHERE schemaname = current_schema() \
                         AND indexname IN ('idx_decisions_agent_id_id', \
                           'idx_decisions_agent_id_status', 'idx_orders_state', \
                           'idx_trades_open') \
                       ORDER BY indexname";
        let indexed = testing::lines(&db, indexes).await;
        assert_eq!(indexed.len(), 4, "{indexed:?}");
        for (index, starts, ends) in [
            (0, "idx_decisions_agent_id_id", "(agent_id, id)"),
            (1, "idx_decisions_agent_id_status", "(agent_id, status)"),
            (2, "idx_orders_state", "(state)"),
            (3, "idx_trades_open", "(agent_id) WHERE (closed_at IS NULL)"),
        ] {
            assert!(
                indexed[index].starts_with(&format!("CREATE INDEX {starts} "))
                    && indexed[index].ends_with(ends),
                "{indexed:?}"
            );
        }
        // It is taken back with the migrations that came after it.
        let all = applied(&db).await;
        let last = "m20261224_000016_performance".to_owned();
        assert_eq!(last_migration(&db).await.unwrap(), all.last().cloned());
        let place = all.iter().position(|name| *name == last).unwrap();
        let from_it_on = u32::try_from(all.len() - place).unwrap();

        // What is stored stays as it is.
        let at = Utc.with_ymd_and_hms(2026, 12, 24, 9, 0, 0).unwrap();
        testing::seed(&db, "ada", at).await;
        let stored = "SELECT format('%s decisions, %s trades, %s orders', \
                        (SELECT count(*) FROM decisions), (SELECT count(*) FROM trades), \
                        (SELECT count(*) FROM orders))";
        let rows = ["1 decisions, 1 trades, 1 orders"];
        assert_eq!(testing::lines(&db, stored).await, rows);

        migration::Migrator::down(&db, Some(from_it_on))
            .await
            .unwrap();
        assert!(testing::lines(&db, indexes).await.is_empty());
        assert!(!applied(&db).await.contains(&last));
        assert_eq!(testing::lines(&db, stored).await, rows);

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, indexes).await, indexed);
        assert_eq!(applied(&db).await, all);
        assert_eq!(testing::lines(&db, stored).await, rows);
    }

    /// The migration of issue #25 is taken back whole, and applied again.
    /// It adds the table of the runs of the service, from which the service
    /// tells how much of a month it was available (REL-004). Nothing else
    /// changes.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_reliability_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let runs = "service_runs".to_owned();
        let before = testing::tables(&db).await;
        assert!(before.contains(&runs), "{before:?}");
        let columns = "SELECT format('%s %s%s', column_name, udt_name, \
                         CASE WHEN is_nullable = 'YES' THEN ' null' END) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() AND table_name = 'service_runs' \
                       ORDER BY ordinal_position";
        let defined = [
            "id int8",
            "started_at timestamptz",
            "seen_at timestamptz",
            "stopped_at timestamptz null",
        ];
        assert_eq!(testing::lines(&db, columns).await, defined);
        let all = applied(&db).await;
        let last = "m20261224_000017_reliability".to_owned();

        // What is stored beside it stays as it is.
        let at = Utc.with_ymd_and_hms(2026, 12, 24, 9, 0, 0).unwrap();
        testing::seed(&db, "ada", at).await;
        // The seven after it are taken back first.
        migration::Migrator::down(&db, Some(7)).await.unwrap();
        assert_eq!(applied(&db).await.last(), Some(&last));
        assert_eq!(last_migration(&db).await.unwrap(), Some(last.clone()));
        let stored = "SELECT format('%s users, %s halts, %s orders', \
                        (SELECT count(*) FROM users), (SELECT count(*) FROM halts), \
                        (SELECT count(*) FROM orders))";
        let rows = ["1 users, 1 halts, 1 orders"];
        assert_eq!(testing::lines(&db, stored).await, rows);
        let counted = "SELECT count(*)::text FROM service_runs";
        assert_eq!(testing::lines(&db, counted).await, ["1"]);

        migration::Migrator::down(&db, Some(1)).await.unwrap();
        let without = testing::tables(&db).await;
        assert!(!without.contains(&runs), "{without:?}");
        // The two tables of entry experience, that of the protective order
        // changes and that of the action records went with the seven after
        // it.
        assert_eq!(without.len(), before.len() - 5);
        assert!(!applied(&db).await.contains(&last));
        assert_eq!(testing::lines(&db, stored).await, rows);

        // Applied again, the table is there and holds no run: what the
        // service measured before is not known any more.
        migrate(&db).await.unwrap();
        assert_eq!(testing::tables(&db).await, before);
        assert_eq!(testing::lines(&db, columns).await, defined);
        assert_eq!(applied(&db).await, all);
        assert_eq!(testing::lines(&db, counted).await, ["0"]);
        assert_eq!(testing::lines(&db, stored).await, rows);
    }

    /// The migration of the live interface is taken back whole, and applied
    /// again. It adds what the system computed of a proposal and what the
    /// agent had made to a decision record: null for the cycles before it.
    /// Nothing else changes.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_live_interface_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s %s %s', column_name, udt_name, is_nullable) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() AND table_name = 'decisions' \
                       ORDER BY ordinal_position";
        let defined = testing::lines(&db, columns).await;
        let added = ["computed jsonb YES", "made numeric YES"];
        assert_eq!(defined[defined.len() - 2..], added);
        let all = applied(&db).await;
        // It is taken back with the six migrations that came after it.
        let last = "m20261225_000018_live_interface".to_owned();
        assert_eq!(all.get(all.len() - 7), Some(&last));

        let at = Utc.with_ymd_and_hms(2026, 12, 25, 9, 0, 0).unwrap();
        testing::seed(&db, "ada", at).await;
        let stored = "SELECT format('%s %s', status, final_decision) FROM decisions ORDER BY id";
        let rows = testing::lines(&db, stored).await;
        assert!(!rows.is_empty());

        migration::Migrator::down(&db, Some(7)).await.unwrap();
        let without = testing::lines(&db, columns).await;
        assert_eq!(without, defined[..defined.len() - 2]);
        assert!(!applied(&db).await.contains(&last));
        assert_eq!(testing::lines(&db, stored).await, rows);

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, columns).await, defined);
        assert_eq!(applied(&db).await, all);
        assert_eq!(testing::lines(&db, stored).await, rows);
        let known = "SELECT (count(computed) + count(made))::text FROM decisions";
        assert_eq!(testing::lines(&db, known).await, ["0"]);
    }

    /// The migration of what a provider offers to a key is taken back whole,
    /// and applied again. A key that was stored before it stays as it was,
    /// with nothing known of that.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_key_models_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s %s %s', column_name, udt_name, is_nullable) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() AND table_name = 'credentials' \
                       ORDER BY ordinal_position";
        let defined = testing::lines(&db, columns).await;
        assert_eq!(defined.last().unwrap(), "models jsonb YES");
        let all = applied(&db).await;
        // It is taken back with the five migrations that came after it.
        let last = "m20261225_000019_key_models".to_owned();
        assert_eq!(all.get(all.len() - 6), Some(&last));

        let at = Utc.with_ymd_and_hms(2026, 12, 25, 9, 0, 0).unwrap();
        testing::seed(&db, "ada", at).await;
        let stored = "SELECT format('%s %s', service, masked) FROM credentials ORDER BY id";
        let rows = testing::lines(&db, stored).await;
        assert!(!rows.is_empty());

        migration::Migrator::down(&db, Some(6)).await.unwrap();
        let without = testing::lines(&db, columns).await;
        assert_eq!(without, defined[..defined.len() - 1]);
        assert!(!applied(&db).await.contains(&last));
        assert_eq!(testing::lines(&db, stored).await, rows);

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, columns).await, defined);
        assert_eq!(applied(&db).await, all);
        assert_eq!(testing::lines(&db, stored).await, rows);
        let known = "SELECT count(models)::text FROM credentials";
        assert_eq!(testing::lines(&db, known).await, ["0"]);
    }

    /// The migration of what the catalog knows of a model's effort is taken
    /// back whole, and applied again. A model that was listed before it
    /// stays as it was, with nothing known of that until the catalog is
    /// synchronized next.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_model_effort_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s %s %s', column_name, udt_name, is_nullable) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() AND table_name = 'provider_models' \
                       ORDER BY ordinal_position";
        let defined = testing::lines(&db, columns).await;
        assert_eq!(defined.last().unwrap(), "effort bool YES");
        let all = applied(&db).await;
        // It is taken back with the four migrations that came after it.
        let last = "m20261229_000020_model_effort".to_owned();
        assert_eq!(all.get(all.len() - 5), Some(&last));

        let at = Utc.with_ymd_and_hms(2026, 12, 29, 9, 0, 0).unwrap();
        testing::seed(&db, "ada", at).await;
        let stored = "SELECT format('%s %s %s', provider, model_id, status) \
                      FROM provider_models ORDER BY id";
        let rows = testing::lines(&db, stored).await;
        assert!(!rows.is_empty());

        migration::Migrator::down(&db, Some(5)).await.unwrap();
        let without = testing::lines(&db, columns).await;
        assert_eq!(without, defined[..defined.len() - 1]);
        assert!(!applied(&db).await.contains(&last));
        assert_eq!(testing::lines(&db, stored).await, rows);

        migrate(&db).await.unwrap();
        assert_eq!(testing::lines(&db, columns).await, defined);
        assert_eq!(applied(&db).await, all);
        assert_eq!(testing::lines(&db, stored).await, rows);
        let known = "SELECT count(effort)::text FROM provider_models";
        assert_eq!(testing::lines(&db, known).await, ["0"]);
    }

    /// The migration of issue #29 is taken back whole, with the three that
    /// came after it, and applied again. An agent that was there before it
    /// is told its entry experience (ENX-011). The proposals and the
    /// measurements go with their tables, and what a stance carried of a
    /// rejected proposal (DXP-004) comes back empty: it is measured of the
    /// entry from now on (ENX-008).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_entry_experience_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s.%s', table_name, column_name) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() \
                         AND column_name IN ('entries_in_prompts', 'rejected_would_have') \
                       ORDER BY 1";
        let indexes = "SELECT indexdef FROM pg_indexes \
                       WHERE schemaname = current_schema() AND indexname IN ( \
                           'idx_entry_proposals_unsettled', 'idx_entry_proposals_unmeasured') \
                       ORDER BY indexname";
        let told = "SELECT entries_in_prompts::text FROM agents";
        let (proposals, measurements) = ("entry_proposals", "trade_measurements");
        let before = testing::tables(&db).await;
        assert!(before.iter().any(|table| table == proposals), "{before:?}");
        assert!(
            before.iter().any(|table| table == measurements),
            "{before:?}"
        );
        assert_eq!(
            testing::lines(&db, columns).await,
            ["agents.entries_in_prompts"]
        );
        // The sweep finds what is due by two indexes of what is not done.
        let indexed = testing::lines(&db, indexes).await;
        assert_eq!(indexed.len(), 2, "{indexed:?}");
        assert!(
            indexed[0].ends_with("WHERE ((cause IS NOT NULL) AND (measured_at IS NULL))"),
            "{indexed:?}"
        );
        assert!(
            indexed[1].ends_with("WHERE (settled_at IS NULL)"),
            "{indexed:?}"
        );
        let all = applied(&db).await;
        let last = "m20261230_000021_entry_experience".to_owned();
        assert_eq!(all.get(all.len() - 4), Some(&last));

        // An agent whose Strategist and Risk Reviewer are not told their
        // entry experience, with a proposal and a measurement.
        let at = Utc.with_ymd_and_hms(2026, 12, 30, 9, 0, 0).unwrap();
        let seed = testing::seed(&db, "ada", at).await;
        let mut agent: agent::ActiveModel = seed.agent.into();
        agent.entries_in_prompts = Set(false);
        agent.update(&db).await.unwrap();
        assert_eq!(testing::lines(&db, told).await, ["false"]);
        let stored = "SELECT format('%s trades, %s stances', \
                        (SELECT count(*) FROM trades), (SELECT count(*) FROM experience_scores))";
        let rows = ["1 trades, 1 stances"];
        assert_eq!(testing::lines(&db, stored).await, rows);

        // The protective order changes and the action records of the
        // migrations after it go too.
        migration::Migrator::down(&db, Some(4)).await.unwrap();
        let without = testing::tables(&db).await;
        assert_eq!(without.len(), before.len() - 4, "{without:?}");
        assert!(!without.iter().any(|table| table == proposals));
        assert!(!without.iter().any(|table| table == measurements));
        assert_eq!(
            testing::lines(&db, columns).await,
            ["experience_scores.rejected_would_have"]
        );
        assert!(testing::lines(&db, indexes).await.is_empty());
        assert!(!applied(&db).await.contains(&last));
        // The trades and the stances are as they were.
        assert_eq!(testing::lines(&db, stored).await, rows);
        let judged = "SELECT count(rejected_would_have)::text FROM experience_scores";
        assert_eq!(testing::lines(&db, judged).await, ["0"]);

        // Applied again, the tables are there and hold nothing, and the
        // agent is told its entry experience: what its user had switched off
        // is not known any more.
        migrate(&db).await.unwrap();
        assert_eq!(testing::tables(&db).await, before);
        assert_eq!(
            testing::lines(&db, columns).await,
            ["agents.entries_in_prompts"]
        );
        assert_eq!(testing::lines(&db, indexes).await.len(), 2);
        assert_eq!(applied(&db).await, all);
        assert_eq!(testing::lines(&db, told).await, ["true"]);
        let counted = "SELECT ((SELECT count(*) FROM entry_proposals) \
                         + (SELECT count(*) FROM trade_measurements))::text";
        assert_eq!(testing::lines(&db, counted).await, ["0"]);
        assert_eq!(testing::lines(&db, stored).await, rows);
    }

    /// The migration of issue #30 is taken back whole, with the two that
    /// came after it, and applied again. An agent that was there before it
    /// is told its stop-loss experience (SLX-010). The protective order
    /// changes go with their table. The proposals and the measurements
    /// stay, without what the migration added to them: nothing is filled in
    /// for the past.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_stop_loss_experience_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s.%s %s %s', table_name, column_name, udt_name, is_nullable) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() \
                         AND table_name IN ('agents', 'entry_proposals', 'trade_measurements') \
                         AND column_name IN ('stop_losses_in_prompts', 'volatility', \
                           'stop_loss_refused', 'after_exit', 'after_exit_ambiguous', \
                           'unmoved_first', 'unmoved_ambiguous', 'unmoved_result') \
                       ORDER BY 1";
        let added = [
            "agents.stop_losses_in_prompts bool NO",
            "entry_proposals.stop_loss_refused bool YES",
            "entry_proposals.volatility numeric YES",
            "trade_measurements.after_exit text YES",
            "trade_measurements.after_exit_ambiguous bool YES",
            "trade_measurements.unmoved_ambiguous bool YES",
            "trade_measurements.unmoved_first text YES",
            "trade_measurements.unmoved_result numeric YES",
        ];
        // DB-004: every foreign key of the new table has an index.
        let indexes = "SELECT indexname::text FROM pg_indexes \
                       WHERE schemaname = current_schema() \
                         AND tablename = 'protective_order_changes' \
                       ORDER BY 1";
        let indexed = [
            "idx_protective_order_changes_agent_id",
            "idx_protective_order_changes_decision_id",
            "idx_protective_order_changes_risk_reviewer_model_id",
            "idx_protective_order_changes_strategist_model_id",
            "idx_protective_order_changes_trade_id",
            "idx_protective_order_changes_user_id",
            "protective_order_changes_pkey",
        ];
        // The schema has no default: the service says what an agent is told.
        let defaults = "SELECT count(*)::text FROM information_schema.columns \
                        WHERE table_schema = current_schema() \
                          AND column_name = 'stop_losses_in_prompts' \
                          AND column_default IS NOT NULL";
        let told = "SELECT stop_losses_in_prompts::text FROM agents";
        let changes = "protective_order_changes";
        let before = testing::tables(&db).await;
        assert!(before.iter().any(|table| table == changes), "{before:?}");
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(testing::lines(&db, indexes).await, indexed);
        assert_eq!(testing::lines(&db, defaults).await, ["0"]);
        let all = applied(&db).await;
        let last = "m20261230_000022_stop_loss_experience".to_owned();
        assert_eq!(all.get(all.len() - 3), Some(&last));

        // An agent whose Strategist and Risk Reviewer are not told their
        // stop-loss experience, with a proposal, a measurement and a move
        // of its stop-loss.
        let at = Utc.with_ymd_and_hms(2026, 12, 30, 9, 0, 0).unwrap();
        let seed = testing::seed(&db, "ada", at).await;
        let mut agent: agent::ActiveModel = seed.agent.into();
        agent.stop_losses_in_prompts = Set(false);
        agent.update(&db).await.unwrap();
        assert_eq!(testing::lines(&db, told).await, ["false"]);
        let moved = "SELECT count(*)::text FROM protective_order_changes";
        assert_eq!(testing::lines(&db, moved).await, ["1"]);
        // What was there before the migration, of the same rows.
        let stored = "SELECT format('%s trades, proposal at %s for %s, measured %s by rule %s', \
                        (SELECT count(*) FROM trades), \
                        (SELECT decision_price FROM entry_proposals), \
                        (SELECT cause FROM entry_proposals), \
                        (SELECT adverse_excursion FROM trade_measurements), \
                        (SELECT rule_version FROM trade_measurements))";
        let rows = testing::lines(&db, stored).await;
        assert_eq!(rows.len(), 1);
        let recorded = "SELECT (count(e.volatility) + count(m.after_exit) \
                          + count(m.unmoved_result))::text \
                        FROM entry_proposals e, trade_measurements m";
        assert_eq!(testing::lines(&db, recorded).await, ["3"]);

        // The action records of the migration after the next go too.
        migration::Migrator::down(&db, Some(3)).await.unwrap();
        let without = testing::tables(&db).await;
        assert_eq!(without.len(), before.len() - 2, "{without:?}");
        assert!(!without.iter().any(|table| table == changes));
        assert!(testing::lines(&db, columns).await.is_empty());
        assert!(testing::lines(&db, indexes).await.is_empty());
        assert!(!applied(&db).await.contains(&last));
        // The proposals and the measurements are as they were.
        assert_eq!(testing::lines(&db, stored).await, rows);

        // Applied again, the table is there and holds nothing, and the
        // agent is told its stop-loss experience: what its user had switched
        // off is not known any more. Nothing is filled in for what was
        // recorded before.
        migrate(&db).await.unwrap();
        assert_eq!(testing::tables(&db).await, before);
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(testing::lines(&db, indexes).await, indexed);
        assert_eq!(testing::lines(&db, defaults).await, ["0"]);
        assert_eq!(applied(&db).await, all);
        assert_eq!(testing::lines(&db, told).await, ["true"]);
        assert_eq!(testing::lines(&db, moved).await, ["0"]);
        assert_eq!(testing::lines(&db, recorded).await, ["0"]);
        assert_eq!(testing::lines(&db, stored).await, rows);
    }

    /// The migration of issue #31 is taken back whole, with the one that
    /// came after it, and applied again.
    /// An agent that was there before it is told its take-profit experience
    /// (TPX-010). The measurements and the moves of the protective orders
    /// stay, without what the migration added to a measurement: nothing is
    /// filled in for the past (TPX-005).
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_take_profit_experience_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s.%s %s %s', table_name, column_name, udt_name, is_nullable) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() \
                         AND column_name IN ('take_profits_in_prompts', 'favorable_since_move') \
                       ORDER BY 1";
        let added = [
            "agents.take_profits_in_prompts bool NO",
            "trade_measurements.favorable_since_move numeric YES",
        ];
        // The schema has no default: the service says what an agent is told.
        let defaults = "SELECT count(*)::text FROM information_schema.columns \
                        WHERE table_schema = current_schema() \
                          AND column_name = 'take_profits_in_prompts' \
                          AND column_default IS NOT NULL";
        let told = "SELECT take_profits_in_prompts::text FROM agents";
        let before = testing::tables(&db).await;
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(testing::lines(&db, defaults).await, ["0"]);
        let all = applied(&db).await;
        let last = "m20261230_000023_take_profit_experience".to_owned();
        assert_eq!(all.get(all.len() - 2), Some(&last));

        // An agent whose Strategist and Risk Reviewer are not told their
        // take-profit experience, with a measurement of a position whose
        // take-profit was moved.
        let at = Utc.with_ymd_and_hms(2026, 12, 30, 9, 0, 0).unwrap();
        let seed = testing::seed(&db, "ada", at).await;
        let mut agent: agent::ActiveModel = seed.agent.into();
        agent.take_profits_in_prompts = Set(false);
        agent.update(&db).await.unwrap();
        assert_eq!(testing::lines(&db, told).await, ["false"]);
        let since_move = "SELECT count(favorable_since_move)::text FROM trade_measurements";
        assert_eq!(testing::lines(&db, since_move).await, ["1"]);
        // What was there before the migration, of the same rows.
        let stored = "SELECT format('%s trades, %s moves, measured %s and %s by rule %s, %s', \
                        (SELECT count(*) FROM trades), \
                        (SELECT count(*) FROM protective_order_changes), \
                        (SELECT favorable_excursion FROM trade_measurements), \
                        (SELECT unmoved_result FROM trade_measurements), \
                        (SELECT rule_version FROM trade_measurements), \
                        (SELECT stop_losses_in_prompts FROM agents))";
        let rows = testing::lines(&db, stored).await;
        assert_eq!(rows.len(), 1);

        // The action records of the migration after it go with it. No other
        // table does.
        migration::Migrator::down(&db, Some(2)).await.unwrap();
        let without = testing::tables(&db).await;
        assert_eq!(without.len(), before.len() - 1, "{without:?}");
        assert!(!without.iter().any(|table| table == "action_records"));
        assert!(testing::lines(&db, columns).await.is_empty());
        assert!(!applied(&db).await.contains(&last));
        // The measurements and the moves are as they were.
        assert_eq!(testing::lines(&db, stored).await, rows);

        // Applied again, the agent is told its take-profit experience: what
        // its user had switched off is not known any more. Nothing is
        // filled in for what was measured before.
        migrate(&db).await.unwrap();
        assert_eq!(testing::tables(&db).await, before);
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(testing::lines(&db, defaults).await, ["0"]);
        assert_eq!(applied(&db).await, all);
        assert_eq!(testing::lines(&db, told).await, ["true"]);
        assert_eq!(testing::lines(&db, since_move).await, ["0"]);
        assert_eq!(testing::lines(&db, stored).await, rows);
    }

    /// The migration of issue #33 is taken back whole, and applied again.
    /// An agent that was there before it is told its action experience
    /// (ACX-014). The action records go with their table, and nothing else
    /// changes: nothing is filled in for the past.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_action_experience_migration_is_reverted_and_applied_again() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let columns = "SELECT format('%s.%s %s %s', table_name, column_name, udt_name, is_nullable) \
                       FROM information_schema.columns \
                       WHERE table_schema = current_schema() \
                         AND column_name = 'actions_in_prompts'";
        let added = ["agents.actions_in_prompts bool NO"];
        // DB-004: every foreign key of the new table has an index, and a
        // cycle has one action record.
        let indexes = "SELECT indexname::text FROM pg_indexes \
                       WHERE schemaname = current_schema() AND tablename = 'action_records' \
                       ORDER BY 1";
        let indexed = [
            "action_records_pkey",
            "idx_action_records_agent_id",
            "idx_action_records_decision_id",
            "idx_action_records_market_analyst_model_id",
            "idx_action_records_risk_reviewer_model_id",
            "idx_action_records_sentiment_news_analyst_model_id",
            "idx_action_records_strategist_model_id",
            "idx_action_records_trade_id",
            "idx_action_records_unmeasured",
            "idx_action_records_unsettled",
            "idx_action_records_user_id",
        ];
        // The sweep finds what is due by two indexes of what is not done.
        let partial = "SELECT indexdef FROM pg_indexes \
                       WHERE schemaname = current_schema() AND indexname IN ( \
                           'idx_action_records_unsettled', 'idx_action_records_unmeasured', \
                           'idx_action_records_decision_id') \
                       ORDER BY indexname";
        // The schema has no default: the service says what an agent is told.
        let defaults = "SELECT count(*)::text FROM information_schema.columns \
                        WHERE table_schema = current_schema() \
                          AND column_name = 'actions_in_prompts' \
                          AND column_default IS NOT NULL";
        let told = "SELECT actions_in_prompts::text FROM agents";
        let records = "action_records";
        let before = testing::tables(&db).await;
        assert!(before.iter().any(|table| table == records), "{before:?}");
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(testing::lines(&db, indexes).await, indexed);
        let defined = testing::lines(&db, partial).await;
        assert_eq!(defined.len(), 3, "{defined:?}");
        assert!(
            defined[0].starts_with("CREATE UNIQUE INDEX idx_action_records_decision_id "),
            "{defined:?}"
        );
        assert!(
            defined[1].ends_with(
                "WHERE ((proposed_action IS NOT NULL) AND (no_proposal IS NULL) \
                 AND (measured_at IS NULL))"
            ),
            "{defined:?}"
        );
        assert!(
            defined[2].ends_with("WHERE (settled_at IS NULL)"),
            "{defined:?}"
        );
        assert_eq!(testing::lines(&db, defaults).await, ["0"]);
        let all = applied(&db).await;
        let last = "m20270102_000024_action_experience".to_owned();
        assert_eq!(all.last(), Some(&last));
        assert_eq!(last_migration(&db).await.unwrap(), Some(last.clone()));

        // An agent whose Strategist and Risk Reviewer are not told their
        // action experience, with an action record.
        let at = Utc.with_ymd_and_hms(2027, 1, 2, 9, 0, 0).unwrap();
        let seed = testing::seed(&db, "ada", at).await;
        let mut agent: agent::ActiveModel = seed.agent.into();
        agent.actions_in_prompts = Set(false);
        agent.update(&db).await.unwrap();
        assert_eq!(testing::lines(&db, told).await, ["false"]);
        let recorded = "SELECT count(*)::text FROM action_records";
        assert_eq!(testing::lines(&db, recorded).await, ["1"]);
        // What was there before the migration, of the same rows.
        let stored = "SELECT format('%s decisions, %s trades, %s stances, %s proposals, %s', \
                        (SELECT count(*) FROM decisions), (SELECT count(*) FROM trades), \
                        (SELECT count(*) FROM experience_scores), \
                        (SELECT count(*) FROM entry_proposals), \
                        (SELECT take_profits_in_prompts::text FROM agents))";
        let rows = ["1 decisions, 1 trades, 1 stances, 1 proposals, true"];
        assert_eq!(testing::lines(&db, stored).await, rows);

        migration::Migrator::down(&db, Some(1)).await.unwrap();
        let without = testing::tables(&db).await;
        assert_eq!(without.len(), before.len() - 1, "{without:?}");
        assert!(!without.iter().any(|table| table == records));
        assert!(testing::lines(&db, columns).await.is_empty());
        assert!(testing::lines(&db, indexes).await.is_empty());
        assert!(!applied(&db).await.contains(&last));
        // The decisions, the trades, the stances and the proposals are as
        // they were.
        assert_eq!(testing::lines(&db, stored).await, rows);

        // Applied again, the table is there and holds nothing, and the
        // agent is told its action experience: what its user had switched
        // off is not known any more.
        migrate(&db).await.unwrap();
        assert_eq!(testing::tables(&db).await, before);
        assert_eq!(testing::lines(&db, columns).await, added);
        assert_eq!(testing::lines(&db, indexes).await, indexed);
        assert_eq!(testing::lines(&db, defaults).await, ["0"]);
        assert_eq!(applied(&db).await, all);
        assert_eq!(testing::lines(&db, told).await, ["true"]);
        assert_eq!(testing::lines(&db, recorded).await, ["0"]);
        assert_eq!(testing::lines(&db, stored).await, rows);
    }

    /// DB-003: a migration that fails is reported and leaves nothing behind,
    /// so the next start can try again.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_failed_migration_is_reported_and_leaves_nothing_behind() {
        let _turn = testing::TURN.lock().await;
        let db = testing::empty_schema(testing::SCHEMA).await;

        let error = migrate_with::<BrokenMigrator>(&db)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with("database migration failed") && error.contains("deliberately broken"),
            "{error}"
        );

        // The migrations before it were applied. Its own table is gone, and
        // it is not recorded as applied.
        let tables = testing::tables(&db).await;
        assert!(tables.contains(&"users".to_owned()), "{tables:?}");
        assert!(!tables.contains(&"half_done".to_owned()), "{tables:?}");
        assert!(!applied(&db).await.contains(&Broken.name().to_owned()));

        migrate(&db).await.unwrap();
    }

    /// A database that a later build has migrated is not served by this one.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_database_of_a_later_build_is_refused() {
        let _turn = testing::TURN.lock().await;
        let db = testing::empty_schema(testing::SCHEMA).await;
        migrate_with::<LaterMigrator>(&db).await.unwrap();

        let error = migrate(&db).await.unwrap_err().to_string();
        assert!(
            error.starts_with("database migration failed") && error.contains(Later.name()),
            "{error}"
        );
    }

    /// DB-006: what SQL derives from a time is in UTC.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn sessions_work_in_utc() {
        let _turn = testing::TURN.lock().await;
        let db = database().await;
        assert_eq!(testing::lines(&db, "SHOW TimeZone").await, ["UTC"]);
    }

    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn instance_lock_admits_one_holder() {
        let _turn = testing::TURN.lock().await;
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
        let _turn = testing::TURN.lock().await;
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
