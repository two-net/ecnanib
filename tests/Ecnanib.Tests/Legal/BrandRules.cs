using System.Reflection;
using System.Text.Json;
using System.Text.RegularExpressions;
using Ecnanib.WebUi.Layout;
using Microsoft.AspNetCore.Components;
using Mono.Cecil;
using Mono.Cecil.Cil;

namespace Ecnanib.Tests.Legal;

/// <summary>A text of the application that names a company behind a provider, or says what would have someone stand behind the service.</summary>
/// <param name="Type">The type that holds the text.</param>
/// <param name="Literal">The text, as the type holds it.</param>
/// <param name="Word">What of it the rule looks for.</param>
internal sealed record FoundWord(string Type, string Literal, string Word)
{
    public override string ToString() => $"{Type}: \"{Literal}\" says \"{Word}\"";
}

/// <summary>An element that shows a picture, where a type writes one to a page.</summary>
/// <param name="Type">The type that writes it.</param>
/// <param name="Element">The element.</param>
internal sealed record FoundPicture(string Type, string Element)
{
    public override string ToString() => $"{Type} writes <{Element}>";
}

/// <summary>A part of a drawing that takes what it shows from an address, where a type writes one to a page.</summary>
/// <param name="Type">The type that writes it.</param>
/// <param name="Element">The element of the drawing.</param>
/// <param name="Address">Where it takes what it shows from.</param>
internal sealed record FoundAddress(string Type, string Element, string Address)
{
    public override string ToString() => $"{Type} draws <{Element}> from {Address}";
}

/// <summary>A font that the application serves.</summary>
/// <param name="Family">The family that the stylesheet names it by.</param>
/// <param name="Weight">How heavy it is, as the stylesheet says it.</param>
internal sealed record ServedFont(string Family, int Weight);

/// <summary>What the types of an assembly hold, as the rule reads them.</summary>
/// <param name="Words">The texts that the rule looks for and that are not listed, in order.</param>
/// <param name="Pictures">The elements that show a picture.</param>
/// <param name="Addresses">The parts of a drawing that take what they show from an address.</param>
/// <param name="Listed">The listed texts that a type holds.</param>
/// <param name="Drawing">The types that write a drawing.</param>
internal sealed record ReadBrands(
    IReadOnlyList<FoundWord> Words,
    IReadOnlyList<FoundPicture> Pictures,
    IReadOnlyList<FoundAddress> Addresses,
    IReadOnlySet<string> Listed,
    IReadOnlySet<string> Drawing);

/// <summary>
/// How the application names the exchange and the AI providers, in one place (NFR-LEG-4): a
/// name is used only to say which one it is, nothing suggests that any of them stands behind
/// the service, and an official logo is used only where the terms of its brand allow it, which
/// is nowhere. The pages draw: icons, charts, the mark of the service, and the mark of a model,
/// each a drawing of the application's own, written into the page. No page shows a picture
/// that is loaded from an address, and the application serves none: only stylesheets, scripts,
/// and the fonts of the reference design. This file is the source of truth:
/// <c>docs/legal.md</c> explains the rule, and <see cref="BrandRuleTests"/> holds the
/// application to it.
/// </summary>
/// <remarks>
/// <para>
/// <b>The compiled application is read, and no page is asked for.</b> A word that a text class,
/// a notification, an email, or a prompt holds is a literal in what was compiled of it, and so
/// is the name of an element that a page writes. So the rule reads every type of the
/// application, with the parts that the compiler made of it, and finds a word wherever it is,
/// whether or not a test reaches the page that shows it.
/// </para>
/// <para>
/// <b>What the rule does not read.</b> What the database holds, such as the name of a provider,
/// which the model catalog seeds from a literal that is read. What the configuration file
/// holds, such as the name of the service and the addresses of the APIs. What a drawing looks
/// like: the rule finds a drawing that reaches for a file, and cannot tell a drawing that was
/// made to look like the mark of someone. And a sentence that says the same in other words:
/// the rule looks for words, and a person reads the texts and looks at the drawings. A change
/// to <see cref="Says"/> or to a list here is a decision, made where it shows.
/// </para>
/// </remarks>
internal static partial class BrandRules
{
    private const string Builder = "Microsoft.AspNetCore.Components.Rendering.RenderTreeBuilder";

