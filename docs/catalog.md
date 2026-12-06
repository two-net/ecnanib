# Model catalog

Ecnanib keeps a catalog of the models that Claude, Gemini, GPT, and Grok offer. It is filled only by syncing from each provider's own list of its models: no model is hard-coded, and none is seeded (FR-CAT-1). A sync runs on a schedule, as the application starts when the catalog is empty, and on demand (FR-CAT-2). It asks with the catalog key that the configuration file holds for the provider. Where the file holds none, the provider's catalog is refreshed whenever a user's key for it is validated (FR-CAT-3). Each model is stored once, with what its provider says about it and with when it was first and last seen (FR-CAT-4). A model that is absent from a set number of syncs in a row is marked unavailable, and is never deleted (FR-CAT-5). A sync that fails leaves the catalog as it was, and every sync is recorded (FR-CAT-7).

Only an eligible model can be selected for an agent: one that the configuration file allows, with patterns for each provider (FR-CAT-6). Whatever depends on a model is told when the model is marked unavailable, and nothing is put in its place (FR-CAT-8). And each time a provider took a user's key, the Catalog says which models the provider lists to that key, for Credentials to keep with the key (FR-CAT-9). A screen lists the catalog by provider (FR-CAT-10).

The code is in `src/Ecnanib/Catalog`, and the screen in `src/Ecnanib/WebUi/Pages/Catalog`. The providers' lists are read by the gateway, in `src/Ecnanib/AiProviderGateway/Adapters`. The rules below are enforced by tests in `tests/Ecnanib.Tests/Catalog`, `tests/Ecnanib.Tests/AiProviderGateway/AiModelListTests.cs`, and `tests/Ecnanib.Tests/BackgroundWork/BackgroundJobDueAtStartTests.cs`.

How a provider's list is read is in [ai-providers.md](ai-providers.md). How a job is scheduled is in [background-work.md](background-work.md). How a user's key is validated is in [credentials.md](credentials.md).

## The tables

| Table | A row is | What it holds |
|---|---|---|
| `ai_models` | A model of a provider. | The provider and the provider's identifier of the model. What the provider says about it: `display_name`, `context_tokens`, `output_tokens`, `released_at`, `deprecated_at`, `retires_at`. Its `status`, `Active` or `Unavailable`, with `missed_syncs`. And `first_seen_at` and `last_seen_at`. |
| `catalog_sync_runs` | One sync of one provider's catalog. | The provider, the `cause`, `started_at` and `finished_at`, the `result`, `Succeeded` or `Failed`, with the `failure` in one word, the counts `added`, `changed`, and `unavailable`, and the `batch_id` of the syncs that it was made with. |

- **A model is stored once for its provider and identifier.** A unique index holds that. The identifier is what a call to the model names it by: see "The call" in [ai-providers.md](ai-providers.md).
- **What a provider does not say is empty.** Empty is unknown. Nothing is guessed, and nothing is filled in from another model. Which provider says what is in "The list of models" in [ai-providers.md](ai-providers.md).
- **The rows belong to the service.** The catalog is the same for every user, so both tables are listed in `OwnershipRules.cs`: see [ownership.md](ownership.md). A row of a sync names no user and no key, also when a user's key was used.
- **No row of `ai_models` is ever deleted,** so what is recorded about a model later still points at it: the roles of a position, which the track record of the model is worked out from. See [experience.md](experience.md).
- **The providers that are synced together are one batch.** The rows of one run of the schedule, and of one sync on demand, carry the same `batch_id`, which the sync gives itself as it begins. A sync that the key of a user was used for is of one provider, and is a batch of its own. A row from before the migration `AddCatalogSyncBatch` has none, and is read as a batch of its own: see "The history of the syncs". The id says nothing but which syncs belong together: it names no user and no key.

## When the catalog is synced

| When | Which providers | With which key | Cause |
|---|---|---|---|
| On the schedule: every `CatalogSync:IntervalHours`, 24 in the tracked file. | Every provider that the file holds a `CatalogKey` for. | That key. | `Scheduled` |
| As the application starts, when the catalog is empty. | The same. | The same. | `Scheduled` |
| On demand: `ICatalogSync.SyncAsync`, and `ICatalogSync.StartAsync`, which does not wait for it. | The same. | The same. | `OnDemand` |
| When a provider took a user's key: `ICatalogSync.KeyValidatedAsync`. | That provider, when the file holds no `CatalogKey` for it. | The user's key. | `KeyValidated` |

- **The schedule is the job `catalog-sync`,** on `BackgroundJobSchedule.Every`. It is due one interval after the start of its previous run, and at once on a database that it has never run on. See [background-work.md](background-work.md).
- **An empty catalog does not wait for the interval.** The job implements `IDueAtStart`, and says that it is due when a provider that the service has a key for has no model in the catalog. So the application syncs as it starts after the first sync failed, and after a key was added to the file. The run is a run of the job like any other: it syncs every provider that the service has a key for, and the next one is due an interval after it. A start with a catalog that is filled for each of them asks no provider: a restart then costs nothing.
- **A sync on demand answers with the sync of each provider, as it was recorded.** It does not move the schedule. An operator asks for it: see "On demand". One that is started and not waited for answers with its batch instead: see "A sync that is started".
- **Each provider is synced on its own, and all at the same time.** One that is slow or fails neither delays nor fails another (FR-CAT-7).
- With no `CatalogKey` in the file at all, the job and a sync on demand ask nobody and write nothing. The catalog of a provider is then empty until a key of a user for it is next validated, which is within a day for a key that is stored.

