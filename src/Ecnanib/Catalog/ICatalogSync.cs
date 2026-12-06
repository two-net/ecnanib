using Ecnanib.Shared;

namespace Ecnanib.Catalog;

/// <summary>
/// Syncs the catalog of models from the providers' own lists, outside the schedule (FR-CAT-2,
/// FR-CAT-3), and says which models a provider lists to a user's key (FR-CAT-9). The schedule is
/// the job's, which this component registers. See docs/catalog.md.
/// </summary>
public interface ICatalogSync
{
    /// <summary>
    /// Syncs, now, the catalog of every provider that the configuration file holds a catalog key
    /// for. It is what an operator's request for a sync comes to.
    /// </summary>
    /// <param name="cancellationToken">Cancels the syncs.</param>
    /// <returns>
    /// The sync of each such provider, as it is recorded. A provider whose sync failed is among
    /// them, with why, and its catalog is as it was: one provider's failure is not another's
    /// (FR-CAT-7). A failed sync that could not be recorded either is among them all the same,
    /// and in the log. A provider without a catalog key is not synced here, and is not among them.
    /// </returns>
    Task<IReadOnlyList<CatalogSyncRun>> SyncAsync(CancellationToken cancellationToken);

    /// <summary>
    /// Starts the same sync, and does not wait for it: it answers as soon as the sync is under
    /// way, for a page that shows how it goes, with <see cref="UnderWay"/>, and how it ended,
    /// with <see cref="HistoryAsync"/>. One is started at a time: while this process syncs with
    /// the keys of the service, on demand or on the schedule, nothing is started.
    /// </summary>
    /// <remarks>
    /// A sync that is started is the catalog's own to see through. It is not given up with
    /// whatever asked for it: it ends when it is over, or when the application begins to stop,
    /// which waits for it. Each provider's sync is recorded and logged as any other, and what
    /// stops the sync as a whole is in the log too.
    /// </remarks>
    /// <param name="cancellationToken">
    /// Cancels the start, which reads the providers. A sync that is under way is not cancelled
    /// by it.
    /// </param>
    /// <returns>
    /// The id of the batch that the syncs are recorded with, or null when nothing was started:
    /// a sync is under way already, or the configuration file holds a catalog key for no
    /// provider whose models the application can list.
    /// </returns>
    Task<Guid?> StartAsync(CancellationToken cancellationToken);

    /// <summary>
    /// How the sync goes that this process runs now with the keys of the service, on demand or
    /// on the schedule: every provider, with where its sync stands. It is kept in memory, and
    /// asks nothing: not the database, and no provider.
    /// </summary>
    /// <returns>
    /// Null when this process runs no such sync. A sync that another instance runs is not said
    /// here, and neither is one that the key of a user is used for: that one is of one provider,
    /// and is over with the check of the key. Where two run at once, as a sync on demand beside
    /// the one of the schedule can, it is the one that began first.
    /// </returns>
    CatalogSyncProgress? UnderWay();

    /// <summary>
    /// The latest syncs, as they are recorded, by batch: the providers that were synced together
    /// are one batch, with the sync of each (FR-CAT-7). It reads the syncs that are recorded,
    /// and asks no provider.
    /// </summary>
    /// <param name="count">How many batches to read, at the most: 1 or more.</param>
    /// <param name="cancellationToken">Cancels the read.</param>
    /// <returns>
    /// The newest batches, the one that started last first. A sync from before the syncs said
    /// their batch is a batch of its own. A batch that is still under way has the syncs that
    /// are over by now, and is not among them before the first is.
    /// </returns>
    Task<IReadOnlyList<CatalogSyncBatch>> HistoryAsync(int count, CancellationToken cancellationToken);

    /// <summary>
    /// Tells the catalog that a provider took a user's key, and answers with the models that the
    /// provider lists to that key (FR-CAT-9). The provider is asked for its list with the key.
    /// When the configuration file holds no catalog key for the provider, the provider's catalog
    /// is refreshed with that list (FR-CAT-3). With a catalog key, the catalog stays as it is,
    /// and no sync is recorded.
    /// </summary>
    /// <param name="provider">The provider that took the key.</param>
    /// <param name="apiKey">
    /// The user's key. It is handed to the gateway for the one list, and is kept nowhere: not in
    /// the catalog, not in a log event, and not in an error.
    /// </param>
    /// <param name="cancellationToken">Cancels the list, and the refresh.</param>
    /// <returns>
    /// The identifiers of the models that the provider listed to the key, as the provider writes
    /// them, or null when it is not known what the key can use: the provider gave no list, or
    /// was not asked, because a list of it ran out of time a moment ago. A list is never empty.
    /// Whose key it is the catalog is not told: the caller keeps the answer with the key. The
    /// task fails only when the caller cancels: a provider that does not list its models, and a
    /// catalog that cannot be written, are the catalog's own to record and to log, and say
    /// nothing about the key.
    /// </returns>
    Task<IReadOnlyList<string>?> KeyValidatedAsync(AiProviderCode provider, string apiKey, CancellationToken cancellationToken);

