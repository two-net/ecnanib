using Ecnanib.Platform.Persistence;
using Microsoft.EntityFrameworkCore;

namespace Ecnanib.Agents;

/// <summary>
/// The agents of a user by their names, for a part of a page that names an agent where no
/// request says who is signed in: the bar of every page, which lists what its user was told,
/// is written over the connection of its page as well (FR-NTF-1, FR-NTF-2). A page that is
/// written for a request reads its agents through <see cref="IStoredAgents"/>.
/// </summary>
/// <remarks>
/// It is asked for by owner, as a page asks: whoever asks hands over the user who is signed in,
/// and an agent of another user is not found (NFR-SEC-3). It only reads, and holds nothing of an
/// agent but its id and its name.
/// </remarks>
public interface IAgentNames
{
    /// <summary>
    /// The names of the agents of a user, by their ids. An agent that was deleted is not among
    /// them, so what was said about it leads nowhere.
    /// </summary>
    /// <param name="userId">The user, who is the one that is signed in.</param>
    /// <param name="cancellationToken">Ends the read.</param>
    Task<IReadOnlyDictionary<Guid, string>> OfUserAsync(Guid userId, CancellationToken cancellationToken);
}

/// <summary>Reads the names of the agents of a user from their rows.</summary>
internal sealed class AgentNames(IDbContextFactory<EcnanibDbContext> contexts) : IAgentNames
{
    public async Task<IReadOnlyDictionary<Guid, string>> OfUserAsync(Guid userId, CancellationToken cancellationToken)
    {
        await using var context = await contexts.CreateDbContextAsync(cancellationToken);

        // Asked for by owner: a user has few agents, which the index of their owner holds.
        return await context.Set<Agent>()
            .AsNoTracking()
            .OwnedBy(userId)
            .ToDictionaryAsync(agent => agent.Id, agent => agent.Name, cancellationToken);
    }
}
