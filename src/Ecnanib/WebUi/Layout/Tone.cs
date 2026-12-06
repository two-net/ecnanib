using Ecnanib.Notifications;

namespace Ecnanib.WebUi.Layout;

/// <summary>
/// How a short message of a page is to be taken: as something to know, as something that went
/// well, as something to look at, or as something that went wrong. A notice that pops up, a row
/// of the notifications, and an alert each say it with a drawing and a colour, beside the words
/// that say it themselves (FR-THM-5: nothing is told by its colour alone).
/// </summary>
public enum Tone
{
    /// <summary>Something to know.</summary>
    Info,

    /// <summary>Something that went well.</summary>
    Good,

    /// <summary>Something to look at.</summary>
    Warning,

    /// <summary>Something that went wrong, or that stops an agent.</summary>
    Bad,
}

/// <summary>What the stylesheet and the pages know a <see cref="Tone"/> by.</summary>
public static class Tones
{
    /// <summary>The name that the stylesheet knows the tone of a notice that pops up by, or none for one that only says something.</summary>
    public static string? ToastClassOf(Tone tone) => tone switch
    {
        Tone.Good => "good",
        Tone.Warning => "warn",
        Tone.Bad => "bad",
        _ => null,
    };

    /// <summary>The name that the stylesheet knows the tone of a small label by.</summary>
    public static string ChipClassOf(Tone tone) => tone switch
    {
        Tone.Good => "good",
        Tone.Warning => "warn",
        Tone.Bad => "bad",
        _ => "acc",
    };

    /// <summary>The drawing that stands for a tone.</summary>
    public static IconName IconOf(Tone tone) => tone switch
    {
        Tone.Good => IconName.Check,
        Tone.Warning => IconName.Warning,
        Tone.Bad => IconName.Cross,
        _ => IconName.Info,
    };

    /// <summary>
    /// How a notification is to be taken, by what it is about (FR-NTF-1): what stops an agent
    /// for good until its user acts, or puts money at risk, went wrong; what waits for its user
    /// or was skipped is to look at; the rest is to know. What a closed position made is in its
    /// words, so it is none of the two that a result would be.
    /// </summary>
    public static Tone Of(NotificationType type) => type switch
    {
        NotificationType.AgentHalted
            or NotificationType.ProtectionFailure
            or NotificationType.LiquidationWarning
            or NotificationType.KeyInvalid
            or NotificationType.ExchangeOutage => Tone.Bad,
        NotificationType.AttentionRequired
            or NotificationType.ModelUnavailable
            or NotificationType.EntrySkipped
            or NotificationType.ReconciliationMismatch => Tone.Warning,
        NotificationType.AgentResumed => Tone.Good,
        _ => Tone.Info,
    };
}
