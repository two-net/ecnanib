using Ecnanib.Platform;
using Ecnanib.Platform.Settings;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Hosting;
using Microsoft.Extensions.Configuration;
using Microsoft.Extensions.Configuration.Json;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Options;

namespace Ecnanib.Tests.Settings;

/// <summary>
/// The settings come from the configuration of the host, and the host has it from where any
/// ASP.NET Core application has it: <c>appsettings.json</c>, the file of the environment over it,
/// environment variables over the files, and command-line arguments over all of them (NFR-CFG-1,
/// NFR-CFG-2). The variables that the runtime platform defines for itself keep their default
/// behavior (NFR-CFG-3).
/// </summary>
/// <remarks>
/// A variable of the process reaches every host that is made while it is set. So these tests run
/// when no other test does.
/// </remarks>
[Collection(ProcessEnvironmentCollection.Name)]
public sealed class ConfigurationSourcesTests : IDisposable
{
    private const string Key = "Limits:MaxAgentsPerUser";
    private const int FromTheFile = 7;

    private readonly SettingsDirectory _contentRoot = new(SettingsJson.Valid().With(Key, FromTheFile));
    private readonly List<IDisposable> _made = [];

    public void Dispose()
    {
        foreach (var made in _made)
        {
            made.Dispose();
        }

        _contentRoot.Dispose();
    }

    [Fact]
    public void The_configuration_is_the_one_that_the_host_makes_with_nothing_added_and_nothing_taken_out()
    {
        _contentRoot.Write("appsettings.Staging.json", "{}");
        string[] args = [$"--contentRoot={_contentRoot.Path}", "--applicationName=Ecnanib", "--environment=Staging"];

        var stock = WebApplication.CreateBuilder(args);
        _made.Add(stock.Configuration);

        var builder = CreateBuilder("Staging");

        Assert.Equal(stock.Configuration.Sources.Select(Described), builder.Configuration.Sources.Select(Described));

        // Among them the two files, which the host reads again when they are saved.
        var files = builder.Configuration.Sources.OfType<JsonConfigurationSource>().ToList();
        Assert.Contains(files, file => file is { Path: "appsettings.json", ReloadOnChange: true });
        Assert.Contains(files, file => file is { Path: "appsettings.Staging.json", ReloadOnChange: true });

        // The settings are in the configuration, as those of any application are.
        Assert.Equal("7", builder.Configuration[Key]);
    }

    [Theory]
    [InlineData("appsettings.Staging.json")]
    [InlineData("Ecnanib.settings.json")]
    [InlineData("Ecnanib.settings.Staging.json")]
    public void A_file_that_the_host_reads_after_appsettings_json_is_laid_over_it(string name)
    {
        _contentRoot.Write(name, """{ "Limits": { "MaxAgentsPerUser": 9 } }""");

        var limits = Settings(CreateBuilder("Staging")).Limits;

        // The key that the file names, and every other key as appsettings.json has it.
        Assert.Equal(9, limits.MaxAgentsPerUser);
        Assert.Equal(400, limits.SignIn.PerClient);
    }

    [Fact]
    public void The_file_of_another_environment_is_not_read()
    {
        _contentRoot.Write("appsettings.Staging.json", """{ "Limits": { "MaxAgentsPerUser": 9 } }""");

        Assert.Equal(FromTheFile, Settings(CreateBuilder("Production")).Limits.MaxAgentsPerUser);
    }

    [Fact]
    public void A_list_is_laid_over_a_list_item_by_item()
    {
        // As the configuration of any application does it: an item takes the place of the item
        // at its position, and a shorter list leaves the rest of the longer one.
        _contentRoot.Write(
            "appsettings.Staging.json",
            """{ "Binance": { "Symbols": [ "ETHUSDT" ] }, "Application": { "RestrictedCountries": [] } }""");

        var settings = Settings(CreateBuilder("Staging"));

        Assert.Equal(["ETHUSDT", "SOLUSDT"], settings.Binance.Symbols);
        Assert.Equal(["AQ", "BV"], settings.Application.RestrictedCountries);
    }