### On demand

An Operator can trigger a catalog sync (FR-CAT-2, FR-OPS-4), in two places. The page `/operator/catalog-sync` has the catalog synced and waits for it. The catalog screen, `/catalog`, has a button "Sync now" for an operator, which starts a sync and does not wait: see "The catalog screen". What does it for the operator is `IOperatorCatalogSync` of Credentials in both: the Catalog may not use Accounts, which keeps the audit trail, and Credentials may use both. See "Syncing the catalog on demand" in [ownership.md](ownership.md).

- **It is recorded when it is asked for,** as `CatalogSyncRequested` in the audit trail, before a provider is asked (FR-OPS-5). The rows of the syncs say what came of it.
- **It counts as a sync of the schedule does.** A model that the list of its provider lacks is counted as missed, and one that was missed in `CatalogSync:MissedSyncsBeforeUnavailable` syncs in a row is marked unavailable: see "Unavailable models". The page of the operator says so before the button, and the catalog screen under its syncs.
- **It is not given up with the request.** The syncs run until they are over, or the application stops.
- **With no `CatalogKey` in the file there is nothing to sync on demand.** The page of the operator says so in place of the button, and the catalog screen in a notice when the button is pressed. Nothing is recorded.
- **It can be started without being waited for.** The button of the catalog screen does. `IOperatorCatalogSync.StartAsync` asks whether the user of its request is an operator, records the event in the same way, has the Catalog start the sync, and answers at once with the id of the batch. A request that starts nothing records nothing: one of a user who is no operator, one that finds no `CatalogKey`, and one that finds a sync under way, on demand or on the schedule. Two operators who ask at the same moment may both be recorded, and one sync is started for both.

### A sync that is started

`ICatalogSync.StartAsync` starts the sync of a sync on demand, and does not wait for it, for a page that shows how it goes:

```csharp
Task<Guid?> StartAsync(CancellationToken cancellationToken);
```

- **It answers with the id of the batch,** as soon as the batch has begun, and before a provider has answered. The rows of the syncs carry that id.
- **One is started at a time.** While this process syncs with the keys of the service, on demand or on the schedule, nothing is started, and the answer is nothing. That is decided under the lock that a batch begins under, so of two that ask at the same moment one starts a sync. It is nothing as well where the file holds a `CatalogKey` for no provider whose models the application can list.
- **Something awaits it, and the log says what ended it.** The sync runs apart from the request that asked for it, and nothing of that request is in what it logs. Each provider's sync is recorded and logged as any other. Where the sync as a whole is stopped, or ends with an error of the application, what awaits it says so: see "The log".
- **It ends with the application.** It is cancelled when the application begins to stop, and what syncs is not disposed of by the host before the sync has ended: nothing of a sync goes on in an application that has stopped. A provider that was not synced by then has no row of that batch, and its catalog is as it was. The token that is handed to `StartAsync` cancels the start alone, which reads the providers.
- **It is started by a request, and by no schedule.** It runs on the instance that served the request, and needs no lock of the background work: a second instance that syncs at the same time stores after the first, as two syncs of one provider always do. See "What a sync does".

### A sync that is under way

`ICatalogSync.UnderWay` says how the sync goes that this process runs now with the keys of the service:

```csharp
CatalogSyncProgress? UnderWay();

public sealed record CatalogSyncProgress(Guid BatchId, DateTimeOffset StartedAt, IReadOnlyList<ProviderSyncProgress> Providers);

public sealed record ProviderSyncProgress(AiProviderCode Provider, ProviderSyncState State);

public enum ProviderSyncState { Waiting, Syncing, Succeeded, Failed, NotSynced }
```

| State | A provider is in it |
|---|---|
| `Waiting` | From when the batch begins until its own sync begins. The providers are synced at the same time, so this is a moment. |
| `Syncing` | While it is asked for its list, and while the list is stored. |
| `Succeeded` | Once its sync is over, and the catalog holds what the list said. |
| `Failed` | Once its sync is over, and failed: its catalog is as it was (FR-CAT-7). The row of the sync says why. |
| `NotSynced` | For the whole batch: the file holds no `CatalogKey` for it, so its catalog is refreshed when the key of a user is validated. |

- **Every provider is in it, by its code,** also one that the batch does not sync.
- **It is of a sync on demand and of one on the schedule alike,** whether something waits for it or not. A sync that the key of a user is used for is not in it: it is of one provider, and is over with the check of the key.
- **It is kept in memory, and asks nothing.** It is updated as the sync of each provider begins and ends, and what was read is a copy that no later change reaches. It is nothing once every provider of the batch has ended, and the rows of the syncs then say how each ended. A sync that another instance runs is not said here.
- Where two run at once, as a sync that something waits for can run beside the one of the schedule, it is the one that began first.

### The history of the syncs

`ICatalogSync.HistoryAsync` reads the latest syncs by batch:

