using Ecnanib.Tests.Themes;
using Ecnanib.WebUi.Layout;

namespace Ecnanib.Tests.Legal;

/// <summary>
/// Holds the application to <see cref="BrandRules"/>: the names of the AI providers and of the
/// exchange are used only to identify them, with no suggestion of endorsement, and an official
/// logo is used only where the terms of its brand allow it, which is nowhere (NFR-LEG-4). What
/// a page draws is the application's own, written into the page, and what the application
/// serves beside its pages are its stylesheets, its scripts, and the fonts of the reference
/// design, each named with whose work it is. See docs/legal.md and docs/dependencies.md.
/// </summary>
/// <remarks>
/// What was compiled of the application is read, and no page is asked for: a word is found
/// whether it is of a page, of a notification, of an email, or of a prompt, and whether or not
/// a test reaches what shows it. That the rule finds what it looks for is shown with types that
/// hold a text or write a picture each, and that it finds nothing else, with types that hold
/// none though they hold what looks like one.
/// </remarks>
public class BrandRuleTests
{
    private const string Planted = "Ecnanib.Tests.Legal.Planted";

    [Fact]
    public void No_text_names_a_company_behind_a_provider_or_has_anyone_stand_behind_the_service()
    {
        var found = BrandRules.Application().Words;

        Assert.True(
            found.Count == 0,
            "These texts name a company behind a provider, speak of a logo, or say what would have the exchange or a provider " +
            $"stand behind the service: {Environment.NewLine}{string.Join(Environment.NewLine, found)}{Environment.NewLine}" +
            "A provider and the exchange are named only to say which one is meant: \"a model of GPT\", \"your key at Binance\". " +
            $"Say it without the word. Where the text names nobody and is shown to nobody, list it in {nameof(BrandRules)}." +
            $"{nameof(BrandRules.TextsThatAreListed)}, with why. See docs/legal.md.");
    }

    [Fact]
    public void No_page_shows_a_picture_that_is_loaded_from_an_address()
    {
        var found = BrandRules.Application().Pictures;

        Assert.True(
            found.Count == 0,
            "These write an element that shows a picture which is loaded from an address. A logo is such a picture, and an " +
            $"official logo is used only where the terms of its brand allow it: {Environment.NewLine}{string.Join(Environment.NewLine, found)}" +
            $"{Environment.NewLine}Say it in words, or draw it in the page itself, as a drawing of the application's own. Before a logo " +
            "is used, the terms of its brand are read and written down: see docs/legal.md.");
    }

    [Fact]
    public void What_a_page_draws_is_the_applications_own_and_reaches_for_no_file()
    {
        var read = BrandRules.Application();

        Assert.True(
            read.Addresses.Count == 0,
            "These write a part of a drawing that takes what it shows from an address. A drawing of the application's own is " +
            $"written into the page, whole: {Environment.NewLine}{string.Join(Environment.NewLine, read.Addresses)}{Environment.NewLine}" +
            "Write what is drawn into the page, and name only a part of the page itself: href=\"#name\", url(#name). See docs/legal.md.");

        // The drawings of the frame are among what was read, so the rule looked at something:
        // the icons, the mark of the service, and what gives a stamp its uneven ink.
        Assert.Contains(typeof(Icon).FullName!, read.Drawing);
        Assert.Contains(typeof(Brand).FullName!, read.Drawing);
        Assert.Contains(typeof(MainLayout).FullName!, read.Drawing);
    }

    [Fact]
    public void The_application_serves_its_stylesheets_its_scripts_and_the_six_fonts_and_nothing_else()
    {
        var addresses = BrandRules.ServedAddresses();

        // The stylesheet of the pages and the scripts of the application are among them, so the
        // list is the one of what is served.
        Assert.Contains("app.css", addresses);
        Assert.Contains("motion.js", addresses);

        var others = BrandRules.OfNoListedKind(addresses);

        Assert.True(
            others.Count == 0,
            $"The application serves these, which are neither a stylesheet, nor a script, nor a font: {string.Join(", ", others)}. " +
            "A picture is where a logo would be. See docs/legal.md.");

        // The fonts are the listed ones, each under fonts/, and no other: a font is a work of
        // someone with terms of its own, which are read before it is served.
        Assert.Equal(BrandRules.Fonts.Keys.Order(StringComparer.Ordinal), BrandRules.FontsAmong(addresses));
        Assert.All(BrandRules.Fonts.Keys, font => Assert.StartsWith("fonts/", font));
    }