    /// <summary>
    /// The companies behind the providers. A provider is named by what its models are called,
    /// "Claude", "Gemini", "GPT", and "Grok", as the specification names them, and the
    /// application says nothing of a company: that a company is named is what suggests that it
    /// has a part in the service.
    /// </summary>
    public static readonly IReadOnlyList<string> Companies = ["Anthropic", "Google", "OpenAI", "xAI"];

    /// <summary>
    /// What a mark of someone is called. No text of the application speaks of one: there is
    /// none to speak of.
    /// </summary>
    public static readonly IReadOnlyList<string> Marks = ["logo", "logos"];

    /// <summary>
    /// What would have the exchange or a provider stand behind the service, or the service be
    /// theirs, each as the word or the start of the words that say so.
    /// </summary>
    public static readonly IReadOnlyList<string> StandingBehind =
    [
        "partner", "endors", "sponsor", "affiliat", "official", "certified",
        "powered by", "approved by", "trusted by", "in association with",
    ];

    /// <summary>
    /// The texts that hold one of those words and name nobody, or say that nobody stands behind
    /// the service, each as the application holds it, with why. A text that is not listed is
    /// found.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> TextsThatAreListed = new Dictionary<string, string>
    {
        ["anthropic-version"] =
            "The name of a header that the API of Claude asks for with every call. It is sent to that API, and no page shows it.",

        ["googleSearch"] =
            "The name that the API of Gemini has for its live search, in a call that asks for it. It is sent to that API, and no page shows it.",

        [Screens.Independence] =
            "The sentence at the foot of every page. It uses the words to say that there is nothing of the kind. " +
            "LayoutPageTests holds its words.",
    };

    /// <summary>
    /// The elements that show a picture which is loaded from an address, or a page of someone
    /// else. A logo of someone is such a picture, so a page that writes none of these shows
    /// none. A drawing that the page writes itself, <c>svg</c>, is not among them: see
    /// <see cref="PartsThatLoadAPicture"/>.
    /// </summary>
    public static readonly IReadOnlyList<string> PictureElements =
        ["img", "picture", "object", "embed", "canvas", "video", "audio", "iframe"];

    /// <summary>The element of a drawing that the page writes itself.</summary>
    public const string Drawing = "svg";

    /// <summary>
    /// The parts of a drawing that load a picture from an address. A drawing that holds one is
    /// no drawing of the application's own.
    /// </summary>
    public static readonly IReadOnlyList<string> PartsThatLoadAPicture = ["image", "feimage"];

    /// <summary>
    /// The attributes by which a part of a drawing names what it takes from elsewhere. In a
    /// drawing of the application's own each names a part of the page itself, <c>#name</c>, and
    /// never a file.
    /// </summary>
    public static readonly IReadOnlyList<string> AttributesThatReach = ["href", "xlink:href"];

    /// <summary>
    /// What the application serves beside its pages, by the ending of the file, each with what
    /// it is. A picture is a file of another ending, so none is served.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, string> ServedFiles = new Dictionary<string, string>
    {
        [".css"] = "A stylesheet: the one of the pages, and the one of the styles that are written beside a component.",
        [".js"] = "A script: the ones of the application, and the ones of the framework that it is built with.",
        [".woff2"] = $"A font of the reference design: the six of {nameof(Fonts)}, and no other.",
    };

    /// <summary>
    /// The fonts that the application serves, by the address of each, with its family and its
    /// weight as the stylesheet of the pages declares it. They are the fonts of the reference
    /// design, each a work of others under <see cref="FontLicence"/>: see docs/dependencies.md.
    /// A font that is not listed fails <see cref="BrandRuleTests"/>.
    /// </summary>
    public static readonly IReadOnlyDictionary<string, ServedFont> Fonts = new Dictionary<string, ServedFont>
    {
        ["fonts/barlow-400.woff2"] = new("Barlow", 400),
        ["fonts/barlow-500.woff2"] = new("Barlow", 500),
        ["fonts/barlow-600.woff2"] = new("Barlow", 600),
        ["fonts/barlow-semi-condensed-600.woff2"] = new("Barlow Semi Condensed", 600),
        ["fonts/jetbrains-mono-400.woff2"] = new("JetBrains Mono", 400),
        ["fonts/jetbrains-mono-500.woff2"] = new("JetBrains Mono", 500),
    };

