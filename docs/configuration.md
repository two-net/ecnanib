# Configuration

Ecnanib takes its settings the way any ASP.NET Core application does. They are in the configuration of the host, which `WebApplication.CreateBuilder` puts together from `appsettings.json`, the file of the environment, environment variables, and command-line arguments. The application adds no source and takes none out. It reads the settings from that configuration once, at startup, into typed settings, and it refuses to start when they are invalid (NFR-CFG-1 to -7).

The rules below are enforced by tests in `tests/Ecnanib.Tests/Settings` and `tests/Ecnanib.Tests/Architecture`.

## Where settings come from

The sources are the host's own, in the host's order. Each goes over those before it, key by key:

| | Source | |
|---|---|---|
| 1 | `appsettings.json` | Every key, with its default. |
| 2 | `appsettings.{Environment}.json` | The keys that differ in the environment that the application runs in, such as `appsettings.Development.json`. |
| 3 | `Ecnanib.settings.json`, then `Ecnanib.settings.{Environment}.json` | Read the same way. The host of .NET 10 looks for them by the name of the application. |
| 4 | User secrets | In the Development environment, once the project has an id for them: `dotnet user-secrets init`, then `dotnet user-secrets set "Email:Password" "..."`. |
| 5 | Environment variables | `Limits__MaxAgentsPerUser=5`, with `__` between the levels of a key. |
| 6 | Command-line arguments | `--Limits:MaxAgentsPerUser=5` |

The files are in the content root, and each of them may be missing. The environment is `Production`, unless `ASPNETCORE_ENVIRONMENT`, `DOTNET_ENVIRONMENT`, or `--environment` names another. The launch profile names `Development`.

How one source goes over another is the configuration's own way:

- **An object is laid over an object key by key.** So a file of an environment holds only what differs:

  ```json
  { "Logging": { "MinimumLevel": "Debug" }, "Limits": { "MaxAgentsPerUser": 50 } }
  ```

- **A list is laid over a list item by item.** `"Symbols": ["ETHUSDT"]` over `["BTCUSDT", "SOLUSDT"]` gives `["ETHUSDT", "SOLUSDT"]`: the first item is replaced and the second stays, and an empty list changes nothing. A list that is to be shorter is written in one source only. A variable names an item by its position, as in `Binance__Symbols__0=ETHUSDT`.
- **No object and no list is taken out.** A later source changes a value, and cannot remove what an earlier one has. An output of `Logging:Outputs` that `appsettings.json` names is on in every environment, and a master key that it lists stays listed.

The variables that the runtime platform defines for itself keep their default behavior (NFR-CFG-3): those with the `ASPNETCORE_` and `DOTNET_` prefixes, such as `ASPNETCORE_ENVIRONMENT`, `ASPNETCORE_URLS`, and `ASPNETCORE_FORWARDEDHEADERS_ENABLED` for a deployment behind a proxy (see [security.md](security.md)), and the host switches `--environment` and `--contentRoot`. The application defines no variable of its own: a setting in a variable has the name of its key.

The connection string is in `ConnectionStrings`, under the name of the database context, where a .NET application keeps it. So it also comes from where a hosting platform puts one: `ConnectionStrings__EcnanibDbContext`, or `CUSTOMCONNSTR_EcnanibDbContext`. Another connection string in that section is left alone.

The configuration holds the host's own keys as well, such as `Kestrel` and `AllowedHosts`. They work as in any ASP.NET Core application, and the application does not validate them. The `Logging` section is the application's, with keys of its own: `Logging:LogLevel`, which a new ASP.NET Core project has, is reported as unknown. See [logging.md](logging.md).

## The files

| File | In source control | Purpose |
|---|---|---|
| `src/Ecnanib/appsettings.json` | Yes | Every key, with the defaults from the specification and values for development on one machine: a local database, a local mail server, and a master key that protects nothing real. |
| `src/Ecnanib/appsettings.Development.json` | No. `.gitignore` names it. | A developer's own values for their machine: the keys that differ from the tracked file. |
| `src/Ecnanib/appsettings.{Environment}.json` of another environment | As any file of the project | The keys that differ in that environment. None is tracked yet. |

They are content of the project, as in any ASP.NET Core project: a build copies them beside the application, and `dotnet publish` puts them into the published application. **So a published application carries the development values of the tracked file**, the master key that is in source control among them, until its deployment gives its own.

### After cloning

