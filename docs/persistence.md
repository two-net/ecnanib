# Persistence

Ecnanib keeps its data in one PostgreSQL database and nowhere else. The schema is defined by the code: the entities and their mappings are the model, migrations are generated from the model, and the application applies the pending ones each time it starts (NFR-DAT-1 to -4, -7, -8, -10). The database is backed up daily, restores are tested, and a migration that drops or rewrites data is preceded by a backup (NFR-DAT-11): see [backups.md](backups.md).

The object-relational mapper is Entity Framework Core with the Npgsql provider. The plumbing is in `src/Ecnanib/Platform/Persistence`. The rules below are enforced by tests in `tests/Ecnanib.Tests/Persistence` and `tests/Ecnanib.Tests/Architecture`.

## The database

| Where | Database |
|---|---|
| Development | `docker compose up -d` starts PostgreSQL 18 with the database, user, and password that the tracked configuration file names. The backups need the client tools of PostgreSQL 18 on the machine as well: see "The tools" in [backups.md](backups.md). |
| A deployment | A database and a role that owns it, named in `ConnectionStrings:EcnanibDbContext` of the deployment's configuration. The database is empty, or not there yet: the application creates one that does not exist. The role may create a database, and the client tools of PostgreSQL 18 are installed where the application runs, both for the backups. See [configuration.md](configuration.md). |
| Tests | A PostgreSQL container that the tests start themselves, and that is removed when the run ends. They need Docker running, with its command, and nothing else: the tools that back a database up are run inside the container. The container is given 512 megabytes of shared memory: PostgreSQL keeps the statistics of every database there, a database of a test stays until the run ends, and the databases of one run outgrow the 64 megabytes that a container has otherwise. Most tests start an application on a database of their own. `PostgresServer.CreateMigratedDatabase` gives such a test a copy of one database that was migrated once, so its application finds the database up to date: the copy is far quicker than applying every migration, and a run of all the tests takes about a third less time for it. `PostgresServer.CreateDatabase` gives an empty database, which a test of the first start, of a migration, or of a database that is behind needs. |

The application creates its database when the server says that it does not exist, and creates and changes the tables inside it. It asks for the database first, and creates it only when the server refuses it by its name: so a start on a database that exists connects to nothing else. The new database is empty, is made from the maintenance database of the server, `postgres`, and belongs to the role of the connection string. That role needs the right to create a database for it, `CREATEDB`, which it needs all the same for one other database: the scratch database that a restore is tested in, which the application makes and drops. See "Testing a restore" in [backups.md](backups.md).

A name that is mistyped in the connection string is therefore a new, empty database, and not a refusal to start. The log says so, once, when it happens:

```
The database ecnanib did not exist, and was created
```

`ConnectionStrings:EcnanibDbContext` is the standard place of a .NET application's connection string, named after the context. It is checked with the rest of the configuration file: a value that is not a PostgreSQL connection string is reported there, by its key.

## At startup

Before it serves a request or starts any scheduled work, the application brings the database to its model (NFR-DAT-3):

1. It opens one session, after creating the database when it does not exist, and takes a PostgreSQL advisory lock on the session. If another instance holds the lock, it logs that it is waiting and tries again until the lock is free.
2. When a pending migration is marked as destructive, it backs the database up (NFR-DAT-11). A database that no migration was applied to yet is not backed up. See "Destructive migrations" in [backups.md](backups.md).
3. It applies the pending migrations on that same session, all in one transaction.
4. It releases the lock, and only then starts the host.

The lock and the migrations share a session, so the lock cannot be lost while a migration runs. Starting a second instance is safe: it waits, finds nothing pending, and starts (NFR-ARC-4). The lock shows in `pg_locks` as an advisory lock with the key `DatabaseMigration.LockKey`.

The database is created before the lock is taken, because the lock belongs to a session of that database. Two instances that start together may both find it missing and both ask for it: the server creates it once, the other instance takes the server's answer that it is there, and the lock decides which of them migrates.

