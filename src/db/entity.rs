//! The data model (SRS section 7): one module for each table.
//!
//! These entities define the schema (DB-002). The migrations in
//! [`super::migration`] create it, and a test proves that the two agree.
//!
//! Conventions:
//!
//! - A table name is plural, so that none is a reserved word.
//! - A key is a `bigint` that the database generates.
//! - A price, quantity, money amount, percentage or ratio is a [`Decimal`],
//!   stored as an unconstrained `numeric`: exact, and never rounded (DB-006).
//! - A time is a [`DateTimeUtc`], stored as `timestamptz` (DB-006).
//! - An enumeration is stored as text, so a new value needs no schema change.
//! - Every table that belongs to a user has `user_id`, and its rows go when
//!   the user goes (DB-007, ACC-007).
//! - The application supplies every value: the schema has no defaults.
//!
//! [`Decimal`]: sea_orm::prelude::Decimal
//! [`DateTimeUtc`]: sea_orm::prelude::DateTimeUtc

pub mod action_record;
pub mod agent;
pub mod ai_call;
pub mod ai_call_summary;
pub mod ai_call_token;
pub mod audit_event;
pub mod catalog_sync;
pub mod credential;
pub mod decision;
pub mod entry_proposal;
pub mod experience_score;
pub mod halt;
pub mod lesson;
pub mod model_price;
pub mod notification;
pub mod order;
pub mod order_fill;
pub mod prompt_version;
pub mod protective_order_change;
pub mod provider_model;
pub mod provider_output;
pub mod role_assignment;
pub mod service_run;
pub mod session;
pub mod snapshot;
pub mod trade;
pub mod trade_measurement;
pub mod user;

use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Select};

/// A table whose rows belong to a user (DB-007).
///
/// What a request reads or changes in such a table, it finds through
/// [`Owned::OWNER`], so that it reaches the rows of its own user and no
/// others (ACC-004, SEC-003).
pub trait Owned: EntityTrait {
    /// The column that holds the owner's identifier.
    const OWNER: Self::Column;

    /// The rows that the user `id` owns.
    fn owned_by(id: i64) -> Select<Self> {
        Self::find().filter(Self::OWNER.eq(id))
    }
}

macro_rules! owned {
    ($($entity:ident),* $(,)?) => {
        $(impl Owned for $entity::Entity {
            const OWNER: Self::Column = $entity::Column::UserId;
        })*

        /// The tables that implement [`Owned`].
        #[cfg(test)]
        fn owned_tables() -> Vec<&'static str> {
            use sea_orm::EntityName;
            vec![$($entity::Entity.table_name()),*]
        }
    };
}