The tracked file names a local database, which the application migrates when it starts, and a local mail server, which takes the email the application sends and delivers it nowhere. Start both with `docker compose up -d`. See [persistence.md](persistence.md) and [accounts.md](accounts.md).

The file also names `https://localhost:7109` as the address of the application, which is where the launch profile listens. Trust the development certificate once, with `dotnet dev-certs https --trust`. See [security.md](security.md).

What a developer wants otherwise on their own machine goes into `appsettings.Development.json`, or into user secrets when it is a secret.

### For a deployment

A deployment gives its own values in any source: its own `appsettings.json` in place of the published one, a file of its environment over it, environment variables, or several of them. Its secrets belong in a source that is not in source control, and that only the account that runs the application can read. The application does not check who can read a file.

```
openssl rand -base64 32
```

The command prints a master key for `Security:MasterKeys`. **Never deploy the tracked master key.** Master keys are laid over each other by their ids, so a key that a later source adds does not take the tracked one out: it stays listed, and a value that was encrypted with it would still be read. A deployment takes it out of the published `appsettings.json`, or replaces that file with its own.

Install the client tools of PostgreSQL 18 beside the application, and let the role of the connection string create a database, with `ALTER ROLE ... CREATEDB`: the application backs the database up with the tools, tests a restore in a database that it makes and drops, and creates its own database when the one that the connection string names does not exist. See [backups.md](backups.md) and "The database" in [persistence.md](persistence.md).

`Security:MasterKeys` may list several keys, and `Security:ActiveKeyId` names the one that encrypts. To change the master key, add a key, name it active, keep the earlier one listed, and start the application: it encrypts every stored secret again with the new key, and its log says when the earlier one can be taken out. See "Changing the master key" in [security.md](security.md).

The `Email` section has no key for encryption: the port and the sign-in decide it. A mail server that takes a sign-in must offer STARTTLS, or listen on port 465. See "Email" in [accounts.md](accounts.md).

`Application:PublicUrl` is the address users reach the application at, and it must be an `https` address. A request over plain HTTP is sent on to its port, and the links in emails start with it. `Security:SessionIdleMinutes`, from 1 to 43200, which is 30 days, is how long a session lasts without being used: 10080, a week, in the file in source control. See [security.md](security.md) and "Sessions" in [accounts.md](accounts.md).

`Application:ShutdownSeconds`, from 90 to 3600, is how long the application has to stop in once its process is told to: the cycles that run are stopped, and what they left is settled with the exchange, before the process ends (NFR-REL-5). The tracked file has 120. Whatever supervises the process must wait for longer before it kills it: Docker waits for 10 seconds unless it is told otherwise, and systemd for 90. Where a deployment sets the platform's own variable for this time, `DOTNET_SHUTDOWNTIMEOUTSECONDS`, the host waits for as long as that says (NFR-CFG-3). See "Stopping" in [reliability.md](reliability.md).

`Application:RestrictedCountries` lists the countries that the service is not offered in, each by its code: the two capital letters that ISO 3166-1 has for it, such as `GB`, and `XK` for Kosovo (NFR-LEG-3). A code that names no country is an error, as `UK` is, and a code in small letters: it would restrict nobody, and nothing would say so. The tracked file lists none. Which countries a deployment lists follows the review by counsel. While the list is empty, no visitor is asked where they live. See "Restrictions by country" in [legal.md](legal.md).

Each entry under `AiProviders` is one AI provider, named by its code. `BaseUrl` is the address of its API, and `TimeoutSeconds`, from 1 to 600, is how long a call to one of its models may take: the whole call, from the request to the end of the answer. It is the only limit on such a call. See [ai-providers.md](ai-providers.md).

`CatalogKey` is the service's own key for the provider, for syncing the model catalog and for nothing else. It may be left empty: the provider's catalog is then refreshed with the keys of users, whenever one is validated. `CatalogSync:IntervalHours`, from 1 to 8760, is the time between two syncs on the schedule. `CatalogSync:MissedSyncsBeforeUnavailable`, from 1 to 100, is how many syncs in a row may lack a model before the model is marked unavailable. See [catalog.md](catalog.md).

`Allow`, `Deny`, and `LiveSearch` are lists of patterns that say which of the provider's models can be selected for an agent, and which of them can search live. A model can be selected when a pattern of `Allow` names it and no pattern of `Deny` does, so an empty `Allow` allows no model of that provider. A pattern is the identifier of a model, in which `*` stands for any run of characters, such as `claude-*` or `*-preview`, and letter case is ignored. It holds no white space, and a list names no pattern twice. The tracked file allows the models that each provider names after itself, which is a start for development: a deployment lists the models it has tried. See "Which models can be selected" in [catalog.md](catalog.md).

