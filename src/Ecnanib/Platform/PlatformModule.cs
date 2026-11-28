using Ecnanib.Platform.Adapters.Http;
using Ecnanib.Platform.Availability;
using Ecnanib.Platform.BackgroundWork;
using Ecnanib.Platform.LiveUpdates;
using Ecnanib.Platform.Logging;
using Ecnanib.Platform.Performance;
using Ecnanib.Platform.Persistence;
using Ecnanib.Platform.Security;
using Ecnanib.Platform.Settings;
using Microsoft.Extensions.Options;
using Serilog.Extensions.Logging;

namespace Ecnanib.Platform;

/// <summary>
/// Platform: the plumbing every component builds on. That is configuration, logging, persistence
/// with the backups of the database, background work, how requests travel, how stored secrets are
/// encrypted, the signals that the open pages follow, and how long the screens take to answer.
/// See docs/configuration.md, docs/logging.md, docs/persistence.md, docs/backups.md,
/// docs/background-work.md, docs/security.md, docs/live-updates.md, and docs/performance.md.
/// </summary>
public static class PlatformModule
{
    /// <summary>
    /// Creates the host builder with the settings registered, with logging as they describe it,
    /// with the database they name, with the scheduler that runs the components' jobs, with the
    /// rules for TLS and cookies, and with the encryption of stored secrets, which follows the
    /// active master key. The composition root starts here.
    /// </summary>
    /// <remarks>
    /// The configuration is the host's own, as <see cref="WebApplication.CreateBuilder(string[])"/>
    /// makes it, with nothing added and nothing taken out: <c>appsettings.json</c>, the file of
    /// the environment over it, user secrets in the Development environment, environment
    /// variables, and command-line arguments, each over those before it. The settings are read
    /// from it once, here, and validated (NFR-CFG-4). See docs/configuration.md.
    /// </remarks>
    /// <exception cref="InvalidSettingsException">The configuration is invalid, so the application must not start.</exception>
    public static WebApplicationBuilder CreateBuilder(string[] args)
    {
        WebApplicationBuilder builder;
        try
        {
            builder = WebApplication.CreateBuilder(args);
        }
        catch (InvalidDataException rejected)
        {
            throw InvalidSettingsException.RejectedByHost(rejected);
        }

        var settings = EcnanibSettings.Load(builder.Configuration);

        builder.Services
            .AddSingleton(settings)
            .AddSingleton(settings.Application)
            .AddSingleton(settings.ConnectionStrings)
            .AddSingleton(settings.Security)
            .AddSingleton(settings.Logging)
            .AddSingleton(settings.Email)
            .AddSingleton(settings.AiProviders)
            .AddSingleton(settings.CatalogSync)
            .AddSingleton(settings.Binance)
            .AddSingleton(settings.Trading)
            .AddSingleton(settings.Experience)
            .AddSingleton(settings.Retention)
            .AddSingleton(settings.Backup)
            .AddSingleton(settings.Limits)
            .AddSingleton(settings.Breakers)
            .AddSingleton(settings.Availability);

        AddLogging(builder, settings);

        builder.Services.AddPersistence();
        builder.Services.AddBackgroundWork();

        // What says that the service is up, how available it was, and the maintenance that is
        // announced (NFR-REL-1, NFR-REL-6).
        builder.Services.AddAvailability();

        // What counts how long the screens take to answer, held against their target (NFR-PRF-1).
        builder.Services.AddScreenTiming();
        GiveTimeToStop(builder, settings.Application);
        builder.Services.AddTransportSecurity(settings.Application);

        // The signals that tell the open pages of a user that something of theirs changed, and
        // what hears the database say so (FR-NTF-2).
        builder.Services.AddLiveUpdates();

        // What encrypts the secrets a component stores, with the master keys of the file, and
        // what encrypts them again at startup when the active key has changed.
        builder.Services.AddSingleton<StoredSecrets>();
        builder.Services.AddSingleton<StoredSecretReencryptor>();

        return builder;
    }

    /// <summary>
    /// Has the host wait for the application to stop for as long as the configuration file says:
    /// the cycles that run are stopped, and what they left is settled with the exchange, before
    /// the process ends (NFR-REL-5). The host's own default, 30 seconds, is less than a cycle
    /// that is being stopped may take. See "Stopping" in docs/reliability.md.
    /// </summary>
    /// <remarks>
    /// The platform has a variable of its own for this time, <c>DOTNET_SHUTDOWNTIMEOUTSECONDS</c>.
    /// Where a deployment sets it, it keeps its default behavior, as every variable of the
    /// platform does (NFR-CFG-3): the host waits for as long as it says, and the file's value is
    /// for a deployment that does not set it.
    /// </remarks>
    private static void GiveTimeToStop(WebApplicationBuilder builder, ApplicationSettings application)
    {
        if (builder.Configuration[WebHostDefaults.ShutdownTimeoutKey] is not null)
        {
            return;
        }

        builder.Services.Configure<HostOptions>(
            options => options.ShutdownTimeout = TimeSpan.FromSeconds(application.ShutdownSeconds));
    }

    /// <summary>
    /// Replaces the host's default logging with the structured logging the <c>Logging</c> section
    /// describes: its levels, its outputs, and nothing else (NFR-LOG-2). See docs/logging.md.
    /// </summary>
    /// <remarks>
    /// Nothing is opened here. The outputs are created when the host is built, so a builder that
    /// is never built leaves no log file behind.
    /// </remarks>
    private static void AddLogging(WebApplicationBuilder builder, EcnanibSettings settings)
    {
        var contentRoot = builder.Environment.ContentRootPath;
        var mask = SecretMask.For(settings);
        var levels = new LogLevels(settings.Logging);

        // The host's console, debug, and event outputs go: outputs come only from the file.
        builder.Logging.ClearProviders();

        // The trace and span of an event are already part of it, so they are not added as scope properties too.
        builder.Logging.Configure(options => options.ActivityTrackingOptions = ActivityTrackingOptions.None);

        builder.Services
            .AddSingleton(mask)
            .AddSingleton(levels)
            .AddSingleton<IPostConfigureOptions<LoggerFilterOptions>>(levels)
            .AddSingleton<IOptionsChangeTokenSource<LoggerFilterOptions>>(levels)

            // What counts the errors and warnings that are logged, for the operator status screen
            // (FR-OPS-2). It is part of the one pipeline, and no provider of its own.
            .AddSingleton<LoggedProblems>()
            .AddSingleton<ILoggedProblems>(provider => provider.GetRequiredService<LoggedProblems>())

            // Registered as a provider of the host's logger factory, which enforces the levels.
            // Serilog's own AddSerilog would add a rule that lets every level through.
            .AddSingleton<ILoggerProvider>(provider => new SerilogLoggerProvider(
                LogPipeline.Create(settings.Logging, contentRoot, mask, provider.GetRequiredService<LoggedProblems>()),
                dispose: true))
            .AddHostedService<LogLevelReloader>()
            .AddSingleton<UnhandledErrors>()
            .AddExceptionHandler<UnhandledExceptionRecorder>()
            .AddOutboundCallLogging();
    }
}
