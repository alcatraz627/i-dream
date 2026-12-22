import SwiftUI

/// The glance: what the owner sees on a click of the glyph. Top to bottom it
/// answers is it alive, what moved since the last look, what the loop holds,
/// and what waits on whom. Every row and box is a dive into the dashboard.
struct DropdownView: View {
    /// The panel's height on screen, where a drag starts. A class, so writing it redraws nothing.
    private final class ShownHeight { var height: CGFloat? }

    /// As tall as its content asks, and never taller than `height`.
    private struct UpTo: Layout {
        var height: CGFloat
        func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
            let ideal = subviews[0].sizeThatFits(ProposedViewSize(width: DropdownView.width, height: nil))
            return CGSize(width: DropdownView.width, height: min(ideal.height, height))
        }
        func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
            subviews[0].place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
        }
    }

    @ObservedObject var model: AppModel
    /// Written by every hover and read only by the footer, so a pointer crossing
    /// the rows redraws one line and not the whole menu.
    let help: HoverHelp
    var openLogs: () -> Void = {}
    /// The popover's starting height; the row list scrolls inside it. Nil in
    /// the probe, which renders the whole thing.
    var height: CGFloat?
    /// The probe draws the default height whatever the owner last dragged to.
    var heightOverride: CGFloat?

    static let width: CGFloat = 424
    static let height: CGFloat = 540

    /// The height the owner dragged the popover to; the grip at the bottom sets it.
    @AppStorage("ui.dropdownHeight") private var savedHeight: Double = Double(DropdownView.height)
    @State private var dragStart: Double?
    @State private var shown = ShownHeight()

    private var maxHeight: Double { Double((NSScreen.main?.visibleFrame.height ?? 900) - 60) }
    private var liveHeight: CGFloat? {
        if let heightOverride { return heightOverride }
        return height == nil ? nil : CGFloat(min(max(savedHeight, 320), maxHeight))
    }

    init(model: AppModel, height: CGFloat? = nil, heightOverride: CGFloat? = nil, openLogs: @escaping () -> Void = {}) {
        self.model = model
        self.help = model.help
        self.height = height
        self.heightOverride = heightOverride
        self.openLogs = openLogs
    }

    var body: some View {
        // With little to list, the panel is only as tall as its rows.
        if let cap = liveHeight, model.record != nil {
            UpTo(height: cap) { panel }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { shown.height = $0 }
                .background(P.bg)
        } else {
            panel.frame(width: Self.width, height: liveHeight, alignment: .top).background(P.bg)
        }
    }

    private var panel: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let r = model.record {
                strip(r)
                nextLine(r)
                sinceLine(r)
                if height != nil {
                    ScrollView { groups(r) }.frame(maxHeight: .infinity)
                } else {
                    groups(r)
                }
            } else {
                emptyState
                if height != nil { Spacer(minLength: 0) }
            }
            MenuFooter(model: model, help: help, openLogs: openLogs)
            if height != nil { grip }
        }
        .frame(width: Self.width)
    }

    /// Drag to make the popover taller or shorter.
    private var grip: some View {
        Capsule().fill(P.fg3.opacity(0.5)).frame(width: 36, height: 4)
            .frame(maxWidth: .infinity).frame(height: 10)
            .contentShape(Rectangle())
            .onHover { inside in
                if inside { NSCursor.resizeUpDown.push() } else { NSCursor.pop() }
                help.text = inside ? "Drag to resize" : ""
            }
            .accessibilityLabel("Resize the menu")
            .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { v in
                    let start = dragStart ?? min(savedHeight, Double(shown.height ?? .infinity))
                    dragStart = start
                    savedHeight = min(max(start + v.translation.height, 320), maxHeight)
                }
                .onEnded { _ in dragStart = nil })
    }

    private func groups(_ r: Record) -> some View {
        VStack(alignment: .leading, spacing: 0) {
                // Whether anything needs the owner is the first answer, above
                // the schedule's Run early buttons, which are optional.
                group("You", r.you, empty: "Nothing waits on you. i-dream runs on its own schedule.", emptyProminent: true)
                // Then what is broken, and whether i-dream's own runs happened:
                // the picture and the stage boxes come after the answers.
                systemGroup(r)
                ownRuns(r)
                band(r)
                ribbon(r)
                schedule(r)
                group("Quiet", r.quiet, empty: nil)
                if !r.checks.isEmpty {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(r.checks, id: \.self) { c in
                            Label(c, systemImage: "xmark.octagon").font(F.meta).foregroundStyle(P.red).fixedSize(horizontal: false, vertical: true)
                        }
                    }.padding(.horizontal, 14).padding(.vertical, 6)
                }
        }
    }

    /// i-dream's own health. While the outcome checks (about two seconds) have
    /// not answered, it says "Checking" and not "nothing wrong"; if they could
    /// not run, it says so and offers another try.
    private func systemGroup(_ r: Record) -> some View {
        let waiting = model.verifying && r.outcomes == nil
        let broken = model.verifyError != nil && r.outcomes == nil
        return group("System", r.system, empty: (waiting || broken) ? nil : "nothing wrong",
                     note: r.failingOutcomes.isEmpty ? nil : "Next check \(r.nextRecheck.map { whenText($0, r.now) } ?? "at the next run")",
                     footer: AnyView(VStack(alignment: .leading, spacing: 3) {
            if waiting { Busy(text: "Checking outcomes") }
            if let why = model.verifyError {
                HStack(spacing: 8) {
                    Label(r.outcomes == nil ? "Outcome checks did not run: \(why)" : "The last outcome check failed, these are from before: \(why)", systemImage: "xmark.octagon")
                        .font(F.meta).foregroundStyle(P.red).fixedSize(horizontal: false, vertical: true)
                    Button { model.refreshVerifyIfDue(force: true) } label: { Text("Try again").font(F.meta).foregroundStyle(P.blue) }
                        .buttonStyle(.plain)
                        .hint("Run the outcome checks again", help)
                }
            } else if model.verifying && !waiting {
                Busy(text: "Checking outcomes", color: P.fg3).afterDelay(0.5)
            }
        }.padding(.horizontal, 14).padding(.bottom, 6)))
    }

    // MARK: strip

    private func strip(_ r: Record) -> some View {
        let mood = r.mood
        return VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 7) {
                    Dot(color: r.daemonRunning ? P.green : P.red)
                        .hint(r.daemonRunning ? "Daemon running" : "Daemon stopped", help)
                    Image(systemName: r.idleNow ? "moon.zzz" : "sun.max").font(.system(size: 11)).foregroundStyle(P.fg2)
                        .hint(r.idleNow ? "Idle now, a cycle may start" : "Active now", help)
                    Text("i-dream").font(F.title).foregroundStyle(P.fg)
                    Text(metaLine(r)).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
                        .hint((r.lastProductive.map { "Last productive cycle \(absoluteTime($0))" } ?? "No productive cycle yet")
                              + (r.lastCycle.map { "\nLast cycle \(ageText(r.now.timeIntervalSince($0))) ago" } ?? ""), help)
                    Spacer(minLength: 4)
                    HStack(spacing: 5) {
                        Dot(color: P.sev(mood.sev))
                        Text(mood.word).font(F.meta).foregroundStyle(P.fg2)
                    }
                    .hint(mood.sentence, help)
                }
                HStack(spacing: 12) {
                    stripLink("person.crop.circle.badge.exclamationmark", "\(r.awaitingItems)", "for you",
                              Dive(pane: .reader, scope: .run(r.awaitingPages.first?.week ?? "")), "Items waiting on you (opens Reader)")
                    stripLink("clock.badge.exclamationmark", "\(r.count(.stale))", "stale", Dive(pane: .ledger, scope: .sourceState(.stale)), "Stale sources (opens Ledger)")
                    let worst = r.system.first { $0.sev == .bad }
                    stripLink("exclamationmark.triangle", "\(r.broken)", "broken", worst?.dive ?? Dive(pane: .flow), worst?.title ?? "All checks pass", alert: r.broken > 0)
                    Spacer(minLength: 0)
                }
            }
            .padding(.horizontal, 14).padding(.top, 10).padding(.bottom, 6)
            // The tide sits in its own band under the text, never behind it.
            Tide(level: ["calm": 0, "paused": 0, "settled": 1, "restless": 2][mood.word] ?? 3)
                .frame(maxWidth: .infinity)
                .frame(height: 26)
        }
        .fixedSize(horizontal: false, vertical: true)
        .overlay(alignment: .bottom) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    private func metaLine(_ r: Record) -> String {
        let prod = r.lastProductive.map { "productive \(ageText(r.now.timeIntervalSince($0))) ago" } ?? "never productive"
        // The last cycle's age is in the hover; idle is the moon icon beside it.
        return "\(r.version) · \(prod)"
    }

    private func stripLink(_ icon: String, _ n: String, _ noun: String, _ d: Dive, _ phrase: String, alert: Bool = false) -> some View {
        Button { model.open(d) } label: {
            HStack(spacing: 3) {
                Image(systemName: icon).font(.system(size: 10)).foregroundStyle(alert ? P.red : P.fg2)
                Text(n).font(F.meta.weight(.semibold)).foregroundStyle(alert ? P.red : P.fg)
                Text(noun).font(F.meta).foregroundStyle(alert ? P.red : P.fg2)
            }
        }
        .buttonStyle(LitButton())
        .hint(phrase, help)
    }

    // MARK: what runs when

    /// The next scheduled run, pinned so it shows at any popover height.
    private func nextLine(_ r: Record) -> some View {
        let first = r.jobs.first
        return HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text("NEXT").font(F.label).tracking(0.6).foregroundStyle(P.fg3)
            if let j = first, let at = j.held ?? j.next {
                Text("\(j.title) \(whenText(at, r.now))\(j.held != nil ? ", delayed" : "")")
                    .font(F.meta).foregroundStyle(P.fg)
            } else {
                Text("nothing scheduled").font(F.meta).foregroundStyle(P.amber)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 14).padding(.vertical, 5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .bottom) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    private func schedule(_ r: Record) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionLabel(text: "Schedule · runs on its own").padding(.horizontal, 14).padding(.top, 8).padding(.bottom, 4)
            if r.jobs.isEmpty {
                Text("no i-dream jobs in the gcc schedule").font(F.meta).foregroundStyle(P.amber).padding(.horizontal, 14).padding(.bottom, 6)
            }
            ForEach(r.jobs) { j in jobView(j, r) }
            if let note = model.jobNote {
                Text(note.text).font(F.meta).foregroundStyle(note.failed ? P.red : P.fg2)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 14).padding(.vertical, 4)
            }
        }
    }

    private func jobView(_ j: JobRow, _ r: Record) -> some View {
        // History stamps whole seconds, so a run that finished within the
        // click's second can carry an earlier stamp than the click itself.
        let started = model.jobStarted[j.name].flatMap { s in (j.lastRun ?? .distantPast) < s.addingTimeInterval(-2) ? s : nil }
        let last: String = {
            guard let at = j.lastRun else { return "never run" }
            let outcome = j.lastSkip ?? (!j.lastFailed ? "ok" : j.failedOutside ? "partly" : "failed")
            return "last ran \(ageText(r.now.timeIntervalSince(at))) ago, \(outcome)"
        }()
        let when: String = {
            if let s = started { return "started \(ageText(r.now.timeIntervalSince(s))) ago, running" }
            if let h = j.held { return "delayed to \(whenText(h, r.now))" }
            if let n = j.next { return "next \(whenText(n, r.now))" }
            return "no next run"
        }()
        let open = model.openJobs.contains(j.name)
        let running = started != nil || j.running
        let busyNow = model.jobBusy[j.name] != nil
        let bad = j.failedOutside ? P.amber : P.red
        return HStack(alignment: .top, spacing: 8) {
            // A run in progress outranks the last outcome: it is neither failed nor fine yet.
            Dot(color: running || j.held != nil ? P.amber : j.lastRun == nil ? P.fg3 : j.lastFailed ? bad : P.green).padding(.top, 5)
                .hint(running ? "Running now" : j.held != nil ? "Delayed" : j.lastRun == nil ? "Never run" : j.lastFailed ? "Last run failed" : "Last run ok", help)
            VStack(alignment: .leading, spacing: 1) {
                Button {
                    withAnimation(Motion.slow) { if open { model.openJobs.remove(j.name) } else { model.openJobs.insert(j.name) } }
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "chevron.right").font(.system(size: 9)).foregroundStyle(P.fg3).rotationEffect(.degrees(open ? 90 : 0))
                        Text(j.title).font(F.body).foregroundStyle(P.fg)
                        if j.running { Text("running now").font(F.meta).foregroundStyle(P.amber) }
                    }
                }
                .buttonStyle(LitButton())
                .hint(open ? "Hide the command and log" : "Show the command and log", help)
                Text("\(when) · \(last)").font(F.meta).foregroundStyle(j.lastFailed && !running ? bad : P.fg2)
                    .fixedSize(horizontal: false, vertical: true)
                    .hint(j.lastRun.map { "Last ran \(absoluteTime($0))" } ?? "Never run", help)
                if let doing = model.jobBusy[j.name] { Busy(text: doing, color: P.fg2) }
                // What the job does is what tells a newcomer it runs by itself;
                // without it, the probe's first-look check reads the run button as a chore.
                Text(j.what).font(F.meta).foregroundStyle(P.fg3).lineLimit(open ? nil : 1).truncationMode(.tail)
                    .fixedSize(horizontal: false, vertical: open)
                    .hint(open ? "" : "Open the row to read all of it", help)
                if model.confirmRun == j.name { runConfirm(j).transition(.opacity) }
                if open { jobDetail(j).transition(.opacity) }
            }
            Spacer(minLength: 6)
            VStack(alignment: .trailing, spacing: 3) {
                Button { withAnimation(Motion.slow) { model.requestRun(j) } } label: {
                    // Optional, so it reads as a link, not a call to action.
                    Text("Run early").font(F.meta).foregroundStyle(P.fg2)
                }
                .buttonStyle(LitButton()).disabled(started != nil || model.confirmRun == j.name || busyNow)
                .opacity(started != nil || model.confirmRun == j.name || busyNow ? 0.5 : 1)
                .hint(runPhrase(j, started: started != nil), help)
                // The command to run it yourself, without opening the row.
                if let manual = j.manual {
                    CopyButton(value: manual, what: "Copy the terminal command", help: help)
                }
                if j.held != nil {
                    Button { model.cancelHold(j.name) } label: {
                        Text("Cancel delay").font(F.meta).foregroundStyle(P.blue)
                    }.buttonStyle(.plain).disabled(busyNow).opacity(busyNow ? 0.5 : 1)
                    .hint(busyNow ? "Wait for the last request to finish" : "Run it at its usual time again", help)
                } else if j.delayable && started == nil {
                    Menu {
                        Button("In 1 hour") { model.delayJob(j.name, hours: 1) }
                        Button("In 3 hours") { model.delayJob(j.name, hours: 3) }
                        Button("Tomorrow 09:00") { model.delayJob(j.name, until: tomorrowAt(9, r.now)) }
                    } label: {
                        Text("Later").font(F.meta).foregroundStyle(P.blue)
                    }
                    .menuStyle(.borderlessButton).menuIndicator(.visible).fixedSize()
                    .disabled(busyNow).opacity(busyNow ? 0.5 : 1)
                    .hint(busyNow ? "Wait for the last request to finish" : "Delay the next run", help)
                }
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 6)
        .overlay(alignment: .top) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    /// What Run early says under the pointer, including why it is switched off.
    private func runPhrase(_ j: JobRow, started: Bool) -> String {
        if let doing = model.jobBusy[j.name] { return doing }
        if started { return "Already running" }
        if model.confirmRun == j.name { return "Answer the question below first" }
        return "Run \(j.title.lowercased()) now"
    }

    /// The question a review asks before it starts early: what it will do and
    /// what it costs. Nothing runs until the owner says so.
    private func runConfirm(_ j: JobRow) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(j.runEarlyWarning).font(F.meta).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 12) {
                Button { model.confirmRun = nil; model.runJob(j.name, title: j.title.lowercased()) } label: {
                    Text("Run it now").font(F.meta.weight(.semibold)).foregroundStyle(P.blue)
                }.buttonStyle(LitButton())
                .hint("Start it and spend the tokens it names", help)
                Button { model.confirmRun = nil } label: {
                    Text("Not now").font(F.meta).foregroundStyle(P.fg2)
                }.buttonStyle(LitButton())
                .hint("Leave it on its schedule", help)
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 6).fill(P.card))
        .overlay(RoundedRectangle(cornerRadius: 6).stroke(P.amber.opacity(0.6), lineWidth: 0.5))
        .padding(.top, 3)
    }

    /// What a job really does: the headless command the scheduler runs, the
    /// same work as a command to paste into a terminal and watch, and the
    /// last lines of its log.
    private func jobDetail(_ j: JobRow) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            if let manual = j.manual {
                HStack(spacing: 6) {
                    Text("Run it yourself").font(F.label).tracking(0.4).foregroundStyle(P.fg3)
                    CopyButton(value: manual, what: "Copy the command", help: help)
                }
                if let note = j.manualNote {
                    Text(note).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
                }
                Text(manual).font(F.mono).foregroundStyle(P.fg).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Text("The scheduler runs").font(F.label).tracking(0.4).foregroundStyle(P.fg3)
            Text(j.command.isEmpty ? "no command recorded" : j.command).font(F.mono).foregroundStyle(P.fg2)
                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 6) {
                Text("Last log lines").font(F.label).tracking(0.4).foregroundStyle(P.fg3)
                if !j.logPath.isEmpty { CopyButton(value: j.logPath, what: "Copy the log path", help: help) }
            }
            if j.logTail.isEmpty {
                Text("the log is empty").font(F.meta).foregroundStyle(P.fg3)
            }
            ForEach(Array(j.logTail.enumerated()), id: \.offset) { _, line in
                Text(line).font(F.mono).foregroundStyle(P.fg3).lineLimit(2).textSelection(.enabled)
            }
        }
        .padding(.top, 6)
    }

    // MARK: since you last looked

    private func sinceLine(_ r: Record) -> some View {
        let s = r.since
        var parts: [String] = []
        if s.newRun { parts.append("a new reader run") }
        if s.newClusters > 0 { parts.append(plural(s.newClusters, "new cluster")) }
        if s.newLanded > 0 { parts.append("\(s.newLanded) landed") }
        if s.newAwaiting > 0 { parts.append("\(plural(s.newAwaiting, "more item")) waiting on you") }
        if s.movedEffects > 0 { parts.append(plural(s.movedEffects, "effect") + " moved") }
        let lead = s.first ? "FIRST LOOK" : "SINCE YOU LAST LOOKED, \(ageText(s.ago).uppercased()) AGO"
        let body = s.first ? "nothing to compare yet" : (parts.isEmpty ? "nothing moved" : parts.joined(separator: " · "))
        let shown = s.changes.prefix(4)
        return VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(lead).font(F.label).tracking(0.6).foregroundStyle(P.fg3)
                if s.changes.isEmpty {
                    Text(body).font(F.meta).foregroundStyle(s.anything ? P.fg : P.fg2).fixedSize(horizontal: false, vertical: true)
                        .hint(s.first ? "The next open compares against this one" : "Changes since you last looked", help)
                }
            }
            ForEach(Array(shown)) { c in
                ChangeRow(change: c, now: r.now, unseen: c.counts, help: help) { model.open($0) }
            }
            if s.changes.count > shown.count {
                Button { model.open(Dive(pane: .changes)) } label: {
                    Text("and \(s.changes.count - shown.count) more · open Changes").font(F.meta).foregroundStyle(P.teal)
                }
                .buttonStyle(.plain)
                .hint("Open Changes", help)
            }
        }
        .padding(.horizontal, 14).padding(.vertical, 7)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(P.card)
        .overlay(alignment: .bottom) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    // MARK: i-dream's own runs

    /// The two runs that are i-dream's own, whoever starts them: the daily read and the weekly page.
    private func ownRuns(_ r: Record) -> some View {
        let daily = r.ownRuns.first { $0.name == "idream-daily" }
        let weekly = r.ownRuns.first { $0.name == "idream-weekly" }
        let page = r.runs.first
        let pageAge = ageText(parseDate(page?.at).map { r.now.timeIntervalSince($0) })
        return VStack(alignment: .leading, spacing: 0) {
            SectionLabel(text: "Last runs").padding(.horizontal, 14).padding(.top, 8).padding(.bottom, 2)
            if let daily { runRow("Daily read", daily, r, extra: daily.state == "done" ? tookText(daily.seconds) : daily.reason, Dive(pane: .runs)) }
            if let weekly, weekly.state != "done" {
                runRow("Weekly page", weekly, r, extra: weekly.reason, Dive(pane: .reader))
            } else if let page {
                runLine("Weekly page", dot: r.weeklyBroken == nil ? P.green : P.red, "\(page.week) · \(pageAge) ago · \(plural(r.findings.filter { $0.week == page.week }.count, "finding"))", Dive(pane: .reader))
            }
        }
        .padding(.bottom, 6)
        .overlay(alignment: .top) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    private func runRow(_ title: String, _ j: StatusDoc.DailyRun.Job, _ r: Record, extra: String, _ d: Dive) -> some View {
        let ago = parseDate(j.started).map { "\(ageText(r.now.timeIntervalSince($0))) ago" } ?? ""
        let dot: Color = ["done": P.green, "failed": P.red, "held": P.amber, "running": P.amber][j.state] ?? P.fg3
        return runLine(title, dot: dot, [j.state, ago, extra].filter { !$0.isEmpty }.joined(separator: " · "), d)
    }

    private func runLine(_ title: String, dot: Color, _ text: String, _ d: Dive) -> some View {
        HoverRow(action: { model.open(d) }) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Dot(color: dot)
                Text(title).font(F.body).foregroundStyle(P.fg)
                Spacer(minLength: 6)
                Text(text).font(F.meta).foregroundStyle(P.fg2).lineLimit(1).truncationMode(.tail)
            }
            .padding(.horizontal, 14).padding(.vertical, 4)
        }
        .hint(title == "Daily read" ? "Open Cycles and runs" : "Open Reader", help)
    }

    private func tookText(_ s: Int) -> String { s < 120 ? "\(s) s" : "\(s / 60) min" }

    // MARK: band: small constellation + the effect note

    private func band(_ r: Record) -> some View {
        HStack(spacing: 0) {
            Constellation(patterns: r.compactPatterns, associations: r.associations, focus: nil, big: false,
                          onSelect: { model.open(Dive(pane: .patterns, scope: .pattern($0.id))) }, help: help)
                .frame(minHeight: 84)
            VStack(alignment: .leading, spacing: 3) {
                SectionLabel(text: "Do fixes work")
                Button { model.open(Dive(pane: .landing)) } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(r.fixVerdict.word).font(F.body).foregroundStyle(r.fixVerdict.sev == .none ? P.fg : P.sev(r.fixVerdict.sev))
                        if r.fixes.judged > 0 {
                            share("Fixed", r.fixes, P.teal)
                            share("Unfixed", r.unfixed, P.fg3)
                        } else {
                            Text(r.fixVerdict.detail).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .buttonStyle(LitButton())
                .hint("Mistakes that came up less (opens Landing)", help)
            }
            .padding(.leading, 10).padding(.trailing, 14).padding(.vertical, 7)
            .frame(width: 200, alignment: .leading)
            .overlay(alignment: .leading) { Rectangle().fill(P.hair).frame(width: 0.5) }
        }
        .overlay(alignment: .bottom) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    /// One side of the comparison: how many of these mistakes came up less.
    @ViewBuilder private func share(_ name: String, _ n: (judged: Int, dropped: Int), _ color: Color) -> some View {
        if n.judged > 0 {
            HStack(spacing: 6) {
                Text(name).frame(width: 46, alignment: .leading)
                ShareBar(share: Double(n.dropped) / Double(n.judged), color: color)
                Text("\(n.dropped) of \(n.judged)").monospacedDigit().frame(width: 50, alignment: .trailing)
            }
            .font(F.meta).foregroundStyle(P.fg2)
        }
    }

    // MARK: ribbon

    private func ribbon(_ r: Record) -> some View {
        HStack(spacing: 0) {
            box("antenna.radiowaves.left.and.right", "Signals", r.sources.count, "sources",
                "\(r.count(.fresh)) fresh · \(r.count(.stale)) stale · \(r.eventsTotal.formatted()) events",
                sev: !r.dead.isEmpty ? .bad : r.count(.stale) > 0 ? .warn : .ok, Dive(pane: .ledger),
                !r.dead.isEmpty ? "Open Ledger: \(plural(r.dead.count, "dead source"))" : r.count(.stale) > 0 ? "Open Ledger: \(plural(r.count(.stale), "stale source"))" : "Open Ledger")
            Connector(moving: r.since.newClusters > 0)
            box("text.magnifyingglass", "Reader", r.findings.filter { $0.week == r.runs.first?.week }.count, "findings",
                "\(r.runs.first?.week ?? "no run") · \(ageText(parseDate(r.runs.first?.at).map { r.now.timeIntervalSince($0) })) ago · \(r.awaitingItems) for you",
                sev: r.weeklyBroken != nil ? .bad : r.awaitingItems > 0 ? .wait : .ok, Dive(pane: .reader),
                r.weeklyBroken != nil ? "Open Reader: the weekly review failed" : r.awaitingItems > 0 ? "Open Reader: \(r.awaitingItems) waiting on you" : "Open Reader")
            Connector(moving: r.since.newLanded > 0)
            box("tray.and.arrow.down", "Landing", r.filed.count, "filed",
                r.filedByStatus.prefix(2).map { "\($0.count) \($0.status)" }.joined(separator: " · "),
                sev: r.landed.isEmpty ? .none : .ok, Dive(pane: .landing), "Open Landing")
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.horizontal, 14).padding(.top, 10).padding(.bottom, 4)
    }

    private func box(_ icon: String, _ name: String, _ n: Int, _ noun: String, _ sub: String, sev: Sev, _ d: Dive, _ phrase: String) -> some View {
        Button { model.open(d) } label: {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 4) {
                    Image(systemName: icon).font(.system(size: 9)).foregroundStyle(P.fg3)
                    SectionLabel(text: name)
                    Spacer(minLength: 0)
                    Dot(color: P.sev(sev), size: 7)
                }
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text("\(n)").font(F.big).foregroundStyle(P.fg)
                    Text(noun).font(F.meta).foregroundStyle(P.fg2)
                }
                Text(sub).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .padding(.horizontal, 9).padding(.vertical, 7)
            .background(RoundedRectangle(cornerRadius: 8).fill(P.card))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(P.hair, lineWidth: 0.5))
        }
        .buttonStyle(LitButton(pad: 0, radius: 8))
        .hint(phrase, help)
    }

    // MARK: rows

    private func group(_ title: String, _ rows: [Row], empty: String?, note: String? = nil,
                       emptyProminent: Bool = false, footer: AnyView? = nil) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionLabel(text: title).padding(.horizontal, 14).padding(.top, 8).padding(.bottom, 4)
            if rows.isEmpty, let empty {
                Text(empty).font(emptyProminent ? F.body : F.meta).foregroundStyle(emptyProminent ? P.fg : P.fg3)
                    .padding(.horizontal, 14).padding(.bottom, 6)
            }
            if !rows.isEmpty, let note {
                Text(note).font(F.meta).foregroundStyle(P.fg3).fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 14).padding(.bottom, 4)
            }
            ForEach(rows) { row in rowView(row) }
            if let footer { footer.padding(.top, rows.isEmpty ? 0 : 4) }
        }
    }

    private func rowView(_ row: Row) -> some View {
        HoverRow(action: { model.open(row.dive) }) {
            HStack(alignment: .top, spacing: 8) {
                Dot(color: P.sev(row.sev)).padding(.top, 5)
                    .hint(Self.sevPhrase(row.sev), help, rest: "Open \(row.dive.pane.title)")
                Icon(name: row.icon, color: row.dim ? P.fg3 : P.fg2).padding(.top, 2)
                VStack(alignment: .leading, spacing: 1) {
                    Text(row.title).font(F.body).foregroundStyle(row.dim ? P.fg2 : P.fg).fixedSize(horizontal: false, vertical: true)
                    Text(row.detail).font(F.meta).foregroundStyle(row.dim ? P.fg3 : P.fg2).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 6)
                VStack(alignment: .trailing, spacing: 3) {
                    if row.age != nil { AgeText(age: row.age, note: row.ageNote, now: model.record?.now, help: help, rest: "Open \(row.dive.pane.title)") }
                    if let a = row.action, let url = row.url {
                        Button { model.openURL(url) } label: {
                            Text(a + " ›").font(F.meta.weight(.semibold)).foregroundStyle(P.blue)
                        }.buttonStyle(.plain)
                        .hint("Open the decision page", help, rest: "Open \(row.dive.pane.title)")
                    }
                }
            }
            .padding(.horizontal, 14).padding(.vertical, 6)
            .overlay(alignment: .top) { Rectangle().fill(P.hair).frame(height: 0.5) }
        }
        .onHover { help.text = $0 ? "Open \(row.dive.pane.title)" : "" }
    }

    private static func sevPhrase(_ s: Sev) -> String {
        switch s {
        case .ok: "Fine"
        case .wait: "Waiting on you"
        case .warn: "Needs a look"
        case .bad: "Failing"
        case .none: "For your information"
        }
    }

    // MARK: empty

    @ViewBuilder private var emptyState: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 7) {
                Image(systemName: "moon.zzz").foregroundStyle(P.fg2)
                Text("i-dream").font(F.title)
            }
            switch model.reading {
            case .loading, .fresh, .stale: loadingSkeleton
            case .unavailable(let why):
                Label(why, systemImage: "minus.circle").font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
                Text("Install i-dream, then open this menu again").font(F.meta).foregroundStyle(P.fg3)
            case .failed(let why):
                Label(why, systemImage: "xmark.octagon").font(F.meta).foregroundStyle(P.red).fixedSize(horizontal: false, vertical: true)
                Button("Retry") { model.refresh() }.font(F.meta)
            }
        }
        .padding(14)
    }

    /// The menu drawn in grey at its real sizes: the strip, the next line and
    /// three rows. The first read takes about 0.15 s, so it shows only when
    /// that read is slow.
    private var loadingSkeleton: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                ForEach([62, 54, 58, 120], id: \.self) { SkeletonBar(width: CGFloat($0), height: 9) }
            }
            SkeletonBar(width: 250, height: 9)
            ForEach(0..<3, id: \.self) { _ in
                HStack(alignment: .top, spacing: 8) {
                    Circle().fill(P.fg3.opacity(0.25)).frame(width: 7, height: 7).padding(.top, 3)
                    VStack(alignment: .leading, spacing: 5) {
                        SkeletonBar(width: 220, height: 10)
                        SkeletonBar(width: 300, height: 8)
                    }
                    Spacer(minLength: 0)
                    SkeletonBar(width: 28, height: 8)
                }
            }
            Busy(text: "Reading status", color: P.fg3)
        }
        .afterDelay(1)
    }
}