```csharp
Task<IReadOnlyList<CatalogSyncBatch>> HistoryAsync(int count, CancellationToken cancellationToken);

public sealed record CatalogSyncBatch(Guid Id, CatalogSyncCause Cause, DateTimeOffset StartedAt, IReadOnlyList<CatalogSyncRun> Runs);
```

- **The newest batches, the one that started last first,** as many as are asked for, each with the sync of every provider that it synced, by the provider's code. A batch started when the first of its syncs did.
- **A sync from before the syncs said their batch is a batch of its own,** under the id of its row.
- **A batch that is under way has the syncs that are over by now.** A sync is recorded when it ends, so a provider that is still being synced has no row yet, and a batch is not in the history before the first of its syncs is over.
- **It reads the syncs that are recorded, and asks no provider.** The newest rows of each provider are read by the index of its syncs, and the other rows of those batches by the index of `batch_id`: no other row of the table is read.

### The status of the syncs

An operator status screen shows the last catalog sync per provider (FR-OPS-2). `ICatalogSync.StatusAsync` says it:

```csharp
Task<IReadOnlyList<ProviderSyncStatus>> StatusAsync(CancellationToken cancellationToken);

public sealed record ProviderSyncStatus(
    AiProviderCode Provider, string ProviderName, bool HasCatalogKey, CatalogSyncRun? Latest, CatalogSyncRun? LatestSucceeded);
```

- **Every provider is in it, by its code,** also one that was never synced.
- **The latest sync, however it ended, and the latest one that succeeded,** which is what the catalog of the provider holds. Each is the newest row of the provider's syncs, which their index finds.
- **`HasCatalogKey` says that there is a key, and nothing of the key.** It is what tells a provider that is synced on the schedule and on demand from one that is synced when the key of a user is checked. It is on this interface because only the Catalog reads the key that the service holds for a provider: `NoSharedKeyTests`.
- **It reads the syncs that are recorded, and asks no provider.** A row of a sync names no user and no key, so neither does this.
- The screen of the catalog, which every user reads, says when a provider was last synced, and that a later sync failed. Why a sync failed is said in its table of the latest syncs to an operator alone, as the operator status screen says it: in the word that the sync was recorded with, and never in the words of a provider or of an error. Every other user reads there that the sync failed and that the existing catalog was kept.

## The key

| Rule | Detail |
|---|---|
| **The service's key is `AiProviders:<Provider>:CatalogKey`.** | Only the Catalog reads it, for each sync, and hands it to the gateway for the one list. `NoSharedKeyTests` fails when anything else reads it. See [configuration.md](configuration.md). |
| **Without one, the catalog is refreshed with the keys of users** (FR-CAT-3). | Credentials tells the Catalog each time a provider took a user's key: when the key is saved, when it is checked daily, and when its user has it checked. The Catalog then asks the provider for its models with that key. Every such check refreshes: none is skipped because another was a moment ago. |
| **With one, no user's key syncs that provider.** | The Catalog decides, and not Credentials, which may not read the file's key. The user's key is still asked for the provider's list, which says what that key can use: see "What a key can use". Nothing of that list is stored in the catalog, and no sync is recorded for it. |
| **A user's key is kept nowhere.** | It is handed to the gateway for the one list. It is not stored, it is in no log event, and no row of the catalog names the user or the key. |
| **What the list gives says nothing about the key.** | The key is stored, and valid, before the Catalog is told. A provider that gives no list, and a catalog that cannot be written, are recorded and logged by the Catalog. `KeyValidatedAsync` fails only when its caller cancels. |
| A list that is asked with a user's key may take 15 seconds. | That is what the check of a key may take: a user waits for both with one form, and for the moment that storing the list takes. A list that is asked with the service's key may take 45 seconds. |
| A provider whose list ran out of that time is left alone for a minute. | The daily check takes the keys of many users one after the other. A provider that does not answer is waited for once in that minute, and not once for every key. This is kept in memory, and holds whichever key the catalog of the provider is synced with. |
| **A list that failed at once keeps no other key from listing.** | A provider that refuses a key the list, or lists no model to it, may do so for that key alone. The keys are checked in the same order every day, so a pause after such a key would keep the same keys after it from ever listing theirs. |

### What a key can use

`KeyValidatedAsync` answers with the identifiers of the models that the provider listed to the key, as the provider writes them and in its order (FR-CAT-9). A key may be listed fewer models than another: Grok lists the models that the key may use, and GPT those of the key's project.

| Rule | Detail |
|---|---|
| **The Catalog is not told whose key it is, and keeps the answer nowhere.** | Credentials keeps it with the key: see "The models a key can use" in [credentials.md](credentials.md). |
| **No list is no answer.** | A provider that gave no list, a list that failed, and a provider that is left alone for its minute all answer with nothing: it is not known what the key can use. A list is never empty, so no answer is ever "none". |
| **The answer is what the provider listed, whatever the catalog holds.** | With a `CatalogKey`, a model that the user's key is listed and the service's key is not is in the answer, and not in the catalog. Without one, a list that could not be stored was listed to the key all the same, and is answered. |
| A list that is asked only for this, with a `CatalogKey` in the file, is not a sync. | Nothing is written. A provider that gives no list is a `Warning` in the log, and an error of the application an `Error`: see "The log". |

## What a sync does

