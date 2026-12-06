namespace Ecnanib.Tests.Accessibility;

/// <summary>
/// Serves the application with the people of <see cref="AccessibilityWorld"/> and what they
/// have, on a port of this machine, for whoever wants to look at its screens in a browser of
/// their own: every screen has something to show there, without a key of anyone. A run that
/// was not told to serves nothing, and the test is skipped, as the tests that drive a browser
/// are. See docs/accessibility.md.
/// </summary>
/// <remarks>
/// Set <c>ECNANIB_SERVE</c> to the path of a file. The address that the application listens at
/// is written into it, and the application answers until the file is deleted, and for an hour
/// at the most. The people sign in with <c>AccountsApplication.Password</c>: the user is
/// <see cref="AccessibilityWorld.User"/>, the operator <see cref="AccessibilityWorld.Operator"/>.
/// </remarks>
public class SeededWorldServes
{
    /// <summary>The variable that tells a run to serve the application, and names the file that says where.</summary>
    public const string Variable = "ECNANIB_SERVE";

    [Fact]
    public async Task The_application_answers_with_its_people_until_it_is_told_to_stop()
    {
        var file = Environment.GetEnvironmentVariable(Variable);

        Assert.SkipWhen(
            string.IsNullOrWhiteSpace(file),
            $"Set {Variable} to the path of a file to have the application serve its seeded people on a port of this machine.");

        using var world = await AccessibilityWorld.SeededAsync(listens: true);

        await File.WriteAllTextAsync(file!, world.ListeningAt.ToString(), TestContext.Current.CancellationToken);

        var until = DateTime.UtcNow.AddHours(1);

        while (File.Exists(file) && DateTime.UtcNow < until)
        {
            await Task.Delay(TimeSpan.FromSeconds(1), TestContext.Current.CancellationToken);
        }
    }
}
