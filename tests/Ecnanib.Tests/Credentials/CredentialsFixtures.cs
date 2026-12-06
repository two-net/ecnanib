using System.Collections.Concurrent;
using System.Net;
using System.Text;
using System.Text.RegularExpressions;
using Ecnanib.AiProviderGateway;
using Ecnanib.Credentials;
using Ecnanib.ExchangeGateway;
using Ecnanib.Shared;
using Ecnanib.Tests.Accounts;
using Ecnanib.Tests.Persistence;
using Ecnanib.WebUi;
using Npgsql;

namespace Ecnanib.Tests.Credentials;

/// <summary>A row of the <c>ai_credentials</c> table, read by a test directly.</summary>
/// <param name="AccessibleModels">
/// The identifiers of the models that the provider listed to the key, or null when the row
/// holds none: it is not known then what the key can use.
/// </param>
internal sealed record StoredAiCredential(
    Guid Id,
    Guid UserId,
    string Provider,
    byte[] EncryptedValue,
    string MasterKeyId,
    string MaskedSuffix,
    DateTimeOffset SavedAt,
    string Status,
    DateTimeOffset? ValidatedAt,
    IReadOnlyList<string>? AccessibleModels)
{
    /// <summary>Every key of an AI provider, by user and provider.</summary>
    public static IReadOnlyList<StoredAiCredential> All(TestDatabase database)
    {
        using var connection = database.Open();
        using var command = new NpgsqlCommand(
            """
            SELECT id, user_id, provider, encrypted_value, master_key_id, masked_suffix, saved_at, status, validated_at,
                   accessible_models
            FROM ai_credentials ORDER BY user_id, provider
            """,
            connection);
        using var reader = command.ExecuteReader();

        var credentials = new List<StoredAiCredential>();
        while (reader.Read())
        {
            credentials.Add(new StoredAiCredential(
                reader.GetGuid(0),
                reader.GetGuid(1),
                reader.GetString(2),
                reader.GetFieldValue<byte[]>(3),
                reader.GetString(4),
                reader.GetString(5),
                reader.GetFieldValue<DateTimeOffset>(6),
                reader.GetString(7),
                reader.IsDBNull(8) ? null : reader.GetFieldValue<DateTimeOffset>(8),
                reader.IsDBNull(9) ? null : reader.GetFieldValue<string[]>(9)));
        }

        return credentials;
    }

    /// <summary>The key of a user for a provider, which must be stored.</summary>
    public static StoredAiCredential Of(TestDatabase database, Guid userId, string provider) =>
        All(database).Single(credential => credential.UserId == userId && credential.Provider == provider);
}

/// <summary>A row of the <c>exchange_credentials</c> table, read by a test directly.</summary>
internal sealed record StoredExchangeCredential(
    Guid Id,
    Guid UserId,
    string Environment,
    byte[] EncryptedValue,
    string MasterKeyId,
    string MaskedSuffix,
    DateTimeOffset SavedAt,
    string Status,
    DateTimeOffset? ValidatedAt,
    bool SpotTrading,
    bool FuturesTrading,
    bool? IpRestricted)
{
    /// <summary>Every Binance credential, by user and environment.</summary>
    public static IReadOnlyList<StoredExchangeCredential> All(TestDatabase database)
    {
        using var connection = database.Open();
        using var command = new NpgsqlCommand(
            """
            SELECT id, user_id, environment, encrypted_value, master_key_id, masked_suffix, saved_at,
                   status, validated_at, spot_trading, futures_trading, ip_restricted
            FROM exchange_credentials ORDER BY user_id, environment
            """,
            connection);
        using var reader = command.ExecuteReader();

        var credentials = new List<StoredExchangeCredential>();
        while (reader.Read())
        {
            credentials.Add(new StoredExchangeCredential(
                reader.GetGuid(0),
                reader.GetGuid(1),
                reader.GetString(2),
                reader.GetFieldValue<byte[]>(3),
                reader.GetString(4),
                reader.GetString(5),
                reader.GetFieldValue<DateTimeOffset>(6),
                reader.GetString(7),
                reader.IsDBNull(8) ? null : reader.GetFieldValue<DateTimeOffset>(8),
                reader.GetBoolean(9),
                reader.GetBoolean(10),
                reader.IsDBNull(11) ? null : reader.GetBoolean(11)));
        }

        return credentials;
    }

    /// <summary>The credential of a user for an environment, which must be stored.</summary>
    public static StoredExchangeCredential Of(TestDatabase database, Guid userId, string environment) =>
        All(database).Single(credential => credential.UserId == userId && credential.Environment == environment);
}

