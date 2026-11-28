namespace Ecnanib.Platform.Settings;

/// <summary>
/// The <c>ConnectionStrings</c> section, where a .NET application keeps its connection strings:
/// the connection to the one PostgreSQL database, under the name of its context.
/// </summary>
public sealed record ConnectionStringsSettings(Secret EcnanibDbContext)
{
    internal static ConnectionStringsSettings Read(SettingsReader file)
    {
        // A hosting platform puts the connection strings that it holds here as well, from
        // variables such as CUSTOMCONNSTR_Name, and they are not all this application's.
        file.SharedWithThePlatform("ConnectionStrings");

        return new(file.ConnectionString("ConnectionStrings:EcnanibDbContext"));
    }
}