owned!(
    action_record,
    agent,
    ai_call,
    ai_call_summary,
    ai_call_token,
    credential,
    decision,
    entry_proposal,
    experience_score,
    lesson,
    notification,
    order,
    order_fill,
    protective_order_change,
    provider_output,
    role_assignment,
    session,
    snapshot,
    trade,
    trade_measurement,
);

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use chrono::{DateTime, Utc};
    use sea_orm::{
        DbBackend, EntityTrait, PaginatorTrait, Schema, sea_query::TableCreateStatement,
    };

    use super::*;
    use crate::db::testing::{self, lines};

    /// The table of every entity, as the entities define it.
    fn defined_tables() -> Vec<TableCreateStatement> {
        let schema = Schema::new(DbBackend::Postgres);
        macro_rules! tables {
            ($($entity:ident),*) => {
                vec![$(schema.create_table_from_entity($entity::Entity)),*]
            };
        }
        tables!(
            user,
            session,
            credential,
            provider_model,
            model_price,
            prompt_version,
            agent,
            role_assignment,
            decision,
            snapshot,
            provider_output,
            ai_call,
            ai_call_token,
            ai_call_summary,
            trade,
            order,
            order_fill,
            experience_score,
            entry_proposal,
            trade_measurement,
            protective_order_change,
            action_record,
            lesson,
            notification,
            audit_event,
            catalog_sync,
            halt,
            service_run
        )
    }

    fn name_of(table: &TableCreateStatement) -> String {
        let name = table.get_table_name().expect("a table has a name");
        name.sea_orm_table().to_string()
    }

    /// The tables that the foreign keys of `table` refer to.
    fn references(table: &TableCreateStatement) -> Vec<String> {
        let keys = table.get_foreign_key_create_stmts().iter();
        keys.map(|key| {
            let to = key.get_foreign_key().get_ref_table();
            to.expect("a key refers to a table")
                .sea_orm_table()
                .to_string()
        })
        .collect()
    }

    /// The tables that the foreign keys of `entity` refer to.
    fn refers_to<E: EntityTrait>(entity: E) -> Vec<String> {
        references(&Schema::new(DbBackend::Postgres).create_table_from_entity(entity))
    }

    /// SVC-003: the service is organized around individual accounts only. A
    /// user refers to no other table, so nothing stands above an account.
    #[test]
    fn an_account_belongs_to_nothing() {
        let none: [&str; 0] = [];
        assert_eq!(refers_to(user::Entity), none);
        // The check does see a key where there is one.
        assert_eq!(refers_to(agent::Entity), ["users"]);
    }

    /// ACC-005: nothing is shared between users. A row has at most one user,
    /// so no table can give one user a part in what another owns.
    #[test]
    fn no_table_relates_one_user_to_another() {
        let tables = defined_tables();
        assert_eq!(tables.len(), 28);
        for table in &tables {
            let users = references(table).iter().filter(|to| *to == "users").count();
            assert!(users <= 1, "{} refers to {users} users", name_of(table));
        }
    }

    /// ACC-005 and ACC-008: the data model holds nothing that stands above an
    /// account, and nothing to charge for.
    ///
    /// A team is not looked for by name: the product's own team is the four
    /// providers of an agent (TEAM-002). A team of users would relate one
    /// user to another, which the test above rules out.
    #[test]
    fn the_data_model_has_no_tenant_and_no_billing() {
        const ABSENT: [&str; 10] = [
            // ACC-005
            "tenant",
            "organization",
            "organisation",
            "workspace",
            // ACC-008
            "payment",
            "plan",
            "subscription",
            "trial",
            "billing",
            "invoice",
        ];
        for table in defined_tables() {
            let table_name = name_of(&table);
            let columns = table
                .get_columns()
                .iter()
                .map(|column| column.get_column_name());
            for name in columns.chain([table_name.clone()]) {
                for word in name.split('_') {
                    let word = word.trim_end_matches('s');
                    assert!(
                        !ABSENT.contains(&word),
                        "`{name}` of `{table_name}` names a {word}"
                    );
                }
            }
        }
    }

    /// ACC-004: every table with an owner is read through its owner.
    #[test]
    fn every_owned_table_has_an_owner_column() {
        let owned = owned_tables();
        assert_eq!(owned.len(), 20);
        for table in defined_tables() {
            let has_owner = table
                .get_columns()
                .iter()
                .any(|column| column.get_column_name() == "user_id");
            let name = name_of(&table);
            assert_eq!(has_owner, owned.contains(&name.as_str()), "{name}");
        }
    }

    // The tests below need the database of `config.toml`:
    // `cargo test -- --ignored`

    /// One line for each column: table, name, type, and whether it may be
    /// null, is generated by the database or has a default.
    const COLUMNS: &str = "
        SELECT format('%s.%s %s%s%s%s', table_name, column_name, udt_name,
                      CASE WHEN is_nullable = 'YES' THEN ' null' END,
                      CASE WHEN is_identity = 'YES' THEN ' generated' END,
                      ' default ' || column_default)
        FROM information_schema.columns
        WHERE table_schema = current_schema() AND table_name <> 'seaql_migrations'";

    /// One line for each primary key and unique key: table and columns.
    const UNIQUE_KEYS: &str = "
        SELECT format('%s (%s)%s', t.relname,
                      (SELECT string_agg(a.attname, ', ' ORDER BY k.position)
                       FROM unnest(i.indkey::int2[]) WITH ORDINALITY AS k (attnum, position)
                       JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum),
                      CASE WHEN i.indisprimary THEN ' primary' END)
        FROM pg_index i
        JOIN pg_class t ON t.oid = i.indrelid
        JOIN pg_namespace n ON n.oid = t.relnamespace
        WHERE i.indisunique AND n.nspname = current_schema()
          AND t.relname <> 'seaql_migrations'";

    /// One line for each foreign key: table, columns, the table referred to,
    /// and what a delete (`a` nothing, `c` cascade, `n` set null) and an
    /// update there do here.
    const FOREIGN_KEYS: &str = "
        SELECT format('%s (%s) -> %s, delete %s, update %s', t.relname,
                      (SELECT string_agg(a.attname, ', ' ORDER BY k.position)
                       FROM unnest(c.conkey) WITH ORDINALITY AS k (attnum, position)
                       JOIN pg_attribute a ON a.attrelid = t.oid AND a.attnum = k.attnum),
                      r.relname, c.confdeltype, c.confupdtype)
        FROM pg_constraint c
        JOIN pg_class t ON t.oid = c.conrelid
        JOIN pg_class r ON r.oid = c.confrelid
        JOIN pg_namespace n ON n.oid = c.connamespace
        WHERE c.contype = 'f' AND n.nspname = current_schema()";

    /// A time given with an offset. It is stored as the instant it is.
    fn at() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-22T10:30:00+09:00")
            .unwrap()
            .with_timezone(&Utc)
    }

    /// DB-002: the schema is defined by the entities, and the migrations
    /// create exactly that.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn migrations_create_what_the_entities_define() {
        let _turn = testing::TURN.lock().await;
        let migrated = testing::migrated_schema(testing::SCHEMA).await;
        let defined = testing::empty_schema(testing::OTHER_SCHEMA).await;
        Schema::new(DbBackend::Postgres)
            .builder()
            .register(user::Entity)
            .register(session::Entity)
            .register(credential::Entity)
            .register(provider_model::Entity)
            .register(model_price::Entity)
            .register(prompt_version::Entity)
            .register(agent::Entity)
            .register(role_assignment::Entity)
            .register(decision::Entity)
            .register(snapshot::Entity)
            .register(provider_output::Entity)
            .register(ai_call::Entity)
            .register(ai_call_token::Entity)
            .register(ai_call_summary::Entity)
            .register(trade::Entity)
            .register(order::Entity)
            .register(order_fill::Entity)
            .register(experience_score::Entity)
            .register(entry_proposal::Entity)
            .register(trade_measurement::Entity)
            .register(protective_order_change::Entity)
            .register(action_record::Entity)
            .register(lesson::Entity)
            .register(notification::Entity)
            .register(audit_event::Entity)
            .register(catalog_sync::Entity)
            .register(halt::Entity)
            .register(service_run::Entity)
            .apply(&defined)
            .await
            .unwrap();

        for (what, sql) in [
            ("columns", COLUMNS),
            ("unique keys", UNIQUE_KEYS),
            ("foreign keys", FOREIGN_KEYS),
        ] {
            let migrated: BTreeSet<String> = lines(&migrated, sql).await.into_iter().collect();
            let defined: BTreeSet<String> = lines(&defined, sql).await.into_iter().collect();
            assert!(!defined.is_empty(), "no {what} found");
            let only_defined: Vec<_> = defined.difference(&migrated).collect();
            let only_migrated: Vec<_> = migrated.difference(&defined).collect();
            assert!(
                only_defined.is_empty() && only_migrated.is_empty(),
                "the {what} differ\nonly in the entities: {only_defined:#?}\n\
                 only in the migrations: {only_migrated:#?}"
            );
        }
    }

    /// Section 7: every entity is stored and read back as it was. DB-006:
    /// decimals are exact and times are instants in UTC.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn a_row_of_every_table_is_read_back_as_stored() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let seed = testing::seed(&db, "ada", at()).await;

        macro_rules! assert_stored {
            ($($entity:ident),*) => {$(
                assert_eq!(
                    $entity::Entity::find().all(&db).await.unwrap(),
                    std::slice::from_ref(&seed.$entity),
                    stringify!($entity)
                );
            )*};
        }
        assert_stored!(
            user,
            session,
            credential,
            provider_model,
            model_price,
            prompt_version,
            agent,
            role_assignment,
            decision,
            snapshot,
            provider_output,
            ai_call,
            ai_call_token,
            ai_call_summary,
            trade,
            order,
            order_fill,
            experience_score,
            entry_proposal,
            trade_measurement,
            protective_order_change,
            action_record,
            lesson,
            notification,
            audit_event,
            catalog_sync,
            halt,
            service_run
        );

        // Twenty significant digits survive, and the database calculates
        // with them exactly.
        assert_eq!(seed.trade.entry_price.to_string(), "67123.123456789012345");
        assert_eq!(
            lines(&db, "SELECT (entry_price * quantity)::text FROM trades").await,
            ["1006.846851851835185175"]
        );
        assert_eq!(seed.trade.funding, testing::decimal("-0.0001"));

        // 10:30 at +09:00 is 01:30 UTC.
        assert_eq!(seed.user.created_at, at());
        assert_eq!(
            lines(&db, "SELECT created_at::text FROM users").await,
            ["2026-12-22 01:30:00+00"]
        );

        // Enumerations are stored as the text the rest of the service uses.
        assert_eq!(
            lines(
                &db,
                "SELECT concat_ws(' ', market_type, timeframe, mode, state) FROM agents"
            )
            .await,
            ["futures 15m paper draft"]
        );
        assert_eq!(
            lines(
                &db,
                "SELECT concat_ws(' ', role, provider, stance) FROM experience_scores"
            )
            .await,
            ["strategist gpt bullish"]
        );

        assert_eq!(seed.credential.ciphertext, [0, 159, 146, 150, 255]);
        assert_eq!(
            lines(&db, "SELECT content ->> 'price' FROM snapshots").await,
            ["67123.4"]
        );
    }

    /// DB-004, DB-006 and DB-007, checked on the schema itself.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn the_schema_keeps_its_rules() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let none: [&str; 0] = [];

        // DB-004: no table is partitioned.
        let partitioned = lines(
            &db,
            "SELECT c.relname::text FROM pg_class c
             JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = current_schema() AND (c.relkind = 'p' OR c.relispartition)",
        )
        .await;
        assert_eq!(partitioned, none);

        // DB-006: no column holds an inexact number or a time without its
        // zone.
        let inexact = lines(
            &db,
            "SELECT format('%s.%s %s', table_name, column_name, udt_name)
             FROM information_schema.columns
             WHERE table_schema = current_schema()
               AND udt_name IN ('float4', 'float8', 'money', 'timestamp', 'time', 'timetz')",
        )
        .await;
        assert_eq!(inexact, none);

        // DB-007: every table but these has a `user_id` that is never null
        // and whose rows go when the user goes.
        let without_owner = lines(
            &db,
            "SELECT t.table_name::text FROM information_schema.tables t
             WHERE t.table_schema = current_schema() AND NOT EXISTS (
                 SELECT FROM pg_constraint c
                 JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = c.conkey[1]
                 WHERE c.conrelid = quote_ident(t.table_name)::regclass
                   AND c.contype = 'f' AND cardinality(c.conkey) = 1
                   AND a.attname = 'user_id' AND a.attnotnull
                   AND c.confrelid = 'users'::regclass AND c.confdeltype = 'c')
             ORDER BY 1",
        )
        .await;
        assert_eq!(
            without_owner,
            [
                "audit_events",
                "catalog_syncs",
                "halts",
                "model_prices",
                "prompt_versions",
                "provider_models",
                "seaql_migrations",
                "service_runs",
                "users",
            ]
        );

        // Every foreign key starts an index, so that a delete on the other
        // side does not read the whole table.
        let unindexed = lines(
            &db,
            "SELECT format('%s.%s', c.conrelid::regclass, a.attname)
             FROM pg_constraint c
             JOIN pg_namespace n ON n.oid = c.connamespace
             JOIN pg_attribute a ON a.attrelid = c.conrelid AND a.attnum = c.conkey[1]
             WHERE c.contype = 'f' AND n.nspname = current_schema() AND NOT EXISTS (
                 SELECT FROM pg_index i
                 WHERE i.indrelid = c.conrelid AND i.indkey[0] = c.conkey[1])",
        )
        .await;
        assert_eq!(unindexed, none);
    }

    /// ACC-007, as far as the schema carries it: deleting a user removes
    /// what they own and nothing else.
    #[tokio::test]
    #[ignore = "needs a PostgreSQL database"]
    async fn deleting_a_user_removes_what_they_own() {
        let _turn = testing::TURN.lock().await;
        let db = testing::migrated_schema(testing::SCHEMA).await;
        let leaving = testing::seed(&db, "leaving", at()).await;
        let staying = testing::seed(&db, "staying", at()).await;

        user::Entity::delete_by_id(leaving.user.id)
            .exec(&db)
            .await
            .unwrap();

        let owned = lines(
            &db,
            "SELECT table_name::text FROM information_schema.columns
             WHERE table_schema = current_schema() AND column_name = 'user_id'",
        )
        .await;
        assert_eq!(owned.len(), 20, "{owned:?}");
        for table in owned {
            let owners = lines(
                &db,
                &format!(
                    "SELECT format('%s: %s', user_id, count(*)) FROM {table} GROUP BY user_id"
                ),
            )
            .await;
            assert_eq!(owners, [format!("{}: 1", staying.user.id)], "{table}");
        }
        assert_eq!(
            user::Entity::find().all(&db).await.unwrap(),
            std::slice::from_ref(&staying.user)
        );

        // The catalog stays, and so does the audit trail.
        assert_eq!(provider_model::Entity::find().count(&db).await.unwrap(), 2);
        assert_eq!(model_price::Entity::find().count(&db).await.unwrap(), 2);
        assert_eq!(catalog_sync::Entity::find().count(&db).await.unwrap(), 2);
        // So does a halt of new positions, without the Administrator who made it.
        assert_eq!(halt::Entity::find().count(&db).await.unwrap(), 2);
        let halt = halt::Entity::find_by_id(leaving.halt.id)
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(halt.actor_user_id, None);
        let prompt = prompt_version::Entity::find_by_id(leaving.prompt_version.id)
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(prompt.created_by, None);
        let event = audit_event::Entity::find_by_id(leaving.audit_event.id)
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        // SEC-009: with the number of its actor, which refers to no user
        // any more. An event without one is the service's own.
        assert_eq!(event.actor_user_id, Some(leaving.user.id));
        assert_eq!(event.action, "sign_in");
    }
}
