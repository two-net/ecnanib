# Ecnanib

AI cryptocurrency trading agents. The requirements are in [SRS.md](SRS.md).

Ecnanib is one application. The same binary serves the web interface, runs the
agents and schedules their decision cycles. Its only backing service is one
PostgreSQL database.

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

## Test it

```sh
cargo test                # no database and no external call
cargo test -- --ignored   # also the tests that need the database of config.toml
```

## Layout

| Path | Holds |
|---|---|
| `src/main.rs` | Start-up, shutdown and the shared `AppState` |
| `src/config.rs` | Settings from the configuration file |
| `src/db.rs` | Database connection and the single-instance lock |
| `src/web.rs` | Web interface routes |
| `src/scheduler.rs` | The candle clock that starts decision cycles |
| `src/agents.rs` | Where agents run at each candle close |
| `src/exchange.rs`, `src/exchange/` | Exchange contract and the Binance adapter |
| `src/provider.rs`, `src/provider/` | AI provider contract and the Claude, Gemini, GPT and Grok adapters |
| `templates/`, `static/` | Pages and assets, compiled into the binary |

Agent logic uses the exchange and the providers only through the two contracts.
A provider's protocol and quirks stay inside its adapter.
