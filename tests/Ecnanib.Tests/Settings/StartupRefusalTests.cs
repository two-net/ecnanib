using Microsoft.Extensions.DependencyInjection;

namespace Ecnanib.Tests.Settings;

/// <summary>
/// On any error in the configuration the application refuses to start and reports which keys are
/// wrong, without printing secret values (NFR-CFG-4).
/// </summary>
public class StartupRefusalTests
{
    private const string Marker = "SECRET-MARKER";

    [Fact]
    public void An_invalid_file_stops_the_application_and_the_wrong_keys_are_reported_without_values()
    {
        using var contentRoot = new SettingsDirectory(SettingsJson.Valid()
            .With("ConnectionStrings:EcnanibDbContext", $"Host=db.example;Password={Marker}")
            .With("Security:MasterKeys:k1", $"{Marker}-that-is-not-a-key")
            .With("Email:Password", $"<{Marker}>")
            .With("Email:Port", 0)
            .With("Limits:MaxAgents", 3));

        var (exitCode, errors) = Run(contentRoot);

        Assert.Equal(1, exitCode);
        Assert.Equal(
            $"""
            Ecnanib cannot start.
            The configuration is invalid:
              Security:MasterKeys:k1: must be 32 random bytes in Base64, which is a 256-bit key
              Email:Port: must be a whole number from 1 to 65535
              Email:Password: still holds a placeholder
              Limits:MaxAgents: is not a known setting

            """,
            errors,
            ignoreLineEndingDifferences: true);
        Assert.DoesNotContain(Marker, errors);
    }

    [Fact]
    public void Without_a_file_the_application_does_not_start()
    {
        // The host starts without appsettings.json, as any ASP.NET Core application does. The
        // settings then come from nowhere, and every section of them is missing.
        using var contentRoot = new SettingsDirectory();

        var (exitCode, errors) = Run(contentRoot);

        Assert.Equal(1, exitCode);
        Assert.StartsWith("Ecnanib cannot start.", errors);
        Assert.Contains("  ConnectionStrings: is required", errors);
        Assert.Contains("  Security: is required", errors);
    }

    [Fact]
    public void A_wrong_key_in_the_file_of_the_environment_stops_the_application()
    {
        using var contentRoot = new SettingsDirectory(SettingsJson.Valid());
        contentRoot.Write("appsettings.Staging.json", $$"""{ "Email": { "Port": 0, "Password": "<{{Marker}}>" } }""");

        var (exitCode, errors) = Run(contentRoot, "--environment=Staging");

        Assert.Equal(1, exitCode);
        Assert.Equal(
            """
            Ecnanib cannot start.
            The configuration is invalid:
              Email:Port: must be a whole number from 1 to 65535
              Email:Password: still holds a placeholder

            """,
            errors,
            ignoreLineEndingDifferences: true);
    }

    [Fact]
    public void A_file_of_the_environment_that_is_not_JSON_stops_the_application_and_is_named()
    {
        using var contentRoot = new SettingsDirectory(SettingsJson.Valid());
        contentRoot.Write("appsettings.Staging.json", $"{{ \"Email\": {{ \"Password\": \"{Marker}\" \n \"Oops\": tru");

        var (exitCode, errors) = Run(contentRoot, "--environment=Staging");

        Assert.Equal(1, exitCode);
        Assert.StartsWith("Ecnanib cannot start.", errors);
        Assert.Contains(Path.Combine(contentRoot.Path, "appsettings.Staging.json"), errors);
        Assert.Contains("not valid JSON at line 2", errors);
        Assert.DoesNotContain(Marker, errors);
    }

    [Theory]
    [InlineData("{ \"Database\": { \"ConnectionString\": \"SECRET-MARKER\" \n \"Oops\": tru", "not valid JSON at line 2")]
    [InlineData("{ \"Limits\": { \"Key\": \"SECRET-MARKER\" }, \"limits\": { \"key\": 1 } }", "no key appears twice")]
    [InlineData("[ \"SECRET-MARKER\" ]", "one JSON object")]
    public void A_file_that_is_not_a_JSON_object_stops_the_application_without_being_quoted(string text, string reported)
    {
        // The host reads its files while it is created, and fails on this one itself. The
        // application still refuses cleanly.
        using var contentRoot = new SettingsDirectory(text);

        var (exitCode, errors) = Run(contentRoot);

        Assert.Equal(1, exitCode);
        Assert.StartsWith("Ecnanib cannot start.", errors);
        Assert.Contains(contentRoot.SettingsPath, errors);
        Assert.Contains(reported, errors);
        Assert.DoesNotContain(Marker, errors);
    }

    [Fact]
    public void The_test_host_does_not_start_either()
    {
        // On a database it could migrate, so that only the file is in its way.
        using var contentRoot = new SettingsDirectory(SettingsJson.Valid().OnTestServer().With("Email:Port", 0));
        using var application = new EcnanibApplicationFactory(contentRoot);

        Assert.ThrowsAny<Exception>(() => application.Services.GetRequiredService<IServiceProvider>());
    }

    /// <summary>Runs the application's entry point. It returns at once, because it refuses to start.</summary>
    private static (int ExitCode, string Errors) Run(SettingsDirectory contentRoot, params string[] args)
    {
        using var errors = new StringWriter();

        var exitCode = Program.Run([$"--contentRoot={contentRoot.Path}", .. args], errors);

        return (exitCode, errors.ToString());
    }
}