/// The menu's last line: two ways out, how old the reading is, and what the pointer is over.
private struct MenuFooter: View {
    @ObservedObject var model: AppModel
    @ObservedObject var help: HoverHelp
    var openLogs: () -> Void
    @State private var overAge = false

    var body: some View {
        HStack(spacing: 14) {
            Button { model.open(Dive(pane: .flow)) } label: { Label("Dashboard", systemImage: "moon.zzz").font(F.meta).fixedSize() }
                .buttonStyle(LitButton()).foregroundStyle(P.fg2)
                .hint("Open the dashboard window", help)
            Button(action: openLogs) { Label("Logs", systemImage: "text.alignleft").font(F.meta).fixedSize() }
                .buttonStyle(LitButton()).foregroundStyle(P.fg2)
                .hint("Open today's daemon log", help)
            if help.text.isEmpty || overAge { readingAge.onHover { inside in overAge = inside; help.text = inside ? readingPhrase : "" } }
            Spacer(minLength: 6)
            // One line at a small size, cut to fit, so a hover never changes the
            // footer's height or pushes the panel wider than the window.
            Text(help.text.isEmpty ? (model.record == nil ? "" : "Click a row to open it") : help.text)
                .font(.system(size: 10)).italic().foregroundStyle(P.fg3)
                .lineLimit(1).truncationMode(.tail).frame(minWidth: 0, alignment: .trailing)
        }
        .padding(.horizontal, 14)
        .frame(height: 32)
        .overlay(alignment: .top) { Rectangle().fill(P.hair).frame(height: 0.5) }
    }