    /// <summary>
    /// How the sync of each provider's catalog stands: its latest sync, with how it ended, and
    /// the latest one that succeeded. It is the last catalog sync per provider that an operator
    /// status screen shows (FR-OPS-2). It reads the syncs that are recorded, and asks no
    /// provider.
    /// </summary>
    /// <param name="cancellationToken">Cancels the read.</param>
    /// <returns>
    /// Every provider of the application, by its code, also one that was never synced. A row
    /// of a sync names no user and no key (FR-CAT-7), so neither does this.
    /// </returns>
    Task<IReadOnlyList<ProviderSyncStatus>> StatusAsync(CancellationToken cancellationToken);
}

/// <summary>How the sync of one provider's catalog stands.</summary>
/// <param name="Provider">The provider.</param>
/// <param name="ProviderName">What the provider is called.</param>
/// <param name="HasCatalogKey">
/// Whether the configuration file holds a key of the service for the provider. With one, the
/// catalog of the provider is synced on the schedule and on demand. Without one, it is synced
/// only when the provider takes the key of a user (FR-CAT-3). It says that there is a key, and
/// nothing of the key.
/// </param>
/// <param name="Latest">The latest sync, however it ended, or null when the provider was never synced.</param>
/// <param name="LatestSucceeded">
/// The latest sync that succeeded, which is what the catalog of the provider holds, or null when
/// none did. It is <paramref name="Latest"/> when that one succeeded.
/// </param>
public sealed record ProviderSyncStatus(
    AiProviderCode Provider, string ProviderName, bool HasCatalogKey, CatalogSyncRun? Latest, CatalogSyncRun? LatestSucceeded);

/// <summary>
/// The providers that were synced together, with the sync of each as it is recorded (FR-CAT-7):
/// one run of the schedule, one sync on demand, or the one sync that the key of a user was used
/// for.
/// </summary>
/// <param name="Id">
/// The id that the syncs of the batch carry. A sync from before the syncs said their batch is a
/// batch of its own, under the id of its row.
/// </param>
/// <param name="Cause">Why the catalog was synced, which is the same for every sync of a batch.</param>
/// <param name="StartedAt">When the first sync of the batch started.</param>
/// <param name="Runs">
/// The sync of each provider that the batch synced, by the provider's code. A provider that was
/// not synced with it has none, and neither has one whose sync is not over yet, or whose failed
/// sync could not be recorded.
/// </param>
public sealed record CatalogSyncBatch(Guid Id, CatalogSyncCause Cause, DateTimeOffset StartedAt, IReadOnlyList<CatalogSyncRun> Runs);

/// <summary>How a sync goes that this process runs now: see <see cref="ICatalogSync.UnderWay"/>.</summary>
/// <param name="BatchId">The id that the syncs of the batch are recorded with.</param>
/// <param name="StartedAt">When the batch began.</param>
/// <param name="Providers">Every provider of the application, by its code, with where its sync stands.</param>
public sealed record CatalogSyncProgress(Guid BatchId, DateTimeOffset StartedAt, IReadOnlyList<ProviderSyncProgress> Providers);

/// <summary>Where the sync of one provider stands, in a sync that is under way.</summary>
/// <param name="Provider">The provider.</param>
/// <param name="State">Where its sync stands.</param>
public sealed record ProviderSyncProgress(AiProviderCode Provider, ProviderSyncState State);

/// <summary>
/// Where the sync of one provider stands, in a sync that is under way. It is kept in memory and
/// stored nowhere.
/// </summary>
public enum ProviderSyncState
{
    /// <summary>The provider is synced with this batch, and its sync has not begun.</summary>
    Waiting,

    /// <summary>The provider is being asked for its list, or the list is being stored.</summary>
    Syncing,

    /// <summary>The sync of the provider is over, and the catalog holds what its list said.</summary>
    Succeeded,

    /// <summary>
    /// The sync of the provider is over, and failed: its catalog is as it was (FR-CAT-7). The
    /// row of the sync says why.
    /// </summary>
    Failed,

    /// <summary>
    /// The provider is not synced with this batch: the configuration file holds no catalog key
    /// for it, so its catalog is refreshed when the key of a user is validated (FR-CAT-3).
    /// </summary>
    NotSynced,
}
