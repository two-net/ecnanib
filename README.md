# Ecnanib

AI cryptocurrency trading agents. The requirements are in [SRS.md](SRS.md).

Ecnanib is one application. The same binary serves the web interface, runs the
agents and schedules their decision cycles. Its only backing service is one
PostgreSQL database.

## Service model

Ecnanib is a hosted service. The operator runs this application, and users
reach it with a browser. There is no client, extension or app to install.

- **Free.** The service has no payment, plan or billing function. Users pay
  their AI providers and Binance themselves, through the keys they supply.
  The operator's `catalog_api_key` only lists models.
- **Individual accounts.** An account is one person. What a user owns
  belongs to their account, and nothing stands above an account: no tenant,
  organization or team.
- **Fair use.** `[limits]` sets how many agents an account may have, and how
  many of them may run at a time. The two values are the same for every
  account, Administrators included, and nothing raises them for one account.
  Set them by what the host can carry. The home page shows them.

## Run it

You need Rust 1.94.1 or later and a PostgreSQL database.

```sh
cp config.example.toml config.toml
chmod 600 config.toml                # it holds secrets
cargo run                            # or: cargo run -- /path/to/config.toml
```

Before the first start, fill in the three settings that the template leaves
blank:

| Setting | Value |
|---|---|
| `security.master_key` | The key that encrypts stored credentials. Generate it with `openssl rand -base64 32`. |
| `administrators.emails` | The email addresses of the Administrator accounts. |
| `server.outbound_ips` | The public IP addresses that the service's outbound requests come from. |

Only one instance runs against a database at a time. A second instance exits
at start-up.

The database starts empty. The service creates its schema at the first start
and upgrades it at later ones, so its database user must be allowed to create
tables.

## Configuration

`config.toml` is the one configuration file. It holds every setting, secrets
included, and is not in source control. There is no override file and no
secret vault.

- Every setting is required. The service checks the file at start-up and does
  not start on a missing or invalid setting. The message names the setting,
  never its value.
- The service does not start while an account other than the file's owner can
  access the file.
- A changed setting takes effect at the next start.
- The service reads no setting from environment variables, and no variable
  names an environment.

Some libraries apply an environment variable whatever the application tells
them. The service does not start while one of these is set: `PGHOSTADDR`,
`PGOPTIONS`, `PGSSLROOTCERT`, `PGSSLCERT`, `PGSSLKEY`, `SSL_CERT_FILE`,
`SSL_CERT_DIR` or `TOKIO_UNSTABLE_SHARDED_BLOCKING_QUEUE`.

## Logging

The service logs with `tracing`. `[logging]` in the configuration file sets
what is logged and where.

- **Levels.** `logging.level` is the lowest level of the service's own
  entries: `error`, `warn`, `info`, `debug` or `trace`. Libraries are logged
  from `info`, or from `level` if it is higher. `[logging.overrides]` gives one
  module path another level, such as `sqlx = "debug"`.
- **Outputs.** The console, and files in `logging.file.directory`. A new file
  starts each day or hour in UTC, named like `ecnanib.2026-12-22.log`, and
  only the newest `keep_files` are kept. Each output writes lines of text or
  JSON objects. The service creates the directory for its own account only.
- **Properties.** An entry holds its UTC time, level, module and message, then
  named properties. What an entry is about is in `user`, `agent`, `cycle`,
  `order`, `provider`, `model` and `correlation_id`. Every request gets a
  correlation identifier, which its response repeats in `x-correlation-id`.
- **Secrets.** Credentials, passwords, session tokens and the master key are
  masked as `***` before an entry reaches an output. A property is masked if
  its name ends in a word such as `password`, `token` or `key`. Every secret of
  the configuration file is masked wherever it appears. So are a bearer token,
  the user part of a URL, and the value of a `name=value` pair with such a
  name.
- **Prompts and provider outputs** are logged at `debug` only. At `debug` the
  files hold them in full, so protect the files like the database.

The same entry as text and as JSON:

```
2026-12-21T18:53:51.911592Z  WARN ecnanib::web: health check: database unreachable error="Connection Error: Disconnected" correlation_id=7e7fd993-c49c-4440-8187-fcc96bb1c686 method=GET path=/health
```

```json
{"time":"2026-12-21T18:53:51.911592Z","level":"WARN","target":"ecnanib::web","message":"health check: database unreachable","error":"Connection Error: Disconnected","correlation_id":"7e7fd993-c49c-4440-8187-fcc96bb1c686","method":"GET","path":"/health"}
```

In code, say what a piece of work is about once, on its span, and every entry
written inside carries it:

```rust
let cycle = tracing::info_span!("cycle", user, agent, cycle, correlation_id = %logging::correlation_id());
```

## Database

PostgreSQL is the only place the service keeps data.

- The schema is defined in Rust: the entities in `src/db/entity/` say what it
  is, and the migrations in `src/db/migration/` create it. Nothing else
  creates a table, an index or a key.
- At start-up the service applies the migrations that the database does not
  have yet, before it serves anything. If one fails, the service logs the
  failure and stops. The failed migration leaves nothing behind.
- Prices, quantities and money are exact decimals (`numeric`). Times are
  instants (`timestamptz`), and sessions work in UTC.
- Every table that belongs to a user has a `user_id`. Deleting a user deletes
  what they own.
- No table is partitioned. A job removes high-volume records once they are
  older than their period in `[retention]`: snapshots, provider outputs and AI
  calls. AI calls are first summarized by day in `ai_call_summaries`, so that
  lifetime cost stays complete.

To change the schema, change the entity, add a migration that makes the same
change, and list it in `src/db/migration.rs`. A migration that has been
released is never edited. A test compares what the migrations create with
what the entities define.

## Test it

```sh
cargo test                # no database and no external call
cargo test -- --ignored   # also the tests that need the database of config.toml
```

The database tests work in schemas of their own, `ecnanib_test` and
`ecnanib_test_entities`, which they drop and create again. They leave the
service's own schema alone, but no instance may be running on the database.

## Layout

| Path | Holds |
|---|---|
| `src/main.rs` | Start-up, shutdown and the shared `AppState` |
| `src/config.rs` | Settings from the configuration file |
| `src/logging.rs` | Log entries, their outputs and the masking of secrets |
| `src/db.rs` | Database connection, the single-instance lock and start-up migration |
| `src/db/entity.rs`, `src/db/entity/` | The data model: one entity for each table |
| `src/db/migration.rs`, `src/db/migration/` | The migrations that create and change the schema |
| `src/db/retention.rs` | The job that removes records past their retention period |
| `src/web.rs` | Web interface routes |
| `src/scheduler.rs` | The candle clock that starts decision cycles |
| `src/agents.rs` | Where agents run at each candle close |
| `src/exchange.rs`, `src/exchange/` | Exchange contract and the Binance adapter |
| `src/provider.rs`, `src/provider/` | AI provider contract and the Claude, Gemini, GPT and Grok adapters |
| `templates/`, `static/` | Pages and assets, compiled into the binary |

Agent logic uses the exchange and the providers only through the two contracts.
A provider's protocol and quirks stay inside its adapter.