Because the lock belongs to a session, the connection must be direct, or go through a connection pooler in session mode. Behind a pooler in transaction mode the session changes between commands, and the application logs a warning that it did not keep the lock.

After the migrations, and still before the host starts, the application encrypts the stored secrets that an earlier master key encrypted again with the active one. That step takes no lock and does not keep the application from starting. See "Changing the master key" in [security.md](security.md).

Once it runs, the application holds another advisory lock, with the key `BackgroundJobs.LockKey`, for as long as it is the instance that runs the background work. The same holds for that one: it needs a direct connection or a pooler in session mode. See [background-work.md](background-work.md).

The migration is the first step of a start. The instance that runs the background work then settles the orders and reconciles the agents with the exchange before it schedules anything (NFR-REL-3): see "Starting" in [reliability.md](reliability.md).

The log says what happened:

```
Applying 1 database migrations, from 20261111050450_Initial to 20261111050450_Initial
The database was migrated to 20261111050450_Initial
```

or, when there was nothing to do:

```
The database is up to date at 20261111050450_Initial
```

### When it fails

If the server cannot be reached, the database does not exist and cannot be created, the backup before a destructive migration fails, a migration fails, or the model is ahead of its migrations, the application does not start. It logs the error once, as `Critical`, with the cause in full, and exits with code 1. The migrations of one start run in a single transaction, so a failure leaves nothing half done. Fix the cause and start again.

There is one exception. An operation that PostgreSQL cannot run inside a transaction, such as creating an index concurrently, ends that transaction, so a migration with one is applied in steps. No migration has one today.

A migration has no time limit of its own, and neither has the backup before a destructive one. One that takes long holds up the start, and the instances waiting behind it.

## The model

An entity lives in the component that owns it, and its mapping sits beside it as an `IEntityTypeConfiguration`:

```csharp
public sealed class AiProvider(AiProviderCode code, string displayName)
{
    public AiProviderCode Code { get; } = code;

    public string DisplayName { get; } = displayName;
}

internal sealed class AiProviderConfiguration : IEntityTypeConfiguration<AiProvider>
{
    public void Configure(EntityTypeBuilder<AiProvider> builder)
    {
        builder.ToTable("ai_providers");
        builder.HasKey(provider => provider.Code);
        builder.Property(provider => provider.DisplayName);
    }
}
```

`EcnanibDbContext` finds every configuration in the application by itself. It has no property per entity, because `Platform` may not name a component's types. See [architecture.md](architecture.md).

**An entity has one configuration, but for a key to a component that its own may not use.** `analyst_calls` and `shadow_trades` are of Experience, and hang on a cycle of the Decision Engine, which Experience may not reference. So each has a second configuration, in the Decision Engine, for that key alone: `ExperienceKeys.cs`. Configurations are applied in the order of their names, and a key is named from the names that its tables have by then. So such a configuration is named to be applied after the one of the table that it points at, and `ExperienceModelTests` holds the names of the keys. `lessons` is of Experience too, and has two such keys, each in a configuration of its own in `LessonKeys.cs`: `PositionLessonConfiguration` for the key to its position, and `PromptTemplateLessonConfiguration` for the key to the version of the instructions that it was written from. See "The data" in [experience.md](experience.md).

**Where neither component may use the other, a third one that may use both declares the key.** `board_opt_outs` is of Experience, and points at `users`, which is of Accounts: Experience may not use Accounts, and Accounts uses no other component. So Agents declares the key, in `BoardKeys.cs`, as `UserBoardOptOutConfiguration`: it may use both, and hands the rows of Experience to the export of a user's data for the same reason. It is applied after the configuration of the account, because Accounts comes before Agents by name.

