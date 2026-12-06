# Ecnanib

Ecnanib is a web service for AI cryptocurrency trading agents on Binance. A user creates agents, and each agent is run by a team of four AI roles, filled by models from Claude, Gemini, GPT, and Grok.

![The screen of an agent: its state, the market of its pair, and the desk where its team decided](docs/screenshots/agent.png)

An agent:

- trades one symbol on Binance, on the Spot market or on USDⓈ-margined perpetual Futures;
- works on one timeframe: 15m, 1H, 4H, or 1D;
- has a Market Analyst, a Sentiment Analyst, a Strategist, and a Risk Manager, each with a provider and a model that its user chose;
- uses its user's own API keys, which are stored encrypted;
- starts in Demo, on Binance's test environment, and trades real funds only after its user switches it to Live.

The service is free, has no tenants and no plans, and never holds funds: they stay in the user's Binance account, and a key that can withdraw is refused.

> [!WARNING]
> **This is version 0.1, and it is not ready for the public.** An agent in Live places real orders with real money, under one aggressive risk profile, and can lose it. The legal work that comes before a public launch is not done: no counsel has reviewed the service, the Terms of Service and the Privacy Policy are drafts, and the name is not cleared. A deployment that the public can reach keeps `Application:RegistrationOpen` at `false` until it is. See [docs/legal.md](docs/legal.md).

Ecnanib is an independent service. It is not affiliated with, endorsed by, or sponsored by Binance or by the providers of Claude, Gemini, GPT, and Grok. Those names say which services it works with, and are trademarks of their owners.

## How an agent decides

A cycle is one run of the team. It starts when a candle of the agent's timeframe closes.

1. The service builds the data package: closed candles, indicators, the context of the higher timeframes, the current position, and the limits. Futures adds the mark price, the funding rate, and the open interest.
2. The Market Analyst and the Sentiment Analyst run in parallel, and each returns a structured report.
3. The Strategist takes both reports and the lessons of past trades, and returns a trade plan.
4. The Risk Manager approves the plan, reduces it, or vetoes it.
5. The Risk Guard, which is fixed rules and no model, checks the plan against the hard limits and computes the size of the order.
6. The entry and its protective orders are placed on Binance, or nothing is.
7. The cycle is recorded, and the open pages of the user follow it live. When a position closes, the track record of each model is updated and a lesson is written.

The record of a cycle shows what each role answered, how the Risk Guard checked the plan rule by rule, and the orders that followed:

![The record of a cycle: the answers of the four roles, the rules of the Risk Guard, and the orders](docs/screenshots/cycle.png)

What holds whatever a model answers:

- Every answer of a model is validated against a fixed schema, and one that does not fit is rejected.
- No model chooses a quantity or a leverage. The Risk Guard computes both, and neither a model nor a user can bypass it for a trade.
- There is one path from a model's answer to an order: the schema, then the Risk Guard, then the exchange.
- Any error, timeout, or outage results in no new entry. An open position stays protected by orders that rest on the exchange.
- The service has no operation that withdraws, deposits, or transfers funds.

The requirements are in [SRS.md](SRS.md). How each part is built is in [docs](docs).

## Screenshots

The screen of an agent, below its desk: the candles with the entry, the stop, and the target of its position, the order book, and the trades of the market.

