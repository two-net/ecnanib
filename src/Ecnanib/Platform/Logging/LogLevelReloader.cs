using Ecnanib.Platform.Settings;
using Microsoft.Extensions.Primitives;

namespace Ecnanib.Platform.Logging;

/// <summary>
/// Puts the log levels of the configuration in force when the configuration changes, without a
/// restart. Every other change still takes effect at the next start (NFR-CFG-7).
/// </summary>
/// <remarks>
/// The host reads a file of its configuration again when the file is saved, as it does by
/// default: <c>appsettings.json</c>, and the file of the environment. This follows the host, and
/// watches no file itself.
/// </remarks>
internal sealed class LogLevelReloader(
    IConfiguration configuration,
    LogLevels levels,
    ILogger<LogLevelReloader> logger) : IHostedService, IDisposable
{
    // One save can reach the configuration as several changes. Reading waits until they have stopped.
    private static readonly TimeSpan Settle = TimeSpan.FromMilliseconds(300);

    private readonly Lock _gate = new();

    private Timer? _settled;
    private IDisposable? _watch;

    public Task StartAsync(CancellationToken cancellationToken)
    {
        lock (_gate)
        {
            _settled = new Timer(_ => Reload(), state: null, Timeout.InfiniteTimeSpan, Timeout.InfiniteTimeSpan);
        }

        _watch = ChangeToken.OnChange(configuration.GetReloadToken, RestartTheWait);

        return Task.CompletedTask;
    }

    public Task StopAsync(CancellationToken cancellationToken)
    {
        Dispose();

        return Task.CompletedTask;
    }

    public void Dispose()
    {
        _watch?.Dispose();
        _watch = null;

        lock (_gate)
        {
            _settled?.Dispose();
            _settled = null;
        }
    }

    private void RestartTheWait()
    {
        lock (_gate)
        {
            _settled?.Change(Settle, Timeout.InfiniteTimeSpan);
        }
    }

    private void Reload()
    {
        try
        {
            // Every setting is validated, as at startup, and only the levels are taken.
            var settings = EcnanibSettings.Load(configuration);

            if (levels.Apply(settings.Logging))
            {
                logger.LogInformation(
                    "The configuration changed. Log levels are now: minimum {MinimumLevel}, overrides {Overrides}. " +
                    "Any other change takes effect at the next start",
                    settings.Logging.MinimumLevel,
                    settings.Logging.Overrides);
            }
            else
            {
                logger.LogInformation(
                    "The configuration changed. Log levels are the same; any other change takes effect at the next start");
            }
        }
        catch (InvalidSettingsException invalid)
        {
            // A problem names a key and a rule, never a value.
            logger.LogWarning(
                "The configuration changed and is invalid, so log levels stay as they are: {Problems}",
                invalid.Problems.Select(problem => problem.ToString()).ToList());
        }
        catch (Exception error)
        {
            // A timer callback has no caller to report to, and an error in it would end the process.
            logger.LogWarning(error, "The configuration changed but could not be read, so log levels stay as they are");
        }
    }
}