    /// The clock time behind "read 1m ago".
    private var readingPhrase: String {
        switch model.reading {
        case .fresh(let at): "Read from the CLI at \(absoluteTime(at))"
        case .stale(let at, _): "Last good read at \(absoluteTime(at))"
        default: ""
        }
    }

    @ViewBuilder private var readingAge: some View {
        switch model.reading {
        case .fresh(let at):
            Text("read \(ageText(Date().timeIntervalSince(at))) ago").font(F.meta).foregroundStyle(P.fg3).fixedSize()
        case .stale(let at, let why):
            Text("as of \(ageText(Date().timeIntervalSince(at))): \(why)").font(F.meta).foregroundStyle(P.amber).fixedSize(horizontal: false, vertical: true)
        default: EmptyView()
        }
    }
}

/// The arrow between two ribbon boxes. A pulse travels it only when data
/// moved through that stage since the last look; under Reduce Motion the
/// pulse is a still dot.
struct Connector: View {
    var moving: Bool
    @Environment(\.accessibilityReduceMotion) private var reduce
    var body: some View {
        ZStack {
            Image(systemName: "arrow.right").font(.system(size: 10)).foregroundStyle(P.fg3)
            if moving {
                if reduce {
                    Circle().fill(P.teal).frame(width: 5, height: 5).offset(y: -7)
                } else {
                    TimelineView(.animation(minimumInterval: 1 / 20)) { t in
                        let f = t.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 2.6) / 2.6
                        Circle().fill(P.teal).frame(width: 5, height: 5).offset(x: CGFloat(f) * 14 - 7, y: -7).opacity(f < 0.9 ? 1 : 0)
                    }
                }
            }
        }
        .frame(width: 18)
    }
}

/// One change, as a row: what kind, what happened, why, and a click that
/// opens where it happened.
struct ChangeRow: View {
    var change: Change
    var now: Date
    var unseen: Bool
    /// Set in the popover, where tooltips never show; the hints go to its footer.
    var help: HoverHelp? = nil
    var open: (Dive) -> Void

    var body: some View {
        Button { open(change.dive) } label: {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Dot(color: unseen ? P.amber : P.fg3, size: 6)
                    .hint(unseen ? "Not seen yet" : "Seen", help, rest: "Open where it happened")
                Text(change.kindWord.uppercased()).font(F.label).tracking(0.6).foregroundStyle(P.fg3).frame(width: 74, alignment: .leading)
                VStack(alignment: .leading, spacing: 1) {
                    Text(change.text).font(F.meta).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
                    Text("because " + change.cause).font(F.meta).foregroundStyle(P.fg2).lineLimit(2).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 6)
                AgeText(age: now.timeIntervalSince(change.seen), now: now, help: help, rest: "Open where it happened")
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .hint("Open where it happened", help)
    }
}