    [Fact]
    public async Task A_stylesheet_loads_the_listed_fonts_and_nothing_else()
    {
        var declared = new List<(string Address, ServedFont Font)>();

        foreach (var (name, styles) in await Stylesheets.AllAsync())
        {
            var loaded = BrandRules.LoadedBy(styles);

            Assert.True(
                loaded.Count == 0,
                $"The stylesheet {name} loads these, which is where a picture would come from: {string.Join(", ", loaded)}. A stylesheet " +
                $"loads the fonts of {nameof(BrandRules)}.{nameof(BrandRules.Fonts)} where it declares them, and nothing else.");

            declared.AddRange(BrandRules.DeclaredBy(styles));
        }

        // Each font is declared once, as the family and the weight that the list says: a file
        // that is served and that no stylesheet loads would be there for nothing.
        Assert.Equal(
            BrandRules.Fonts.OrderBy(font => font.Key, StringComparer.Ordinal).Select(font => (font.Key, font.Value)),
            declared.OrderBy(font => font.Address, StringComparer.Ordinal));
    }

    [Fact]
    public async Task Every_font_is_named_with_whose_work_it_is_in_the_stylesheet_and_in_the_documents()
    {
        var pages = await Stylesheets.OfThePagesAsync();
        var first = pages.IndexOf("@font-face", StringComparison.Ordinal);

        Assert.True(first > 0, "The stylesheet of the pages declares no font.");

        // The notice stands above the fonts that it is of, and goes where the stylesheet goes:
        // each family by its name, whose work it is, and the licence that it is under.
        var notice = pages[..first];

        Assert.Contains(BrandRules.FontLicence, notice);
        Assert.All(BrandRules.Fonts.Values.Select(font => font.Family).Distinct(), family =>
        {
            Assert.Contains(family, notice);
            Assert.Contains($"Copyright {BrandRules.FontAuthors[family]}", notice);
        });

        // And docs/dependencies.md names each file, with its family, and the licence.
        var documents = File.ReadAllText(Path.Combine(AppContext.BaseDirectory, "dependencies.tracked.md"));

        Assert.Contains(BrandRules.FontLicence, documents);
        Assert.All(BrandRules.Fonts, font =>
        {
            Assert.Contains($"`{Path.GetFileName(font.Key)}`", documents);
            Assert.Contains(font.Value.Family, documents);
            Assert.Contains(BrandRules.FontAuthors[font.Value.Family], documents);
        });
    }

    [Fact]
    public void What_is_listed_is_there()
    {
        var read = BrandRules.Application();

        // A text that is listed and is not there is a hole that something else can fall into later.
        var texts = BrandRules.TextsThatAreListed.Keys.Except(read.Listed).ToList();

        Assert.True(
            texts.Count == 0,
            $"These are listed in {nameof(BrandRules)}.{nameof(BrandRules.TextsThatAreListed)}, and the application holds no such text: " +
            string.Join(" | ", texts));

        Assert.All(BrandRules.TextsThatAreListed, listed =>
            Assert.False(string.IsNullOrWhiteSpace(listed.Value), $"\"{listed.Key}\" does not say why it is listed."));
        Assert.All(BrandRules.ServedFiles, listed =>
            Assert.False(string.IsNullOrWhiteSpace(listed.Value), $"{listed.Key} does not say what it is."));

        // The sentence at the foot of every page is the one text of a page that is listed.
        Assert.Contains(Screens.Independence, BrandRules.TextsThatAreListed.Keys);

        // A picture is listed for nobody, in no kind of file, and a drawing is no picture
        // element: what holds a drawing is that it reaches for no file.
        Assert.DoesNotContain(".svg", BrandRules.ServedFiles.Keys);
        Assert.DoesNotContain(".png", BrandRules.ServedFiles.Keys);
        Assert.DoesNotContain(".ico", BrandRules.ServedFiles.Keys);
        Assert.DoesNotContain(BrandRules.Drawing, BrandRules.PictureElements);

        // Every family of the fonts says whose work it is.
        Assert.Empty(BrandRules.Fonts.Values.Select(font => font.Family).Except(BrandRules.FontAuthors.Keys));
    }

    [Fact]
    public void A_text_that_the_rule_looks_for_is_found_wherever_it_is()
    {
        var read = ReadPlanted();

        // Each where it is: in a text class, in a sentence that is joined with a value, in a
        // method that waits, in a constant, and in the name of a class of the stylesheet.
        Assert.Equal(
            [
                "PlantedCompanies: OpenAI",
                "PlantedConstant: Endorsed by the exchange",
                "PlantedLogo: provider-logo",
                "PlantedNotification: Powered by Claude",
                "PlantedPartner: The official trading partner of Binance.",
            ],
            read.Words.Select(found => $"{Short(found.Type)}: {(found.Literal.Contains("OpenAI", StringComparison.Ordinal) ? found.Word : found.Literal)}")
                .Order(StringComparer.Ordinal));

        // The word that is found is the first that the text says.
        Assert.Equal("official", read.Words.Single(found => Short(found.Type) == "PlantedPartner").Word);
        Assert.Equal("Powered by", read.Words.Single(found => Short(found.Type) == "PlantedNotification").Word);
        Assert.Equal("logo", read.Words.Single(found => Short(found.Type) == "PlantedLogo").Word);
    }