    [Fact]
    public void An_environment_variable_goes_over_the_files()
    {
        _contentRoot.Write("appsettings.Staging.json", """{ "Limits": { "MaxAgentsPerUser": 9 } }""");
        using var variable = new EnvironmentVariable("Limits__MaxAgentsPerUser", "11");

        Assert.Equal(11, Settings(CreateBuilder("Staging")).Limits.MaxAgentsPerUser);
    }

    [Fact]
    public void A_command_line_argument_goes_over_everything()
    {
        _contentRoot.Write("appsettings.Staging.json", """{ "Limits": { "MaxAgentsPerUser": 9 } }""");
        using var variable = new EnvironmentVariable("Limits__MaxAgentsPerUser", "11");

        Assert.Equal(12, Settings(CreateBuilder("Staging", $"--{Key}=12")).Limits.MaxAgentsPerUser);
    }

    [Fact]
    public void A_connection_string_that_a_hosting_platform_gives_is_taken()
    {
        // The section is the one a .NET host fills from such variables, and a hosting platform
        // sets them. One that is not this application's is in nobody's way.
        using var own = new EnvironmentVariable("CUSTOMCONNSTR_EcnanibDbContext", "Host=elsewhere.example;Database=elsewhere");
        using var other = new EnvironmentVariable("CUSTOMCONNSTR_Reporting", "Host=reports.example");

        var settings = Settings(CreateBuilder("Production"));

        Assert.Equal("Host=elsewhere.example;Database=elsewhere", settings.ConnectionStrings.EcnanibDbContext.Reveal());
    }

    [Fact]
    public void A_wrong_value_stops_the_application_whichever_source_it_is_from()
    {
        _contentRoot.Write("appsettings.Staging.json", """{ "Email": { "Port": 0 } }""");
        using var variable = new EnvironmentVariable("Limits__MaxAgents", "3");

        var invalid = Assert.Throws<InvalidSettingsException>(() => CreateBuilder("Staging", "--Retention:AuditDays=never"));

        Assert.Equal(
            [
                new SettingsProblem("Email:Port", "must be a whole number from 1 to 65535"),
                new SettingsProblem("Retention:AuditDays", "must be a whole number from 1 to 36500"),
                new SettingsProblem("Limits:MaxAgents", "is not a known setting"),
            ],
            invalid.Problems);
    }

    [Fact]
    public void The_hosts_own_keys_for_log_levels_are_not_in_the_Logging_section()
    {
        // The section is the application's, with its own keys: MinimumLevel, Overrides, and
        // Outputs. A level that is written the host's way would change nothing, so it is
        // reported, and nobody takes it for a level that is in force.
        using var variable = new EnvironmentVariable("Logging__LogLevel__Default", "Trace");

        var invalid = Assert.Throws<InvalidSettingsException>(() => CreateBuilder("Production"));

        Assert.Equal([new SettingsProblem("Logging:LogLevel", "is not a known setting")], invalid.Problems);
    }

    [Fact]
    public void The_platforms_own_variables_keep_their_default_behavior()
    {
        using var environment = new EnvironmentVariable("ASPNETCORE_ENVIRONMENT", "Staging");
        using var urls = new EnvironmentVariable("ASPNETCORE_URLS", "http://localhost:5005");
        using var server = new EnvironmentVariable("ASPNETCORE_Kestrel__Limits__MaxRequestBodySize", "1024");
        _contentRoot.Write("appsettings.Staging.json", """{ "Limits": { "MaxAgentsPerUser": 9 } }""");

        var builder = CreateBuilder(environment: null);

        // The name of the environment, and with it the file of the environment.
        Assert.True(builder.Environment.IsStaging());
        Assert.Equal(9, Settings(builder).Limits.MaxAgentsPerUser);

        Assert.Equal("http://localhost:5005", builder.Configuration[WebHostDefaults.ServerUrlsKey]);
        Assert.Equal("1024", builder.Configuration["Kestrel:Limits:MaxRequestBodySize"]);
    }

