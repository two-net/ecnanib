using Ecnanib.Accounts;
using Ecnanib.Platform.Persistence;
using Microsoft.EntityFrameworkCore;
using Microsoft.EntityFrameworkCore.Metadata.Builders;

namespace Ecnanib.Notifications;

/// <summary>
/// A group of kinds of in-app notification that a user can mute as one (FR-NTF-1): see
/// <see cref="NotificationTypes.CategoryOf"/> for the kinds of each. A member is stored by its
/// name, so renaming one changes stored data and needs a migration.
/// </summary>
public enum NotificationCategory
{
    /// <summary>A position that was opened, and one that was closed.</summary>
    Positions,

    /// <summary>An agent that is halted, that needs attention, and that runs again.</summary>
    AgentState,

    /// <summary>A model of the catalog that is unavailable.</summary>
    Catalog,
}

/// <summary>
/// That a user muted a category of in-app notifications, as a row of the
/// <c>notification_mutes</c> table (FR-NTF-1). See "Muting a category" in docs/notifications.md.
/// </summary>
/// <remarks>
/// <para>
/// <b>A row says that the category is muted for its user,</b> and a user with no row of a
/// category is told of it as of everything else: no user has muted anything until they choose
/// so, and a user who turns a category on again has no row of it again.
/// </para>
/// <para>
/// <b>Muting takes the announcement away, and not the notification.</b> A notification of a
/// muted category is still written, as one that is read: it is on the page of the
/// notifications, and raises no count, no alert, and nothing that pops up. An email for a
/// critical event is sent all the same (FR-NTF-3).
/// </para>
/// <para>
/// <b>It is the user's own choice, and a preference of theirs.</b> It says nothing of who the
/// user is: an id, the name of a category, and a time. It is in the export of the user's data.
/// </para>
/// </remarks>
/// <param name="userId">The user who muted the category.</param>
/// <param name="category">The category that is muted.</param>
/// <param name="mutedAt">When they muted it.</param>
public sealed class NotificationMute(Guid userId, NotificationCategory category, DateTimeOffset mutedAt) : IUserOwned
{
    public Guid UserId { get; } = userId;

    public NotificationCategory Category { get; } = category;

    public DateTimeOffset MutedAt { get; } = mutedAt;
}

internal sealed class NotificationMuteConfiguration : IEntityTypeConfiguration<NotificationMute>
{
    public void Configure(EntityTypeBuilder<NotificationMute> builder)
    {
        builder.ToTable("notification_mutes");

        // A user has muted a category or has not: the row is found by its user and its
        // category, and there is one at the most. The key finds the rows of a user as well.
        builder.HasKey(mute => new { mute.UserId, mute.Category });

        builder.Property(mute => mute.UserId).ValueGeneratedNever();
        builder.Property(mute => mute.Category);
        builder.Property(mute => mute.MutedAt);

        // The choice belongs to the account and goes with it when it is deleted (FR-ACC-9).
        builder.HasOne<User>()
            .WithMany()
            .HasForeignKey(mute => mute.UserId)
            .OnDelete(DeleteBehavior.Cascade);
    }
}

/// <summary>
/// Which categories of in-app notifications the signed-in user muted, which is the user's own
/// choice (FR-NTF-1). See "Muting a category" in docs/notifications.md.
/// </summary>
/// <remarks>
/// <para>
/// The user is the one of the session, and the choice of anyone else is neither read nor changed
/// (NFR-SEC-3). The choice exposes no key and moves no money, so it asks for no proof of
/// identity, and is in no event of the audit trail.
/// </para>
/// <para>
/// Only the kinds of a category can be muted. What puts money at risk, and what is of no
/// category, is always announced: see <see cref="NotificationTypes.CategoryOf"/>.
/// </para>
/// </remarks>
public interface INotificationMutes
{
    /// <summary>
    /// The categories that the signed-in user muted. No user has muted any until they choose so.
    /// </summary>
    /// <param name="request">The request, which says who is signed in.</param>
    Task<IReadOnlySet<NotificationCategory>> OfUserAsync(HttpContext request);