    [Fact]
    public void A_picture_that_a_page_writes_is_found_wherever_it_is()
    {
        var read = ReadPlanted();

        // An element that is opened, markup that the page holds as it is, in any letter case,
        // what a component writes beside its drawing, and a part of a drawing that loads a picture.
        Assert.Equal(
            [
                "PlantedChart: canvas",
                "PlantedDrawing: image",
                "PlantedLogo: img",
                "PlantedMarkup: iframe",
                "PlantedMarkup: img",
            ],
            read.Pictures.Select(found => $"{Short(found.Type)}: {found.Element}").Order(StringComparer.Ordinal));
    }

    [Fact]
    public void A_drawing_that_reaches_for_a_file_is_found_wherever_it_does()
    {
        var read = ReadPlanted();

        // A part that names a file, by an attribute that is given a text and by one that the
        // page works out, a part of markup that names another site, the picture that a part
        // loads, a link inside a drawing, and a fill that is taken from a file.
        Assert.Equal(
            [
                "a: /agents",
                "image: /claude.png",
                "rect: url(/marks.svg#fill)",
                "use: /marks.svg#claude",
                "use: an address that the page works out",
                "use: https://elsewhere.example/marks.svg#gpt",
            ],
            read.Addresses.Select(found => $"{found.Element}: {found.Address}").Order(StringComparer.Ordinal));

        Assert.All(read.Addresses, found => Assert.Equal("PlantedDrawing", Short(found.Type)));
    }

    [Fact]
    public void What_names_nobody_shows_no_picture_and_draws_from_the_page_itself_is_not_found()
    {
        var read = ReadPlanted();

        // The names of the providers and of the exchange where they say which one is meant,
        // words that only hold a word of the rule, names of the code, elements that show no
        // picture, a link outside a drawing, and drawings whose parts name parts of the page.
        Assert.DoesNotContain(read.Words, found => Short(found.Type) is "PlantedClean" or "PlantedListed");
        Assert.DoesNotContain(read.Pictures, found => Short(found.Type) == "PlantedClean");
        Assert.DoesNotContain(read.Addresses, found => Short(found.Type) == "PlantedClean");

        // What is listed is not found, and is known to be there. And a drawing is known to be one.
        Assert.Equal(["anthropic-version"], read.Listed);
        Assert.Equal(
            ["PlantedChart", "PlantedClean", "PlantedDrawing", "PlantedMarkup"],
            read.Drawing.Select(Short).Order(StringComparer.Ordinal));
    }

    [Theory]
    [InlineData("A model of OpenAI", "OpenAI")]
    [InlineData("made by xAI.", "xAI")]
    [InlineData("anthropic-version", "anthropic")]
    [InlineData("googleSearch", "google")]
    [InlineData("The Google of trading", "Google")]
    [InlineData("our partners", "partner")]
    [InlineData("In partnership with Binance", "partner")]
    [InlineData("Endorsed by Binance", "Endors")]
    [InlineData("an endorsement", "endors")]
    [InlineData("Sponsored by the exchange", "Sponsor")]
    [InlineData("an affiliate of Binance", "affiliat")]
    [InlineData("the official app", "official")]
    [InlineData("Officially supported", "Official")]
    [InlineData("a certified integration", "certified")]
    [InlineData("POWERED BY GPT", "POWERED BY")]
    [InlineData("approved by Binance", "approved by")]
    [InlineData("trusted by traders", "trusted by")]
    [InlineData("in association with Binance", "in association with")]
    [InlineData("the logo of the provider", "logo")]
    [InlineData("provider-logo", "logo")]
    [InlineData("logos.svg", "logos")]
    public void A_text_says_what_the_rule_looks_for(string text, string word) =>
        Assert.Equal(word, BrandRules.Says().Match(text).Value);

    [Theory]
    [InlineData("A model of GPT")]
    [InlineData("Claude, Gemini, GPT, and Grok")]
    [InlineData("your real Binance account")]
    [InlineData("an unofficial figure")]
    [InlineData("the certificate of the server")]
    [InlineData("untrusted content")]
    [InlineData("the model catalog")]
    [InlineData("LogOutputsSettings")]
    [InlineData("logout")]
    [InlineData("https://api.x.ai")]
    [InlineData("a maximal drawdown")]
    [InlineData("approved")]
    [InlineData("trusted")]
    [InlineData("")]
    public void A_text_that_names_nobody_says_nothing_of_the_kind(string text) =>
        Assert.DoesNotMatch(BrandRules.Says(), text);