/// <summary>The keys that the tests store. None has the shape of a real key, so that nothing masks one for its shape.</summary>
internal static class Keys
{
    /// <summary>A key that the rules accept, which ends in <c>Wx7Z</c>.</summary>
    public const string Claude = "claude-0123456789-abcdefghij-klmnop-Wx7Z";

    /// <summary>Another one, which ends in <c>Qr5T</c>.</summary>
    public const string AnotherClaude = "claude-9876543210-jihgfedcba-ponmlk-Qr5T";

    /// <summary>An API key of Binance that the rules accept, which ends in <c>Lm3N</c>.</summary>
    public const string BinanceApi = "binance-api-0123456789-abcdefghij-Lm3N";

    /// <summary>The secret key that belongs to it, which ends in <c>Zz9Y</c>.</summary>
    public const string BinanceSecret = "binance-sealed-0123456789-abcdefghij-Zz9Y";

    /// <summary>A key of a provider for a user, different for each, which ends in four characters of the provider's code.</summary>
    public static string Of(string owner, string provider) => $"{owner}-0123456789-abcdefghij-{provider.PadRight(4, '0')[..4]}";

    /// <summary>The forms in which the bytes of a key could be written, none of which may be anywhere.</summary>
    public static IReadOnlyList<string> FormsOf(string key)
    {
        var bytes = Encoding.UTF8.GetBytes(key);

        return [key, Convert.ToBase64String(bytes), Convert.ToHexString(bytes), Convert.ToHexString(bytes).ToLowerInvariant()];
    }
}

/// <summary>What a browser does with the pages of a user's keys.</summary>
internal static class KeyBrowser
{
    /// <summary>The page that lists the keys of the signed-in user.</summary>
    public const string KeysPage = WebUiModule.KeysPath;

    /// <summary>The form that stores a key.</summary>
    public const string StoreForm = "store-key";

    /// <summary>The form that deletes one.</summary>
    public const string DeleteForm = "delete-key";

    /// <summary>The page that stores the key for an AI provider.</summary>
    public static string AiKeyPage(string provider) => $"{KeysPage}/ai/{provider}";

    /// <summary>The page that deletes it.</summary>
    public static string DeleteAiKeyPage(string provider) => $"{AiKeyPage(provider)}/delete";

    /// <summary>The page that stores the Binance credential for an environment: <c>demo</c> or <c>live</c>.</summary>
    public static string ExchangeKeyPage(string environment) => $"{KeysPage}/binance/{environment}";

    /// <summary>The page that deletes it.</summary>
    public static string DeleteExchangeKeyPage(string environment) => $"{ExchangeKeyPage(environment)}/delete";

    /// <summary>
    /// Enters a key for an AI provider and saves it, and follows where the answer leads. A user
    /// who has not just proved who they are is not shown the page: the form is then posted all
    /// the same, as something that is not a browser can.
    /// </summary>
    public static Task<(string Path, string Page)> StoreAiKeyAsync(this HttpClient client, string provider, string key) =>
        client.SubmitAsync(AiKeyPage(provider), StoreForm, ("ApiKey", key));

    /// <summary>Enters the two keys of a Binance credential and saves them, in the same way.</summary>
    public static Task<(string Path, string Page)> StoreExchangeKeyAsync(
        this HttpClient client, string environment, string apiKey, string secretKey) =>
        client.SubmitAsync(ExchangeKeyPage(environment), StoreForm, ("ApiKey", apiKey), ("SecretKey", secretKey));