1. It notes the time, and asks the gateway for the provider's list, with no transaction open.
2. Without a list, it records a failed sync, and nothing else is written.
3. With a list, it stores the list and the sync in one transaction. The transaction begins by locking the provider's row of `ai_providers`, so two syncs of one provider store one after the other.

| A model that | Becomes |
|---|---|
| The list names, and the catalog does not hold. | A new row: `Active`, first seen and last seen at the start of the sync. It is counted as added. |
| The list names, and the catalog holds. | Seen at the start of the sync, with no missed sync, and `Active`. It is counted as changed when the provider says something else about it than the row holds, and when it was `Unavailable`. |
| The catalog holds, and the list does not name. | Missed once more. It is marked `Unavailable` by the rule below, and is then counted as unavailable. |

A sync that finds the catalog as the list has it counts nothing.

## Unavailable models

A model is marked `Unavailable` when as many syncs in a row lacked it as `CatalogSync:MissedSyncsBeforeUnavailable` says, which is 2 in the tracked file (FR-CAT-5). A sync that failed is none of them.

| Synced with | A model is marked when | Why |
|---|---|---|
| The service's key | That many syncs in a row lacked it. | Every list is the view of the same key, so a model that it lacks that often is gone. On the schedule that is two days with the tracked file. Syncs on demand count like any other, so two of them confirm that a model was retired. |
| The keys of users | That many syncs in a row lacked it, **and no sync has listed it for that many days and half a day**: 60 hours with the tracked file. | See below. |

With the keys of users, a provider is synced as often as keys are validated, and a key may list fewer models than another: Grok lists the models that the key may use, and GPT those of the key's project. The number of syncs then says nothing: two checks of a key that sees less would take a model away from every user.

What counts instead is how often a key that does see the model could have listed it. Every stored key is checked daily, an hour later each day (FR-KEY-3). So the days that no key has listed a model stand for the syncs that it missed:

- A model that one user's key alone lists is seen once a day. It stays through a check of that key that gave no list, as a model stays through one sync that lacks it on the schedule.
- It is marked when that key has not listed it at two checks in a row, which is after 50 hours, and before its third, at 75.
- The time does not come from `CatalogSync:IntervalHours`: the keys are checked daily whatever the interval of the schedule is.

| Rule | Detail |
|---|---|
| **The row stays** (FR-CAT-5). | It keeps what was known about the model, and when it was last seen. |
| **A model that reappears is `Active` again.** | The same row, counted as changed. |

The log has an event for each model that is marked. Whatever depends on the model is told in the same transaction: see "What depends on a model".

## Which models can be selected

Only an eligible model can be selected for an agent (FR-CAT-6). Which models are eligible is set in the configuration file, because the providers do not report what their models can do in one way: a provider's list holds the models that write no text beside those that do, and only some say whether a model returns a structured result.

| Key | What it says |
|---|---|
| `AiProviders:<Provider>:Allow` | Patterns of the models that may be selected. |
| `AiProviders:<Provider>:Deny` | Patterns of the models that may not, whatever `Allow` says. |
| `AiProviders:<Provider>:LiveSearch` | Patterns of the models that can search live, which a selector shows, and which the call of a Sentiment Analyst goes by (FR-CYC-3). |

- **A model is eligible when an `Allow` pattern of its provider names it, and no `Deny` pattern does.** A provider with no `Allow` pattern has no eligible model: a model is selected because someone allowed it, and never because nobody thought of it. The tracked file allows the models that each provider names after itself, such as `claude-*`. A deployment lists what it has tried.
- **A pattern is the identifier of a model, in which `*` stands for any run of characters,** an empty one included. Nothing else in it is special, and letter case is ignored. `gpt-5*` names `gpt-5` and `gpt-5.5-mini`, and `*-preview` every identifier that ends so.
- **To allow a model is to say that it can do the work of a role.** Every role returns a structured result (FR-TEAM-6), so a model that cannot return one is not allowed. There is no list for that capability beside `Allow`: it would say the same again.
- **`LiveSearch` says something of a model, and allows none.** A model that cannot search live is selected like any other: its role runs without live data.
- **A `LiveSearch` pattern names models that take the search of their provider together with a result schema.** A Sentiment Analyst whose model the file names is called with that search: see "Live search" in [ai-providers.md](ai-providers.md). A provider refuses the call of a model that does not take both, and the call fails. Not every model of a provider does, and no provider's documentation promises it of all, so a deployment names what it has tried. The tracked file names `grok-4*` for Grok, and no model of the other three.
- **A model that can be selected is `Active` too.** One that its provider no longer offers cannot be selected until the provider lists it again.
- **Nothing of this is stored.** The file is read once, as the application starts, and the patterns are held against the active models when someone asks. A pattern that was changed holds for every model of the catalog from the next start, with no sync in between. A model that the file no longer allows tells nothing to an agent that was given it before: the agent is not started or resumed with it, and one that runs is not told. See "Not built yet".

`ISelectableModels` answers, the same for every user:

```csharp
public interface ISelectableModels
{
    Task<IReadOnlyList<SelectableModel>> ListAsync(CancellationToken cancellationToken);

    Task<SelectableModel?> FindAsync(Guid modelId, CancellationToken cancellationToken);
}
```