    /// <summary>Whose work each family is, as the notice at the top of the stylesheet of the pages names them.</summary>
    public static readonly IReadOnlyDictionary<string, string> FontAuthors = new Dictionary<string, string>
    {
        ["Barlow"] = "The Barlow Project Authors",
        ["Barlow Semi Condensed"] = "The Barlow Project Authors",
        ["JetBrains Mono"] = "The JetBrains Mono Project Authors",
    };

    /// <summary>The licence that the fonts are under, as the notice names it.</summary>
    public const string FontLicence = "SIL Open Font License 1.1";

    /// <summary>The types of the application, as the rule reads them.</summary>
    public static ReadBrands Application() =>
        Read(typeof(Program).Assembly, "Ecnanib", new HashSet<string>(TextsThatAreListed.Keys, StringComparer.Ordinal), withoutNamespace: true);

    /// <summary>The types of a namespace of an assembly, or of one under it, as the rule reads them.</summary>
    /// <param name="assembly">The assembly.</param>
    /// <param name="namespace">The namespace of the types.</param>
    /// <param name="listed">The texts that are listed.</param>
    /// <param name="withoutNamespace">Whether the types that are in no namespace are read as well: the one that starts the application is.</param>
    public static ReadBrands Read(Assembly assembly, string @namespace, IReadOnlySet<string> listed, bool withoutNamespace = false)
    {
        ArgumentNullException.ThrowIfNull(assembly);
        ArgumentNullException.ThrowIfNull(listed);

        var resolver = new DefaultAssemblyResolver();

        foreach (var folder in new[] { assembly, typeof(object).Assembly, typeof(IComponent).Assembly }
                     .Select(known => Path.GetDirectoryName(known.Location))
                     .Where(folder => !string.IsNullOrEmpty(folder))
                     .Distinct())
        {
            resolver.AddSearchDirectory(folder);
        }

        using var read = AssemblyDefinition.ReadAssembly(assembly.Location, new ReaderParameters { AssemblyResolver = resolver });

        var words = new List<FoundWord>();
        var pictures = new List<FoundPicture>();
        var addresses = new List<FoundAddress>();
        var listedAndThere = new HashSet<string>(StringComparer.Ordinal);
        var drawing = new HashSet<string>(StringComparer.Ordinal);

        var types = read.MainModule.Types
            .Where(type => IsWithin(type.Namespace, @namespace) || (withoutNamespace && IsOfTheCode(type)))
            .OrderBy(type => type.FullName, StringComparer.Ordinal);

        foreach (var type in types)
        {
            foreach (var part in WithNested(type))
            {
                // A constant is copied into whatever uses it, and stands here even when nothing does.
                foreach (var constant in part.Fields.Where(field => field.HasConstant).Select(field => field.Constant).OfType<string>())
                {
                    Hold(type.FullName, constant);
                }

                foreach (var method in part.Methods.Where(method => method.HasBody))
                {
                    var instructions = method.Body.Instructions;

                    // The elements that the method has opened and not closed yet, in the order
                    // that it writes them in: what it writes meanwhile is inside them.
                    var open = new List<string>();

                    for (var index = 0; index < instructions.Count; index++)
                    {
                        if (CallOnBuilder(instructions[index]) is { Name: "CloseElement" } && open.Count > 0)
                        {
                            open.RemoveAt(open.Count - 1);
                        }

                        if (instructions[index] is not { OpCode.Code: Code.Ldstr, Operand: string literal })
                        {
                            continue;
                        }

                        Hold(type.FullName, literal);

                        if (index + 1 < instructions.Count && CallOnBuilder(instructions[index + 1]) is { Name: "OpenElement" })
                        {
                            // The name of an element that is opened.
                            Opens(type.FullName, literal.ToLowerInvariant());
                            open.Add(literal.ToLowerInvariant());
                        }
                        else if (NamesAnAttribute(instructions, index))
                        {
                            // The name of an attribute, with what it is given: a text, or
                            // something that the page works out.
                            var given = index + 2 < instructions.Count
                                && instructions[index + 1] is { OpCode.Code: Code.Ldstr, Operand: string value }
                                && CallOnBuilder(instructions[index + 2]) is { Name: "AddAttribute" }
                                    ? value
                                    : null;

                            Gives(type.FullName, open.LastOrDefault() ?? string.Empty, literal.ToLowerInvariant(), given, open.Contains(Drawing));
                        }
                        else
                        {
                            // Markup that the page holds as it is.
                            HoldsMarkup(type.FullName, literal, open.Contains(Drawing));
                        }
                    }
                }
            }
        }

        return new ReadBrands(words, pictures, addresses, listedAndThere, drawing);

        void Hold(string type, string literal)
        {
            if (Says().Match(literal) is not { Success: true } said)
            {
                return;
            }

            if (listed.Contains(literal))
            {
                listedAndThere.Add(literal);
            }
            else
            {
                words.Add(new FoundWord(type, Shown(literal), said.Value));
            }
        }

        // An element that a page writes: a picture, a drawing, or a part of a drawing that
        // loads a picture.
        void Opens(string type, string element)
        {
            if (element == Drawing)
            {
                drawing.Add(type);
            }
            else if (PictureElements.Contains(element) || PartsThatLoadAPicture.Contains(element))
            {
                pictures.Add(new FoundPicture(type, element));
            }
        }

        // An attribute of an element that a page writes. Of a part of a drawing, what it names
        // is a part of the page itself, and what it is filled or filtered with likewise.
        void Gives(string type, string element, string name, string? given, bool inADrawing)
        {
            var ofADrawing = inADrawing || element == "use" || PartsThatLoadAPicture.Contains(element);

            if (ofADrawing && AttributesThatReach.Contains(name) && given?.StartsWith('#') != true)
            {
                addresses.Add(new FoundAddress(type, element, given ?? "an address that the page works out"));
            }
            else if (given is not null && ReachedFor(given) is { } address)
            {
                addresses.Add(new FoundAddress(type, element, address));
            }
        }

        // Markup that a page holds as it is: its elements, one after the other, each with its
        // attributes, and whether it stands inside a drawing.
        void HoldsMarkup(string type, string markup, bool inADrawing)
        {
            var drawings = inADrawing ? 1 : 0;

            foreach (Match tag in Tag().Matches(markup))
            {
                var element = tag.Groups["name"].Value.ToLowerInvariant();

                if (tag.Groups["closes"].Success)
                {
                    drawings -= element == Drawing && drawings > 0 ? 1 : 0;

                    continue;
                }

                Opens(type, element);
                drawings += element == Drawing ? 1 : 0;

                foreach (Match attribute in AttributeOfATag().Matches(tag.Groups["attributes"].Value))
                {
                    Gives(type, element, attribute.Groups["name"].Value.ToLowerInvariant(), attribute.Groups["value"].Value, drawings > 0);
                }
            }
        }
    }