    /// <summary>Presses the button of the page that deletes the key for an AI provider.</summary>
    public static Task<(string Path, string Page)> DeleteAiKeyAsync(this HttpClient client, string provider) =>
        client.SubmitAsync(DeleteAiKeyPage(provider), DeleteForm);

    /// <summary>Presses the button of the page that deletes the Binance credential for an environment.</summary>
    public static Task<(string Path, string Page)> DeleteExchangeKeyAsync(this HttpClient client, string environment) =>
        client.SubmitAsync(DeleteExchangeKeyPage(environment), DeleteForm);

    /// <summary>
    /// Presses the button of the list that has the provider asked about the stored key again.
    /// The answer is the list itself, with what the provider said.
    /// </summary>
    public static Task<(string Path, string Page)> CheckAiKeyAsync(this HttpClient client, string provider) =>
        client.SubmitAsync(KeysPage, $"check-ai-{provider}");

    /// <summary>Presses the button of the list that has Binance asked about the stored credential of an environment again.</summary>
    public static Task<(string Path, string Page)> CheckExchangeKeyAsync(this HttpClient client, string environment) =>
        client.SubmitAsync(KeysPage, $"check-binance-{environment}");

    /// <summary>A page as a person reads it: with the characters that the markup writes as numbers.</summary>
    public static string Read(string page) => WebUtility.HtmlDecode(page);

    /// <summary>A stored key as the pages show it: dots, and its last four characters.</summary>
    public static string Masked(string key) => $"••••••••{key[^4..]}";

    /// <summary>
    /// The cards of the keys on the page of the keys, in its order: each with the name that it
    /// says, and its markup as a person reads it.
    /// </summary>
    public static IReadOnlyList<(string Name, string Markup)> Cards(string page)
    {
        var read = Read(page);
        var start = read.IndexOf("<section class=\"panel\" id=\"p-keys\">", StringComparison.Ordinal);

        if (start < 0)
        {
            return [];
        }

        var end = read.IndexOf("</section>", start, StringComparison.Ordinal);

        return
        [
            .. read[start..end]
                .Split("<div class=\"kcard\">")
                .Skip(1)
                .Select(card => (Regex.Match(card, "<div class=\"fw-5\">([^<]+)</div>").Groups[1].Value, card)),
        ];
    }

    /// <summary>The card of one key on the page of the keys, by the name that it says, such as "Claude key".</summary>
    public static string CardOf(string page, string name)
    {
        var cards = Cards(page);

        Assert.True(cards.Any(card => card.Name == name), $"The page has no card of the {name}:{Environment.NewLine}{page}");

        return cards.Single(card => card.Name == name).Markup;
    }

    /// <summary>
    /// The labels on a card, in its order: what the last check of its key found, how the key is
    /// kept, and, for Binance, what Binance said of it.
    /// </summary>
    public static IReadOnlyList<string> LabelsOn(string card) =>
        [.. Regex.Matches(card, "<span class=\"chip[^\"]*\">(?:\\s*<svg.*?</svg>)?\\s*([^<]+?)\\s*</span>", RegexOptions.Singleline).Select(label => label.Groups[1].Value)];

    /// <summary>
    /// A link of a card, as a pattern: where it leads, what a screen reader says of it, which
    /// names the key, and the word that it shows.
    /// </summary>
    public static string Link(string path, string label, string text) =>
        $"<a [^>]*href=\"{Regex.Escape(path)}\" aria-label=\"{Regex.Escape(label)}\"[^>]*>{Regex.Escape(text)}</a>";

    /// <summary>The button of a card that has its key checked again, as a pattern: what a screen reader says of it names the key.</summary>
    public static string ValidateButton(string key) =>
        $"<button class=\"btn btn-sm\" type=\"submit\" aria-label=\"Validate the {Regex.Escape(key)}\">Validate</button>";
}

