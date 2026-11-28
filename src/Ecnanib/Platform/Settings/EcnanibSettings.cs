using System.Reflection;

namespace Ecnanib.Platform.Settings;

/// <summary>
/// Every application setting, read once at startup from the configuration of the host
/// (NFR-CFG-1). A component takes the section it needs as a constructor parameter. Nothing here
/// changes while the application runs: user preferences, agent settings, and runtime flags live
/// in the database (NFR-CFG-6).
/// </summary>
public sealed record EcnanibSettings(
    ApplicationSettings Application,
    ConnectionStringsSettings ConnectionStrings,
    SecuritySettings Security,
    LoggingSettings Logging,
    EmailSettings Email,
    AiProvidersSettings AiProviders,
    CatalogSyncSettings CatalogSync,
    BinanceSettings Binance,
    TradingSettings Trading,
    ExperienceSettings Experience,
    RetentionSettings Retention,
    BackupSettings Backup,
    LimitsSettings Limits,
    BreakersSettings Breakers,
    AvailabilitySettings Availability)
{
    /// <summary>The names of the sections of the configuration that hold the settings, which are the properties above. They ignore case.</summary>
    internal static IReadOnlySet<string> Sections { get; } = typeof(EcnanibSettings)
        .GetProperties(BindingFlags.Public | BindingFlags.Instance)
        .Select(section => section.Name)
        .ToHashSet(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// Reads the settings from the configuration of the host, which has them from its usual
    /// sources: <c>appsettings.json</c>, the file of the environment over it, and whatever else
    /// the host reads. They are validated as a whole (NFR-CFG-4). See docs/configuration.md.
    /// </summary>
    /// <exception cref="InvalidSettingsException">
    /// A key is missing, is wrong, or is unknown. The exception lists every problem.
    /// </exception>
    public static EcnanibSettings Load(IConfiguration configuration)
    {
        var reader = new SettingsReader(configuration);
        var settings = Read(reader);
        reader.ReportUnknownKeys();

        return reader.Problems.Count == 0
            ? settings
            : throw new InvalidSettingsException("The configuration is invalid:", reader.Problems);
    }

    internal static EcnanibSettings Read(SettingsReader file)
    {
        var application = ApplicationSettings.Read(file);
        var connectionStrings = ConnectionStringsSettings.Read(file);
        var security = SecuritySettings.Read(file);
        var logging = LoggingSettings.Read(file);
        var email = EmailSettings.Read(file);
        var aiProviders = AiProvidersSettings.Read(file);
        var catalogSync = CatalogSyncSettings.Read(file);
        var binance = BinanceSettings.Read(file);
        var trading = TradingSettings.Read(file, aiProviders);
        var experience = ExperienceSettings.Read(file);
        var retention = RetentionSettings.Read(file);
        var backup = BackupSettings.Read(file);
        var limits = LimitsSettings.Read(file);
        var breakers = BreakersSettings.Read(file);
        var availability = AvailabilitySettings.Read(file);

        return new EcnanibSettings(
            application, connectionStrings, security, logging, email, aiProviders, catalogSync, binance, trading,
            experience, retention, backup, limits, breakers, availability);
    }
}