A `SelectableModel` is the id of the model in the catalog, its provider, its identifier, its name, and whether it can search live. Which of these a user's own key can use is for Credentials to say, and that is what the form of an agent offers for each role of its team: see "The models a key can use" in [credentials.md](credentials.md), and "The team" in [agents.md](agents.md). A role stores the id of its model, and `ICatalogModels.FindAsync` finds the model for good, also once it is gone.

`IModelCapabilities` answers what calls a model, from the file alone:

```csharp
public interface IModelCapabilities
{
    bool SearchesLive(AiProviderCode provider, string identifier);
}
```

- **It says what a selector shows.** `SelectableModel.LiveSearch` is the same answer, so what a user was shown when they chose a model and what a call of that model goes by are the same (FR-CYC-3).
- It asks no database and no provider, and says the same of a model for as long as the application runs. It answers for any identifier, also of a model that is in no catalog.
- The Decision Engine asks it whether the model of a Sentiment Analyst searches live: see "Live search" in [cycles.md](cycles.md).

### What depends on a model

When a model assigned to an agent becomes unavailable, the agent moves to Attention required, and the system does not substitute another model on its own (FR-CAT-8). The Catalog may not use Agents, so it declares `IModelDependents`, and Agents implements and registers it. See "When a lower component must trigger a higher one" in [architecture.md](architecture.md).

```csharp
public interface IModelDependents
{
    Task ModelsUnavailableAsync(
        EcnanibDbContext context, AiProviderCode provider, IReadOnlyList<Guid> modelIds, CancellationToken cancellationToken);
}
```

- **It is told inside the transaction that stores the sync,** with the context that holds it, before the rows change: while the models are still `Active`. What an implementation changes is stored when the models are marked, and not when they are not.
- **It is told once:** when models that were active become unavailable, with all of them that one sync marks. A model that stays unavailable tells nothing again, and neither does one that is active again: its user decides what the agent does then.
- **When it fails, the sync fails.** The transaction is undone, and the sync is recorded as one that failed, with `Error`. The catalog of that provider is as it was, for every user, a new model included, until a later sync can tell it. An agent is not left running on a model that is taken for gone.
- **Nothing is put in the place of a model.** The Catalog names the models that go, and offers no other. A model that is unavailable is not among the models that can be selected, and the gateway calls the model that it is given: see "The call" in [ai-providers.md](ai-providers.md).
- **An implementation commits nothing, and takes the owner of an agent from the agent's row.** With the keys of users the sync runs in the request of the user whose key listed the models, and the agents are those of every user.
- **It minds the locks.** The transaction holds the row of the provider and the rows of its models, and two providers are synced at the same time. An implementation locks its rows in one order, and takes no lock on a model while it holds one on an account. It takes nothing of Credentials, which itself takes the Catalog.
- A model that an agent was given while the sync was storing is not among what an implementation finds. The call that then reports that the model does not exist is what tells of it, and nothing moves the agent for that yet: see "Not built yet".
- **Agents implements it,** as `AgentModelDependents`: the agents that run with a model that goes move to Attention required, with the cause `ModelUnavailable`, and their roles keep the models that their users gave them. It locks the accounts concerned in the order of their ids, and takes no lock on a model. `ModelDependentsTests` holds Agents to being told, for every row of Agents that points at a model, and `AgentModelDependentsTests` shows what it does. See "When a model goes" in [agents.md](agents.md).

## Prices

Price per token can be supplied in the configuration file, so that what the calls of a user cost can be estimated (FR-CAT-11). The providers do not report their prices in one way, and most of the lists that the catalog is synced from say none, so the file says them, for the models that a deployment gives a price.

| Key | What it says |
|---|---|
| `AiProviders:<Provider>:Prices` | A list of entries, each with `Model`, a pattern of the models that the price is of, `InputPerMillionTokens`, and `OutputPerMillionTokens`. |

- **A price is in US dollars for a million tokens,** as the providers publish their prices: one for the tokens of a prompt, and one for the tokens of an answer. A price is 0 or more, and 0 for a model that is not charged for.
- **The price of a model is the first entry whose pattern names it,** in the order of the file. A pattern is written as the patterns of `Allow` are, and `ModelPattern` is the one rule for both. So a pattern that names fewer models goes before one that names more: `claude-opus-*` before `claude-*`. The other way round, the second entry is never reached. See [configuration.md](configuration.md).
- **A model that no entry names has no price,** and neither has a model of a provider that the file has no entry for. No price is not a price of nothing: what the calls of such a model cost is not known, and is shown as unknown. The tracked file names no price, so every cost is unknown until a deployment writes one.
- **A price says nothing about whether a model can be selected.** It is said of a model whatever its status, also of one that the file does not allow: a call that was made is priced, whatever became of its model since.
- **Nothing of it is stored.** The file is read once, as the application starts. So a price that was changed holds from the next start, also for the calls that were made before: an estimate uses the price that the file names now.

`IModelPrices` answers with the price of a model, or with null for a model that has none:

```csharp
public interface IModelPrices
{
    ModelPrice? Of(AiProviderCode provider, string identifier);
}

public sealed record ModelPrice(decimal InputPerMillionTokens, decimal OutputPerMillionTokens)
{
    public decimal CostOf(long inputTokens, long outputTokens);
}
```

What estimates the cost of the calls of a user is the Decision Engine, which keeps the calls: see "AI usage" in [team.md](team.md).

