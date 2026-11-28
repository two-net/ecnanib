using System.Globalization;
using System.Net;
using Npgsql;

namespace Ecnanib.Platform.Settings;

/// <summary>
/// Reads typed values from the configuration of the host and collects every problem it finds, so
/// the application can report all wrong keys at once (NFR-CFG-4).
/// </summary>
/// <remarks>
/// <para>
/// Keys are paths with <c>:</c> between levels, such as <c>Email:Port</c>, and ignore case, as
/// the configuration does. A read that fails records a problem and returns an empty value, so
/// reading continues; the caller discards the result when any problem was recorded. Problems name
/// the key and the rule, never the value.
/// </para>
/// <para>
/// The configuration holds every value as text, whichever source it came from, so a number or a
/// flag is read from text: <c>7</c> in a file and <c>7</c> in an environment variable are the
/// same. It also keeps less of a file than the file says. A list with nothing in it is the same
/// as empty text, and an object with nothing in it is the same as <c>null</c>.
/// </para>
/// </remarks>
internal sealed class SettingsReader
{
    private const char Separator = ':';

    private enum Kind
    {
        /// <summary>Text, a number, or a flag, as text that is not empty.</summary>
        Value,

        /// <summary>Empty text, or a list with nothing in it.</summary>
        Empty,

        /// <summary><c>null</c>, or an object with nothing in it.</summary>
        Nothing,

        /// <summary>An object or a list that holds something.</summary>
        Section,
    }

    private readonly record struct Node(Kind Kind, string? Text);

    private readonly Dictionary<string, Node> _nodes = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, List<string>> _children = new(StringComparer.OrdinalIgnoreCase);
    private readonly List<string> _keysInOrder = [];

    // Keys the application asked for, with their parents. A key of a section that is not here is unknown.
    private readonly HashSet<string> _read = new(StringComparer.OrdinalIgnoreCase);

    // Keys already reported with the wrong shape. Whatever they contain is not reported again.
    private readonly HashSet<string> _closed = new(StringComparer.OrdinalIgnoreCase);

    // Optional objects that are there with nothing in them. What they must hold is reported key by key.
    private readonly HashSet<string> _presentAndEmpty = new(StringComparer.OrdinalIgnoreCase);

    // Sections that the platform fills as well. A key of one that the application did not ask for is left alone.
    private readonly HashSet<string> _shared = new(StringComparer.OrdinalIgnoreCase);

    private readonly List<SettingsProblem> _problems = [];

    /// <param name="configuration">
    /// The configuration of the host. Only the sections of <see cref="EcnanibSettings"/> are read
    /// from it: it also holds the host's own keys, and every environment variable of the process.
    /// </param>
    public SettingsReader(IConfiguration configuration)
    {
        foreach (var section in configuration.GetChildren())
        {
            if (EcnanibSettings.Sections.Contains(section.Key))
            {
                Add(section);
            }
        }
    }

    public IReadOnlyList<SettingsProblem> Problems => _problems;

    public static string Join(string parent, string child) => $"{parent}{Separator}{child}";

    public void Problem(string key, string rule)
    {
        var problem = new SettingsProblem(key, rule);
        if (!_problems.Contains(problem))
        {
            _problems.Add(problem);
        }
    }

    /// <summary>Required text that is not empty and is not a placeholder such as <c>&lt;the mail server&gt;</c>.</summary>
    public string Text(string key) =>
        TryScalar(key, "must be text", out var text) && IsFilledIn(key, text) ? text : string.Empty;

    /// <summary>Text that may be left out or left empty.</summary>
    public string? OptionalText(string key)
    {
        if (IsAbsent(key) || IsEmptyText(key))
        {
            return null;
        }

        var text = Text(key);
        return text.Length == 0 ? null : text;
    }

    /// <summary>True when an optional text key holds something, valid or not.</summary>
    public bool IsSet(string key) => !IsAbsent(key) && !IsEmptyText(key);