/// <summary>Rows of keys that a test needs a user to have, without the pages that store them.</summary>
internal static class StoredKeyRows
{
    /// <summary>
    /// Gives a user a key for an AI provider and a Binance credential, stored as the application
    /// stores them: encrypted with its active master key, each bound to its row and its owner,
    /// and valid as of the moment it was stored, as a key is that its provider took. It is for a
    /// test that is about something else, and needs a row in every table that holds rows of
    /// users. Nobody is signed in for it, and nothing is recorded. No provider has listed its
    /// models to the key of the AI provider, so it is not known what that key can use.
    /// </summary>
    public static async Task GiveKeysAsync(this AccountsApplication application, Guid userId, DateTimeOffset savedAt)
    {
        await application.GiveAiKeyAsync(userId, "claude", savedAt, accessibleModels: null);
        await application.GiveExchangeKeyAsync(userId, savedAt);
    }

    /// <summary>
    /// Gives a user a Binance credential for Demo, stored as the application stores it, and valid
    /// as of the moment it was stored. Nobody is signed in for it, and nothing is recorded.
    /// </summary>
    public static async Task GiveExchangeKeyAsync(this AccountsApplication application, Guid userId, DateTimeOffset savedAt)
    {
        var exchangeId = Guid.CreateVersion7();
        var apiKey = Keys.Of(userId.ToString("N"), "demo");
        var exchange = application.Secrets.Encrypt(
            ExchangeCredential.ValueOf(apiKey, Keys.Of(userId.ToString("N"), "seal")),
            ExchangeCredential.BoundTo(exchangeId, userId));

        await using var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);

        context.Add(new ExchangeCredential(
            exchangeId,
            userId,
            TradingMode.Demo,
            exchange.Value,
            exchange.KeyId,
            apiKey[^4..],
            savedAt,
            KeyStatus.Valid,
            savedAt,
            spotTrading: true,
            futuresTrading: true,
            ipRestricted: null));

        await context.SaveChangesAsync(TestContext.Current.CancellationToken);
    }

    /// <summary>
    /// Gives a user a key for one AI provider, stored as the application stores it, and valid as
    /// of the moment it was stored. Nobody is signed in for it, and nothing is recorded.
    /// </summary>
    /// <param name="application">The application.</param>
    /// <param name="userId">The user.</param>
    /// <param name="provider">The code of the provider.</param>
    /// <param name="savedAt">When the key was stored, and taken by its provider.</param>
    /// <param name="accessibleModels">
    /// The identifiers that the provider listed to the key, or null when it has listed none yet,
    /// so that it is not known what the key can use.
    /// </param>
    public static async Task GiveAiKeyAsync(
        this AccountsApplication application, Guid userId, string provider, DateTimeOffset savedAt, string[]? accessibleModels)
    {
        var id = Guid.CreateVersion7();
        var key = Keys.Of(userId.ToString("N"), provider);
        var stored = application.Secrets.Encrypt(Encoding.UTF8.GetBytes(key), AiCredential.BoundTo(id, userId));

        await using var context = await application.Contexts.CreateDbContextAsync(TestContext.Current.CancellationToken);

        context.Add(new AiCredential(
            id,
            userId,
            new AiProviderCode(provider),
            stored.Value,
            stored.KeyId,
            key[^4..],
            savedAt,
            KeyStatus.Valid,
            savedAt,
            accessibleModels));

        await context.SaveChangesAsync(TestContext.Current.CancellationToken);
    }
}

/// <summary>One time that <see cref="StandInProviders"/> was asked about a key.</summary>
/// <param name="About">Whose key: the code of the AI provider, or <c>Demo</c> or <c>Live</c> for Binance.</param>
/// <param name="Key">The key as it was handed over. For Binance, the API key.</param>
/// <param name="SecretKey">The secret key of a Binance credential, and null for an AI provider.</param>
internal sealed record AskedKey(string About, string Key, string? SecretKey = null);

/// <summary>One time that <see cref="StandInProviders"/> was asked about the position of an account in a symbol of the Futures market.</summary>
/// <param name="UserId">Whose account.</param>
/// <param name="Mode">The environment.</param>
/// <param name="Symbol">The symbol.</param>
internal sealed record AskedPosition(Guid UserId, TradingMode Mode, string Symbol);