    [Fact]
    public void Every_word_of_the_lists_is_one_that_the_rule_looks_for()
    {
        // The lists say what the rule looks for, and the rule is what finds it: neither has a
        // word that the other lacks.
        Assert.All(
            BrandRules.Companies.Concat(BrandRules.Marks).Concat(BrandRules.StandingBehind),
            word => Assert.Equal(word, BrandRules.Says().Match($"A text of {word}.").Value));
    }

    [Fact]
    public void A_file_that_is_neither_a_stylesheet_nor_a_script_nor_a_font_is_found()
    {
        Assert.Equal(
            ["favicon.ico", "fonts/inter.ttf", "img/claude.svg", "img/mark.png.gz"],
            BrandRules.OfNoListedKind(
            [
                "app.css", "app.css.gz", "app.fdtujw287n.css", "motion.js", "_framework/blazor.web.js.gz", "fonts/barlow-400.woff2",
                "img/claude.svg", "img/mark.png.gz", "favicon.ico", "fonts/inter.ttf", "img/claude.svg",
            ]));

        Assert.Empty(BrandRules.OfNoListedKind(["app.CSS", "WebUi/Layout/ReconnectModal.razor.js", "fonts/barlow-400.kr1jhevi8z.woff2"]));

        // A font is told by the name of its file, whatever the build put into the name: one
        // that is not listed is among them, to be found.
        Assert.Equal(
            ["fonts/barlow-400.woff2", "fonts/inter.woff2", "inter.woff2"],
            BrandRules.FontsAmong(["app.css", "fonts/barlow-400.woff2", "fonts/barlow-400.kr1jhevi8z.woff2", "fonts/inter.woff2", "inter.x2zmr38iqt.woff2"]));
    }

    [Theory]
    [InlineData("motion.pio798r2bk.js", "motion.js")]
    [InlineData("motion.pio798r2bk.js.gz", "motion.js")]
    [InlineData("motion.js", "motion.js")]
    [InlineData("WebUi/Layout/ReconnectModal.abdmv1u4y3.razor.js", "WebUi/Layout/ReconnectModal.razor.js")]
    [InlineData("Ecnanib.7xx2nu04hk.styles.css", "Ecnanib.styles.css")]
    [InlineData("fonts/jetbrains-mono-400.s2zmr38iqt.woff2", "fonts/jetbrains-mono-400.woff2")]
    [InlineData("fonts/barlow-semi-condensed-600.woff2", "fonts/barlow-semi-condensed-600.woff2")]
    public void A_file_is_told_by_its_name_without_the_fingerprint_of_its_content(string address, string file) =>
        Assert.Equal(file, BrandRules.FileOf(address));

    [Theory]
    [InlineData(".mark { background-image: url(/claude.svg); }", "url(/claude.svg)")]
    [InlineData(".mark { background: URL( 'data:image/png;base64,AAAA' ) no-repeat; }", "url(data:image/png;base64,AAAA)")]
    [InlineData("@import \"fonts.css\";", "@import")]
    [InlineData("@font-face { font-family: Mark; src: url(mark.woff2); }", "url(mark.woff2)")]
    [InlineData("@font-face{font-family:\"Barlow\";src:url(https://elsewhere.example/barlow-400.woff2) format(\"woff2\")}", "url(https://elsewhere.example/barlow-400.woff2)")]
    [InlineData(".mark { background: url(fonts/barlow-400.woff2); }", "url(fonts/barlow-400.woff2)")]
    [InlineData(".stamp { filter: url(\"marks.svg#ink\"); }", "url(marks.svg#ink)")]
    public void A_stylesheet_that_loads_something_is_found(string styles, string loaded) =>
        Assert.Equal([loaded], BrandRules.LoadedBy(styles));

    [Theory]
    [InlineData("@font-face{font-family:\"Barlow\";font-weight:400;src:url(fonts/barlow-400.woff2) format(\"woff2\")}")]
    [InlineData("@font-face { font-family: \"JetBrains Mono\"; src: url( 'fonts/jetbrains-mono-500.woff2' ) format('woff2'); }")]
    [InlineData(".stamp{filter:url(#ink)}")]
    [InlineData("/* no logo: nothing is loaded with url( here */ .mark { color: red; }")]
    [InlineData(".curl { color: CanvasText; }")]
    [InlineData("")]
    public void A_stylesheet_that_loads_a_listed_font_or_names_a_part_of_the_page_loads_nothing_else(string styles) =>
        Assert.Empty(BrandRules.LoadedBy(styles));

    private static ReadBrands ReadPlanted() => BrandRules.Read(
        typeof(BrandRuleTests).Assembly,
        Planted,
        new HashSet<string> { "anthropic-version", "listed-and-not-there" });

    private static string Short(string type) => type[(Planted.Length + 1)..];
}
