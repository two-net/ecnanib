using Ecnanib.Platform.Settings;
using Ecnanib.Tests.Settings;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Logging;

namespace Ecnanib.Tests.Logging;

/// <summary>
/// Log levels change without a restart when a file of the configuration changes. Other changes
/// take effect at restart (NFR-CFG-7).
/// </summary>
public class LogLevelReloadTests
{
    private const string Marker = "SECRET-MARKER";

    [Fact]
    public async Task A_minimum_level_changed_in_the_file_takes_effect_without_a_restart()
    {
        using var application = new LoggedApplication(SettingsJson.Valid().With("Logging:MinimumLevel", "Warning"));

        // A logger that exists before the change, as every component's does.
        var logger = application.Logger("Ecnanib.Tests.Reload");
        logger.LogInformation("Written {When}", "before the change");
        Assert.False(logger.IsEnabled(LogLevel.Information));

        await ChangeFileAsync(
            application,
            SettingsJson.Valid().With("Logging:MinimumLevel", "Information"),
            until: () => logger.IsEnabled(LogLevel.Information));

        logger.LogInformation("Written {When}", "after the change");

        Assert.Equal(
            ["after the change"],
            application.Events().Where(written => written.Has("When")).Select(written => written.Text("When")));
    }

    [Fact]
    public async Task An_override_added_to_the_file_takes_effect_and_so_does_removing_it()
    {
        using var application = new LoggedApplication(SettingsJson.Valid().With("Logging:MinimumLevel", "Warning"));
        var investigated = application.Logger("Ecnanib.Tests.Reload.Investigated");
        var other = application.Logger("Ecnanib.Tests.Reload.Other");

        await ChangeFileAsync(
            application,
            SettingsJson.Valid().WithJson(
                "Logging:Overrides", """{ "Microsoft.AspNetCore": "Error", "Ecnanib.Tests.Reload.Investigated": "Debug" }"""),
            until: () => investigated.IsEnabled(LogLevel.Debug));

        Assert.False(other.IsEnabled(LogLevel.Information));

        await ChangeFileAsync(
            application,
            SettingsJson.Valid(),
            until: () => !investigated.IsEnabled(LogLevel.Debug));

        Assert.False(investigated.IsEnabled(LogLevel.Information));
        Assert.True(investigated.IsEnabled(LogLevel.Warning));
    }

    [Fact]
    public async Task A_change_that_makes_the_file_invalid_is_reported_without_values_and_changes_nothing()
    {
        using var application = new LoggedApplication(SettingsJson.Valid().With("Logging:MinimumLevel", "Warning"));
        var logger = application.Logger("Ecnanib.Tests.Reload");

        await ChangeFileAsync(
            application,
            SettingsJson.Valid()
                .With("Logging:MinimumLevel", "Information")
                .With("Email:Port", 0)
                .With("ConnectionStrings:EcnanibDbContext", $"<{Marker}>"),
            until: () => application.Events().Any(written => written.Has("Problems")));

        Assert.False(logger.IsEnabled(LogLevel.Information));

        var reported = application.Events().First(written => written.Has("Problems"));
        Assert.Equal("Warning", reported.Level);
        Assert.Equal(
            ["ConnectionStrings:EcnanibDbContext: still holds a placeholder", "Email:Port: must be a whole number from 1 to 65535"],
            reported["Problems"].EnumerateArray().Select(problem => problem.GetString()));
        Assert.DoesNotContain(Marker, application.LogText());

        // Once the file is valid again, its levels apply.
        await ChangeFileAsync(
            application,
            SettingsJson.Valid().With("Logging:MinimumLevel", "Information"),
            until: () => logger.IsEnabled(LogLevel.Information));
    }

    [Fact]
    public async Task Any_other_change_in_the_file_waits_for_a_restart()
    {
        using var application = new LoggedApplication(SettingsJson.Valid().With("Logging:MinimumLevel", "Warning"));
        var logger = application.Logger("Ecnanib.Tests.Reload");

        await ChangeFileAsync(
            application,
            SettingsJson.Valid()
                .With("Logging:MinimumLevel", "Information")
                .With("Limits:MaxAgentsPerUser", 9)
                .Without("Logging:Outputs:File"),
            until: () => logger.IsEnabled(LogLevel.Information));

        // The level changed. The limit and the outputs are still those the application started with.
        Assert.Equal(7, application.Services.GetRequiredService<LimitsSettings>().MaxAgentsPerUser);
        Assert.Equal(7, application.Services.GetRequiredService<EcnanibSettings>().Limits.MaxAgentsPerUser);

        logger.LogInformation("Written {When}", "after the change");
        Assert.Contains(application.Events(), written => written.Text("When") == "after the change");
    }

    [Fact]
    public async Task A_level_in_the_file_of_the_environment_takes_effect_without_a_restart_too()
    {
        // The application of a test runs in the Development environment. Its file is not
        // there when the application starts, and the host reads it once it is.
        using var application = new LoggedApplication(SettingsJson.Valid().With("Logging:MinimumLevel", "Warning"));
        var logger = application.Logger("Ecnanib.Tests.Reload");
        Assert.False(logger.IsEnabled(LogLevel.Information));

        await ChangeFileAsync(
            application,
            """{ "Logging": { "MinimumLevel": "Information" } }""",
            until: () => logger.IsEnabled(LogLevel.Information),
            name: "appsettings.Development.json");

        // Over appsettings.json, which still says Warning.
        Assert.False(logger.IsEnabled(LogLevel.Debug));
    }

    [Fact]
    public async Task A_save_that_is_not_JSON_changes_no_level_and_the_next_one_that_is_does()
    {
        using var application = new LoggedApplication(SettingsJson.Valid().With("Logging:MinimumLevel", "Warning"));
        var logger = application.Logger("Ecnanib.Tests.Reload");

        // The host cannot read the file, and holds nothing of it until it can again. The
        // settings that the application started with are its own, and stay.
        application.ContentRoot.Write(SettingsDirectory.FileName, $"{{ \"Logging\": {{ \"MinimumLevel\": \"{Marker}\" \n tru");
        await Task.Delay(TimeSpan.FromSeconds(2), TestContext.Current.CancellationToken);

        Assert.False(logger.IsEnabled(LogLevel.Information));
        Assert.True(logger.IsEnabled(LogLevel.Warning));
        Assert.Equal(7, application.Services.GetRequiredService<LimitsSettings>().MaxAgentsPerUser);
        Assert.DoesNotContain(Marker, application.LogText());

        await ChangeFileAsync(
            application,
            SettingsJson.Valid().With("Logging:MinimumLevel", "Information"),
            until: () => logger.IsEnabled(LogLevel.Information));
    }

    /// <summary>
    /// Replaces the configuration file of a running application and waits for the effect. The file
    /// is written again every second while waiting, in case a change notification is lost.
    /// </summary>
    private static Task ChangeFileAsync(LoggedApplication application, SettingsJson settings, Func<bool> until) =>
        ChangeFileAsync(application, settings.ToString(), until, SettingsDirectory.FileName);

    private static Task ChangeFileAsync(LoggedApplication application, string text, Func<bool> until, string name)
    {
        application.ContentRoot.Write(name, text);

        return Wait.UntilAsync(
            until,
            "the application noticing the changed configuration file",
            again: () => application.ContentRoot.Write(name, text));
    }
}
