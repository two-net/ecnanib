using System.Text;
using Ecnanib.Tests.Logging;

[assembly: AssemblyFixture(typeof(QuietConsole))]

namespace Ecnanib.Tests.Logging;

/// <summary>
/// Keeps what the applications of the tests log to the console out of the output of a run: from
/// before the first test to after the last, the standard output of the test process leads
/// nowhere.
/// </summary>
/// <remarks>
/// A valid file has the console output, so nearly every application of a test writes each event
/// twice: to its file, which the tests read, and to the console, which belongs to the whole test
/// process and which nobody reads. <c>dotnet test</c> keeps what the process wrote there, and
/// prints all of it once a test has failed: tens of megabytes behind the one failure, more than
/// the log of a workflow run shows. The results of the tests do not go this way, so nothing of
/// them is lost. A test that is about the console puts a writer of its own in its place for as
/// long as it reads: see <see cref="ConsoleCapture"/>.
/// </remarks>
public sealed class QuietConsole : IDisposable
{
    private readonly TextWriter _before = Console.Out;

    public QuietConsole() => Console.SetOut(new Nowhere(_before.Encoding));

    public void Dispose() => Console.SetOut(_before);

    /// <summary>A writer that keeps nothing, in the encoding of the writer that it stands in for.</summary>
    private sealed class Nowhere(Encoding encoding) : TextWriter
    {
        public override Encoding Encoding => encoding;

        public override void Write(char value)
        {
        }

        public override void Write(char[] buffer, int index, int count)
        {
        }

        public override void Write(ReadOnlySpan<char> buffer)
        {
        }

        public override void Write(string? value)
        {
        }
    }
}
