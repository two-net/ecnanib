using Ecnanib.Accounts;

namespace Ecnanib.WebUi.Animation;

/// <summary>
/// How much of a page moves: as the device asks, reduced, or in full (FR-ANI-4). The server
/// decides it for every page that it answers with, and writes it into the first element of the
/// page beside the theme, so the stylesheet gives nothing that moves to a page that says
/// "reduce", and everything to one that says "full". What the device asks is for the stylesheet
/// to see, and the server is never told it. See docs/motion.md.
/// </summary>
public static class PageMotion
{
    /// <summary>
    /// How much moves on the page that a request is answered with. For a user who is signed in
    /// it is what their account says, on every device. A visitor has chosen nothing, and nothing
    /// is stored for one: their pages move as their device asks.
    /// </summary>
    public static Motion Of(HttpContext request)
    {
        ArgumentNullException.ThrowIfNull(request);

        return SignedInUser.MotionOf(request.User) ?? Motion.System;
    }

    /// <summary>
    /// What a page says of it to the stylesheet and to the scripts, as <c>data-motion</c> on its
    /// first element: <c>reduce</c> or <c>full</c>, as the stylesheet of the reference design
    /// names them. A page that moves as the device asks says nothing, and the stylesheet follows
    /// the device.
    /// </summary>
    public static string? AttributeOf(Motion motion) => motion switch
    {
        Motion.Reduced => "reduce",
        Motion.Full => "full",
        _ => null,
    };

    /// <summary>A choice as a form spells it: <c>system</c>, <c>reduced</c>, or <c>full</c>.</summary>
    public static string WordOf(Motion motion) => motion switch
    {
        Motion.Reduced => "reduced",
        Motion.Full => "full",
        _ => "system",
    };

    /// <summary>The choice that a word names, or null for anything that is no such word.</summary>
    public static Motion? OfWord(string? word) => word switch
    {
        "system" => Motion.System,
        "reduced" => Motion.Reduced,
        "full" => Motion.Full,
        _ => null,
    };
}
