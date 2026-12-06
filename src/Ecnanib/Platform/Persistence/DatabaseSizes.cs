using Npgsql;

namespace Ecnanib.Platform.Persistence;

/// <summary>
/// Asks the database for the sizes of its tables (FR-OPS-2). See <see cref="IDatabaseSizes"/>.
/// </summary>
/// <remarks>
/// The statement is fixed text, takes no value, and reads the catalog of the database and its
/// statistics alone: it names no table of the application, so it lists whatever tables there
/// are, the one that keeps the migrations included. It is sent on a connection of the
/// application's pool.
/// </remarks>
internal sealed class DatabaseSizes(NpgsqlDataSource database) : IDatabaseSizes
{
    public async Task<IReadOnlyList<TableSize>> ReadAsync(CancellationToken cancellationToken)
    {
        // The ordinary tables of the schema that the application's tables are in. The size is the
        // table with its indexes and its out-of-line storage, which is what grows on the disk.
        // The rows are the live rows that the statistics of the database count for the table:
        // an estimate that costs nothing to read, where counting the rows would read them all.
        await using var command = database.CreateCommand(
            """
            SELECT tables.relname, pg_total_relation_size(tables.oid), pg_stat_get_live_tuples(tables.oid)
            FROM pg_class AS tables
            JOIN pg_namespace AS schemas ON schemas.oid = tables.relnamespace
            WHERE schemas.nspname = current_schema() AND tables.relkind = 'r'
            ORDER BY pg_total_relation_size(tables.oid) DESC, tables.relname
            """);

        await using var rows = await command.ExecuteReaderAsync(cancellationToken);

        var sizes = new List<TableSize>();
        while (await rows.ReadAsync(cancellationToken))
        {
            // An answer that is no number is no estimate, and is not read as a table of no rows.
            sizes.Add(new TableSize(rows.GetString(0), rows.GetInt64(1), rows.IsDBNull(2) ? null : rows.GetInt64(2)));
        }

        return sizes;
    }
}