    public Secret SecretText(string key) => new(Text(key));

    public Secret? OptionalSecret(string key) => OptionalText(key) is { } text ? new Secret(text) : null;

    /// <summary>The connection to the PostgreSQL database, in the form the database driver reads.</summary>
    public Secret ConnectionString(string key)
    {
        var text = Text(key);
        if (text.Length == 0)
        {
            return new Secret(string.Empty);
        }

        try
        {
            _ = new NpgsqlConnectionStringBuilder(text);
        }
        catch (Exception)
        {
            // Whatever the driver objects to. Its own message can quote a piece of the text,
            // which holds the password, so it is not passed on.
            Problem(key, "must be a PostgreSQL connection string");
        }

        return new Secret(text);
    }

    /// <summary>A master encryption key: 32 random bytes in Base64, which is 256 bits (FR-KEY-6).</summary>
    public Secret MasterKey(string key)
    {
        var text = Text(key);
        if (text.Length == 0)
        {
            return new Secret(string.Empty);
        }

        Span<byte> decoded = stackalloc byte[64];
        if (!Convert.TryFromBase64String(text, decoded, out var length) || length != 32)
        {
            Problem(key, "must be 32 random bytes in Base64, which is a 256-bit key");
        }

        return new Secret(text);
    }

    public int WholeNumber(string key, int minimum = 1, int maximum = int.MaxValue)
    {
        var rule = maximum == int.MaxValue
            ? $"must be a whole number, {minimum} or more"
            : $"must be a whole number from {minimum} to {maximum}";

        if (!TryScalar(key, rule, out var text))
        {
            return 0;
        }

        if (!int.TryParse(text, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var number)
            || number < minimum
            || number > maximum)
        {
            Problem(key, rule);
            return 0;
        }

        return number;
    }

    /// <summary>One number that need not be whole, from the least to the most that it may be, both included.</summary>
    public decimal Number(string key, decimal minimum, decimal maximum)
    {
        var rule = $"must be a number from {Show(minimum)} to {Show(maximum)}";

        if (!TryDecimal(key, rule, out var number))
        {
            return 0m;
        }

        if (number < minimum || number > maximum)
        {
            Problem(key, rule);
            return 0m;
        }

        return number;
    }

    public bool Flag(string key)
    {
        const string rule = "must be true or false";

        if (!TryScalar(key, rule, out var text))
        {
            return false;
        }

        if (!bool.TryParse(text, out var flag))
        {
            Problem(key, rule);
        }

        return flag;
    }

    /// <summary>An absolute http or https address.</summary>
    public Uri Url(string key)
    {
        var text = Text(key);
        if (text.Length > 0)
        {
            if (Uri.TryCreate(text, UriKind.Absolute, out var url)
                && (url.Scheme == Uri.UriSchemeHttp || url.Scheme == Uri.UriSchemeHttps))
            {
                return url;
            }

            Problem(key, "must be an absolute http or https address");
        }

        return new Uri("about:blank");
    }

    /// <summary>An absolute address that is reached over TLS: <c>https</c>, and nothing else (NFR-SEC-1).</summary>
    public Uri HttpsUrl(string key)
    {
        var text = Text(key);
        if (text.Length > 0)
        {
            if (Uri.TryCreate(text, UriKind.Absolute, out var url) && url.Scheme == Uri.UriSchemeHttps)
            {
                return url;
            }

            Problem(key, "must be an absolute https address");
        }

        return new Uri("about:blank");
    }

    /// <summary>
    /// An absolute address of a WebSocket that is reached over TLS, <c>wss</c>, which may be
    /// left out or left empty: there is none then. What is sent to it may hold a credential, so
    /// <c>ws</c> is taken for an address of this machine alone.
    /// </summary>
    public Uri? OptionalSocketUrl(string key)
    {
        if (OptionalText(key) is not { } text)
        {
            return null;
        }

        if (Uri.TryCreate(text, UriKind.Absolute, out var url)
            && (url.Scheme == Uri.UriSchemeWss || (url.Scheme == Uri.UriSchemeWs && url.IsLoopback)))
        {
            return url;
        }

        Problem(key, "must be an absolute wss address, or be left empty");

        return null;
    }

