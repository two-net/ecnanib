using System.Data.Common;
using Microsoft.EntityFrameworkCore;
using Microsoft.EntityFrameworkCore.Infrastructure;
using Microsoft.EntityFrameworkCore.Migrations;
using Microsoft.EntityFrameworkCore.Storage;
using Npgsql;

namespace Ecnanib.Platform.Persistence;

/// <summary>Brings the database to the application's model when the application starts.</summary>
public static class DatabaseMigration
{
    /// <summary>
    /// The key of the PostgreSQL advisory lock that is held while migrations are applied. It is
    /// the text "Ecnanib" as a number, and it shows in <c>pg_locks</c> while an instance migrates.
    /// </summary>
    public const long LockKey = 0x45636E616E6962;

    /// <summary>
    /// Applies the migrations the database does not have yet, under a database lock, so that two
    /// instances starting together do not both migrate (NFR-DAT-3, NFR-ARC-4). A database that
    /// does not exist yet is created first. Call it before the host starts: nothing is served
    /// or scheduled until it returns.
    /// </summary>
    /// <exception cref="DatabaseMigrationException">
    /// The database could not be reached or created, or a migration failed, so the application
    /// must not start.
    /// </exception>
    public static void MigrateDatabase(this IHost host)
    {
        ArgumentNullException.ThrowIfNull(host);

        host.Services.GetRequiredService<DatabaseMigrator>().Migrate();
    }
}

/// <summary>The database is not at the application's model, and could not be brought to it.</summary>
public sealed class DatabaseMigrationException(Exception cause)
    : Exception("The database could not be migrated, so Ecnanib does not start.", cause);