    /// <summary>
    /// Mutes a category for the signed-in user, or turns it on again. It holds for the
    /// notifications that are raised from then on: what was raised before stays as it is, read
    /// or not. A choice that is made twice changes nothing the second time.
    /// </summary>
    /// <param name="request">The request, which says who is signed in.</param>
    /// <param name="category">The category.</param>
    /// <param name="muted">Whether the category is to be muted.</param>
    Task SetAsync(HttpContext request, NotificationCategory category, bool muted);
}

/// <summary>Reads and stores which categories of notifications a user muted.</summary>
internal sealed class StoredNotificationMutes(
    IDbContextFactory<EcnanibDbContext> contexts, TimeProvider clock, ILogger<StoredNotificationMutes> logger) : INotificationMutes
{
    public async Task<IReadOnlySet<NotificationCategory>> OfUserAsync(HttpContext request)
    {
        var userId = SignedInUser.RequiredIdOf(request);
        var cancellationToken = request.RequestAborted;

        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // Asked for by owner: the rows of another user say nothing here.
        var muted = await context.Set<NotificationMute>()
            .AsNoTracking()
            .OwnedBy(userId)
            .Select(mute => mute.Category)
            .ToListAsync(cancellationToken);

        return muted.ToHashSet();
    }

    public async Task SetAsync(HttpContext request, NotificationCategory category, bool muted)
    {
        // A number that names no category is the mistake of whoever calls, and is stored for nobody.
        if (!Enum.IsDefined(category))
        {
            throw new ArgumentOutOfRangeException(nameof(category), category, "There is no such category of notifications.");
        }

        var userId = SignedInUser.RequiredIdOf(request);
        var cancellationToken = request.RequestAborted;

        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        if (!muted)
        {
            // By owner: the row of the user, and no other.
            if (await context.Set<NotificationMute>()
                .OwnedBy(userId)
                .Where(mute => mute.Category == category)
                .ExecuteDeleteAsync(cancellationToken) > 0)
            {
                logger.LogInformation("User {UserId} turned the notifications of the category {NotificationCategory} on again", userId, category);
            }

            return;
        }

        var now = clock.GetUtcNow();

        // A category is stored by its name, as the model stores it.
        var name = category.ToString();

        // Of two forms that are sent at the same time, the second finds the row of the first,
        // and writes nothing: a user has one row of a category at the most. The statement names
        // the owner itself.
        var written = await context.Database.ExecuteSqlAsync(
            $"""
            INSERT INTO notification_mutes (user_id, category, muted_at)
            VALUES ({userId}, {name}, {now})
            ON CONFLICT (user_id, category) DO NOTHING
            """,
            cancellationToken);

        if (written > 0)
        {
            logger.LogInformation("User {UserId} muted the notifications of the category {NotificationCategory}", userId, category);
        }
    }
}

/// <summary>
/// That a user muted a category of in-app notifications, as the export of the user's data holds
/// it (NFR-SEC-9, FR-NTF-1).
/// </summary>
/// <param name="Category">The category that is muted.</param>
/// <param name="MutedAt">When the user muted it.</param>
public sealed record ExportedNotificationMute(NotificationCategory Category, DateTimeOffset MutedAt);

/// <summary>
/// Which categories of in-app notifications a user muted, for the export of their data
/// (NFR-SEC-9, FR-NTF-1): a preference of the user, which is in the export. The section has one
/// row for each category that the user muted, and none for a user who muted nothing.
/// </summary>
internal sealed class NotificationMutesExport : IExportedPart
{
    public string Section => "notificationMutes";

    public async Task<IReadOnlyList<object>> ReadAsync(EcnanibDbContext context, Guid userId, CancellationToken cancellationToken)
    {
        // The rows of the user, where there are any: asked for by owner.
        var mutes = await context.Set<NotificationMute>()
            .AsNoTracking()
            .OwnedBy(userId)
            .ToListAsync(cancellationToken);

        // In the order of the categories, which is the same wherever the database runs.
        return [.. mutes.OrderBy(mute => mute.Category).Select(mute => new ExportedNotificationMute(mute.Category, mute.MutedAt))];
    }
}