    public string EmailAddress(string key)
    {
        var text = Text(key);
        if (text.Length > 0 && !LooksLikeEmailAddress(text))
        {
            Problem(key, "must be an email address");
            return string.Empty;
        }

        return text;
    }

    public IPAddress IpAddress(string key)
    {
        var text = Text(key);
        if (text.Length > 0)
        {
            if (IPAddress.TryParse(text, out var address))
            {
                return address;
            }

            Problem(key, "must be an IP address");
        }

        return IPAddress.None;
    }

    /// <summary>One of the names of <typeparamref name="T"/>, in any letter case.</summary>
    public T Choice<T>(string key)
        where T : struct, Enum
    {
        var text = Text(key);
        if (text.Length == 0)
        {
            return default;
        }

        foreach (var name in Enum.GetNames<T>())
        {
            if (name.Equals(text, StringComparison.OrdinalIgnoreCase))
            {
                return Enum.Parse<T>(name);
            }
        }

        Problem(key, $"must be one of: {string.Join(", ", Enum.GetNames<T>())}");
        return default;
    }

    /// <summary>Three numbers in the order minimum, default, maximum, each above and up to the given limits.</summary>
    public Bounded<decimal> Bounds(string key, decimal above, decimal upTo) =>
        ThreeValues<decimal>(key, item => Within(item, above, upTo));

    /// <summary>Two numbers in the order minimum, default, each above and up to the given limits.</summary>
    public Floored<decimal> Floor(string key, decimal above, decimal upTo)
    {
        var items = List(key);
        if (IsAbsent(key) || _closed.Contains(key))
        {
            return default;
        }

        if (items.Count != 2)
        {
            Problem(key, "must be a list of two numbers: minimum, default");
            _closed.Add(key);
            return default;
        }

        var minimum = Within(items[0], above, upTo);
        var @default = Within(items[1], above, upTo);
        if (minimum is null || @default is null)
        {
            return default;
        }

        if (minimum.Value > @default.Value)
        {
            Problem(key, "must be in the order minimum, default");
        }

        return new Floored<decimal>(minimum.Value, @default.Value);
    }

    /// <summary>Three whole numbers in the order minimum, default, maximum, each within the given range.</summary>
    public Bounded<int> WholeBounds(string key, int minimum, int maximum)
    {
        return ThreeValues<int>(key, item =>
        {
            var before = _problems.Count;
            var number = WholeNumber(item, minimum, maximum);
            return _problems.Count == before ? number : null;
        });
    }

    /// <summary>
    /// The keys of the items of a required list, in order. Each item is then read like any other
    /// key. <paramref name="emptyRule"/>, when given, is the problem reported for an empty list.
    /// </summary>
    public IReadOnlyList<string> List(string key, string? emptyRule = null)
    {
        const string rule = "must be a list";

        if (IsAbsent(key))
        {
            ReportMissing(key);
            return [];
        }

        var positions = _children[key];
        switch (_nodes[key].Kind)
        {
            // Text that is not empty is no list. Neither is an object, whose keys are names:
            // the configuration keeps the items of a list under their positions.
            case Kind.Value:
            case Kind.Section when !positions.All(IsPosition):
                WrongShape(key, rule);
                return [];
        }

        if (positions.Count == 0 && emptyRule is not null)
        {
            Problem(key, emptyRule);
        }

        return [.. positions.Select(position => Join(key, position))];
    }