/// <summary>Applies pending migrations on one database session that holds the migration lock.</summary>
/// <remarks>
/// <para>
/// The lock and the migrations share a session, so the lock cannot be lost while the migrations
/// go on: when the session ends, both end. The object-relational mapper's own lock covers less,
/// because it is held only inside the transaction of a migration.
/// </para>
/// <para>
/// A database that does not exist is created before the session is opened, and so before the
/// lock, which belongs to a session of that database. Two instances that both find it missing
/// may both ask for it: the server creates it once, and the other one goes on to the lock.
/// </para>
/// <para>
/// A migration that is marked as destructive is preceded by a backup (NFR-DAT-11): the database
/// is backed up under the lock, before the first of the pending migrations is applied, and when
/// the backup fails, none of them is. See <see cref="DestructiveMigrationAttribute"/>.
/// </para>
/// <para>
/// This is synchronous on purpose. It runs once, on the thread that starts the application,
/// before anything else does.
/// </para>
/// </remarks>
internal sealed class DatabaseMigrator(
    IDbContextFactory<EcnanibDbContext> contexts,
    DatabaseBackups backups,
    ILogger<DatabaseMigrator> logger)
{
    private static readonly TimeSpan TimeBetweenTries = TimeSpan.FromMilliseconds(250);

    public void Migrate()
    {
        try
        {
            using var context = contexts.CreateDbContext();
            var database = context.Database;

            // A migration takes as long as it takes. It runs in one transaction, so stopping it
            // half-way would only mean doing all of it again.
            database.SetCommandTimeout(0);

            // Opened here, the connection stays open until it is closed here: everything below
            // runs on this one session.
            Open(database);
            try
            {
                var session = database.GetDbConnection();

                WaitForTheLock(session);

                var applied = false;
                try
                {
                    Apply(database);
                    applied = true;
                }
                finally
                {
                    Unlock(session, applied);
                }
            }
            finally
            {
                database.CloseConnection();
            }
        }
        catch (Exception error)
        {
            throw new DatabaseMigrationException(error);
        }
    }

    /// <summary>
    /// Opens the session, and creates the database first when the server says that it is not there.
    /// </summary>
    /// <remarks>
    /// The database is created only after the server refused it by its name. So a start on a
    /// database that exists connects to nothing else, and needs no right that it did not need.
    /// </remarks>
    private void Open(DatabaseFacade database)
    {
        try
        {
            database.OpenConnection();
        }
        catch (PostgresException error) when (error.SqlState == PostgresErrorCodes.InvalidCatalogName)
        {
            Create(database);

            database.OpenConnection();
        }
    }

    /// <summary>
    /// Creates the database of the connection string, empty, from the maintenance database of
    /// the server, <c>postgres</c>. The role needs the right to create a database for it, and
    /// without it the error of the server ends the start.
    /// </summary>
    private void Create(DatabaseFacade database)
    {
        var name = database.GetDbConnection().Database;

        try
        {
            database.GetService<IRelationalDatabaseCreator>().Create();
        }
        catch (PostgresException error) when (
            error.SqlState is PostgresErrorCodes.DuplicateDatabase or PostgresErrorCodes.UniqueViolation)
        {
            // Another instance that started together with this one created it meanwhile. The
            // server answers so only once the database is there, and the lock decides the rest.
            return;
        }

        logger.LogInformation("The database {Database} did not exist, and was created", name);
    }

    private void Apply(DatabaseFacade database)
    {
        var pending = database.GetPendingMigrations().ToList();

        if (pending.Count > 0)
        {
            logger.LogInformation(
                "Applying {MigrationCount} database migrations, from {FirstMigration} to {LastMigration}",
                pending.Count,
                pending[0],
                pending[^1]);
        }

        BackUpBeforeTheDestructive(database, pending);

        // Called even with nothing pending: it also refuses a model that is ahead of its migrations.
        database.Migrate();

        var current = database.GetAppliedMigrations().LastOrDefault();
        if (pending.Count > 0)
        {
            logger.LogInformation("The database was migrated to {Migration}", current);
        }
        else
        {
            logger.LogInformation("The database is up to date at {Migration}", current);
        }
    }

    /// <summary>
    /// Backs the database up when a pending migration is marked as destructive, before any of
    /// them is applied. A backup that cannot be taken ends the start: the migration does not run
    /// without it.
    /// </summary>
    /// <remarks>
    /// A database that no migration was applied to yet holds nothing that a migration could
    /// drop or rewrite, so it is not backed up.
    /// </remarks>
    private void BackUpBeforeTheDestructive(DatabaseFacade database, List<string> pending)
    {
        var migrations = database.GetService<IMigrationsAssembly>().Migrations;

        var destructive = pending.FirstOrDefault(migration =>
            migrations.TryGetValue(migration, out var type) && type.IsDefined(typeof(DestructiveMigrationAttribute), inherit: false));

        if (destructive is null || !database.GetAppliedMigrations().Any())
        {
            return;
        }

        logger.LogInformation(
            "Backing up the database before the migration {Migration}, which is marked as destructive",
            destructive);

        // On a thread of its own: the thread that starts the application only waits for it.
        Task.Run(() => backups.TakeAsync(BackupReason.Before(destructive), CancellationToken.None)).GetAwaiter().GetResult();
    }

    /// <summary>
    /// Takes the lock, waiting for as long as another instance holds it. It asks again instead
    /// of waiting inside the database, so no time limit set on the connection can end the wait.
    /// </summary>
    private void WaitForTheLock(DbConnection session)
    {
        var waiting = false;

        while (!Scalar(session, "SELECT pg_try_advisory_lock(@key)"))
        {
            if (!waiting)
            {
                logger.LogInformation("Waiting for another instance to finish migrating the database");
                waiting = true;
            }

            Thread.Sleep(TimeBetweenTries);
        }
    }

    private void Unlock(DbConnection session, bool applied)
    {
        try
        {
            if (!Scalar(session, "SELECT pg_advisory_unlock(@key)"))
            {
                // The lock belongs to one session. A connection that is handed from session to
                // session between commands, as a pooler in transaction mode does, takes the
                // lock on one and asks another to release it.
                logger.LogWarning(
                    "The migration lock was not held by the session that released it, so the migrations may have run " +
                    "without it. Connect to the database directly, or through a pooler in session mode");
            }
        }
        catch (Exception error) when (error is DbException or InvalidOperationException)
        {
            // The session has ended, and its lock went with it. After a failed migration, what
            // ended the session is the error that matters, and it is already on its way out.
            logger.Log(
                applied ? LogLevel.Warning : LogLevel.Debug,
                error,
                "The migration lock could not be released, because its session has ended");
        }
    }

    private static bool Scalar(DbConnection session, string sql)
    {
        using var command = session.CreateCommand();
        command.CommandText = sql;

        var key = command.CreateParameter();
        key.ParameterName = "key";
        key.Value = DatabaseMigration.LockKey;
        command.Parameters.Add(key);

        return command.ExecuteScalar() is true;
    }
}
