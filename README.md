# Ecnanib

AI cryptocurrency trading agents. What the product must do is in [SRS.md](SRS.md).
Every setting is documented in [config.example.toml](config.example.toml).

Ecnanib is one application. The same binary serves the web interface, runs the
agents and schedules their decision cycles. Its only backing service is one
PostgreSQL database. The operator runs it, and users reach it with a browser.
An [Android app](#android-app) shows a user their agents.

The service is free. A user brings their own Binance key and their own keys
for Claude, Gemini, GPT and Grok, and pays those services themselves. An
account is one person. `[limits]` caps how many agents an account may have
and how many may run, the same for every account, and how many the service
runs over all accounts. The home page shows the three numbers.

Ecnanib is independent: it is not affiliated with, and not endorsed by,
Binance or any AI provider: Anthropic (Claude), Google (Gemini), OpenAI (GPT)
and xAI (Grok).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/agent-dark.webp">
  <img src="docs/screenshots/agent-light.webp" alt="The page of an agent: the order book, the candle chart with the entry, stop-loss and take-profit of the open position, the steps of the last decision cycle, the order that it placed, and the position">
</picture>

The page of an agent. [More screens](#screens) are below. All of them show
demo data: paper agents on live Binance prices. The models, the decisions and
the results are made up.

## Run it

You need Rust 1.94.1 or later and a PostgreSQL server.

```sh
cp config.example.toml config.toml
chmod 600 config.toml
cargo run                            # or: cargo run -- /path/to/config.toml
```

Before the first start, fill in the six settings the template leaves blank:

| Setting | Value |
|---|---|
| `security.master_key` | Encrypts stored credentials. Generate it with `openssl rand -base64 32`. |
| `administrators.emails` | Email addresses that may hold the Administrator role. |
| `administrators.sign_up_code` | What those accounts present to take the role. Generate it with `openssl rand -base64 24`. |
| `server.outbound_ips` | The public addresses the service calls out from. Users restrict their Binance keys to them. |
| `legal.operator` | Who offers the service, as the terms of service and the privacy notice name them. |
| `legal.contact` | Where a user reaches the operator: an email address, or an `https` page. |

Leave `security.previous_master_key` empty until
[changing the master key](#changing-the-master-key). Leave
`legal.live_mode_open` at `false` until
[Live mode](#legal-and-disclosure) is opened. Until then, the agents of users
trade on paper.

Only one instance runs against a database. A second instance exits at start-up.

The service creates the database of `[database]` at start-up if the server
does not have it, through the `postgres` database. Its database user needs the
`CREATEDB` attribute for that. Without it, create an empty database yourself.
The service creates its schema at the first start and upgrades it at later
ones, so its database user must be allowed to create tables.

The service speaks plain HTTP, and only on a loopback address. Browsers reach
it through [a proxy on the same host](#the-proxy). To try it without TLS, use
Chrome or Firefox at `http://localhost:8080`: they treat `localhost` as a
secure origin, so the session cookie is kept. Safari does not keep it over
plain HTTP.

Stop the service with SIGINT or SIGTERM and let it finish. In production, run
it under [a supervisor](#supervisor).

The `Dockerfile` builds a release image. Mount `config.toml` at
`/etc/ecnanib/config.toml`, mode 600, owned by user 10001, and give the
container the network of its host or of the proxy.

## Configuration

`config.toml` holds every setting, secrets included, and is kept out of source
control.

- Every setting is required. At start-up a missing or invalid setting is
  named, and its value is not.
- The service refuses to start while an account other than the file's owner
  can access the file.
- A changed setting takes effect at the next start.
- Settings come from this file. The service refuses to start while one of
  these is set: `PGHOSTADDR`, `PGOPTIONS`, `PGSSLROOTCERT`, `PGSSLCERT`,
  `PGSSLKEY`, `SSL_CERT_FILE`, `SSL_CERT_DIR`,
  `TOKIO_UNSTABLE_SHARDED_BLOCKING_QUEUE`.

## How it works

A visitor signs up with an email address and a password and becomes a User.
The service sends no email. Sign-up shows a recovery code once. With the
address and the code, the user resets a forgotten password. Without the code,
the password cannot be reset. An account is an Administrator when its address
is in `administrators.emails` and it has presented
`administrators.sign_up_code`. An address taken off that list loses the role
at the next start.

A user stores keys on the API keys page. A key is checked with a request that
changes nothing, then stored under AES-256-GCM with `security.master_key`. A
Binance key must be allowed to trade and must not be allowed to withdraw.
The database holds no key in the clear. Whoever has the database and
`config.toml` has the keys.

An agent trades one pair on Spot or on USDⓈ-margined Futures, on a timeframe
of 15m, 1H, 4H or 1D. Four models decide together: a Market Analyst, a
Sentiment & News Analyst, a Strategist and a Risk Reviewer. At each candle
close the service takes a market snapshot, asks the four roles in turn, sizes
the position itself, and sends an order only when the Strategist proposes it,
the Risk Reviewer approves it and the Risk Guard passes it. A new agent
trades on paper. Switching it to Live takes a confirmation on its own page.

Loss limits and AI budgets pause or stop an agent. An open position keeps a
stop-loss and a take-profit resting at Binance, so its safety does not depend
on this process staying up. The service scores each model's stances and the
trades that followed. An Administrator publishes prompts, synchronizes the
model catalog, sets prices a provider does not tell, suspends accounts and
can halt the opening of new positions.

The service also records every proposal to open a position with what became
of it: the position that it opened, or the cause for which it opened none. It
measures how the price moved after each entry from Binance candles shorter
than the agent's own, which `[experience.measure_interval]` names for each
timeframe. An entry is measured once its position has closed and
`experience.follow_up_candles` candles of the agent's timeframe have passed. A
stop-out within `experience.early_stop_candles` candles of the entry counts as
early. What a proposal that opened no position would have come to is computed
with the fees and the slippage of Paper mode, and is labeled hypothetical
wherever it is shown. A proposal that the Risk Reviewer rejected is judged the
same way, by which of its take-profit and its stop-loss the price reached
first: rejections from before this was measured are not judged. A
`config.toml` from 0.5.5 or earlier has none of the three settings: add them
from the template, or the service names the setting and does not start.

Every stop-loss is on record from its proposal to the close of its position:
the price it was set at, each move of it with the decision that moved it, and
what closed the position. A stop-loss counts for the Strategist that proposed
it and the Risk Reviewer that approved it, and from a move on for the models
of the decision that moved it last. Once the follow-up window of a position
has passed, the service measures what the price did after a stop-loss or a
decision closed it, with the same candles and the same settings as an entry.
For a position whose stop-loss or take-profit was moved it also computes what
the levels that the position was opened with would have come to, with the
fees, the slippage and the funding of Paper mode: that is labeled
hypothetical wherever it is shown. A position that its user closed, that was
closed outside Ecnanib, or that the service closed because no stop-loss could
be placed is counted and left out of every rate. No position is closed at a
loss limit. Moves and these measurements are recorded from the release that
adds them on: nothing is filled in for older positions.

Every take-profit is on record the same way, and counts for the Strategist
that proposed it or moved it last and for the Risk Reviewer that approved
that proposal. The service reports how far from the entry it stood, in
percent and as the planned reward-to-risk ratio, how often it closed its
position, and what the closed positions came to beside what they planned. It
also reports how far the price went on after a take-profit closed a position,
how much of the furthest move in their favor the positions kept that ended in
profit, and what the price reached first after a decision closed a position
in profit. A position that closed without reaching its take-profit counts as
a near miss where the price had covered at least
`experience.near_miss_percent` of the way to it and the position then closed
further from it. For a take-profit that was moved, only what the price did
after its last move counts: that is measured from this release on, and an
older position whose take-profit was moved is left out of that one rate. A
`config.toml` from 0.6.0 or earlier has no `near_miss_percent`: add it from
the template, or the service names the setting and does not start.

Every decision cycle also records its action: what the agent held, what the
Strategist proposed, the Risk Reviewer's verdict, and whether the proposal
was carried out or the cause for which it was not. Once the evaluation
horizon of a decision has passed, the service classifies which way the price
went first by `experience.decisive_move_atr` times the volatility measure of
that decision, up, down or neither, and scores the proposed action by it,
whether it was carried out or not. To open or to hold a position is correct
if the price went its way, to close one if the price then went against it,
and to hold with no position if the price went no way that the agent could
have opened a position in. This judges the direction and the timing of an
action alone: its prices are judged by the entry, stop-loss and take-profit
experience. The Actions report tells it per model and per provider, with how
often a model held against its own stance, what a reduced or rejected
proposal would have come to, which is labeled hypothetical, and the same
decisions scored for never holding a position and for always being long or
short. A position that a proposal to close closed within
`experience.early_close_candles` candles of its entry counts as closed early.
A cycle whose Strategist returned no valid proposal is counted by its cause
and enters no rate. Actions are recorded from this release on: nothing is
filled in for older cycles. A `config.toml` from 0.8.6 or earlier has neither
setting: add them from the template, or the service names the setting and
does not start.

The model catalog of a provider is read with the key that an Administrator
stores for it on the API keys page: `config.toml` holds no key of a provider.
The catalog is synchronized at every start, every
`catalog.sync_interval_hours`, on demand on the Models page, and for one
provider as soon as an Administrator stores a key for it. A provider that no
Administrator holds a valid key for is not synchronized, so its models cannot
be chosen. A `config.toml` from 0.2.0 or earlier still has `catalog_api_key`
in each `[providers.*]` section: remove those lines, or the service names the
setting and does not start.

## Screens

| Dashboard | A decision, role by role |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dashboard-dark.webp"><img src="docs/screenshots/dashboard-light.webp" alt="The Dashboard: equity across agents, each agent with its position, result, equity line and AI cost, the AI cost by provider, and the latest decisions"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/decision-dark.webp"><img src="docs/screenshots/decision-light.webp" alt="A decision: the stance, the confidence and the reasoning of the Market Analyst, the Sentiment &amp; News Analyst, the Strategist and the Risk Reviewer"></picture> |

| Provider experience | Home page |
|---|---|
| <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/providers-dark.webp"><img src="docs/screenshots/providers-light.webp" alt="Provider experience: how often each model was correct in a role, how sure it was, and what a decision cost"></picture> | <picture><source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/home-dark.webp"><img src="docs/screenshots/home-light.webp" alt="The home page: the number of decisions made so far, prices on Binance Spot, the suggested roles, how to start, and what the service is and is not"></picture> |

## Android app

`android/` holds an app for Android 10 and later. A user enters the address
of the service, signs in with the account of the web interface, and sees the
Dashboard: what their agents are worth together, and each agent with its
state, its position, its result and its AI cost. Selecting an agent opens it:
its team at work on the latest cycle, and its position with the orders that
rest for it, its decisions, its closed trades, its AI cost or the experience
of its team, one at a time. The app reads what it shows again every 15
seconds, and changes nothing. Signing up, resetting a password, every action
on an agent and every other screen stay in the web interface, which the app
opens in the browser.

While an agent holds a position, the app shows the position and what the
closed trades made. What the open position makes depends on a current price,
and is told in the web interface, as are the chart and the order book.

The app reaches a service over HTTPS only, through [the proxy](#the-proxy)
as a browser does. It keeps the address of the service and the token of its
session, the token encrypted under a key of the Android Keystore. It keeps no
password and no key of Binance or of an AI provider, and nothing of it goes
into a backup of the device.

Build it with JDK 17 and the Android SDK with platform 36. Name the SDK in
`android/local.properties`, as `sdk.dir=/path/to/sdk`, or in `ANDROID_HOME`.

```sh
cd android
./gradlew assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

There is no release signing yet: `./gradlew assembleRelease` builds an
unsigned package.

To try the app against a service on your own machine, forward the port of
the service to the device and enter `http://localhost:8080` in the app. Plain
HTTP is accepted for `localhost` and `127.0.0.1` alone.

```sh
adb reverse tcp:8080 tcp:8080
```

The app asks the service in JSON, under `/app/v1`:

| Request | Answer |
|---|---|
| `GET /app/v1` | That the service is Ecnanib, and the version of the interface. It needs no session. |
| `POST /app/v1/session` | Signs in with `email` and `password`, and answers the token of a session. |
| `DELETE /app/v1/session` | Signs out. |
| `GET /app/v1/agents` | The Dashboard of the signed-in user. |
| `GET /app/v1/agents/{id}` | An agent of the signed-in user, with one of its records: `?records=` names `positions`, `decisions`, `trades`, `cost` or `experience`. Without a name it is the first. |

The token goes in the `Authorization` header, after `Bearer`. A cookie is no
session there. A sign-in counts toward the same limits and the same lockout
as one on the page, and is written to the same audit trail.

## The proxy

A reverse proxy on the same host terminates TLS. The service trusts it,
because only a program on that host can reach a loopback address. The proxy
passes the `Host` header on, appends the client address to `X-Forwarded-For`,
sets `X-Forwarded-Proto` to `https` or `http` as the request arrived, and
passes each answer on as it arrives. Prices of an open page are one long
answer: the service sends `X-Accel-Buffering: no` and writes something at
least every 15 seconds. Let the proxy speak HTTP/2 to browsers.

```nginx
location / {
    proxy_pass http://127.0.0.1:8080;
    proxy_set_header Host $http_host;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
}
```

A proxy or a content delivery network before the service may keep its static
files, and so may a browser: a page names them under an address that changes
with them, `/static/<stamp>/app.js`, and the service says that such a file
may be kept for a year. Nothing may keep a page. So a new release is drawn by
its own scripts and styles at once, whatever was kept of the one before.

`GET /health` needs no session. It answers 200 when the service runs and its
database answers.

## Supervisor

Stop the service with a signal. A kill skips the shutdown: a limit entry can
keep resting at Binance, and a position filled in that moment waits for its
stop-loss until the next start. On a clean stop the service cancels resting
limit entries, records orders that were already on their way, and writes
`stopped` as its last log line.

Give the supervisor 15 seconds more than `server.shutdown_grace_seconds`
before it kills the process. With the template's 30 seconds, that is 45.

```ini
[Unit]
Description=Ecnanib
After=network-online.target postgresql.service
Wants=network-online.target

[Service]
User=ecnanib
WorkingDirectory=/var/lib/ecnanib
ExecStart=/usr/local/bin/ecnanib /etc/ecnanib/config.toml
Restart=always
RestartSec=5
KillSignal=SIGTERM
TimeoutStopSec=45
LimitNOFILE=4096

[Install]
WantedBy=multi-user.target
```

For announced maintenance, halt new positions on the Risk page first, stop
the service, do the work, start it, then resume new positions. A stop without
that halt counts as time down. Service health shows how much of the month the
service was up.

## Changing the master key

1. Stop the service.
2. Move `security.master_key` to `security.previous_master_key` and put a new
   key in `security.master_key`.
3. Start the service. Before it serves anything, it re-encrypts every stored
   credential with the new key, all of them or none.
4. Empty `security.previous_master_key`.

If a credential opens with neither key, the service does not start and
changes nothing. A dump from before the change opens with the old key only.
Keep that key for as long as you keep the dump.

## Backup and restore

Back up two things, and keep them apart. Together they are every user's keys.

- The database, with `pg_dump`, while the service runs.
- `config.toml`, because a restored database does not open without
  `security.master_key`.

```sh
pg_dump --host=localhost --port=5432 --username=ecnanib --format=custom \
  --file="ecnanib-$(date -u +%Y%m%dT%H%M%SZ).dump" ecnanib
```

Use the host, port, user and database from `[database]`. Put the password in
`~/.pgpass`. Take a dump at least daily, and keep the dumps on another host.

After a schema change, after a change to the backup job, and every month,
restore the newest dump into a scratch database and drop it:

```sh
createdb --host=localhost --port=5432 --username=ecnanib ecnanib_restore_test
pg_restore --host=localhost --port=5432 --username=ecnanib \
  --dbname=ecnanib_restore_test --exit-on-error --single-transaction --no-owner \
  ecnanib-20261224T060000Z.dump
dropdb --host=localhost --port=5432 --username=ecnanib ecnanib_restore_test
```

Start no service on that copy. It would trade on the users' Binance accounts
beside the real one. The instance lock holds for one database.

To restore for real, stop the service, create an empty database of the name
in `[database]`, restore the newest dump into it, put `config.toml` back with
the master key the dump was made under, and start the service. The first pass
of order following lines the records up with Binance. Anything recorded after
the dump is gone.

## Performance

The template is built for 250 running agents on one instance
(`limits.running_agents`). A cycle is started within 5 seconds of its candle
close and ends within `decision.deadline_seconds`. Pages are answered within
a second for 95 in 100 of them. Service health shows late cycles, cycles the
deadline ended, and that page time.

The roles of a cycle answer one after the other within that deadline. A model
that reasons at length before it answers can use it up: the cycle then ends as
hold, and its calls are paid for all the same. `decision.effort` tells a model
how much effort to put into an answer, by the agent's timeframe. The template
tells the models of a 15m cycle to take low effort, and those of the longer
timeframes nothing: with medium effort, which some models take anyway when
they are told nothing, the four answers of some providers' models take up to
90 seconds. Only a model whose provider lists that it can be told is told:
today the models of Claude and of Grok that have the setting, and the models
of Gemini that think before they answer.

A deadline also has to hold a call that goes wrong. A call that runs into
`decision.call_timeout_seconds` is given up and made again, and the cycle then
takes that limit longer than it usually does. The template gives a call 60
seconds and a 15m cycle 180: with the slower models at low effort its four
answers take up to 60 seconds when it holds and up to 110 when it proposes and
reviews an order, and with one call given up after 60 seconds up to 170. When
cycles of a timeframe end by their deadline, lower its effort, or raise its
deadline to what its cycles take at most and the limit of a call on top.

A call that is given up was not always stuck. A model that is still reasoning
when the limit of a call comes is given up all the same: its call is recorded
as timed out, and asked again it takes as long, so the role often ends without
an answer and the cycle as failed, however much of the deadline is left. The
slower models take up to 45 seconds over a proposal at low effort, and longer
when they are told nothing. Keep the limit of a call above the slowest answer
of the models in use, or lower the effort of the timeframe. A `config.toml`
from 0.5.1 or earlier has no `[decision.effort]` section: add it from the
template, or the service names the setting and does not start. One from 0.8.4
or earlier gives a call 40 seconds and the 15m cycle 90 or 150: raise
`decision.call_timeout_seconds` to 60 and `decision.deadline_seconds.15m` to
180.

To carry more agents, raise `limits.running_agents` and
`database.max_connections` together. PostgreSQL must allow one more connection
than `max_connections`. At a candle close the per-agent work takes at most
half of the pool, so a page still finds a connection.

Give the service account an open-file limit of 4096 or more. With 250 agents,
calls in flight can hold about 500 connections of their own, beside Binance,
the database and the proxy.

Order following reads each open Live order every
`exchange.binance.follow_interval_seconds`. When service health shows a
market's request weight staying high, raise that interval. The stop-loss and
take-profit already rest at Binance.

## Legal and disclosure

`legal.live_mode_open` stays `false` until two things are done. While it is
false, only an Administrator switches an agent to Live or runs one there.
Closing it again pauses the running Live agents of users at the next start.
An open position stays under its protective orders.

1. Have counsel review, for every region the service will be offered in,
   whether automated trading offered to the public needs a license or may be
   offered at all, whether an agent's decisions count as advice or as managing
   assets, and what the terms, the privacy notice and the risk disclosure must
   say.
2. Read the terms of Binance and of each AI provider with counsel. The
   service stores a user's key and trades with it from the operator's
   addresses, decides trades with the models, stores and compares their
   answers, lists models with the keys of the Administrators, and names
   Binance and the providers on its pages.

The terms of service and the privacy notice, in `templates/terms.html` and
`templates/privacy.html`, are drafts written from what the software does.
They are not legal advice. They name `legal.operator` and `legal.contact`,
and they leave out governing law, jurisdiction, a minimum age and the rights
a privacy law gives a person. Counsel adds those. The service does not ask an
account to accept the terms again when the text changes.

When that review is done, set `legal.live_mode_open = true` and start the
service again.

## Logging

`[logging]` sets the level, the console and a daily or hourly file under
`logging.file.directory`. Credentials, passwords, session tokens and the
master key are masked before an entry is written. Full prompts and provider
outputs are logged at `debug` only; at that level the files need the same
care as the database. Each request gets a correlation id, repeated in the
`x-correlation-id` response header.

## Database

PostgreSQL is the only store. Entities in `src/db/entity/` define the schema,
and migrations in `src/db/migration/` create it. At start-up, before it serves
anything, the service creates the database if it does not exist and applies
pending migrations. A migration that has been released is never edited.

Prices and money are `numeric`. Times are `timestamptz`, in UTC. Deleting a
user deletes what they own. A job removes snapshots, provider outputs and AI
calls once they pass the periods in `[retention]`. AI calls are summarized by
day first, so a lifetime cost stays complete.

## Test it

```sh
cargo test                # no database and no external call
cargo test -- --ignored   # also the tests that need the database of config.toml
```

The database tests use their own schemas, `ecnanib_test` and
`ecnanib_test_entities`, and leave the service schema alone. One creates and
drops a database of its own, `ecnanib_test_created`, so the database user
needs the `CREATEDB` attribute. No instance may be running on that database
while they run.

`cargo test -- --ignored one_instance_carries` is the capacity test. It
starts 250 agents.

The Android app has tests of its own. They need no device and no service.

```sh
cd android && ./gradlew test lint
```

## Layout

| Path | Holds |
|---|---|
| `src/main.rs` | Start-up, background jobs, shutdown |
| `src/config.rs`, `src/logging.rs` | Settings, log outputs, masking of secrets |
| `src/db/` | Connections, entities, migrations, retention |
| `src/web/` | The pages, and in `api.rs` what the Android app asks |
| `src/accounts.rs`, `src/credentials.rs`, `src/catalog.rs` | Accounts, encrypted keys, the model catalog |
| `src/agents.rs`, `src/prompts.rs`, `src/decisions.rs` | Agents, prompts, decision cycles |
| `src/experience.rs`, `src/costs.rs`, `src/risk.rs`, `src/orders.rs` | Scores and trades, AI cost, the Risk Guard, orders |
| `src/exchange/`, `src/provider/`, `src/market.rs` | Binance, the four providers, the prices the pages show |
| `templates/`, `static/` | Pages, styles and scripts, compiled into the binary |
| `android/` | The Android app |

Agent logic reaches Binance and the providers through the contracts in
`src/exchange.rs` and `src/provider.rs`. A provider's protocol stays inside
its adapter.

## License

Ecnanib is under the [MIT License](LICENSE). The IBM Plex Sans fonts in
`static/fonts/` are under the SIL Open Font License, in
[static/fonts/OFL.txt](static/fonts/OFL.txt).