    /// <summary>
    /// The names of the entries of a required object whose names are chosen in the file, such as
    /// the master keys. The key of an entry is <see cref="Join"/> of <paramref name="key"/> and
    /// its name. <paramref name="emptyRule"/>, when given, is the problem reported when the object
    /// has no entries.
    /// </summary>
    public IReadOnlyList<string> Map(string key, string? emptyRule = null)
    {
        MarkRead(key);

        if (!_nodes.TryGetValue(key, out var node))
        {
            ReportMissing(key);
            return [];
        }

        if (node.Kind is Kind.Value or Kind.Empty)
        {
            WrongShape(key, "must be an object");
            return [];
        }

        var names = _children[key];
        if (names.Count == 0 && emptyRule is not null)
        {
            Problem(key, emptyRule);
        }

        return names;
    }

    /// <summary>True when an optional object is present, with or without anything in it.</summary>
    public bool Has(string key)
    {
        MarkRead(key);

        if (!_nodes.TryGetValue(key, out var node))
        {
            return false;
        }

        switch (node.Kind)
        {
            case Kind.Section:
                return true;

            case Kind.Nothing:
                _presentAndEmpty.Add(key);
                return true;

            default:
                WrongShape(key, "must be an object");
                return false;
        }
    }

    /// <summary>
    /// Says that the platform fills a section as well, as it fills <c>ConnectionStrings</c> from
    /// the variables that a hosting platform sets. A key of it that the application did not ask
    /// for is then not reported as unknown.
    /// </summary>
    public void SharedWithThePlatform(string section) => _shared.Add(section);

    /// <summary>Reports a problem when the same item appears twice in a list, ignoring case.</summary>
    public void Distinct(string key, IEnumerable<string> items)
    {
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        if (items.Where(item => item.Length > 0).Any(item => !seen.Add(item)))
        {
            Problem(key, "must not list the same item twice");
        }
    }

    /// <summary>
    /// Reports every key of a section that the application did not ask for. Call it last. A key
    /// inside an unknown or wrongly shaped key is not reported again.
    /// </summary>
    /// <remarks>
    /// A key beside the sections is not reported. The configuration has the host's own keys
    /// there, such as <c>AllowedHosts</c> and <c>Kestrel</c>, and one for every environment
    /// variable of the process.
    /// </remarks>
    public void ReportUnknownKeys()
    {
        foreach (var key in _keysInOrder)
        {
            if (_read.Contains(key))
            {
                continue;
            }

            var reportedWithParent = Parents(key).Any(parent =>
                _closed.Contains(parent) || _shared.Contains(parent) || (_nodes.ContainsKey(parent) && !_read.Contains(parent)));

            if (!reportedWithParent)
            {
                Problem(key, "is not a known setting");
            }
        }
    }

    private void Add(IConfigurationSection section)
    {
        var key = section.Path;
        var children = section.GetChildren().ToList();

        // What a key holds beside its children is not looked at. A variable of the process that
        // has the name of a section, as EMAIL has, is text at a key whose settings are below it.
        var node = (children.Count, section.Value) switch
        {
            ( > 0, _) => new Node(Kind.Section, null),
            (_, null) => new Node(Kind.Nothing, null),
            (_, "") => new Node(Kind.Empty, string.Empty),
            (_, var text) => new Node(Kind.Value, text),
        };

        _nodes.Add(key, node);
        _keysInOrder.Add(key);
        _children[key] = [.. children.Select(child => child.Key)];

        foreach (var child in children)
        {
            Add(child);
        }
    }

    private bool TryScalar(string key, string rule, out string text)
    {
        text = string.Empty;

        if (IsAbsent(key))
        {
            ReportMissing(key);
            return false;
        }

        var node = _nodes[key];
        if (node.Kind == Kind.Section)
        {
            WrongShape(key, rule);
            return false;
        }

        text = node.Text ?? string.Empty;
        return true;
    }

    private bool TryDecimal(string key, string rule, out decimal number)
    {
        number = 0;

        if (!TryScalar(key, rule, out var text))
        {
            return false;
        }

        if (!decimal.TryParse(text, NumberStyles.Float, CultureInfo.InvariantCulture, out number))
        {
            Problem(key, rule);
            return false;
        }

        return true;
    }

