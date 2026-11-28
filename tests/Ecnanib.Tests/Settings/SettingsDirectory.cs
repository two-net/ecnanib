using Ecnanib.Platform.Settings;
using Microsoft.Extensions.Configuration;

namespace Ecnanib.Tests.Settings;

/// <summary>
/// A temporary content root for one test, holding the configuration file the test wants. No test
/// runs the application against the file in the project folder.
/// </summary>
internal sealed class SettingsDirectory : IDisposable
{
    /// <summary>The file that a host reads first, in its content root.</summary>
    public const string FileName = "appsettings.json";

    public SettingsDirectory(string? settings = null)
    {
        if (settings is not null)
        {
            Write(FileName, settings);
        }
    }

    public SettingsDirectory(SettingsJson settings)
        : this(settings.ToString())
    {
    }

    public string Path { get; } = Directory.CreateTempSubdirectory("ecnanib-tests-").FullName;

    /// <summary>Where the application looks for its configuration file in this content root.</summary>
    public string SettingsPath => System.IO.Path.Combine(Path, FileName);

    public void Write(string name, string content) => File.WriteAllText(System.IO.Path.Combine(Path, name), content);

    /// <summary>
    /// Reads and validates the settings of the file, and of nothing else: no file of an
    /// environment, no environment variable, and no host. For a test of what a file may hold.
    /// What a host adds to the file is in <see cref="ConfigurationSourcesTests"/>.
    /// </summary>
    public EcnanibSettings Load() =>
        EcnanibSettings.Load(new ConfigurationBuilder().AddJsonFile(SettingsPath, optional: true).Build());

    public void Dispose() => Directory.Delete(Path, recursive: true);
}