    /// <summary>
    /// The files that the application serves which are of no listed kind, from the addresses
    /// that it serves a file at. A compressed copy is of the kind of what it is a copy of.
    /// </summary>
    /// <param name="addresses">The addresses.</param>
    public static IReadOnlyList<string> OfNoListedKind(IEnumerable<string> addresses) =>
    [
        .. addresses
            .Where(address => !ServedFiles.ContainsKey(Path.GetExtension(Uncompressed(address)).ToLowerInvariant()))
            .Distinct(StringComparer.Ordinal)
            .Order(StringComparer.Ordinal),
    ];

    /// <summary>
    /// The fonts among the addresses that the application serves a file at, each by the name of
    /// its file: without the fingerprint of its content.
    /// </summary>
    /// <param name="addresses">The addresses.</param>
    public static IReadOnlyList<string> FontsAmong(IEnumerable<string> addresses) =>
    [
        .. addresses
            .Select(FileOf)
            .Where(file => Path.GetExtension(file).Equals(".woff2", StringComparison.OrdinalIgnoreCase))
            .Distinct(StringComparer.Ordinal)
            .Order(StringComparer.Ordinal),
    ];

    /// <summary>
    /// The name of the file that an address serves: without the fingerprint that the build
    /// puts into the name for the content of the file, and without what marks a compressed copy.
    /// </summary>
    public static string FileOf(string address)
    {
        ArgumentNullException.ThrowIfNull(address);

        return Fingerprint().Replace(Uncompressed(address), string.Empty);
    }