| Convention | Meaning |
|---|---|
| Names | Tables and columns are in snake_case: `prompt_templates.is_active`. A configuration names its table with `ToTable`. |
| Enums | Stored as the name of the member, as text. Renaming a member changes stored data and needs a migration. |
| Prices, quantities, and money | `decimal` in the code, which is `numeric` in the database: exact. No floating-point column is allowed, for any purpose (NFR-DAT-8). |
| Timestamps | `DateTimeOffset` or a UTC `DateTime` in the code, which is `timestamp with time zone` in the database. A value that is not in UTC is refused when it is written (NFR-DAT-8). |
| Partitioning | No table is partitioned, by any mechanism (NFR-DAT-4). |
| Ownership | A table holds rows that belong to users or rows that belong to the service, and never both. An entity of the first kind implements `IUserOwned`, and its `user_id` has a foreign key that ends at `users.id`. That key is declared with `OnDelete(DeleteBehavior.Cascade)`, so that the row goes with its account (FR-ACC-9). A table of the second kind is listed in `OwnershipRules.cs` (NFR-DAT-9). A row of the service that says which account changed it last points at `users` with `OnDelete(DeleteBehavior.SetNull)`: the row stays, and keeps nothing of an account that is deleted. `runtime_flags.changed_by` is the one such key. See [ownership.md](ownership.md). |
| Stored secrets | A secret that the application must read again is stored encrypted, as bytes, with the id of its master key in a column beside it whose name ends in `_key_id`. The component declares the column with `AddStoredSecret`, so that its values follow the active master key (FR-KEY-6, FR-KEY-7). See "Adding a stored secret" in [security.md](security.md). |
| Personal data | A column of a user's row that could say who the user is, which is any column that is not an id, a flag, a number, a time, or an enum, is listed in `PersonalDataRules.cs` with what it holds (NFR-SEC-9). See "Personal data" in [accounts.md](accounts.md). |
| Shared vocabulary | A lookup table for a type in `Shared`, such as `roles` for `Role`, is mapped in `Platform/Persistence`, so that every component can point at it. |
| Foreign keys between components | Configured in the component that is allowed to reference the other, following the dependency rules. Where that is not the component of the entity that carries the key, the entity has a second configuration there, for the key alone. Where neither may reference the other, it is in a component that may reference both. |
| Foreign keys to a seeded table | Declared with `OnDelete(DeleteBehavior.Restrict)`, so that taking a seeded row away can never delete the rows that point at it. |

Operational logs are never written to the database (NFR-DAT-7). The audit trail, which is not a log, is: see "The audit trail" in [accounts.md](accounts.md).

Market data is never written to the database either: it is not a market-data warehouse (NFR-DAT-6). Candles, prices, and the rules of the symbols are read from Binance when they are asked for and held in memory for a short time, and no table is for them. See "Market data" in [exchange.md](exchange.md).

## Using the database

A component takes the context factory and creates a context for each piece of work:

```csharp
internal sealed class TemplateReader(IDbContextFactory<EcnanibDbContext> contexts)
{
    public async Task<List<PromptTemplate>> InUseAsync(CancellationToken cancellationToken)
    {
        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        return await context.Set<PromptTemplate>().Where(template => template.IsActive).ToListAsync(cancellationToken);
    }
}
```

The factory is the form to use in a Blazor component, where an injected context would live as long as the user's connection.

Three rules guard the one database:

- Only `Platform` may use the types of the database driver, the `Npgsql` namespace, so no other area opens a connection of its own with them.
- Only `Platform` may use `System.Data`, so no other area writes a database command of its own, and no code may call `ExecuteSqlRaw`, `SqlQueryRaw`, or `FromSqlRaw`. A statement that is written as SQL takes its values as parameters, with `ExecuteSqlAsync` or `SqlQuery` and an interpolated string (NFR-SEC-4). See "Injection" in [security.md](security.md).
- No package for another database may be added. See the deployment guard in [architecture.md](architecture.md).

