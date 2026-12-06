using System.Net;
using System.Text.RegularExpressions;
using Ecnanib.Accounts;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Legal;
using Ecnanib.WebUi;

namespace Ecnanib.Tests.Scripts;

/// <summary>
/// Holds every script of the application to <see cref="ScriptRules"/>: a page names the
/// scripts of the list and no other, each as a file of this site, and writes none into itself
/// but the import map of the framework (NFR-SEC-4); and a script runs no text as code, writes
/// no markup from text, opens no second way to the server and polls nothing (NFR-ARC-6), keeps
/// nothing on the device (NFR-SEC-1), sends only where the list says and never to an address of
/// its own, and holds no words (NFR-USA-4). See docs/texts.md, docs/security.md, and
/// docs/motion.md.
/// </summary>
/// <remarks>
/// None of these tests runs a script: what is held is each script as it is written, and as the
/// application serves it. That the rules find what they look for is shown with texts and
/// scripts that are planted here, and that they find nothing else, with what only looks like it.
/// </remarks>
public partial class ScriptRuleTests
{
    private const string Ada = "ada@example.com";

    private static CancellationToken Cancellation => TestContext.Current.CancellationToken;

    [Fact]
    public async Task Every_page_names_the_scripts_of_the_list_and_no_other_each_once_as_a_file_of_this_site()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();
        using var user = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await user.SignInAsync(Ada);

        var pages = new[]
        {
            await visitor.PageAsync("/"),
            await visitor.PageAsync(SessionAuthentication.SignInPath),
            await user.PageAsync("/"),
            await user.PageAsync(WebUiModule.AccountPath),
            (await user.OpenAsync("/no-such-page")).Page,
        };

        foreach (var page in pages)
        {
            var named = ServedScripts.NamedBy(page);

            // A file of this site: a path, and no address with a host. The policy of the answer
            // would refuse any other.
            Assert.All(named, script =>
            {
                Assert.DoesNotContain("//", script.Address);
                Assert.DoesNotContain(":", script.Address);
            });

            // The script of the framework, once, and no module: the others listen to it.
            var framework = Assert.Single(named, script => script.Name == ScriptRules.Framework);

            Assert.False(framework.IsModule);

            // Every other is a script of the application, named once and as a module, which
            // runs once the page is read and holds up nothing. A page of a visitor names them
            // too: a page that the browser goes to without leaving this one runs no script that
            // it brings, so every script is on every page.
            var own = named.Where(script => script != framework).ToList();

            Assert.All(own, script => Assert.True(script.IsModule, $"A page names {script.Name}, and not as a module."));
            Assert.Equal(own.Select(script => script.Name).Distinct(), own.Select(script => script.Name));

            var unlisted = own.Select(script => script.Name).Where(name => !IsListed(name)).ToList();

            Assert.True(
                unlisted.Count == 0,
                $"A page names these scripts, which {nameof(ScriptRules)} does not list: {string.Join(", ", unlisted)}. List each in " +
                $"{nameof(ScriptRules)}.{nameof(ScriptRules.OfTheApplication)}, with what it is for: it is then held to the rules of every script.");

            var missing = ScriptRules.OfTheApplication.Keys.Concat(ScriptRules.BesideAComponent.Keys)
                .Except(own.Select(script => script.Name))
                .ToList();

            Assert.True(missing.Count == 0, $"A page does not name these scripts of {nameof(ScriptRules)}: {string.Join(", ", missing)}.");

            // The scripts of wwwroot come after the script of the framework.
            Assert.All(
                own.Where(script => !ScriptRules.BesideAComponent.ContainsKey(script.Name)),
                script => Assert.True(framework.At < script.At, $"{script.Name} is named ahead of the script of the framework."));
        }