## The catalog screen

A signed-in user reads the catalog at `/catalog`, which the bar at the top of every page leads to (FR-CAT-10). The page is rendered on the server for each request. The catalog is the same for every user: its rows belong to the service, so nothing of it is asked for by owner, and it names no user and no key. One thing on the screen is of the user who reads it: how many of their own agents give a role to a model, which is asked for by owner.

Under its heading the screen says when the latest sync started, and when the catalog is synced without anyone asking: on the schedule, as often as `CatalogSync:IntervalHours` says, for a provider that the file holds a `CatalogKey` for, and for any other when the key of a user for it is checked (FR-CAT-2, FR-CAT-3).

Every provider has a panel, in the order of the providers' codes, also one that the catalog holds no model of. The panel lists the provider's models by identifier, and says under them when the provider's catalog was last synced. A model says:

| Part | What it says |
|---|---|
| Name | The `display_name` that the provider gives the model, or its identifier where the provider gives none. It is a link to the model's experience record, at `/experience/models/<id>`. A model that was first seen within the last 24 hours is marked "New". |
| Identifier | The identifier that a call names the model by. |
| Labels | "Context", with `context_tokens`. Whether the file says that the model can search live: it says so of the model, also of one that the file does not allow. And whether the model is for agents: it is `Active`, and the file allows it. See "Which models can be selected". Whether the user's own key can use it is not said here: a selector says that. |
| Status | "Active", or "Unavailable", or, for a model that is `Active` and that the latest syncs lacked, "Missing, 1 of 2 syncs": how many lacked it, of how many mark it. A model that is unavailable stays on the screen, as its row stays (FR-CAT-5), and says the day that its provider last listed it. |
| Under the status | "Used by 2 agents": how many agents of the user who reads the screen give a role to the model. A model that none of them uses says the day that it was first seen. |
| What else is reported | In one line: `output_tokens`, and the days of `released_at`, `deprecated_at`, and `retires_at`. |

Under the panels, the table "Sync runs" lists the latest 6 syncs, the newest first, as `ICatalogSync.HistoryAsync` says them: a row for the providers that were synced together, with when the sync started and why, and a cell for each provider with what its sync came to, in the words of the operator status screen (FR-CAT-7). A provider that a sync was not of says so.

| Rule | Detail |
|---|---|
| **What a provider does not say is shown as not reported.** | Nothing is guessed, and nothing is left out: what is left out would read as "none". The label of the context says "Context not reported", and the line under a model names what else its provider does not say: a name, an output limit, and each of the three days. |
| **A number of tokens is cut short only where that loses nothing.** | 1,000,000 is "1M", 200,000 is "200K", and 1,048,576 is written as it is. |
| **"Last synced" is the start of the latest sync that succeeded.** | It is the time that the list is of: the models that the list named were last seen then. A provider that no sync has succeeded for says "Not synced yet". |
| **A sync that failed since is said.** | When the latest sync of the provider failed, the panel says so beside the name of the provider, and under its models with when, and that the list is as it was before (FR-CAT-7). Why it failed is in the table of the syncs for an operator, in the word that the sync was recorded with: what a provider or an error said is in the log alone. |
| **Why a sync failed is for an operator to read.** | It says how a key of the service stands. The page asks the operator policy for each cell of the table of the syncs: an operator reads why a sync failed, and every other user reads "Sync failed. The existing catalog was kept." (`CatalogPages.RunFailed`). |
| **An operator has the button "Sync now"** (FR-CAT-2, FR-OPS-4). | It is a form of the screen, which a user who is no operator is not shown: the form that such a user posts is the form of no page. `IOperatorCatalogSync.StartAsync` asks again whether the user of the request is an operator, and records that the sync was asked for (FR-OPS-5). The screen does not wait for the sync: it is asked for again at once, by a request that starts nothing, and says in a notice that the sync started, or that nothing was started, because a sync is under way or because the file holds a `CatalogKey` for no provider. |
| **A sync that is under way is followed.** | While `ICatalogSync.UnderWay` says one, on demand or on the schedule, the screen says beside the name of each provider where its sync stands: "Waiting", "Syncing", "Synced", "Sync failed", or "Not in this sync" for a provider without a `CatalogKey`. The models of the provider that is being synced are dimmed, and the button says "Syncing" and starts nothing. The screen then asks for itself again every 3 seconds, for every user who has it open: no row of a user says how far a sync has come. At any other time it follows nothing, so a screen that was open before a sync began shows the sync when it is loaded again. |
| **What a provider wrote is shown as text.** | A name or an identifier that holds markup is written as its characters, like everything else on a page (NFR-SEC-4). |
| **A model is linked by its id in the catalog.** | The id stays the same for good, and what a provider wrote is never part of a path. |
| **A moment is in the time zone of the page, and a day that a provider says is a UTC day** (NFR-USA-3). | When the catalog was last synced, when a sync failed, and the days that a model was first seen and last listed on are written in the time zone of the page. A sync of the table says when it started in short, as "15 Nov 09:20", in the time zone that the strip of the page names. Released, deprecated, and retires are dates of the provider, stored as the start of a UTC day, and are written as they are for every user: `PageTimes.UtcDay`. See "What stays UTC" in [times.md](times.md). |