They do not make `EcnanibDbContext` the only possible way in. Registering another context, or migrating from a component, is not caught by a test and is not done.

A database error is logged once, by whoever handles the exception. The mapper's own error events would log it a second time, so they are written at the `Debug` level. The tracked configuration file sets `Microsoft.EntityFrameworkCore` to `Warning`; set it to `Information` to see every SQL statement. See [logging.md](logging.md).

### The sizes of the tables

An operator status screen shows table sizes (FR-OPS-2): decision records and transcripts grow with every cycle, and this is how that growth is watched, beside the retention jobs that hold it back (risk R7 of the specification, NFR-DAT-5): see [retention.md](retention.md). `IDatabaseSizes` says them, in `Platform/Persistence`:

```csharp
public interface IDatabaseSizes
{
    Task<IReadOnlyList<TableSize>> ReadAsync(CancellationToken cancellationToken);
}

public sealed record TableSize(string Name, long Bytes, long? Rows = null);
```

- **Every ordinary table of the schema, the largest first.** The statement reads the catalog of the database, and names no table of the application: so it lists whatever tables there are, the one that keeps the migrations among them, and a table that nobody thought of shows too.
- **The size is what the table takes on disk in all:** with its indexes, and with what it stores out of line, which is `pg_total_relation_size`.
- **The rows are an estimate, and no count.** `Rows` is how many live rows the statistics of the database count for the table, which is `pg_stat_get_live_tuples`, read in the same statement. The database keeps that number as transactions end, so it follows what is written a little behind, and sets it right when it analyzes the table. It starts anew when the database recovers from a crash: a table then reads as holding fewer rows than it does, until the database analyzes it. Counting the rows would read every one of them, and is not done.
- **It reads no row of any table.** The statement is fixed text, takes no value, reads the catalog of the database and its statistics alone, and is sent by `Platform` on a connection of the application's pool, as the lock of the background work sends its own.

`DatabaseSizesTests` holds the list to the tables of the model, finds a table that grew larger, and holds the rows of a table to what the database estimates.

### Reads that agree

Each statement of a transaction sees what was committed before the statement began. So two statements can stand on either side of a write of another transaction: a sum that is read first and a row that is read second may count the same thing twice, or not at all. Where several reads must agree with each other, they are made in a snapshot:

```csharp
await using var context = await contexts.CreateDbContextAsync(cancellationToken);
await using var snapshot = await context.BeginSnapshotAsync(cancellationToken);
```

`BeginSnapshotAsync` of `Snapshots` begins a transaction in which every statement reads the database as it was when the first of them began. It is in `Platform`, which alone may use `System.Data`: a component does not name an isolation level of its own.

- **It is for reading.** A snapshot that writes may be refused by the database when another transaction wrote the same row meanwhile. What writes takes the lock that guards its rows, in a transaction of its own.
- **It holds no lock that keeps a writer waiting,** and is disposed of when the reads are over.
- What works out the equity of an agent reads this way: an order that is executed writes its row and its position at once, and must be counted once. See "The equity of an agent" in [orders.md](orders.md).

## Migrations

Migrations are generated from the model, not written by hand, and are versioned with the code in `src/Ecnanib/Platform/Persistence/Migrations`. The tool is pinned in `dotnet-tools.json`. Restore it once after cloning:

```
dotnet tool restore
```

After changing an entity or its configuration, generate a migration:

```
dotnet ef migrations add <Name> --project src/Ecnanib --output-dir Platform/Persistence/Migrations
```

This needs neither a configuration file nor a database. Read the generated file, and commit it together with its `.Designer.cs` file and the changed snapshot.