    /// <summary>
    /// The addresses that the application serves a file at, as the build wrote them down beside
    /// what was built: the files of <c>wwwroot</c>, the styles that are written beside a
    /// component, and the scripts of the framework.
    /// </summary>
    public static IReadOnlyList<string> ServedAddresses()
    {
        var manifest = Path.Combine(AppContext.BaseDirectory, $"{typeof(Program).Assembly.GetName().Name}.staticwebassets.endpoints.json");

        using var read = JsonDocument.Parse(File.ReadAllText(manifest));

        return [.. read.RootElement.GetProperty("Endpoints").EnumerateArray().Select(endpoint => endpoint.GetProperty("Route").GetString()!)];
    }

    /// <summary>
    /// What a stylesheet loads that it may not: another stylesheet, and anything from an
    /// address but a listed font where a font is declared. What it says about itself, between
    /// the signs of a comment, loads nothing, and neither does what names a part of the page
    /// itself, as the filter of a stamp does: <c>url(#ink)</c>.
    /// </summary>
    /// <param name="styles">The stylesheet.</param>
    public static IReadOnlyList<string> LoadedBy(string styles)
    {
        var loaded = new List<string>();

        // Where a font is declared, a listed font may be loaded, and nothing else.
        var others = FontFace().Replace(Comment().Replace(styles, string.Empty), face =>
        {
            loaded.AddRange(Url().Matches(face.Value).Select(AddressOf).Where(address => !Fonts.ContainsKey(address)).Select(address => $"url({address})"));

            return string.Empty;
        });

        loaded.AddRange(Import().Matches(others).Select(import => import.Value));
        loaded.AddRange(Url().Matches(others).Select(AddressOf).Where(address => !address.StartsWith('#')).Select(address => $"url({address})"));

        return loaded;
    }

    /// <summary>The fonts that a stylesheet declares, each by the address that it loads it from, with its family and its weight.</summary>
    /// <param name="styles">The stylesheet.</param>
    public static IReadOnlyList<(string Address, ServedFont Font)> DeclaredBy(string styles) =>
    [
        .. FontFace().Matches(Comment().Replace(styles, string.Empty)).Select(face => (
            AddressOf(Url().Match(face.Value)),
            new ServedFont(
                Family().Match(face.Value).Groups[1].Value,
                int.TryParse(Weight().Match(face.Value).Groups[1].Value, out var weight) ? weight : 0))),
    ];

    /// <summary>
    /// What the rule looks for in a text: a company behind a provider, a logo, or what would
    /// have someone stand behind the service. A word counts where it begins, so that
    /// "unofficial" and the "LogO" of a name of the code are left alone, and the short ones
    /// count only as whole words: "logo" and "xAI" are in "logout" and in other words.
    /// </summary>
    [GeneratedRegex(
        "(?<![A-Za-z0-9])(?i:(?:xai|logos?)(?![A-Za-z0-9])|anthropic|google|openai|partner|endors|sponsor|affiliat|official|certified" +
        "|powered by|approved by|trusted by|in association with)")]
    public static partial Regex Says();

    /// <summary>What a value of an attribute reaches for with <c>url( )</c>, when that is anything but a part of the page itself.</summary>
    private static string? ReachedFor(string value) =>
        Url().Matches(value).Select(AddressOf).Where(address => !address.StartsWith('#')).Select(address => $"url({address})").FirstOrDefault();

    private static string AddressOf(Match url) => url.Groups["address"].Value.Trim();