A model that `LiveSearch` names is called with the live search of its provider when it is the model of a Sentiment Analyst, which may add charges of the provider to the key of the agent's user. So a pattern names only models that take that search together with a result schema: the call of one that does not fails. The tracked file names `grok-4*` for Grok and nothing for the other providers. With it, only the Grok 4 models search, and the report of a Sentiment Analyst on any other model is marked "no live data". A call that searches takes longer: a provider whose models search may need a longer `TimeoutSeconds`. See "Live search" in [ai-providers.md](ai-providers.md) and in [cycles.md](cycles.md).

`Prices` is a list of what the tokens of the provider's models cost, so that what the calls of a user cost can be estimated (FR-CAT-11). An entry is a pattern, `Model`, written as the patterns of `Allow` are, and two prices in US dollars for a million tokens, as the providers publish them: `InputPerMillionTokens` for the tokens of a prompt, and `OutputPerMillionTokens` for the tokens of an answer. A price is a number from 0 to 1000000, and 0 for a model that is not charged for.

```json
"Prices": [
  { "Model": "claude-opus-*", "InputPerMillionTokens": 15, "OutputPerMillionTokens": 75 },
  { "Model": "claude-*", "InputPerMillionTokens": 3, "OutputPerMillionTokens": 15 }
]
```

The price of a model is the first entry whose pattern names it, so a pattern that names fewer models goes before one that names more. In the example a model of Opus has the first price, and every other model of Claude the second. The other way round, `claude-*` would name every model, and the entry after it would never be reached. A list names no pattern twice. The tracked file names no price, and the numbers above are an example and no price list: a deployment writes what the models that it runs cost. A model that no entry names has no price, and what its calls cost is shown as unknown, never as nothing. See "Prices" in [catalog.md](catalog.md) and "AI usage" in [team.md](team.md).

Each of `Binance:Spot` and `Binance:Futures` has a `BaseUrl` under `Live` and under `Demo`: the address of Binance's API for that market, on the real exchange and in Binance's test environment. An address is the host alone, such as `https://api.binance.com`. The gateway adds the path of each call, with the `/api` or `/fapi` that it begins with, so an address that already ends in one of them is wrong: Binance's page on its demo mode writes the address of Spot that way. See [exchange.md](exchange.md).

Each of the four may also have a `FeedUrl`: the address of Binance's account event feed for that market, on the real exchange and in its test environment, which is a WebSocket that is reached over TLS, `wss` (FR-BIN-7): what is sent to it may hold a credential, so `ws` is taken for an address of this machine alone. On Spot it is the address of Binance's WebSocket API, with its path, such as `wss://ws-api.binance.com:443/ws-api/v3`. On Futures it is the address that the user data streams are under, such as `wss://fstream.binance.com/private`, to which the gateway adds the stream of an account. The key may be left out, or left empty: the accounts of users are not followed there then, and their agents are reconciled on the schedule alone. See "The account event feed" in [exchange.md](exchange.md).

Each of the four may have a `StreamUrl` as well: the address of Binance's public market streams for that market, on the real exchange and in its test environment, which the prices of a page, the order book, and the trades of a symbol are followed on (FR-NTF-2). It is a WebSocket that is reached over TLS, `wss`, as the address of a feed is, and `ws` is taken for an address of this machine alone. An address is the host, such as `wss://stream.binance.com:9443` on Spot and `wss://fstream.binance.com` on Futures. The gateway adds the streams that it reads, and on Futures the route that serves them, `/market` or `/public`, so an address that already ends in a route, in `/ws`, or in `/stream` is wrong. Nothing is sent there, and no credential. It is another address than `FeedUrl`, on both markets. The key may be left out, or left empty: the statistics that a page shows are then read with calls there, while the limit on requests has room, and the candle in progress, the order book, and the trades of a symbol are not available. See "Market streams" in [exchange.md](exchange.md).

`Binance:Symbols` lists the symbols that an agent may trade, each in capital letters and digits, such as `BTCUSDT`, and at least one. They are also the only symbols that market data is read for, but for the price of a symbol that prices a fee: see "Market data" in [exchange.md](exchange.md).

