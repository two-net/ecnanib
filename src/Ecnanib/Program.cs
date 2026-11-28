using Ecnanib.Accounts;
using Ecnanib.Agents;
using Ecnanib.AiProviderGateway;
using Ecnanib.Api;
using Ecnanib.Catalog;
using Ecnanib.Credentials;
using Ecnanib.DecisionEngine;
using Ecnanib.ExchangeGateway;
using Ecnanib.Experience;
using Ecnanib.Notifications;
using Ecnanib.Platform;
using Ecnanib.Platform.Logging;
using Ecnanib.Platform.Performance;
using Ecnanib.Platform.Persistence;
using Ecnanib.Platform.Security;
using Ecnanib.Platform.Settings;
using Ecnanib.RiskGuard;
using Ecnanib.WebUi;

/// <summary>
/// The composition root. Ecnanib is one process: every component registers here, and the jobs
/// a component registers run in this same host, on the platform's scheduler. The rules are in
/// docs/architecture.md and docs/background-work.md.
/// </summary>
/// <remarks>
/// This is a class with a Main method, not top-level statements, because the architecture tests
/// cannot see into the method that top-level statements compile to.
/// </remarks>
public class Program
{
    public static int Main(string[] args) => Run(args, Console.Error);

    /// <summary>
    /// Runs the application until it is stopped. When the configuration is invalid it does
    /// not start: it writes which keys are wrong to <paramref name="errors"/>,
    /// without their values, and returns a non-zero exit code (NFR-CFG-4). It also returns a
    /// non-zero exit code when an error stops the application, after logging it (NFR-LOG-6). A
    /// database that cannot be migrated is such an error: the application does not start (NFR-DAT-3).
    /// </summary>
    /// <remarks>
    /// <para>
    /// <b>It starts in an order</b> (NFR-REL-3): the database is migrated, then the host starts,
    /// and its scheduler settles the orders and reconciles the agents with the exchange before
    /// it starts any other job, the cycles among them. See "Starting" in docs/reliability.md.
    /// </para>
    /// <para>
    /// <b>It stops in an order</b> (NFR-REL-5): the scheduler stops the cycles that run, waits
    /// for them, and settles what they left with the exchange, within the time that the
    /// configuration file gives the application to stop in. See "Stopping" in docs/reliability.md.
    /// </para>
    /// </remarks>
    public static int Run(string[] args, TextWriter errors)
    {
        // Settings come from the host's configuration, as any ASP.NET Core application has it. See docs/configuration.md.
        WebApplicationBuilder builder;
        try
        {
            builder = PlatformModule.CreateBuilder(args);
        }
        catch (InvalidSettingsException invalid)
        {
            errors.WriteLine("Ecnanib cannot start.");
            errors.WriteLine(invalid.Message);
            return 1;
        }

        // Components, in dependency order, leaves first.
        builder.Services
            .AddAccounts()
            .AddAiProviderGateway()
            .AddExchangeGateway()
            .AddRiskGuard()
            .AddNotifications()
            .AddCatalog()
            .AddExperience()
            .AddCredentials()
            .AddAgents()
            .AddDecisionEngine()
            .AddWebUi()
            .AddApi();

        var app = builder.Build();

        // Configure the HTTP request pipeline. The rules for TLS, cookies, and what a browser is
        // told to refuse are in docs/security.md. First, so that every answer carries them: no
        // script or style that is not the application's own, and no frame around it.
        app.UseBrowserDefenses();

        // Every cookie is sent only over TLS and is hidden from scripts, whoever sets it.
        app.UseCookiePolicy();

        // Correlation comes next, so that everything after it, authentication and error handling
        // included, logs with the request's properties.
        app.UseRequestCorrelation();

        // How long a screen takes to answer is measured from here on, with everything below:
        // who is signed in, the page, and what an error is answered with (NFR-PRF-1). See
        // docs/performance.md.
        app.UseScreenTiming();

        // Who is signed in, and then the user as a property of what the request logs. The handler
        // of Accounts does not fail a request here, ahead of the error handling: see docs/accounts.md.
        app.UseAuthentication();
        app.UseUserCorrelation();

        if (!app.Environment.IsDevelopment())
        {
            // An unhandled error is logged once, under a reference id, by the platform. The API
            // answers with that id as JSON, and every other request gets the error page.
            app.UseExceptionHandler(new ExceptionHandlerOptions
            {
                ExceptionHandlingPath = "/Error",
                CreateScopeForErrors = true,

                // The middleware would log the error a second time, without the reference id.
                SuppressDiagnosticsCallback = _ => true,
            });

            // Not in development, where a browser would remember it for every project on localhost.
            app.UseHsts();
        }
        app.UseStatusCodePagesWithReExecute("/not-found", createScopeForStatusCodePages: true);

        // A request over plain HTTP is sent on to TLS, and is not served.
        app.UseHttpsRedirection();

        // A page for signed-in users sends a visitor to sign in.
        app.UseAuthorization();
        app.UseAntiforgery();

        app.MapStaticAssets();
        app.MapApi();
        app.MapWebUi();

        // The same as app.Run(), except that an error which stops the application is logged
        // while the log outputs are still open.
        try
        {
            // Pending migrations are applied first. Requests are served and scheduled work is
            // started only by app.Start(), so neither can meet a database that is behind.
            app.MigrateDatabase();

            // Then the stored secrets that an earlier master key encrypted are encrypted again
            // with the active one. The active key changes only with a start, so this is when
            // there is something to do. It does not keep the application from starting.
            app.ReencryptStoredSecrets();

            // Starting the host starts the scheduler, which runs what settles and what
            // reconciles first, and then everything else on its schedule (NFR-REL-3).
            app.Start();

            // Returns once the application was told to stop and has stopped: the scheduler
            // has ended its runs and done what is done last, or the time to stop in is over
            // (NFR-REL-5).
            app.WaitForShutdown();

            return 0;
        }
        catch (Exception error)
        {
            app.Logger.LogCritical(error, "Ecnanib stopped because of an unhandled error");

            return 1;
        }
        finally
        {
            app.DisposeAsync().AsTask().GetAwaiter().GetResult();
        }
    }
}