- `ModelTests` fails when the model has changed and no migration has been generated. The application refuses to start in the same state, which `MigrationFailureTests` covers.
- A migration that has been applied anywhere is never edited. A further change is a further migration.
- A migration that drops or rewrites data is marked as destructive, with `[DestructiveMigration]` on its class, and the application backs the database up before it applies one (NFR-DAT-11). `DestructiveMigrationTests` fails for one that is not marked. Marking a migration that was applied changes nothing that it does. See "Destructive migrations" in [backups.md](backups.md).
- Two things in the database are not of the model, each a function with its triggers. The tool generated the migration of each empty, and the statements were written by hand. `ModelTests` cannot tell whether they are there.
  - What keeps the versions of the prompt templates as they are: `PromptTemplateVersionTests` holds the database to it. See [prompts.md](prompts.md).
  - What says that a row of a user changed, for the pages that follow: `live_signal()`, with a trigger on each table of [`LiveRules.cs`](../tests/Ecnanib.Tests/LiveUpdates/LiveRules.cs). `LiveRuleTests` holds the database to that list. A migration that rebuilds one of those tables gives it its trigger again, and a table that a page comes to follow is given one by a migration that is written by hand, as `AddEquitySignal` gives one to the equity of an agent over time. The columns whose change alone a trigger says to nobody are arguments of the trigger, so a migration that adds such a column drops the trigger and creates it anew, by hand as well, as `AddPositionMargin` does for what is read of the margin of a position. See "What the database says" in [live-updates.md](live-updates.md).

## Seed data

Roles, providers, and prompt templates are seeded through migrations (NFR-DAT-10). The rows are declared in the entity's configuration with `HasData`, so they are part of the model, and generating a migration turns a changed row into an insert, update, or delete.

| Table | Rows | Declared in |
|---|---|---|
| `roles` | The members of the `Role` enum. | `Platform/Persistence/RoleRow.cs` |
| `ai_providers` | Claude, Gemini, GPT, and Grok, under the codes that name them in the tracked configuration file. | `AiProviderGateway/AiProvider.cs` |
| `prompt_templates` | Every version of the template of each role, market, timeframe, and profile, with one of them in use. | `DecisionEngine/PromptTemplate.cs` |

Models are never seeded: the catalog is filled only by syncing (FR-CAT-1). The default role mapping is configuration, not data (FR-TEAM-3).

A prompt template has a kind (role, market, timeframe, or profile), a subject (which one of that kind, such as `MarketAnalyst` or `15m`), and a version. Version 1 of each carries the outline from the specification, and version 2 of each module, which is a template of a market, a timeframe, or the profile, its full wording. Version 2 of each role is its outline with the instructions about untrusted content (FR-PRM-8). **A version is never changed** (FR-PRM-6): to change a template, add a row with the next version, which takes the earlier one out of use. A trigger on the table refuses everything else that is asked of a stored row, so a migration that edits or deletes a seeded template fails where it is applied. See [prompts.md](prompts.md).

A seeded row is found by its key. Changing a key, such as renaming a member of `Role`, therefore generates a delete and an insert. Edit that one migration by hand so that it updates the row in place, or the rows pointing at it stand in the way.

Keep each seeded text on one line in the source file. A text that spans lines would change with the line endings of a checkout, and the model with it.

## Adding an entity

1. Add the entity and its `IEntityTypeConfiguration` to the component that owns it. Name the table with `ToTable`.
2. Use `decimal` for prices, quantities, and money, and `DateTimeOffset` for timestamps.
3. Say whose its rows are. Rows of a user implement `IUserOwned`, are read through `OwnedBy`, and go with their account. Rows of the service are listed in `OwnershipRules.cs`. See "Adding a kind of resource" in [ownership.md](ownership.md).
4. Generate a migration, read it, and commit it. Mark it as destructive when it drops or rewrites data.
5. Run the tests. `ModelTests` checks the model against its migrations and against the rules for columns, `OwnershipModelTests` checks that every table says whose its rows are and that the rows of a user go with the account, `PersonalDataTests` checks that every column which could say who a user is has been listed, and `StoredSecretRuleTests` checks that a column which names a master key belongs to a stored secret that is declared.