    private static MethodReference? CallOnBuilder(Instruction instruction) =>
        instruction is { OpCode.Code: Code.Call or Code.Callvirt, Operand: MethodReference method } && method.DeclaringType.FullName == Builder
            ? method
            : null;

    /// <summary>
    /// Whether a text is the name of an attribute: it follows the number of its place, and the
    /// next thing that the page is told is to add an attribute.
    /// </summary>
    private static bool NamesAnAttribute(IList<Instruction> instructions, int index)
    {
        if (index == 0 || !LoadsANumber(instructions[index - 1]))
        {
            return false;
        }

        for (var next = index + 1; next < instructions.Count; next++)
        {
            if (CallOnBuilder(instructions[next]) is { } call)
            {
                return call.Name == "AddAttribute";
            }
        }

        return false;
    }

    private static bool LoadsANumber(Instruction instruction) => instruction.OpCode.Code is
        Code.Ldc_I4 or Code.Ldc_I4_S or Code.Ldc_I4_M1 or Code.Ldc_I4_0 or Code.Ldc_I4_1 or Code.Ldc_I4_2 or Code.Ldc_I4_3
        or Code.Ldc_I4_4 or Code.Ldc_I4_5 or Code.Ldc_I4_6 or Code.Ldc_I4_7 or Code.Ldc_I4_8;

    private static IEnumerable<TypeDefinition> WithNested(TypeDefinition type) =>
        type.NestedTypes.SelectMany(WithNested).Prepend(type);

    private static bool IsWithin(string? name, string @namespace) =>
        name is not null && (name == @namespace || name.StartsWith(@namespace + ".", StringComparison.Ordinal));

    /// <summary>Whether a type that is in no namespace was written as code, and not made by the compiler.</summary>
    private static bool IsOfTheCode(TypeDefinition type) => string.IsNullOrEmpty(type.Namespace) && !type.Name.StartsWith('<');

    private static string Uncompressed(string address) =>
        address.EndsWith(".gz", StringComparison.OrdinalIgnoreCase) ? address[..^3] : address;

    private static string Shown(string text)
    {
        var line = Spaces().Replace(text, " ").Trim();

        return line.Length > 160 ? line[..160] + "…" : line;
    }

    // A tag in markup: whether it closes an element, the name of the element, and its attributes.
    [GeneratedRegex("<(?<closes>/)?(?<name>[A-Za-z][A-Za-z0-9]*)(?<attributes>(?:\\s[^<>]*)?)/?>")]
    private static partial Regex Tag();

    // An attribute of a tag, with its value between quotes.
    [GeneratedRegex("(?<name>[A-Za-z_:][-A-Za-z0-9_:.]*)\\s*=\\s*(?:\"(?<value>[^\"]*)\"|'(?<value>[^']*)')")]
    private static partial Regex AttributeOfATag();

    // What is loaded from an address, by a stylesheet or by the value of an attribute.
    [GeneratedRegex("url\\(\\s*(?:\"(?<address>[^\"]*)\"|'(?<address>[^']*)'|(?<address>[^'\")]*))\\s*\\)", RegexOptions.IgnoreCase)]
    private static partial Regex Url();

    [GeneratedRegex("@import", RegexOptions.IgnoreCase)]
    private static partial Regex Import();

    // What declares a font.
    [GeneratedRegex(@"@font-face\s*\{[^{}]*\}", RegexOptions.IgnoreCase)]
    private static partial Regex FontFace();

    [GeneratedRegex("font-family:\\s*[\"']?([^\"';}]+)", RegexOptions.IgnoreCase)]
    private static partial Regex Family();

    [GeneratedRegex(@"font-weight:\s*(\d+)", RegexOptions.IgnoreCase)]
    private static partial Regex Weight();

    // The fingerprint that the build puts into the name of a file: ten letters and digits,
    // ahead of what the file ends with.
    [GeneratedRegex(@"\.[a-z0-9]{10}(?=\.[A-Za-z0-9.]+$)")]
    private static partial Regex Fingerprint();

    [GeneratedRegex(@"/\*.*?\*/", RegexOptions.Singleline)]
    private static partial Regex Comment();

    [GeneratedRegex(@"\s+")]
    private static partial Regex Spaces();
}