    [Fact]
    public void The_application_of_a_test_reads_the_file_of_its_environment()
    {
        // The whole application, on a database that it can migrate. The factory runs it in the
        // Development environment.
        using var contentRoot = new SettingsDirectory(SettingsJson.Valid().OnTestServer());
        contentRoot.Write("appsettings.Development.json", """{ "Limits": { "MaxAgentsPerUser": 9 } }""");
        using var application = new EcnanibApplicationFactory(contentRoot);

        Assert.Equal(9, application.Services.GetRequiredService<EcnanibSettings>().Limits.MaxAgentsPerUser);
        Assert.Equal(9, application.Services.GetRequiredService<LimitsSettings>().MaxAgentsPerUser);
    }

    [Fact]
    public void The_host_waits_for_the_application_to_stop_for_as_long_as_the_file_says_unless_the_platforms_own_variable_says()
    {
        using var contentRoot = new SettingsDirectory(SettingsJson.Valid().OnTestServer());

        // A minute and a half in the file of the tests: the cycles that run are stopped, and
        // what they left is settled with the exchange, within it (NFR-REL-5). The host's own
        // default is 30 seconds.
        using (var application = new EcnanibApplicationFactory(contentRoot))
        {
            Assert.Equal(TimeSpan.FromSeconds(90), application.Services.GetRequiredService<IOptions<HostOptions>>().Value.ShutdownTimeout);
        }

        // The platform has a variable of its own for this time. Where a deployment sets it,
        // it keeps its default behavior, as every variable of the platform does (NFR-CFG-3).
        using var variable = new EnvironmentVariable("DOTNET_SHUTDOWNTIMEOUTSECONDS", "200");
        using var other = new EcnanibApplicationFactory(contentRoot);

        Assert.Equal(TimeSpan.FromSeconds(200), other.Services.GetRequiredService<IOptions<HostOptions>>().Value.ShutdownTimeout);
    }

    /// <summary>
    /// The builder of the application, in the content root of the test. Nothing is started, and
    /// no database is reached. The application has its own name, as it has when it is run, which
    /// the host looks for <c>Ecnanib.settings.json</c> by.
    /// </summary>
    private WebApplicationBuilder CreateBuilder(string? environment, params string[] args)
    {
        string[] host = environment is null ? [] : [$"--environment={environment}"];

        var builder = PlatformModule.CreateBuilder(
            [$"--contentRoot={_contentRoot.Path}", "--applicationName=Ecnanib", .. host, .. args]);
        _made.Add(builder.Configuration);

        return builder;
    }

    /// <summary>The settings that the builder read, which it registered for the components.</summary>
    private static EcnanibSettings Settings(WebApplicationBuilder builder) =>
        (EcnanibSettings)builder.Services.Single(service => service.ServiceType == typeof(EcnanibSettings)).ImplementationInstance!;

    /// <summary>A source by its kind, and a file by its name as well.</summary>
    private static string Described(IConfigurationSource source) =>
        source is JsonConfigurationSource file ? $"{source.GetType().Name} {file.Path}" : source.GetType().Name;

    /// <summary>Sets an environment variable for the length of a test.</summary>
    private sealed class EnvironmentVariable : IDisposable
    {
        private readonly string _name;
        private readonly string? _before;

        public EnvironmentVariable(string name, string value)
        {
            _name = name;
            _before = Environment.GetEnvironmentVariable(name);
            Environment.SetEnvironmentVariable(name, value);
        }

        public void Dispose() => Environment.SetEnvironmentVariable(_name, _before);
    }
}

/// <summary>
/// The tests that set a variable of the process. They run one at a time, and while no other test
/// runs: a host that another test makes meanwhile would read the variable too.
/// </summary>
[CollectionDefinition(Name, DisableParallelization = true)]
public sealed class ProcessEnvironmentCollection
{
    public const string Name = "Process environment";
}