        // And each is there to be had, as a script.
        foreach (var script in ServedScripts.NamedBy(pages[0]))
        {
            using var answer = await visitor.GetAsync(script.Address, Cancellation);

            Assert.Equal(HttpStatusCode.OK, answer.StatusCode);
            Assert.Contains("javascript", answer.Content.Headers.ContentType?.MediaType);
        }
    }

    [Fact]
    public void Every_script_that_the_application_serves_is_one_of_the_list()
    {
        // The files that the build wrote down as served: a script that no page names, and that
        // another script could load, would be held to nothing.
        var served = BrandRules.ServedAddresses()
            .Where(address => address.EndsWith(".js", StringComparison.OrdinalIgnoreCase))
            .Select(ScriptRules.NameOf)
            .Where(name => !name.StartsWith("_framework/", StringComparison.Ordinal))
            .Distinct()
            .Order(StringComparer.Ordinal)
            .ToList();

        Assert.Contains("motion.js", served);
        Assert.All(served, name => Assert.True(
            IsListed(name),
            $"The application serves the script {name}, which {nameof(ScriptRules)} does not list. List it, with what it is for, and have every page name it."));
        Assert.Empty(ScriptRules.OfTheApplication.Keys.Concat(ScriptRules.BesideAComponent.Keys).Except(served));
    }

    [Fact]
    public async Task The_only_script_that_is_written_into_a_page_is_the_import_map_of_the_framework_with_the_nonce_of_the_answer()
    {
        using var application = new AccountsApplication();
        using var visitor = application.CreateClient();
        using var user = application.CreateClient();
        await application.RegisterVerifiedAsync(Ada);
        await user.SignInAsync(Ada);

        foreach (var (client, path) in new[] { (visitor, "/"), (visitor, SessionAuthentication.SignInPath), (user, "/"), (user, WebUiModule.AccountPath) })
        {
            using var answer = await client.GetAsync(path, Cancellation);
            var page = await answer.Content.ReadAsStringAsync(Cancellation);
            var nonce = Nonce().Match(Assert.Single(answer.Headers.GetValues("Content-Security-Policy"))).Groups[1].Value;

            Assert.NotEmpty(nonce);

            // One, which the framework writes: what a module is asked for by is read from it.
            // A browser runs it only with the nonce, which is new for every answer.
            var written = Assert.Single(ServedScripts.WrittenInto(page));

            Assert.Contains("type=\"importmap\"", written);
            Assert.Contains($"nonce=\"{nonce}\"", written);
        }
    }

    [Fact]
    public async Task No_script_says_what_the_rules_forbid()
    {
        var found = (await ServedScripts.AllAsync())
            .SelectMany(script => ScriptRules.Never
                .Where(never => Regex.IsMatch(script.Read.Code, never.Pattern))
                .Select(never => $"{script.Name} says {never.What}. {never.Why}"))
            .ToList();

        Assert.True(found.Count == 0, string.Join(Environment.NewLine, found));
    }

    [Fact]
    public async Task Only_the_scripts_of_the_list_send_something_and_none_to_an_address_of_its_own()
    {
        var scripts = await ServedScripts.AllAsync();

        // Updates reach a page over its one connection (NFR-ARC-6). What a script sends is a
        // form of the page, or a question that the page names the address of.
        var sending = scripts.Where(script => Fetch().IsMatch(script.Read.Code)).Select(script => script.Name).Order(StringComparer.Ordinal).ToList();
        var unlisted = sending.Except(ScriptRules.Sending.Keys).ToList();

        Assert.True(
            unlisted.Count == 0,
            $"These scripts call fetch, and {nameof(ScriptRules)}.{nameof(ScriptRules.Sending)} does not list them: {string.Join(", ", unlisted)}. " +
            "A script that only shows what the page wrote sends nothing. Where it has to, list it with what it sends.");

        // Nothing is listed that sends nothing by now, or that no page names.
        Assert.Empty(ScriptRules.Sending.Keys.Except(sending));

        // No script holds an address: not one of another site, which the policy of the answer
        // would refuse to be asked, and not a path of this one, which the page says. So an
        // address that changes is changed in one place.
        var addresses = scripts
            .SelectMany(script => script.Read.Literals
                .Where(text => ScriptRules.IsAnAddress(text) && !ScriptRules.NamesThatLookLikeAddresses.ContainsKey(text))
                .Select(text => $"{script.Name}: \"{text}\""))
            .ToList();

        Assert.True(
            addresses.Count == 0,
            $"These scripts hold an address of their own: {string.Join(", ", addresses)}. The page says where a script asks, in a " +
            "form, a link, or an attribute.");
    }

    [Fact]
    public async Task No_script_holds_words()
    {
        // What a script shows, the page wrote or the server said: so no text of the application
        // is in a script (NFR-USA-4), and a text that changes is changed in a text class.
        var found = (await ServedScripts.AllAsync())
            .SelectMany(script => script.Read.Literals.Where(ScriptRules.ReadsAsWords).Select(text => $"{script.Name}: \"{text}\""))
            .ToList();

        Assert.True(
            found.Count == 0,
            $"These texts of a script read as words: {Environment.NewLine}{string.Join(Environment.NewLine, found)}{Environment.NewLine}" +
            "A script holds no words: have the page write the text, from a text class, in an attribute or in a <template>, and " +
            "have the script show that. Where the text is names of the stylesheet, name them one by one. See docs/texts.md.");
    }

    [Fact]
    public async Task What_is_listed_is_there_and_says_why()
    {
        var scripts = await ServedScripts.AllAsync();

        // A script that is listed to send, and that the application does not have, is a hole
        // that another script can fall into later.
        Assert.Empty(ScriptRules.Sending.Keys.Except(scripts.Select(script => script.Name)));

        Assert.All(
            ScriptRules.OfTheApplication.Concat(ScriptRules.MayBeNamed).Concat(ScriptRules.BesideAComponent).Concat(ScriptRules.Sending)
                .Concat(ScriptRules.NamesThatLookLikeAddresses),
            listed => Assert.False(string.IsNullOrWhiteSpace(listed.Value), $"{listed.Key} does not say what it is for."));

        Assert.All(ScriptRules.Never, never =>
        {
            Assert.False(string.IsNullOrWhiteSpace(never.Why), $"{never.What} does not say why no script has it.");

            // Each is found in a script that says it by its name.
            Assert.Matches(never.Pattern, Planted(never.What));
        });

        // No script is listed twice, as one of the application and as one that need not be there.
        Assert.Empty(ScriptRules.OfTheApplication.Keys.Intersect(ScriptRules.MayBeNamed.Keys));
    }

    [Theory]
    [InlineData("The session has ended.")]
    [InlineData("Try again")]
    [InlineData("Agent saved as a draft")]
    [InlineData("opens in a new tab")]
    [InlineData("(opens in a new tab)")]
    [InlineData("could not be sent.")]
    [InlineData("0 agents are running")]
    [InlineData("Close the dialog")]
    [InlineData("Welcome back, 0")]
    public void A_text_that_reads_as_words_is_found(string text) =>
        Assert.True(ScriptRules.ReadsAsWords(text), text);

    [Theory]
    [InlineData("")]
    [InlineData(" ")]
    [InlineData("data-changed")]
    [InlineData("[data-w], [data-basis], [data-d]")]
    [InlineData(".form-error, .field-error + *, .btn-primary, .btn")]
    [InlineData("button, .btn")]
    [InlineData("input[type=hidden]:not([name^=__])")]
    [InlineData("button[name=\"0\"][value=\"0\"]")]
    [InlineData("main h1")]
    [InlineData("form button")]
    [InlineData("wf flow")]
    [InlineData("light dark")]
    [InlineData("(prefers-reduced-motion: reduce)")]
    [InlineData("text/html")]
    [InlineData("application/json")]
    [InlineData("cubic-bezier(.3,.7,.2,1)")]
    [InlineData("circle(0px at 0px 0px)")]
    [InlineData("::view-transition-new(root)")]
    [InlineData("X-Ecnanib-Part")]
    [InlineData("same-origin")]
    [InlineData("POST")]
    [InlineData("Escape")]
    [InlineData("M 0 0 L 10 10 Z M 20 20")]
    [InlineData("translate(0px, 0px) rotate(-1.2deg)")]
    [InlineData("http://www.w3.org/2000/svg")]
    public void A_text_that_names_something_of_the_page_or_of_the_browser_is_left_alone(string text) =>
        Assert.False(ScriptRules.ReadsAsWords(text), text);

    [Theory]
    [InlineData("/notifications/seen", true)]
    [InlineData("/agents/0", true)]
    [InlineData("https://elsewhere.example/collect", true)]
    [InlineData("//elsewhere.example/collect", true)]
    [InlineData("wss://elsewhere.example", true)]
    [InlineData("http://www.w3.org/2000/svg", true)]
    [InlineData("/", false)]
    [InlineData("text/html", false)]
    [InlineData("0?0", false)]
    [InlineData("?", false)]
    [InlineData("same-origin", false)]
    public void A_text_that_is_an_address_is_found(string text, bool address) =>
        Assert.Equal(address, ScriptRules.IsAnAddress(text));

    [Fact]
    public void A_script_is_read_without_its_comments_and_with_every_text_that_it_holds()
    {
        // A planted script: a comment with a quote in it, a text with two slashes in it, a
        // pattern with a quote in it, and a text between backticks that takes values in, one
        // of them with a text of its own.
        const string script = """
            // It doesn't hold a text: "this is a comment".
            const one = "a text // with 'slashes'"; /* and "another" comment */
            const parts = /^(["'])\d+/.exec(one); // the "end"
            const two = `Welcome back ${names.map(name => `the ${name}`).join(", ")}, as ever`;
            const half = total / 2 / parts.length;
            document.title = 'Saved. It\'s done.';
            """;

        var read = ScriptText.Read(script);

        Assert.Equal(
            ["a text // with 'slashes'", "the 0", ", ", "Welcome back 0, as ever", "Saved. It's done."],
            read.Literals);

        Assert.DoesNotContain("comment", read.Code);
        Assert.DoesNotContain("the \"end\"", read.Code);
        Assert.Contains("const half = total / 2 / parts.length;", read.Code);
        Assert.Contains("/^([\"'])\\d+/.exec(one);", read.Code);

        // And the rules find in it what a person would: two sentences, and no address.
        Assert.Equal(["Welcome back 0, as ever", "Saved. It's done."], read.Literals.Where(ScriptRules.ReadsAsWords));
        Assert.DoesNotContain(read.Literals, ScriptRules.IsAnAddress);
    }

    [Fact]
    public void A_script_that_breaks_a_rule_is_found()
    {
        // A planted script that does what none may, each once.
        const string script = """
            const socket = new WebSocket("wss://elsewhere.example");
            setInterval(() => fetch("/poll"), 1000);
            status.innerHTML = "<b>Saved</b>";
            localStorage.setItem("seen", document.cookie);
            import("./more.js");
            """;

        var read = ScriptText.Read(script);

        Assert.Equal(
            ["WebSocket", "a cookie", "import(", "innerHTML", "localStorage", "setInterval"],
            ScriptRules.Never.Where(never => Regex.IsMatch(read.Code, never.Pattern)).Select(never => never.What).Order(StringComparer.Ordinal));

        Assert.Matches(Fetch(), read.Code);
        Assert.Equal(["wss://elsewhere.example", "/poll"], read.Literals.Where(ScriptRules.IsAnAddress));

        // What is said in a comment is said by no script.
        Assert.DoesNotMatch(Fetch(), ScriptText.Read("// It does not fetch(anything).\nconst sent = fetched;").Code);
    }

    /// <summary>Whether a script is one of the list: of the application, beside a component, or one that may be named.</summary>
    private static bool IsListed(string name) =>
        ScriptRules.OfTheApplication.ContainsKey(name) || ScriptRules.BesideAComponent.ContainsKey(name) || ScriptRules.MayBeNamed.ContainsKey(name);

    /// <summary>A line of a script that says what a rule forbids, by the name that the rule has for it.</summary>
    private static string Planted(string what) => what switch
    {
        "eval" => "eval(text);",
        "new Function" => "const run = new Function(text);",
        "document.write" => "document.write(text);",
        "a worker" => "new Worker(address); navigator.serviceWorker.register(address);",
        "import(" => "await import(address);",
        "require(" => "const more = require(address);",
        "a cookie" => "const kept = document.cookie;",
        _ => $"use({what});",
    };

    // A request that a script makes.
    [GeneratedRegex(@"\bfetch\s*\(")]
    private static partial Regex Fetch();

    [GeneratedRegex("'nonce-([^']+)'")]
    private static partial Regex Nonce();
}