    private bool IsFilledIn(string key, string text)
    {
        if (string.IsNullOrWhiteSpace(text))
        {
            Problem(key, "must not be empty");
            return false;
        }

        if (text.StartsWith('<') && text.EndsWith('>'))
        {
            Problem(key, "still holds a placeholder");
            return false;
        }

        return true;
    }

    /// <summary>A number of a list, above and up to the given limits, or null when it is none.</summary>
    private decimal? Within(string item, decimal above, decimal upTo)
    {
        var rule = $"must be a number above {Show(above)} and at most {Show(upTo)}";

        if (!TryDecimal(item, rule, out var number))
        {
            return null;
        }

        if (number <= above || number > upTo)
        {
            Problem(item, rule);
            return null;
        }

        return number;
    }

    private Bounded<T> ThreeValues<T>(string key, Func<string, T?> read)
        where T : struct, IComparable<T>
    {
        var items = List(key);
        if (IsAbsent(key) || _closed.Contains(key))
        {
            return default;
        }

        if (items.Count != 3)
        {
            Problem(key, "must be a list of three numbers: minimum, default, maximum");
            _closed.Add(key);
            return default;
        }

        var minimum = read(items[0]);
        var @default = read(items[1]);
        var maximum = read(items[2]);
        if (minimum is null || @default is null || maximum is null)
        {
            return default;
        }

        if (minimum.Value.CompareTo(@default.Value) > 0 || @default.Value.CompareTo(maximum.Value) > 0)
        {
            Problem(key, "must be in the order minimum, default, maximum");
        }

        return new Bounded<T>(minimum.Value, @default.Value, maximum.Value);
    }

    /// <summary>True when the configuration has no such key, or nothing at it. Either way it now counts as asked for.</summary>
    private bool IsAbsent(string key)
    {
        MarkRead(key);

        return !_nodes.TryGetValue(key, out var node) || node.Kind == Kind.Nothing;
    }

    private void MarkRead(string key)
    {
        _read.Add(key);
        foreach (var parent in Parents(key))
        {
            _read.Add(parent);
        }
    }

    private bool IsEmptyText(string key) =>
        _nodes.TryGetValue(key, out var node) && node.Kind == Kind.Empty;

    /// <summary>Reports the highest missing level once, so a missing section is one problem, not one per key.</summary>
    private void ReportMissing(string key)
    {
        foreach (var level in Parents(key).Reverse().Append(key))
        {
            if (!_nodes.TryGetValue(level, out var node)
                || (node.Kind == Kind.Nothing && !_presentAndEmpty.Contains(level)))
            {
                Problem(level, "is required");
                return;
            }

            if (level != key && node.Kind is Kind.Value or Kind.Empty)
            {
                Problem(level, "must be an object");
                return;
            }
        }
    }

    private void WrongShape(string key, string rule)
    {
        Problem(key, rule);
        _closed.Add(key);
    }

    /// <summary>The keys above a key, nearest first: for <c>A:B:C</c>, <c>A:B</c> then <c>A</c>.</summary>
    private static IEnumerable<string> Parents(string key)
    {
        for (var end = key.LastIndexOf(Separator); end > 0; end = key.LastIndexOf(Separator, end - 1))
        {
            yield return key[..end];
        }
    }

    /// <summary>True for the name that the configuration keeps an item of a list under: its position.</summary>
    private static bool IsPosition(string name) =>
        int.TryParse(name, NumberStyles.None, CultureInfo.InvariantCulture, out _);

    private static bool LooksLikeEmailAddress(string text)
    {
        var at = text.IndexOf('@');
        return at > 0
            && at == text.LastIndexOf('@')
            && at < text.Length - 1
            && !text.Any(char.IsWhiteSpace);
    }

    private static string Show(decimal number) => number.ToString(CultureInfo.InvariantCulture);
}