`Binance:FeeSymbols` lists the symbols that price a fee which Binance took in an asset of neither side of the symbol that was traded: `BNBUSDT` for a fee in BNB of a symbol that is priced in USDT, which an account that pays its fees with BNB is charged. Each is written as a symbol of `Binance:Symbols` is, and the list may be empty. The price that such a symbol last traded at on Spot is read, and nothing else of it: no agent trades a symbol for being listed here. A fee in an asset that the list names no symbol for has no value, and is in no profit and loss figure (FR-BIN-10). A deployment that lists symbols which are priced in another asset, such as USDC, lists the symbol that prices BNB in it as well. See "The value of a fee" in [orders.md](orders.md).

`Binance:LimitSharePercent`, from 2 to 100, is the part of Binance's limits on requests that the service allows itself. Binance counts them against the address that the calls come from, so the part is of what all users together may ask in a minute. The rest is left for whatever else calls Binance from the same address. It starts at 2 because the part must hold the heaviest call that the service makes, or that call would never pass: the read of funding on Futures weighs 30, and a hundredth of what Binance allows there in a minute is 24. See "The limiter" in [exchange.md](exchange.md).

`Binance:ClockCheckSeconds`, from 30 to 3600, is the time between two readings of Binance's clocks, which the clock of the service is held against. `Binance:ClockToleranceMilliseconds`, from 1 to 999, is how far the clock of the service may be from Binance's, ahead of it or behind it, before new entries pause. Binance refuses a signed call whose time is a second or more ahead of its own, so the tolerance is below that. See "The clock" in [exchange.md](exchange.md).

`Binance:OutageFailures`, from 1 to 1000, is how many calls in a row Binance may leave without an answer, on a market in an environment, before that is an outage there: new entries then pause until it answers again (NFR-REL-4). `Binance:OutageAlertSeconds`, from 0 to 3600, is how long an outage lasts before the users whose agents run there are told of it, so that a connection which broke for a moment is told to nobody. The tracked file has 5 and 60. See "A Binance outage" in [reliability.md](reliability.md).

`Binance:ReconcileMinutes`, 1 or more, is the time between reconciliations with the exchange, which the specification gives as 5 (FR-BIN-7). Three things go by it. It is the time between two runs of the job that reconciles the agents with the exchange: every agent that holds something is asked about, what the account of its user holds is held against its records, and the records are corrected. It is how often a stop-loss that rests on the exchange is asked about again by the job that settles the orders: one that was last asked about longer ago than this is asked about by the next run. And it is the time between two runs of the job that watches the positions of Futures, which checks the margin of every open position and reads its funding (FR-BIN-F4, FR-BIN-F5). See "Reconciling", "Settling", and "Watching the positions of Futures" in [orders.md](orders.md).

`Trading:Aggressive` is the one trading profile: the hard bounds that a user chooses each risk setting of an agent within, and the default that a new agent starts from. A list of three numbers is the minimum, the default, and the maximum, in that order. `MinRewardToRisk` and `LiquidationBuffer` are lists of two, the minimum and the default: a user raises either from its minimum. A percentage is above 0 and at most 100, and `LeverageCap` is from 1 to 125. The reward-to-risk ratio is above 0, the liquidation buffer is above 1, and neither is above 100. The file has no place for a second profile. See "The risk settings" in [agents.md](agents.md).

`Trading:StaleSeconds` is the stale limit of each timeframe, under its code: `15m`, `1H`, `4H`, and `1D`. It is how many seconds after the close of a candle a decision may still open a position, and each is 1 or more. A decision that completes later opens none, and can still close a position or tighten protection (FR-CYC-9). The tracked file has the limits of the specification: 120, 300, 600, and 900 (SRS Appendix B). A key for another code is unknown, and a code that is missing is reported. See "The stale limit" in [team.md](team.md).

`Trading:Cycles` says how many of the cycles that share a candle boundary run at once (FR-CYC-11). `MaxPerProvider` is the most cycles that use one AI provider at once, of all users together, and `MaxPerKey` the most that use the key of one user for one provider at once. Each is 1 or more. A cycle uses every provider that a role of its agent's team has, so with teams of four providers `MaxPerProvider` is also how many cycles run at once. A cycle that finds no place waits in the queue. The tracked file has 500 and 4: the cycles of 500 agents that share a close start at once, which is what has every one of them started within 30 seconds, as the load test confirmed (NFR-PRF-3). A deployment that sets `MaxPerProvider` lower has the cycles beyond it wait for a round. See "The queue" in [cycles.md](cycles.md), and "What was measured" in [performance.md](performance.md).