/// <summary>One time that <see cref="StandInProviders"/> was asked about the funding of an account in a symbol of the Futures market.</summary>
/// <param name="UserId">Whose account.</param>
/// <param name="Mode">The environment.</param>
/// <param name="Symbol">The symbol.</param>
/// <param name="From">The first moment that was asked for.</param>
/// <param name="To">The last moment that was asked for.</param>
internal sealed record AskedFunding(Guid UserId, TradingMode Mode, string Symbol, DateTimeOffset From, DateTimeOffset To);

/// <summary>
/// Stands for the AI providers and for Binance, where the application asks them about a key
/// (FR-KEY-3): it keeps what it was asked, and answers as the test says. Unless a test says
/// otherwise, every provider takes every key, and Binance takes every credential as one that
/// trades on both markets and cannot withdraw.
/// </summary>
internal sealed class StandInProviders : IAiKeyChecks, IExchangeAdapter
{
    /// <summary>What Binance says about a credential of its test environment: it reports no permissions of a key there.</summary>
    public static readonly ExchangeKeyCheck TakenInDemo = new(KeyVerdict.Accepted, SpotTrading: true, FuturesTrading: true);

    /// <summary>What Binance says about a credential of the real exchange that a careful user made.</summary>
    public static readonly ExchangeKeyCheck TakenInLive =
        new(KeyVerdict.Accepted, SpotTrading: true, FuturesTrading: true, CanWithdraw: false, IpRestricted: true);

    /// <summary>What an account of the tests holds unless a test says otherwise: more USDT than a plan of the tests needs.</summary>
    public static readonly ExchangeBalances Funded =
        new(ExchangeCallOutcome.Succeeded, [new ExchangeBalance("USDT", Total: 100_000m, Available: 100_000m)]);

    /// <summary>
    /// How an account of the tests stands on the Futures market unless a test says otherwise:
    /// in one-way mode, with one asset, and with no position in the symbol.
    /// </summary>
    public static readonly ExchangeFuturesAccount OneWay =
        new(ExchangeCallOutcome.Succeeded, HedgeMode: false, MultiAssetsMargin: false, HoldsPosition: false);

    /// <summary>
    /// The position that an account of the tests holds in a symbol of the Futures market unless
    /// a test says otherwise: none.
    /// </summary>
    public static readonly ExchangeFuturesPosition NoPosition = ExchangeFuturesPosition.Without(ExchangeCallOutcome.Succeeded);

    /// <summary>What an account of the tests received and paid as funding unless a test says otherwise: nothing.</summary>
    public static readonly ExchangeFundings NoFunding = new(ExchangeCallOutcome.Succeeded, [], More: false);

    private readonly ConcurrentQueue<AskedKey> _asked = new();
    private readonly ConcurrentQueue<(Market Market, TradingMode Mode)> _balancesAsked = new();
    private readonly ConcurrentQueue<(TradingMode Mode, string Symbol)> _accountsAsked = new();
    private readonly ConcurrentQueue<AskedPosition> _positionsAsked = new();
    private readonly ConcurrentQueue<AskedFunding> _fundingAsked = new();

    /// <summary>Every time it was asked, in order.</summary>
    public IReadOnlyList<AskedKey> Asked => [.. _asked];

    /// <summary>What Binance says that an account holds on a market in an environment, or how asking ends.</summary>
    public Func<Market, TradingMode, ExchangeBalances> Balances { get; set; } = (_, _) => Funded;

    /// <summary>Every time it was asked what an account holds, in order.</summary>
    public IReadOnlyList<(Market Market, TradingMode Mode)> BalancesAsked => [.. _balancesAsked];

    /// <summary>What Binance says of how an account stands on the Futures market for a symbol, or how asking ends.</summary>
    public Func<TradingMode, string, ExchangeFuturesAccount> FuturesAccount { get; set; } = (_, _) => OneWay;

    /// <summary>Every time it was asked how an account stands on the Futures market, in order.</summary>
    public IReadOnlyList<(TradingMode Mode, string Symbol)> FuturesAccountsAsked => [.. _accountsAsked];

