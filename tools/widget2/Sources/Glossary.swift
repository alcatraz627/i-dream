import SwiftUI

/// The words each pane uses, each with one plain line saying what it means.
/// Shown under the pane header's `?`. Definitions follow the code that
/// computes them (Record.swift), so a change there belongs here too.
enum Glossary {
    static func terms(_ pane: Pane) -> [(String, String)] {
        switch pane {
        case .flow: [
            ("cycle", "One pass of the daemon. An idle cycle only tidies up; the daily run is where model work happens."),
            ("productive", "A cycle that extracted at least one pattern, association or insight."),
            ("recon", "The daily join of every signal stream, followed by the paid extractors."),
            ("reader run", "The weekly pass that names the strongest clusters and puts them on a page for you."),
            ("stage card age", "How long ago that stage last did its work: the last write for signals, the last productive cycle for patterns and associations, the last recon for findings, the last run for filed, the last armed gate for landed."),
            ("drag", "Drag across the week to count every stage over just that range."),
        ]
        case .ledger: [
            ("fresh", "Written within its cadence and read by its consumer."),
            ("stale", "Past its cadence, or its consumer is behind or has never read it. Dimmed past twice the cadence."),
            ("dead", "Past twice its cadence, a queue older than its limit, or a store that does not exist."),
            ("SOURCE", "The stream: a lane or a domain."),
            ("CONSUMER", "Who reads the stream. on-demand: read only when you open it; never: no read recorded; live: read recently."),
            ("idle", "Ran and produced nothing."),
            ("retired", "A ruling took its consumer away, so it counts toward nothing."),
            ("lane", "A stream the daemon itself measures."),
            ("domain", "A stream the reader reads, such as atone or memory."),
            ("cadence", "How often the stream is expected to be written."),
            ("WRITTEN / READ", "How long ago the producer last wrote, and the consumer last read."),
            ("EVENTS", "Rows in the stream inside the reader's 28-day window."),
        ]
        case .patterns: [
            ("pattern", "A recurring behaviour the dreaming step extracted from your sessions."),
            ("strength", "How strongly the pattern holds, 0 to 1. Bigger and brighter marks are stronger."),
            ("rank", "Its place by strength among all patterns, 1 being strongest."),
            ("valence", "Whether the behaviour is good (positive) or a problem (negative)."),
            ("new", "First seen this week."),
            ("worsening", "A negative pattern seen more this week than last. Marked on the map; the legend names the mark."),
            ("reinforced", "A positive pattern seen more this week than last. Marked on the map; the legend names the mark."),
            ("easing", "Seen less this week than last."),
            ("steady", "Seen as often this week as last."),
            ("quiet", "Not seen this week or last."),
            ("association", "A link dreaming drew between two patterns, with a hypothesis; the lines on the map."),
            ("drawn", "The map shows only the strongest patterns and the ones they link to, not all of them. \"Drawn with no link\" counts the shown ones that no line touches."),
            ("category", "The kind of behaviour a pattern is about; each has its own region of the map."),
            ("occurrences", "How many times the pattern has been seen in all."),
        ]
        case .reader: [
            ("recon", "The daily join of every signal stream, followed by the paid extractors."),
            ("cluster", "Evidence rows from different streams joined on the same key."),
            ("join key", "What the rows in a cluster share, usually a mistake type or a session."),
            ("forwarded", "Clusters the weekly run sent to the model to name."),
            ("named", "Clusters the model turned into a finding with a title and a reason."),
            ("noise", "Clusters the model judged not worth your time."),
            ("structural-need", "A finding that says something needs a mechanism, not another reminder."),
            ("repeat", "A finding about the same mistake coming back."),
            ("drift", "A finding about something slowly getting worse."),
            ("provenance", "Where the evidence came from, such as a person, an agent, a pin, a proposal, or an echo of an earlier note."),
            ("evidence row", "One record from a stream that a finding rests on."),
            ("score", "How strongly the recon ranked a cluster before naming."),
            ("awaiting you", "Findings on a decision page you have not answered yet."),
        ]
        case .landing: [
            ("slug", "A mistake type from the atone log, such as structural-claim-without-reading-code."),
            ("filed", "Your answer turned the finding into a proposal. A row says where it stands: open (nothing built yet), done, rejected or superseded."),
            ("armed", "Your answer switched on a hook that now acts."),
            ("credited", "The slug moved after a fix that is in place: an armed hook or a finished proposal."),
            ("unattributed", "The slug moved but no fix in place explains it."),
            ("too soon to credit", "The fix landed under a week ago, so no full week has been measured after it."),
            ("gate candidate", "Rising and past 20 recorded mistakes: it needs a hook, not more text."),
            ("live / candidate / shadow", "A hint or nudge that is shown, one waiting for your approval, and one only being counted."),
            ("fired", "Shown to a session, counted once per session."),
            ("heed", "Whether Claude acted on a hint. Not measured yet."),
            ("TOTAL", "Every recorded mistake of that type, all time."),
            ("MOVE", "This week's count minus last week's."),
            ("worsening / easing / flat", "Here they mean MOVE above, below or at zero, not the pattern trends."),
            ("LAST", "How long ago a mistake of that type was last recorded."),
            ("CREDITED TO", "The fix that explains the move, \"too soon to credit\", or \"unattributed\"."),
        ]
        case .changes: [
            ("change", "Something i-dream did or noticed since you last closed the menu or this window, with what caused it."),
            ("new", "Not seen yet: it arrived after your last look. The menu bar number counts these, except the daily row of uncredited moves."),
            ("went live", "A hint or nudge is now shown to sessions, either because you approved it or because its mistake kept coming back."),
            ("proposal", "A proposal you filed from a weekly finding changed status, such as open to done."),
            ("job failed", "A scheduled job's last run ended with an error; the cause is the last line of its log."),
            ("moved", "A mistake type's count over the last 7 days changed, with the fix it is credited to, if any."),
        ]
        case .proposals: [
            ("proposal", "A suggested improvement in the backlog, from a weekly finding you filed or from any other session."),
            ("status", "open: not built yet; done: built; rejected or superseded: will not be built as written."),
        ]
        case .hints: [
            ("hint / nudge", "A hint is added to your prompt; a nudge is shown before a tool runs. Both only advise."),
            ("sessions", "How many sessions were shown it, counted once each."),
            ("cited", "How many sessions Claude echoed its tag in, out of those the firing scan has checked. Not checked yet means no scan has judged it."),
            ("promoted by", "you: you approved it; its evidence: its mistake kept coming back past the bar."),
        ]
        case .intentions: [
            ("intention", "A reminder a future session gets when its first prompt matches the keywords."),
            ("fires", "Times it was shown, out of the most it may be shown."),
            ("shown to", "How many sessions saw it at their start."),
            ("votes", "Down when a prompt you typed in that session corrected something it was about; up when you praised it. Only live reminders are listed; expired ones keep no votes here."),
        ]
        case .insights: [
            ("insight", "An association the wake phase judged strong enough to promote, with the rule it suggests."),
            ("intention", "The reminder this insight produced, if any."),
        ]
        case .sessions: [
            ("shown", "Live hints and nudges the session was shown."),
            ("cited", "Items the session echoed back, by the firing scan."),
            ("corrections", "Prompts in that session that corrected Claude, and ones that praised it."),
            ("votes", "The votes those prompts cast, one per reminder the session was shown, so one correction can cast several down votes. Headless runs and prompts that both corrected and praised are not counted."),
        ]
        case .evidence: [
            ("evidence row", "One record from a stream that the daily recon read."),
            ("domain", "The stream it came from, such as atone, proposals or sessions."),
            ("by", "Who made it: a person, an agent, a pin, telemetry, or an echo of an earlier note."),
        ]
        case .runs: [
            ("run", "One scheduled run of a job, from the scheduler's history: ok, failed with its exit code and reason, or unknown when the scheduler did not record how it ended."),
            ("cycle", "One consolidation pass the daemon journaled, with what it extracted. Passes that read nothing are not journaled."),
        ]
        case .gates: [
            ("armed gate", "A hook your answer on a weekly page switched on. Unlike a hint, it acts."),
        ]
        case .settings: [
            ("idle time", "How long you must be away before the daemon runs a cycle."),
            ("usage guard", "Token limits used only when the account-wide usage gate is missing."),
            ("module", "One part of i-dream that can be switched on or off."),
        ]
        }
    }
}

private struct TermsOpenKey: EnvironmentKey { static let defaultValue = false }

extension EnvironmentValues {
    /// Opens every pane's term list; the probe sets it to render them.
    var termsOpen: Bool {
        get { self[TermsOpenKey.self] }
        set { self[TermsOpenKey.self] = newValue }
    }
}