`Trading:DataPackage` says how many candles the data package of a cycle holds (FR-CYC-2). `Candles` is the most recent closed candles of the agent's own timeframe, and `ContextCandles` those of each higher timeframe that is its context. Each is from 1 to 498, which is what one read of the exchange gives. Fewer candles make a prompt shorter, and so a call of a model cheaper, and no indicator less exact: the indicators are computed from every candle that was read. Their periods are fixed, and are no settings. See "The data package" in [cycles.md](cycles.md).

`Trading:LiquidationWarningPercent`, a whole number from 1 to 99, says when a position of Futures approaches liquidation (FR-BIN-F5). It is a share, in percent, of the way from the price that the position was entered at to the price that Binance liquidates it at: the user of the position is told when no more than that is left between the mark price and the liquidation price. The tracked file has 20, a fifth of the way. With the bounds of `Trading:Aggressive` in the tracked file, a stop-loss is no further than about seven tenths of the way, so one that works closes the position before the warning: a lower least liquidation buffer or a higher greatest leverage brings the two closer, and this number is then to be lowered with them. See "The margin of a position" in [orders.md](orders.md).

`Trading:RoleReassignmentDays`, a whole number from 1 to 365, says how many days, each of 24 hours, pass at the least between two times that the service gives the roles of one agent other models by strength (FR-TEAM-10). It counts for an agent whose user turned the automatic reassignment on, and from the last time that the service gave a role of it another model. The tracked file has 7. See "Reassigning the roles automatically" in [agents.md](agents.md).

`Retention` says for how many days each kind of record is kept (NFR-DAT-5): `TranscriptDays` what a role answered in a cycle, `DecisionDays` the record of a cycle, `NotificationDays` a notification, and `AuditDays` an event of the audit trail. Each is a whole number from 1 to 36500, and a day is 24 hours. A job deletes what is older, every hour: when a number is made smaller, the first run after the restart deletes what is stored of the time between, and nothing brings it back. The tracked file has 90, 365, 90, and 730. `TranscriptDays` below 90 shortens what the page of the AI usage can add up, and what a role answered is not kept for longer than its cycle, whatever `TranscriptDays` says. See [retention.md](retention.md).

`Backup` says how the database is backed up (NFR-DAT-11). `Directory` is the folder of the backups: a path that is not a full one starts at the folder that the application runs from, as the path of the log file does, and the folder is made when it is not there. `IntervalHours`, a whole number from 1 to 24, is the time between two backups: the database is backed up daily, or more often, and no file asks for less. `KeepDays`, from 1 to 36500, is how many days, each of 24 hours, a backup is kept, and the latest backup stays however old it is. `RestoreTestDays`, from 1 to 365, is the time in days between two tests of a restore. `PgDump` and `PgRestore` name the client tools of PostgreSQL that take a backup and restore one: a name that is found on the path of the process, or a full path. The tracked file has `backups`, 24, 14, 7, `pg_dump`, and `pg_restore`. The tools are of the major version of the server or later, the role of the connection string may create a database, for the one that a restore is tested in, and the folder is to be copied elsewhere by the deployment: a backup holds what the database holds. See [backups.md](backups.md).

`Limits:SignIn`, `Limits:Registration`, and `Limits:PasswordReset` say how often each may be tried: `PerClient` times from one IP address and `PerAddress` times for one email address, each 1 or more, within `Minutes`, from 1 to 1440. Behind a proxy, set `ASPNETCORE_FORWARDEDHEADERS_ENABLED`, or all visitors count as one client. See "Limits on attempts" in [accounts.md](accounts.md).

`Breakers` says when the calls to the models are paused after failures in a row, and for how long (NFR-REL-4). `Breakers:AiProvider` is of the calls to one AI provider, of all users, and `Breakers:AiKey` of the calls with one key. In each, `Failures`, from 1 to 100, is how many calls in a row may fail before the calls are paused: for a provider the calls that it left without an answer or answered with a fault of its own, and for a key the calls that the provider refused. `PauseSeconds`, from 1 to 86400, is how long the first pause lasts, and `LongestPauseSeconds`, which is no less and at most 86400, how long a pause lasts at the most: a pause that follows another with no answer between them lasts twice as long as the one before it. `Breakers:AiKey:TripsBeforeAttention`, from 1 to 100, is how many pauses in a row of a key move the agent whose call began the last of them to Attention required. `Breakers:AiKey:ProviderWideKeys`, from 2 to 10000, is how many keys of one provider that are refused at the same time say that the trouble is no key's: no agent is moved then. The tracked file has 5, 60, and 3600 for a provider, and 3, 60, 3600, 3, and 3 for a key. See "The breakers of the AI providers" and "Calls that fail repeatedly" in [reliability.md](reliability.md).