![The candles of an agent's pair with its entry, stop, and target, beside the order book and the market trades](docs/screenshots/agent-market.png)

Its decisions, its position, its figures, and how much of its loss limits is used.

![The decisions of an agent, its open position, its figures, and its loss limits](docs/screenshots/agent-position.png)

The dashboard, which is of one mode: Demo results and Live results are never combined.

![The dashboard in Demo: equity, the result of the day, a card for each agent, recent decisions, and alerts](docs/screenshots/dashboard.png)

The light theme, and the width of a phone.

<p>
  <img src="docs/screenshots/agent-light.png" alt="The screen of an agent in the light theme" width="75%">
  <img src="docs/screenshots/agent-phone.png" alt="The screen of an agent at the width of a phone" width="23%">
</p>

The screenshots show the seeded data of the tests, and no real trade. To look at the same screens in your own browser, without a key of anyone:

```
ECNANIB_SERVE=/tmp/ecnanib-address dotnet test --solution Ecnanib.slnx --filter-class "*SeededWorldServes"
```

The address that the application listens at is written into that file. The application answers until the file is deleted, and for an hour at the most. Sign in as `ada@example.com`, or as the operator `olive@example.com`, with the password `correct horse battery staple`. The certificate is made for the run, so the browser warns of it. Docker must be running, as for every test.

## Run it on your machine

You need the [.NET 10 SDK](https://dotnet.microsoft.com/download) and Docker.

```
docker compose up -d
dotnet dev-certs https --trust
dotnet run --project src/Ecnanib
```

The first command starts PostgreSQL 18 and a mail server that delivers nothing. The second trusts the development certificate, and is needed once. The application creates its database, applies the migrations, and listens at <https://localhost:7109>.

Then:

1. Register. The email with the link that verifies your address is at <http://localhost:8025>.
2. Add your keys in the settings: one for each AI provider that a role of a team is to use, and a Binance Demo credential. The model catalog is filled from each provider's own list of models when a key of it is validated.
3. Create an agent and start it. It is in Demo. A test cycle runs the team once, at any time, and places no order.

To see the operator screens, list the verified address of your account in `src/Ecnanib/appsettings.Development.json`, which is not in source control, and start again:

```json
{ "Application": { "Operators": ["you@example.com"] } }
```

The daily backup of the database runs `pg_dump` and `pg_restore` of PostgreSQL 18. On macOS, `brew install libpq` and add its `bin` folder to the path. Without the tools the backup job fails and nothing else is affected. See [docs/backups.md](docs/backups.md).

## Tests

```
dotnet test --solution Ecnanib.slnx
```

Docker must be running: the tests start a PostgreSQL container of their own, and do not use the services of `compose.yaml`. A full run takes about 10 minutes on a fast machine. To run one class:

```
dotnet test --solution Ecnanib.slnx --filter-class "*DependencyRuleTests"
```

Two kinds of tests are skipped unless a run asks for them:

| Tests | How to run them | See |
|---|---|---|
| Every screen in a browser: axe, a walk with the keyboard, and the widths. About 10 minutes. | `ECNANIB_BROWSER=chromium`, with `ECNANIB_BROWSER_INSTALL=1` the first time, and `--filter-class "*AccessibilityBrowserTests"` | [docs/accessibility.md](docs/accessibility.md) |
| Calls to the AI providers themselves, with your key. They cost tokens. | `ECNANIB_LIVE_<PROVIDER>_KEY` and `ECNANIB_LIVE_<PROVIDER>_MODEL`, and `--filter-class "*LiveProviderTests"` | [docs/ai-providers.md](docs/ai-providers.md) |

The release workflow runs the tests in parts, with [`test-part.sh`](.github/scripts/test-part.sh): `bash .github/scripts/test-part.sh 2 4` runs the second part of four, after a build. The test classes are dealt out in the order of their names, so each class is in exactly one part.

The tests also hold the code to the rules of the documents: which component may use which, that every setting of the tracked file is known, that the model has a migration, and that no page breaks a rule of accessibility. A rule is changed where its test reads it, such as [`ComponentRules.cs`](tests/Ecnanib.Tests/Architecture/ComponentRules.cs).

### Changing the database

The schema is defined by the code, and migrations are generated from it:

```
dotnet tool restore
dotnet ef migrations add <Name> --project src/Ecnanib --output-dir Platform/Persistence/Migrations
```

See [docs/persistence.md](docs/persistence.md).

## Configuration

Ecnanib takes its settings the way any ASP.NET Core application does: `appsettings.json`, the file of the environment, user secrets in development, environment variables such as `Limits__MaxAgentsPerUser=5`, and command-line arguments. It defines no variable of its own.

[`src/Ecnanib/appsettings.json`](src/Ecnanib/appsettings.json) holds every key with its default, and values for development on one machine. The settings are read once, at startup. When a key is missing, unknown, or out of its range, the application names it and does not start.

Every key is explained in [docs/configuration.md](docs/configuration.md).

## Deployment

Ecnanib is one process and one PostgreSQL database. The process serves the UI and the API, and runs the scheduler and the background work. Version 1 targets one running instance.

The image holds the published application and the client tools of PostgreSQL 18, and nothing is built in it:

```
dotnet publish src/Ecnanib/Ecnanib.csproj --configuration Release --output publish
docker build -t ecnanib .
```

Pushing a version tag, such as `v0.1.0`, runs [the release workflow](.github/workflows/ci.yml): it builds, runs the tests, publishes, pushes the image to `ghcr.io/two-net/ecnanib`, and signs it with cosign. The tests run in four parts at once, each on a machine of its own. To verify a signature:

```
cosign verify ghcr.io/two-net/ecnanib:v0.1.0 \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  --certificate-identity-regexp '^https://github\.com/two-net/ecnanib/\.github/workflows/ci\.yml@refs/tags/v'
```

**The image carries the development values of the tracked `appsettings.json`, with a master key that is in source control.** A deployment gives its own:

| What | How |
|---|---|
| The master key | A new one from `openssl rand -base64 32`, under `Security:MasterKeys`, named by `Security:ActiveKeyId`. The tracked key is taken out only by putting the deployment's own file over `/app/appsettings.json`: a later source cannot remove it. |
| The database | `ConnectionStrings__EcnanibDbContext`: PostgreSQL 18, with a role that may create a database, over a direct connection or a pooler in session mode. |
| The address | `Application:PublicUrl`, which is an `https` address. |
| TLS | A proxy in front terminates it and passes requests on to port 8080, with `ASPNETCORE_FORWARDEDHEADERS_ENABLED=true`. Only the proxy may be able to reach that port. |
| Email | An SMTP server, under `Email`. |
| Volumes | Over `/app/logs` and `/app/backups`, which are lost with the container otherwise. A backup holds everything that the database holds, and nothing copies it elsewhere. |
| Stopping | A stop timeout longer than `Application:ShutdownSeconds`, which is 120. Docker waits for 10 seconds unless it is told otherwise. |
| Binance | `Binance:OutboundIps`: the fixed addresses that the service calls Binance from, which users allow on their keys. |
| Registration | `Application:RegistrationOpen` at `false` until the record of [docs/legal.md](docs/legal.md) is complete. |

`GET /api/health` answers `{"status":"ok"}` while the process serves requests.

See [docs/configuration.md](docs/configuration.md), [docs/security.md](docs/security.md), [docs/backups.md](docs/backups.md), and [docs/reliability.md](docs/reliability.md).

## Architecture

The application is one project, [`src/Ecnanib`](src/Ecnanib), on .NET 10: ASP.NET Core with Blazor pages that are rendered on the server, Entity Framework Core on PostgreSQL, and Serilog. Each component is a top-level folder.

| Folder | What it does |
|---|---|
| `WebUi` | The screens, the themes, the animation, and the live updates. |
| `Api` | The HTTP endpoints under `/api`. |
| `Accounts` | Registration, sign-in, two-factor authentication, preferences, and the audit trail. |
| `Credentials` | The keys of the users: storing them encrypted, and validating them. |
| `Catalog` | The models that the providers offer, synced from their own lists, and which of them can be selected. |
| `Agents` | The settings of an agent and its states. |
| `DecisionEngine` | Schedules the cycles, composes the prompts, runs the team, validates its answers, and keeps the orders and the positions. |
| `RiskGuard` | The limit checks and the sizing of a position, without a model. |
| `AiProviderGateway` | One adapter for each AI provider, behind a common interface. |
| `ExchangeGateway` | Binance: market data, orders, account events, and the limiter of its requests. |
| `Experience` | The track record of each provider and model, the strength scores, and the lessons. |
| `Notifications` | In-app and email messages. |
| `Platform` | Configuration, logging, persistence, backups, background work, and security. |
| `Shared` | Vocabulary that several components use. |

Dependencies between the components point one way, every call to an external system stays inside an adapter, and tests enforce both. See [docs/architecture.md](docs/architecture.md).

Beside the code:

| Path | What it is |
|---|---|
| [`SRS.md`](SRS.md) | The requirements. Their identifiers, such as FR-AGT-3, are what the documents and the code refer to. |
| [`docs`](docs) | How each part is built, and which tests hold it to that. |
| [`tests/Ecnanib.Tests`](tests/Ecnanib.Tests) | The tests, in one folder for each topic. |
| [`demo.html`](demo.html) | The reference design, which the look of the pages is taken from. |
| [`compose.yaml`](compose.yaml) | The database and the mail server for development. |
| [`Dockerfile`](Dockerfile) | The image of the published application. |
| [`.github`](.github) | The release workflow, and the daily scan of the dependencies for known vulnerabilities. |

## Documentation

Each document says what is built, the rules that its tests enforce, and under "Not built yet" what is still open.

| Topic | Documents |
|---|---|
| Start here | [SRS](SRS.md), [architecture](docs/architecture.md), [configuration](docs/configuration.md) |
| Trading | [agents](docs/agents.md), [team](docs/team.md), [cycles](docs/cycles.md), [prompts](docs/prompts.md), [Risk Guard](docs/risk-guard.md), [orders](docs/orders.md), [experience](docs/experience.md) |
| Providers and the exchange | [AI providers](docs/ai-providers.md), [model catalog](docs/catalog.md), [exchange](docs/exchange.md), [credentials](docs/credentials.md) |
| Accounts and data | [accounts](docs/accounts.md), [ownership](docs/ownership.md), [notifications](docs/notifications.md), [export](docs/export.md), [retention](docs/retention.md), [legal](docs/legal.md) |
| Operations | [persistence](docs/persistence.md), [backups](docs/backups.md), [background work](docs/background-work.md), [logging](docs/logging.md), [security](docs/security.md), [reliability](docs/reliability.md), [performance](docs/performance.md), [dependencies](docs/dependencies.md) |
| The UI | [layout](docs/layout.md), [dashboard](docs/dashboard.md), [agent screen](docs/agent-screen.md), [markets](docs/markets.md), [live updates](docs/live-updates.md), [themes](docs/themes.md), [motion](docs/motion.md), [accessibility](docs/accessibility.md), [texts](docs/texts.md), [times](docs/times.md) |