The page of a model's experience record is for signed-in users too. A path that names no model of the catalog is answered with "not found". The page names the model, with its provider, its identifier, and its status, and shows the track record of the model from the closed trades of the user who is signed in, by role (FR-EXP-2), and under it the strength score of the model in each role, market, and timeframe, with its formula (FR-EXP-4). For a model that no trade of the user counts for it says so. The record is Experience's, and is asked for by owner, where the catalog is the same for everyone: see "The screens" in [experience.md](experience.md).

Both pages ask `ICatalogModels` about the catalog, which reads and writes nothing else. The screen asks `ICatalogSync` as well: for the sync that is under way, for the latest syncs, and, with `StatusAsync`, for which providers the file holds a `CatalogKey`.

```csharp
public interface ICatalogModels
{
    Task<IReadOnlyList<ProviderCatalog>> ListAsync(CancellationToken cancellationToken);

    Task<IReadOnlyDictionary<AiProviderCode, string>> ProviderNamesAsync(CancellationToken cancellationToken);

    Task<CatalogModel?> FindAsync(Guid modelId, CancellationToken cancellationToken);
}
```

A `ProviderCatalog` is a provider with its name, when it was last synced, when its latest sync failed if it did, and its models. A `CatalogModel` is a model as its row holds it, with whether it can be selected and whether it can search live. What the provider did not say is null in it: how unknown is worded is the page's, in `CatalogPages.cs`.

A `CatalogModel` says when the model was first and last seen as well, `FirstSeenAt` and `LastSeenAt`, and how many syncs in a row its provider's list has lacked it, `MissedSyncs` (FR-CAT-4, FR-CAT-5). A model that is `Active` with a number of missed syncs is on its way to being marked: a page can hold the number against `CatalogSync:MissedSyncsBeforeUnavailable`, as "Unavailable models" has the rule. The number goes on counting after the model is marked, and with the keys of users a model is marked later than the syncs alone say: the screen then says how many syncs lacked it, and no longer of how many.

`ProviderNamesAsync` is the name of every provider as users read it, by its code. It reads the rows of the providers and nothing else, for a page that only names them: the start page, which anyone can open, names the provider of each role of a new team with it. See "The start page" in [layout.md](layout.md).

The syncs of a provider are read by their index, the newest row first, and no other row of `catalog_sync_runs` is read: the table has a row for every sync there ever was.

## A sync that fails

| `failure` | When |
|---|---|
| `KeyRefused` | The provider answered as it answers a wrong key. |
| `TimedOut` | The list took longer than it may, or the sync as a whole did: see "How long a sync takes". |
| `NoList` | Anything else that gave no list: no connection, a limit on requests, a fault of the provider, or an answer that is not its list, an empty one included. |
| `Error` | Something went wrong in the application itself: storing the list, most likely, or telling what depends on a model that the sync would mark. The log has the error. |

- **The catalog of that provider is as it was** (FR-CAT-7). No model is changed, and none is counted as missed: a sync that failed says nothing about what the provider offers.
- **The other providers are synced all the same.**
- **A list is whole or it is none.** The gateway hands on no part of one, because the models of the rest would look gone. See "The list of models" in [ai-providers.md](ai-providers.md).
- **The row says that it failed, and why in one word of the application's own.** It holds no text of an error and nothing that a provider wrote. Those are in the log (NFR-DAT-7).
- A failed sync is not tried again before the next one is due, or before the application starts with that provider's catalog still empty. A failure that repeats does not become a loop.
- A failed sync whose row cannot be written either is in the log, as an `Error`, and in the answer of a sync on demand all the same.

## How long a sync takes

A sync of one provider finishes within a minute (NFR-PRF-4). It has 55 seconds in all, by `CatalogSync.Limit`, which leaves it the time to record how it ended. The list has 45 of them for all of its pages, by `ModelListCall.Limit`, and what is left is for the one transaction that stores it. A sync that runs out of its time while it waits to store, behind another sync of the same provider, gives up: nothing of the list is stored, and it is recorded as `TimedOut`. The providers are synced at the same time, so the whole run takes no longer than its slowest provider.

## The log

The Catalog logs under the area `Ecnanib.Catalog.CatalogSync`. Each event carries the provider as `Provider`.

| Level | Event |
|---|---|
| `Information` | `The catalog of the AI provider claude was synced with the 12 models that the provider lists: 1 added, 0 changed, and 0 marked unavailable` |
| `Information` | `The model claude-haiku-4-5 of the AI provider claude is marked unavailable: the provider has not listed it in the last 2 syncs or more` |
| `Warning` | `The catalog of the AI provider claude was not synced: TimedOut. The catalog stays as it is`, with the `failure` of the sync |
| `Warning` | `The configuration file holds a catalog key for mistral, which is not an AI provider whose models the application can list, so nothing is synced for it` |
| `Error` | `The catalog of the AI provider claude was not synced, because of an error. The catalog stays as it is`, with the error. |
| `Error` | `The failed sync of the catalog of the AI provider claude could not be recorded`, with the error. |
| `Warning` | `The AI provider claude gave a user's key no list of its models: TimedOut. Which models the key can use is not known`, with the word that a failed sync is recorded with. Only where the file holds a `CatalogKey` for the provider: without one, such a list is a sync that was not synced. |
| `Error` | `The AI provider claude could not be asked for the models that it lists to a user's key, because of an error. Which models the key can use is not known`, with the error. |
| `Information` | `The sync of the model catalog that was started on demand, batch 0199…, was stopped with the application. The catalog of a provider that it had not synced by then stays as it is`, with the id of the batch as `BatchId`. It carries no provider: it is of the batch. |
| `Error` | `The sync of the model catalog that was started on demand, batch 0199…, ended with an error`, with the error. A sync of a provider that fails is recorded and logged where it is made, so this is an error that none of them caught. |