`Availability` says what the availability of the service is held to, and what makes maintenance announced maintenance (NFR-REL-1, NFR-REL-6). `TargetPercent`, a number from 1 to 100, is the share of a month that the service is to be up for, in percent. `MaintenanceNoticeHours`, a whole number from 0 to 720, is how long before its start maintenance is announced for it to be announced in advance: what the service is down for during such maintenance is left out of its availability, and maintenance that is announced later is told of all the same, and counts. With 0, all that is announced before it starts is announced in advance. `LongestMaintenanceHours`, from 1 to 168, is how long maintenance that is announced lasts at the most. The tracked file has 99.5, 24, and 8. What is announced is no setting: an operator announces it while the application runs, and it is stored in the database (NFR-CFG-6). See "Availability" and "Announced maintenance" in [reliability.md](reliability.md).

## Validation at startup

The settings are read once, before anything else starts, from the configuration as all its sources make it. They are checked for required keys, forms, ranges, and key lengths. On any error the application writes every wrong key to standard error and exits with code 1:

```
Ecnanib cannot start.
The configuration is invalid:
  Security:MasterKeys:key-1: must be 32 random bytes in Base64, which is a 256-bit key
  Email:Port: must be a whole number from 1 to 65535
  Limits:MaxAgents: is not a known setting
```

A report names keys and rules. It never prints a value, secret or not, and it does not say which source a value is from.

- **Every key is required**, except `Email:User` and `Email:Password`, each provider's `CatalogKey`, and the two entries of `Logging:Outputs`. Lists may be empty unless a rule says otherwise. There are no defaults in code: the defaults are the values in the tracked file. Without `appsettings.json` the host still starts, as any does, and every section is then reported as required.
- **Unknown keys of a section are errors.** A misspelled key is reported instead of ignored, whichever source it is from. This also keeps user preferences, agent settings, and runtime flags such as the global halt out of the settings. They belong in the database (NFR-CFG-6). A key beside the sections is not the application's, and is not reported: the host's own keys are there, and one for every environment variable of the process.
- **Every value is text.** The configuration holds it so, whichever source it is from, and a variable can give nothing else. So `"Port": "2525"` is the number, as `"Port": 2525` is.
- **A placeholder is an error.** A value in the form `<...>` has not been filled in.
- **Empty is the same as nothing.** The configuration does not tell an object with nothing in it from `null`, nor a list with nothing in it from empty text. A required section that is `{}` is reported as required.
- As in any appsettings file, keys ignore letter case, and comments and trailing commas are allowed.
- A file that is not a JSON object, or that has a key twice, stops the application as well. The host reports that itself, with the name of the file.
- A change takes effect at the next start, except for log levels.

The rules for each key are next to its section in `src/Ecnanib/Platform/Settings`.

## Changes while the application runs

The host reads a file of its configuration again when the file is saved, as it does by default. `Logging:MinimumLevel` and `Logging:Overrides` then take effect within a few seconds, with no restart (NFR-CFG-7), whether they are in `appsettings.json` or in the file of the environment. The application logs the levels now in force. Every other key, the log outputs included, is read at the next start: the typed settings are those of the start.

Every setting is validated again when the configuration changes. If it is invalid, the levels stay as they were, and the application logs a warning that names the wrong keys and rules, never a value. The next valid save applies. A save that is not JSON is the host's to deal with: it holds nothing of that file until the file can be read again, and says nothing. The levels stay as they were then too. See [logging.md](logging.md).

## Using a setting

A component takes the section it needs as a constructor parameter:

```csharp
internal sealed class BinanceLimiter(BinanceSettings settings)
{
    private readonly int _percent = settings.LimitSharePercent;
}
```

Two architecture rules keep this the only way:

- Only `Platform` may use `Microsoft.Extensions.Configuration`.
- No code may read the process environment or the command line directly.

Secrets are of type `Secret`, which prints as `***`. Call `Reveal()` at the point of use.

## Adding a setting

1. Add it to the section's record in `src/Ecnanib/Platform/Settings` and read it in that record's `Read` method, with its rule.
2. Add it to `src/Ecnanib/appsettings.json` with its default, or a value for development if each deployment supplies its own.
3. Give it to each deployment that has its own `appsettings.json`, or that wants another value than the default.

`TrackedFileTests` fails when the tracked file and the records disagree.