    /// <summary>What Binance says of the position of an account in a symbol of the Futures market, with its margin, or how asking ends.</summary>
    public Func<AskedPosition, ExchangeFuturesPosition> FuturesPosition { get; set; } = _ => NoPosition;

    /// <summary>Every time it was asked about the position of an account in a symbol of the Futures market, in order.</summary>
    public IReadOnlyList<AskedPosition> FuturesPositionsAsked => [.. _positionsAsked];

    /// <summary>What Binance says that an account received and paid as funding in a symbol, in the time that is asked for, or how asking ends.</summary>
    public Func<AskedFunding, ExchangeFundings> Funding { get; set; } = _ => NoFunding;

    /// <summary>Every time it was asked about the funding of an account, in order.</summary>
    public IReadOnlyList<AskedFunding> FundingAsked => [.. _fundingAsked];

    /// <summary>What an AI provider, named by its code, says about a key.</summary>
    public Func<string, string, KeyVerdict> AiAnswer { get; set; } = (_, _) => KeyVerdict.Accepted;

    /// <summary>What Binance says about a credential of an environment, by its API key.</summary>
    public Func<TradingMode, string, ExchangeKeyCheck> BinanceAnswer { get; set; } =
        (environment, _) => environment == TradingMode.Live ? TakenInLive : TakenInDemo;

    /// <summary>
    /// When set, it runs once while a provider is asked, before the answer: for what happens to
    /// a key in the time that its provider takes to answer.
    /// </summary>
    public Func<Task>? WhileAsked { get; set; }

    public async Task<KeyVerdict> CheckAsync(AiProviderCode provider, string apiKey, CancellationToken cancellationToken)
    {
        _asked.Enqueue(new AskedKey(provider.Value, apiKey));
        await MeanwhileAsync();

        return AiAnswer(provider.Value, apiKey);
    }

    public async Task<ExchangeKeyCheck> CheckKeyAsync(
        Guid userId, TradingMode mode, string apiKey, string secretKey, CancellationToken cancellationToken)
    {
        _asked.Enqueue(new AskedKey(mode.ToString(), apiKey, secretKey));
        await MeanwhileAsync();

        return BinanceAnswer(mode, apiKey);
    }

    public Task<ExchangeTime> GetServerTimeAsync(Market market, TradingMode mode, CancellationToken cancellationToken) =>
        Task.FromResult(new ExchangeTime(ExchangeCallOutcome.Succeeded, TimeProvider.System.GetUtcNow()));

    public Task<ExchangeBalances> GetBalancesAsync(
        Guid userId, Market market, TradingMode mode, string apiKey, string secretKey, CancellationToken cancellationToken)
    {
        _balancesAsked.Enqueue((market, mode));

        return Task.FromResult(Balances(market, mode));
    }

    public Task<ExchangeFuturesAccount> GetFuturesAccountAsync(
        Guid userId, TradingMode mode, string apiKey, string secretKey, string symbol, CancellationToken cancellationToken)
    {
        _accountsAsked.Enqueue((mode, symbol));

        return Task.FromResult(FuturesAccount(mode, symbol));
    }

    public Task<ExchangeFuturesPosition> GetFuturesPositionAsync(
        Guid userId, TradingMode mode, string apiKey, string secretKey, string symbol, CancellationToken cancellationToken)
    {
        var asked = new AskedPosition(userId, mode, symbol);
        _positionsAsked.Enqueue(asked);

        return Task.FromResult(FuturesPosition(asked));
    }

    public Task<ExchangeFundings> GetFundingAsync(
        Guid userId,
        TradingMode mode,
        string apiKey,
        string secretKey,
        string symbol,
        DateTimeOffset from,
        DateTimeOffset to,
        CancellationToken cancellationToken)
    {
        var asked = new AskedFunding(userId, mode, symbol, from, to);
        _fundingAsked.Enqueue(asked);

        return Task.FromResult(Funding(asked));
    }

    private async Task MeanwhileAsync()
    {
        if (WhileAsked is { } meanwhile)
        {
            WhileAsked = null;
            await meanwhile();
        }
    }
}
