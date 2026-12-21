# Ecnanib

AI cryptocurrency trading agents. The requirements are in [SRS.md](SRS.md).

Ecnanib is one application. The same binary serves the web interface, runs the
agents and schedules their decision cycles. Its only backing service is one
PostgreSQL database.

## Run it

You need Rust 1.94.1 or later and a PostgreSQL database.

```sh
cp config.example.toml config.toml   # then fill it in
cargo run                            # or: cargo run -- /path/to/config.toml
```

`config.toml` is the one configuration file. It holds secrets and is not
in source control. The application reads no setting from environment variables.

Only one instance runs against a database at a time. A second instance exits
at start-up.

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
