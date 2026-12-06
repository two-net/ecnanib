namespace Ecnanib.Accounts;

/// <summary>
/// How much of the pages moves for a user: as their device asks, reduced, or in full
/// (FR-ANI-4). It is stored with the account by the name of its member, so a member is not
/// renamed without a migration. See docs/motion.md.
/// </summary>
/// <remarks>
/// A device that asks for reduced motion is overruled by nothing but the choice of its own
/// user: <see cref="Full"/> is chosen among the preferences, by whoever wants the pages to move
/// although the device asks for less, and it holds for their account alone.
/// </remarks>
public enum Motion
{
    /// <summary>
    /// As the device asks: the pages move, unless the device asks for reduced motion. It is what
    /// a new user has, and a visitor.
    /// </summary>
    System,

    /// <summary>Reduced, whatever the device asks: a change shows at once, and nothing moves by itself.</summary>
    Reduced,

    /// <summary>In full, whatever the device asks: the pages move also on a device that asks for reduced motion.</summary>
    Full,
}