The calls to the provider are in the log of outbound calls, and an answer that is no list in the gateway's own event: see [logging.md](logging.md) and [ai-providers.md](ai-providers.md). A sync that fails because of the provider is a warning, and not an error of the application.

## Testing

No test reaches a provider. `StandInModelLists` stands for the providers' lists: it keeps what it was asked, with which key, and lists what the test says. `CatalogApplication` runs the application with it, on a database of the test's own. `AccountsApplication` has it too, because a key that a test stores is handed to the Catalog. A test that is about what depends on a model registers a stand-in of its own for `IModelDependents`, with the `services` of `CatalogApplication`.

The configuration file of the tests holds no `CatalogKey`, as the tracked file holds none, so an application of a test syncs nothing by itself. A test that is about the key adds it with `SettingsJson.WithCatalogKey()`. Its application then syncs as it starts, and `CatalogApplication.StartedAsync` waits for that.

The file of the tests allows the models of Claude that `claude-*` names, but for those that `*-preview` names, and no model of another provider. A test that needs other patterns writes them into its own file, with `SettingsJson.WithJson`. What is eligible is asked through `ISelectableModels`, as a component asks.

The file of the tests gives one price, to the models of Claude that `claude-priced-*` names, which is no model that a test runs with. A test that needs other prices writes them into its own file in the same way. `ModelPriceTests` asks `IModelPrices` for the price of a model, as a component asks.

`CatalogSyncTests` holds the batches to their rule: the providers of one sync under one id, a sync with the key of a user under its own, the history by batch with its order and with a row that says no batch, and a batch that keeps all of its syncs where another ran at the same time, with rows that the test writes itself. It starts a sync whose providers answer when the test lets them, and reads where each stands as it starts and as it ends, that one is started at a time, and that a sync which was started ends with the application, which the test tells to stop. It asks `ICatalogModels` for when a model was first seen and how many syncs it has missed.

`OperatorCatalogSyncTests` has an operator sync the catalog from the page of the operator, and holds it to what is synced, recorded, and shown, and to who may ask. Its tests of `IOperatorCatalogSync.StartAsync` reach it past any page, with a request handler of their own: who may ask, what is recorded and when, and that a request which starts nothing records nothing. The page that starts a sync this way is the catalog screen, which `CatalogPageTests` holds.

`CatalogPageTests` reads the screen as a signed-in user does, on `AccountsApplication`, which has the pages of an account. It waits for the first run of the job, and then asks for each further sync itself, with `ICatalogSync.SyncAsync`. Those syncs are minutes apart: the session of the user who reads the screen ends after 45 idle minutes in the file of the tests. It has an operator start a sync with the button of the screen, whose provider answers when the test lets it: what the screen says while the sync is under way, to the operator and to another user, that a second request starts nothing, and what the screen says once it is over. And it holds the button to who has it: the form of a user who is no operator is the form of no page.

## Not built yet

- What follows a call that reports that the model does not exist (FR-CAT-8). The gateway answers such a call with the outcome `ModelNotFound`: see "Outcomes" in [ai-providers.md](ai-providers.md). What runs the team of an agent records the call, and the cycle ends as its role says: see "When a role gives no valid result" in [team.md](team.md). Moving the agent to Attention required then is not built: it takes an operation of Agents that a cycle can ask. Until then such an agent is called again at each close, until a sync marks the model. The Catalog is not told, and marks nothing for it: a model is marked by the provider's list alone.
- Telling the user of an agent that does not run that a model of its team is unavailable (FR-NTF-1). The user of an agent that ran with it is told, by Agents, which moves the agent: see "When a model goes" in [agents.md](agents.md). The catalog names no user, and may not use Notifications.
- Telling an agent that its model is no longer eligible, after the patterns of the file were changed. The model cannot be selected anew, and an agent that has it keeps it: it is not started or resumed with it, and one that runs with it runs on.
- Deleting old rows of `catalog_sync_runs`. Every sync adds a row. With the keys of users that is a row for each check of a key, which is about one a day for each stored key.
- Following a sync on a catalog screen that was open before the sync began. The screen follows a sync that is under way as it is written, and nothing at any other time: it shows a sync that began since when it is loaded again.
- Telling an operator on the screen that the sync which they started is over, other than by its row among the latest syncs.
- How a sync goes that another instance runs. What is under way is kept in memory by the instance that runs it, and version 1 targets one.
- Keeping the prices that a provider lists. Grok lists them, and they are not kept: the price of a model is what the configuration file says (FR-CAT-11), and a model that the file gives none has none.
- The price of a model on the catalog screen. The page of the AI usage shows what the calls of a user are estimated to cost, and not what a model costs.
