import SwiftUI

/// The glance: what the owner sees on a click of the glyph. One headline says
/// how i-dream is, with the week's dreaming drawn beside it. Under it come only
/// the things that need someone, then what it holds and what runs next.
/// Detail opens on a click, and every row leads into the dashboard.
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
    /// The panel's starting height; the cards scroll inside it. Nil in
    /// the probe, which renders the whole thing.
    var height: CGFloat?
    /// The probe draws the default height whatever the owner last dragged to.
    var heightOverride: CGFloat?

    static let width: CGFloat = 372
    static let height: CGFloat = 540

    /// The height the owner dragged the panel to; the grip at the bottom sets it.
    @AppStorage("ui.dropdownHeight") private var savedHeight: Double = Double(DropdownView.height)
    @State private var dragStart: Double?
    @State private var shown = ShownHeight()
    @State private var notesOpen = false

    private var maxHeight: Double { Double((model.menuRoom ?? NSScreen.main?.visibleFrame.height ?? 900) - 60) }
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

    // The panel draws no backdrop of its own: the window under it does.
    var body: some View {
        sized
            .backgroundPreferenceValue(MenuStops.self) { stops in
                let _ = model.cursor.stops = stops
                Color.clear
            }
            .environmentObject(model.cursor)
    }

    @ViewBuilder private var sized: some View {
        // With little to list, the panel is only as tall as its rows.
        if let cap = liveHeight, model.record != nil {
            UpTo(height: cap) { panel }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { shown.height = $0 }
        } else {
            panel.frame(width: Self.width).fixedSize(horizontal: false, vertical: true)
        }
    }

    private var panel: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let r = model.record {
                hero(r)
                if height != nil {
                    ScrollViewReader { proxy in
                        ScrollView { cards(r) }.background(FollowCursor(proxy: proxy))
                    }
                    .frame(maxHeight: .infinity)
                } else {
                    cards(r)
                }
            } else {
                emptyState
            }
            MenuFooter(model: model, help: help, openLogs: openLogs)
            if height != nil, model.record != nil { grip }
        }
        .frame(width: Self.width)
    }

    /// Drag to make the panel taller or shorter.
    private var grip: some View {
        Capsule().fill(P.fg3.opacity(0.5)).frame(width: 36.sp, height: 4.sp)
            .frame(maxWidth: .infinity).frame(height: 10.sp)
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

    private func cards(_ r: Record) -> some View {
        VStack(alignment: .leading, spacing: 10.sp) {
            attention(r)
            if !r.since.changes.isEmpty { news(r) }
            holds(r)
            schedule(r)
            notes(r)
        }
        .padding(.horizontal, 12.sp).padding(.bottom, 10.sp)
    }

    // MARK: the headline

    private func hero(_ r: Record) -> some View {
        let h = model.headline(r)
        let checking = model.verifying && r.outcomes == nil
        return HStack(spacing: 12.sp) {
            Button { model.open(h.dive) } label: {
                HStack(spacing: 12.sp) {
                    HeroTile(icon: h.icon, tint: h.tint)
                    VStack(alignment: .leading, spacing: 2.sp) {
                        Text(h.title).font(F.hero).foregroundStyle(P.fg)
                            .fixedSize(horizontal: false, vertical: true)
                        if checking { Busy(text: h.sub) }
                        else if !h.sub.isEmpty { Text(h.sub).font(F.heroSub).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true) }
                    }
                }
            }
            .buttonStyle(LitButton(pad: 5, radius: 10))
            .menuStop(pad: 5, radius: 10) { model.open(h.dive) }
            .hint(h.fact ?? "Open \(h.dive.pane.title)", help)
            Spacer(minLength: 4)
            Button { model.open(Dive(pane: .flow)) } label: { WeekOfDreams(cycles: r.cycles, now: r.now) }
                .buttonStyle(LitButton(pad: 5, radius: 8))
                .hint(weekPhrase(r), help)
        }
        .padding(.horizontal, 14.sp).padding(.top, 14.sp).padding(.bottom, 12.sp)
    }

    private func weekPhrase(_ r: Record) -> String {
        "\(plural(r.weekCycles.filter(\.produced).count, "useful cycle")) in 7 days"
    }

    // MARK: what needs someone

    /// What waits on the owner, then what is broken or worth a look. Not drawn when there is nothing.
    @ViewBuilder private func attention(_ r: Record) -> some View {
        // The headline says a single stop whole; a row under it would say it again.
        let rows = r.you + (r.system.filter { $0.sev == .bad }.count == 1 ? r.system.filter { $0.sev != .bad } : r.system)
        if !rows.isEmpty || model.verifyError != nil || !r.checks.isEmpty {
            MenuCard {
                ForEach(Array(rows.enumerated()), id: \.element.id) { i, row in
                    if i > 0 { CardLine() }
                    attentionRow(row)
                }
                if model.verifyError != nil {
                    if !rows.isEmpty { CardLine() }
                    HStack(spacing: 8.sp) {
                        IconTile(name: "arrow.triangle.2.circlepath", tint: P.red)
                        Text(r.outcomes == nil ? "Run the checks again" : "The last check did not finish").font(F.body).foregroundStyle(P.fg)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: 6)
                        Button { model.refreshVerifyIfDue(force: true) } label: { Label("Try again", systemImage: "arrow.clockwise").font(F.meta).foregroundStyle(P.blue) }
                            .buttonStyle(LitButton()).menuStop(pad: 4, radius: 5) { model.refreshVerifyIfDue(force: true) }
                            .hint(model.verifyError ?? "", help)
                    }
                    .padding(.horizontal, 10.sp).padding(.vertical, 8.sp)
                }
                ForEach(r.checks, id: \.self) { c in
                    CardLine()
                    cardNote(c, color: P.red)
                }
            }
        }
    }

    private func attentionRow(_ row: Row) -> some View {
        CardRow(action: { model.open(row.dive) }) {
            HStack(alignment: .top, spacing: 10.sp) {
                IconTile(name: row.icon, tint: P.sev(row.sev))
                VStack(alignment: .leading, spacing: 2.sp) {
                    Text(row.title).font(F.body.weight(.medium)).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
                    Text(row.detail).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
                    if let a = row.action, let url = row.url {
                        Button { model.openURL(url) } label: {
                            Label(a, systemImage: "arrow.up.forward.square").font(F.meta.weight(.semibold)).foregroundStyle(P.blue)
                        }
                        .buttonStyle(LitButton()).menuStop(pad: 4, radius: 5) { model.openURL(url) }.padding(.top, 3.sp)
                        .hint("Open the decision page", help, rest: "Open \(row.dive.pane.title)")
                    }
                }
                Spacer(minLength: 6)
                if let age = row.age { Text(ageText(age)).font(F.meta).foregroundStyle(P.fg2).monospacedDigit()
                    .hint([row.ageNote, absoluteTime(age: age, now: r_now)].compactMap { $0 }.joined(separator: " "), help, rest: "Open \(row.dive.pane.title)") }
            }
        }
        .onHover { help.text = $0 ? row.fact ?? "Open \(row.dive.pane.title)" : "" }
    }

    private var r_now: Date { model.record?.now ?? Date() }

    private func cardNote(_ text: String, color: Color = P.fg2) -> some View {
        Text(text).font(F.meta).foregroundStyle(color).fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10.sp).padding(.vertical, 7.sp)
    }

    // MARK: since you last looked

    private func news(_ r: Record) -> some View {
        let all = r.since.changes
        let rows = all.prefix(3)
        return MenuCard(title: r.since.first ? "New" : "New since \(ageText(r.since.ago)) ago", icon: "sparkles", tint: P.amber) {
            ForEach(Array(rows)) { c in
                CardRow(action: { model.open(c.dive) }, tight: true) {
                    HStack(alignment: .firstTextBaseline, spacing: 8.sp) {
                        Text(c.text.prefix(1).uppercased() + c.text.dropFirst()).font(F.meta).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: 6)
                        Text(ageText(r.now.timeIntervalSince(c.seen))).font(F.meta).foregroundStyle(P.fg2).monospacedDigit()
                    }
                }
                .hint("Because \(c.cause)", help)
            }
            if all.count > rows.count {
                CardRow(action: { model.open(Dive(pane: .changes)) }, tight: true) {
                    HStack { Text("\(all.count - rows.count) more").font(F.meta).foregroundStyle(P.blue); Spacer(minLength: 0); Chevron() }
                }
                .hint("Open Changes", help)
            }
        }
    }

    // MARK: what it holds

    private func holds(_ r: Record) -> some View {
        let stale = r.count(.stale), dead = r.dead.count
        let open = r.filedByStatus.first { $0.status == "open" }?.count ?? 0
        let findings = r.findings.filter { $0.week == r.runs.first?.week }.count
        return MenuCard {
            HStack(spacing: 0) {
                figure(r.sources.count, "sources", dead + stale > 0 ? "\(dead + stale) quiet" : "all fresh", .none, Dive(pane: .ledger), "\(r.eventsTotal.formatted()) events in 28 days")
                Rectangle().fill(P.hair).frame(width: 1).padding(.vertical, 10.sp)
                figure(findings, findings == 1 ? "finding" : "findings", "last review", .none, Dive(pane: .reader),
                       "Weekly review \(r.runs.first?.week ?? "not run yet"), \(ageText(parseDate(r.runs.first?.at).map { r.now.timeIntervalSince($0) })) ago")
                Rectangle().fill(P.hair).frame(width: 1).padding(.vertical, 10.sp)
                figure(open, open == 1 ? "fix" : "fixes", "to build", .none, Dive(pane: .landing), "Filed from your answers: \(r.filedStatusLine)")
            }
            .fixedSize(horizontal: false, vertical: true)
            CardLine()
            CardRow(action: { model.open(Dive(pane: .landing)) }) {
                HStack(spacing: 8.sp) {
                    Text("Do fixes work").font(F.body).foregroundStyle(P.fg)
                    Spacer(minLength: 6)
                    Text(r.fixVerdict.word).font(F.body).foregroundStyle(r.fixVerdict.sev == .none ? P.fg2 : P.sev(r.fixVerdict.sev))
                    Chevron()
                }
            }
            .hint(r.fixes.judged > 0 ? "Came up less: \(r.fixes.dropped) of \(r.fixes.judged) fixed, \(r.unfixed.dropped) of \(r.unfixed.judged) not" : r.fixVerdict.detail, help)
        }
    }

    /// One number the owner can take in at a glance, and the way to what it counts.
    private func figure(_ n: Int, _ noun: String, _ sub: String, _ sev: Sev, _ d: Dive, _ phrase: String) -> some View {
        CardRow(action: { model.open(d) }) {
            VStack(alignment: .leading, spacing: 1) {
                HStack(alignment: .firstTextBaseline, spacing: 4.sp) {
                    Text("\(n)").font(F.big).foregroundStyle(P.fg)
                    Text(noun).font(F.meta).foregroundStyle(P.fg)
                }
                Text(sub).font(F.meta).foregroundStyle(sev == .none ? P.fg2 : P.sev(sev))
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .hint(phrase, help)
    }

    // MARK: what runs next

    private func schedule(_ r: Record) -> some View {
        MenuCard(title: "Runs on its own", icon: "clock", tint: P.blue) {
            if r.jobs.isEmpty { cardNote("Nothing scheduled", color: P.amber) }
            ForEach(r.jobs) { j in jobView(j, r) }
            if let note = model.jobNote { cardNote(note.text, color: note.failed ? P.red : P.fg2) }
        }
    }

    private func jobView(_ j: JobRow, _ r: Record) -> some View {
        // History stamps whole seconds, so a run that finished within the
        // click's second can carry an earlier stamp than the click itself.
        let started = model.jobStarted[j.name].flatMap { s in (j.lastRun ?? .distantPast) < s.addingTimeInterval(-2) ? s : nil }
        let running = started != nil || j.running
        let doing = model.jobBusy[j.name]
        let asking = model.confirmRun == j.name
        let open = model.openJobs.contains(j.name) || asking
        // A run in progress outranks the last outcome: it is neither failed nor fine yet.
        let bad: Color? = running || j.held != nil ? nil : j.lastFailed ? (j.failedOutside ? P.amber : P.red) : nil
        // The day and time; how far off it is waits on the hover.
        let at = (j.held ?? j.next).map { String(whenText($0, r.now).split(separator: "(")[0]).trimmingCharacters(in: .whitespaces) }
        return VStack(alignment: .leading, spacing: 0) {
            CardRow(action: {
                withAnimation(Motion.slow) { if open { model.openJobs.remove(j.name); if asking { model.confirmRun = nil } } else { model.openJobs.insert(j.name) } }
            }, tight: true) {
                HStack(spacing: 8.sp) {
                    Text(j.title).font(F.body).foregroundStyle(P.fg)
                    if let bad { Text(j.failedOutside ? "partly failed" : "failed").font(F.meta).foregroundStyle(bad) }
                    Spacer(minLength: 6)
                    if let doing { Busy(text: doing) }
                    else if running { Busy(text: "Running") }
                    else { Text(at.map { j.held != nil ? "Delayed to \($0)" : $0 } ?? "No next run").font(F.meta).foregroundStyle(j.held != nil || at == nil ? P.amber : P.fg2).monospacedDigit() }
                    Chevron(open: open)
                }
            }
            .hint(lastLine(j, r), help)
            if open { jobOpen(j, r, started: started, busy: doing != nil).transition(.opacity) }
        }
    }

    /// "Last ran 9h ago, ok".
    private func lastLine(_ j: JobRow, _ r: Record) -> String {
        guard let at = j.lastRun else { return "Never run" }
        let outcome = j.lastSkip ?? (!j.lastFailed ? "ok" : j.failedOutside ? "partly" : "failed")
        return "Last ran \(ageText(r.now.timeIntervalSince(at))) ago, \(outcome)"
    }

    /// An opened job: what it does, how it last went, and everything that can be done with it.
    private func jobOpen(_ j: JobRow, _ r: Record, started: Date?, busy: Bool) -> some View {
        let off = started != nil || model.confirmRun == j.name || busy
        return VStack(alignment: .leading, spacing: 6.sp) {
            Text(j.what.prefix(1).uppercased() + j.what.dropFirst()).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
            Text(lastLine(j, r)).font(F.meta).foregroundStyle(P.fg2)
                .hint(j.lastRun.map { "Last ran \(absoluteTime($0))" } ?? "Never run", help)
            if j.lastFailed, let why = j.errorLine { Text(why).font(F.meta).foregroundStyle(j.failedOutside ? P.amber : P.red).fixedSize(horizontal: false, vertical: true) }
            VStack(alignment: .leading, spacing: 6.sp) {
                HStack(spacing: 16.sp) {
                    Button { withAnimation(Motion.slow) { model.requestRun(j) } } label: { Label("Run early", systemImage: "play") }
                        .buttonStyle(LitButton()).menuStop(pad: 4, radius: 5) { if !off { model.requestRun(j) } }.disabled(off).opacity(off ? 0.5 : 1)
                        .hint(runPhrase(j, started: started != nil), help)
                    if j.held != nil {
                        Button { model.cancelHold(j.name) } label: { Label("Cancel delay", systemImage: "xmark") }
                            .buttonStyle(LitButton()).menuStop(pad: 4, radius: 5) { if !busy { model.cancelHold(j.name) } }.disabled(busy).opacity(busy ? 0.5 : 1)
                            .hint(busy ? "Wait for the last request to finish" : "Run it at its usual time again", help)
                    }
                }
                if j.held == nil && j.delayable && started == nil {
                    HStack(spacing: 14.sp) {
                        Label("Delay", systemImage: "clock.arrow.circlepath").foregroundStyle(P.fg2)
                        delay("1 hour", busy) { model.delayJob(j.name, hours: 1) }
                        delay("3 hours", busy) { model.delayJob(j.name, hours: 3) }
                        delay("to tomorrow 09:00", busy) { model.delayJob(j.name, until: tomorrowAt(9, r.now)) }
                    }
                }
            }
            .font(F.meta).foregroundStyle(P.blue).padding(.vertical, 2.sp)
            if model.confirmRun == j.name { runConfirm(j) }
            if model.openJobs.contains(j.name) { jobDetail(j) }
        }
        .padding(.horizontal, 10.sp).padding(.bottom, 10.sp)
    }

    private func delay(_ label: String, _ busy: Bool, _ act: @escaping () -> Void) -> some View {
        Button(action: act) { Text(label) }.buttonStyle(LitButton()).menuStop(pad: 4, radius: 5) { if !busy { act() } }
            .disabled(busy).opacity(busy ? 0.5 : 1)
            .hint(busy ? "Wait for the last request to finish" : "Delay the next run", help)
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
        VStack(alignment: .leading, spacing: 5.sp) {
            Text(j.runEarlyWarning).font(F.meta).foregroundStyle(P.fg).fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 12.sp) {
                Button { model.confirmRun = nil; model.runJob(j.name, title: j.title.lowercased()) } label: {
                    Text("Run it now").font(F.meta.weight(.semibold)).foregroundStyle(P.blue)
                }.buttonStyle(LitButton()).menuStop(pad: 4, radius: 5) { model.confirmRun = nil; model.runJob(j.name, title: j.title.lowercased()) }
                .hint("Start it and spend the tokens it names", help)
                Button { model.confirmRun = nil } label: {
                    Text("Not now").font(F.meta).foregroundStyle(P.fg2)
                }.buttonStyle(LitButton()).menuStop(pad: 4, radius: 5) { model.confirmRun = nil }
                .hint("Leave it on its schedule", help)
            }
        }
        .padding(8.sp)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 6.sp).fill(P.card))
        .overlay(RoundedRectangle(cornerRadius: 6.sp).stroke(P.amber.opacity(0.6), lineWidth: 0.5))
        .padding(.top, 3.sp)
    }

    /// The command and the log, folded away: they are for when something is wrong.
    @ViewBuilder private func jobDetail(_ j: JobRow) -> some View {
        let open = model.openLogs.contains(j.name)
        let turn = { withAnimation(Motion.slow) { if open { model.openLogs.remove(j.name) } else { model.openLogs.insert(j.name) } } }
        Button(action: turn) {
            HStack(spacing: 5.sp) { Text("Command and log").font(F.meta).foregroundStyle(P.fg2); Chevron(open: open) }
        }
        .buttonStyle(LitButton()).menuStop(pad: 4, radius: 5, turn)
        if open {
            VStack(alignment: .leading, spacing: 5.sp) {
                if let manual = j.manual {
                    detailHead("To run it in a terminal", copy: manual, "Copy the command")
                    if let note = j.manualNote { Text(note).font(F.meta).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true) }
                    mono(manual)
                }
                detailHead("On schedule", copy: j.command, "Copy the scheduled command")
                mono(j.command.isEmpty ? "No command recorded" : j.command)
                detailHead("End of the log", copy: j.logPath, "Copy the log's path")
                if j.logTail.isEmpty { Text("Empty").font(F.meta).foregroundStyle(P.fg2) }
                ForEach(Array(j.logTail.enumerated()), id: \.offset) { _, line in mono(line) }
            }
            .transition(.opacity)
        }
    }

    private func detailHead(_ title: String, copy: String, _ what: String) -> some View {
        HStack(spacing: 6.sp) {
            Text(title).font(F.label).foregroundStyle(P.fg2)
            if !copy.isEmpty { CopyButton(value: copy, what: what, help: help) }
        }
        .padding(.top, 3.sp)
    }

    private func mono(_ text: String) -> some View {
        Text(text).font(F.mono).foregroundStyle(P.fg2).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }

    // MARK: notes

    /// Things worth knowing that ask nothing of anyone, folded into one line.
    @ViewBuilder private func notes(_ r: Record) -> some View {
        // Fresh sources are the first figure above.
        let rows = r.quiet.filter { $0.id != "fresh" }
        if !rows.isEmpty {
            MenuCard {
                CardRow(action: { withAnimation(Motion.slow) { notesOpen.toggle() } }, tight: true) {
                    HStack(spacing: 8.sp) {
                        Text(plural(rows.count, "note")).font(F.body).foregroundStyle(P.fg2)
                        if rows.contains(where: { $0.sev == .warn }) { Dot(color: P.amber, size: 6) }
                        Spacer(minLength: 6)
                        Chevron(open: notesOpen)
                    }
                }
                .hint(rows.map(\.title).joined(separator: ", "), help)
                if notesOpen {
                    ForEach(rows) { row in
                        CardLine()
                        attentionRow(row)
                    }
                    .transition(.opacity)
                }
            }
        }
    }

    // MARK: empty

    @ViewBuilder private var emptyState: some View {
        switch model.reading {
        case .loading, .fresh, .stale: loadingSkeleton
        case .unavailable(let why): standIn("Not installed", "Install i-dream", "Program not found", why, "shippingbox.fill", P.fg3, then: "Then open this menu again")
        case .failed(let why): standIn("No reading", "i-dream did not answer", "Read failed", why, "exclamationmark.triangle.fill", P.red, retry: true)
        }
    }

    /// The headline when there is no reading: what is wrong and what to do. The exact
    /// reason is on the hover, and in full in the dashboard window.
    private func standIn(_ title: String, _ sub: String, _ state: String, _ why: String, _ icon: String, _ tint: Color, retry: Bool = false, then: String? = nil) -> some View {
        VStack(alignment: .leading, spacing: 12.sp) {
            HStack(spacing: 12.sp) {
                HeroTile(icon: icon, tint: tint)
                VStack(alignment: .leading, spacing: 2.sp) {
                    Text(title).font(F.hero).foregroundStyle(P.fg)
                    Text(sub).font(F.heroSub).foregroundStyle(P.fg2).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
            }
            MenuCard {
                cardNote(state).hint(why, help)
                if let then { cardNote(then) }
                if retry {
                    CardLine()
                    CardRow(action: { model.refresh() }, tight: true) {
                        Label("Try again", systemImage: "arrow.clockwise").font(F.body).foregroundStyle(P.blue)
                    }
                    .hint("Read i-dream again", help)
                }
            }
        }
        .padding(.horizontal, 12.sp).padding(.top, 14.sp).padding(.bottom, 8.sp)
    }

    /// The menu drawn in grey at its real sizes. The first read takes about
    /// 0.15 s, so it shows only when that read is slow.
    private var loadingSkeleton: some View {
        VStack(alignment: .leading, spacing: 10.sp) {
            HStack(spacing: 12.sp) {
                RoundedRectangle(cornerRadius: 10.sp, style: .continuous).fill(P.fg3.opacity(0.25)).frame(width: 40.sp, height: 40.sp)
                VStack(alignment: .leading, spacing: 7.sp) {
                    SkeletonBar(width: 110.sp, height: 13.sp)
                    Busy(text: "Reading status")
                }
            }
            .padding(.leading, 2.sp).padding(.bottom, 4.sp)
            MenuCard {
                HStack(spacing: 30.sp) { ForEach(0..<3, id: \.self) { _ in SkeletonBar(width: 70.sp, height: 16.sp) } }.padding(12.sp)
            }
            MenuCard {
                VStack(alignment: .leading, spacing: 14.sp) {
                    ForEach(0..<3, id: \.self) { _ in
                        HStack { SkeletonBar(width: 90.sp, height: 10.sp); Spacer(); SkeletonBar(width: 80.sp, height: 10.sp) }
                    }
                }
                .padding(12.sp)
            }
        }
        .padding(.horizontal, 12.sp).padding(.top, 14.sp).padding(.bottom, 8.sp)
        .afterDelay(1)
    }
}

/// The headline's picture: white on the state's own colour.
struct HeroTile: View {
    var icon: String
    var tint: Color
    var body: some View {
        Image(systemName: icon).font(.system(size: 18.ic, weight: .medium)).foregroundStyle(.white)
            .frame(width: 40.sp, height: 40.sp)
            .background(RoundedRectangle(cornerRadius: 10.sp, style: .continuous)
                .fill(LinearGradient(colors: [tint.opacity(0.95), tint.opacity(0.65)], startPoint: .top, endPoint: .bottom)))
    }
}

/// Seven days of dreaming: a bar a day, taller for more cycles that found
/// something, a stub for a day with none.
struct WeekOfDreams: View {
    var cycles: [CycleMark]
    var now: Date

    var body: some View {
        let cal = Calendar.current
        let letters = DateFormatter().veryShortWeekdaySymbols ?? []
        HStack(alignment: .bottom, spacing: 5.sp) {
            ForEach((0..<7).reversed(), id: \.self) { back in
                let day = cal.date(byAdding: .day, value: -back, to: now) ?? now
                let n = cycles.filter { $0.kind == "cycle" && $0.produced && cal.isDate($0.at, inSameDayAs: day) }.count
                VStack(spacing: 4.sp) {
                    RoundedRectangle(cornerRadius: 2.5.sp, style: .continuous)
                        .fill(n > 0 ? AnyShapeStyle(LinearGradient(colors: [P.violet, P.blue], startPoint: .top, endPoint: .bottom)) : AnyShapeStyle(P.fg3.opacity(0.35)))
                        .frame(width: 9.sp, height: n > 0 ? 10 + 6 * CGFloat(min(n, 3)) : 3)
                    Text(letters[safe: cal.component(.weekday, from: day) - 1] ?? "")
                        .font(.system(size: 10.ic, weight: back == 0 ? .bold : .regular)).foregroundStyle(back == 0 ? P.fg : P.fg2)
                }
                .frame(width: 11.sp, height: 44.sp, alignment: .bottom)
            }
        }
        .accessibilityHidden(true)
    }
}

/// A group on the panel: a light fill the panel's material shows through.
struct MenuCard<Content: View>: View {
    var title: String? = nil
    var icon: String = ""
    var tint: Color = P.fg2
    @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let title {
                HStack(spacing: 6.sp) {
                    Image(systemName: icon).font(.system(size: 11 * F.k, weight: .semibold)).foregroundStyle(tint)
                    Text(title).font(F.meta.weight(.semibold)).foregroundStyle(P.fg2)
                }
                .padding(.horizontal, 10.sp).padding(.top, 9.sp).padding(.bottom, 3.sp)
            }
            content
        }
        .padding(.bottom, title == nil ? 0 : 4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 10.sp, style: .continuous).fill(P.glass))
        .clipShape(RoundedRectangle(cornerRadius: 10.sp, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 10.sp, style: .continuous).strokeBorder(P.hair, lineWidth: 0.5).allowsHitTesting(false))
    }
}

/// A row in a card, clickable across its whole width.
struct CardRow<Content: View>: View {
    var action: () -> Void
    var tight = false
    @ViewBuilder var content: Content
    var body: some View {
        HoverRow(action: action) {
            content.padding(.horizontal, 10.sp).padding(.vertical, tight ? 6 : 9).frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// The hairline between rows of one card, inset to the text. A whole point tall: half a point
/// falls between the pixels of an ordinary display and some lines vanish.
struct CardLine: View { var body: some View { Rectangle().fill(P.hair).frame(height: 1).padding(.leading, 10.sp) } }

struct Chevron: View {
    var open = false
    var body: some View {
        Image(systemName: "chevron.right").font(.system(size: 9.ic, weight: .semibold)).foregroundStyle(P.fg2)
            .rotationEffect(.degrees(open ? 90 : 0))
    }
}

/// What a row is about, on a soft tile in its state's colour.
struct IconTile: View {
    var name: String
    var tint: Color
    var body: some View {
        Image(systemName: name).font(.system(size: 12.ic, weight: .semibold)).foregroundStyle(tint)
            .frame(width: 26.sp, height: 26.sp)
            .background(RoundedRectangle(cornerRadius: 7.sp, style: .continuous).fill(tint.opacity(0.16)))
    }
}

/// The menu's last line: two ways out, how old the reading is, and what the pointer is over.
private struct MenuFooter: View {
    @ObservedObject var model: AppModel
    @ObservedObject var help: HoverHelp
    var openLogs: () -> Void
    @State private var overAge = false

    var body: some View {
        HStack(spacing: 14.sp) {
            Button { model.open(Dive(pane: .flow)) } label: { Label("Dashboard", systemImage: "moon.zzz").font(F.meta).fixedSize() }
                .buttonStyle(LitButton()).menuStop(pad: 4, radius: 5) { model.open(Dive(pane: .flow)) }.foregroundStyle(P.fg2)
                .hint("Open the dashboard window", help)
            Button(action: openLogs) { Image(systemName: "text.alignleft").font(F.meta).accessibilityLabel("Logs") }
                .buttonStyle(LitButton()).menuStop(pad: 4, radius: 5, openLogs).foregroundStyle(P.fg2)
                .hint("Open today's daemon log", help)
            if help.text.isEmpty || overAge { readingAge.onHover { inside in overAge = inside; help.text = inside ? readingPhrase : "" } }
            Spacer(minLength: 6)
            // Two short lines fit the footer's fixed height, so a hover never moves the panel.
            Text(help.text)
                .font(F.meta).foregroundStyle(P.fg2).multilineTextAlignment(.trailing)
                .lineLimit(2).frame(minWidth: 0, alignment: .trailing)
        }
        .padding(.horizontal, 14.sp)
        .frame(height: 36.sp)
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
            Text("read \(ageText(Date().timeIntervalSince(at))) ago").font(F.meta).foregroundStyle(P.fg2).fixedSize()
        case .stale(let at, let why):
            Text("as of \(ageText(Date().timeIntervalSince(at))): \(why)").font(F.meta).foregroundStyle(P.amber).fixedSize(horizontal: false, vertical: true)
        default: EmptyView()
        }
    }
}

/// The menu's top line: the issue in a few words, where to look under it, and where a click goes.
/// The colour says how bad it is, so the words never do.
struct Headline {
    var title: String, sub: String, sev: Sev, icon: String, dive: Dive
    var fact: String? = nil
    init(_ title: String, _ sub: String, _ sev: Sev, _ icon: String, _ dive: Dive, fact: String? = nil) {
        (self.title, self.sub, self.sev, self.icon, self.dive, self.fact) = (title, sub, sev, icon, dive, fact)
    }
    var tint: Color { sev == .ok || sev == .none ? P.violet : P.sev(sev) }
}

extension AppModel {
    /// One row by its own name and place; several by their count, and the place when they
    /// all share one. The menu lists their names under it.
    static func named(_ rows: [Row], _ sev: Sev, _ many: String, _ icon: String) -> Headline? {
        guard let first = rows.first else { return nil }
        let place = rows.allSatisfy { $0.dive.pane == first.dive.pane } ? "See \(first.dive.pane.title)" : ""
        return rows.count == 1 ? Headline(first.title, first.detail, sev, icon, first.dive, fact: first.brief ?? first.fact)
            : Headline("\(rows.count) \(many)", place, sev, icon, first.dive)
    }

    /// How i-dream is, in one line, worst first.
    func headline(_ r: Record) -> Headline {
        if !r.daemonRunning { return Headline("Not running", "Start the daemon", .bad, "moon.zzz.fill", Dive(pane: .flow), fact: "i-dream start") }
        if let h = Self.named(r.system.filter { $0.sev == .bad }, .bad, "parts stopped", "exclamationmark.triangle.fill") { return h }
        if r.awaitingItems > 0 {
            return Headline("\(plural(r.awaitingItems, "item")) for you", "Weekly page", .wait, "tray.full.fill", Dive(pane: .reader, scope: .run(r.awaitingPages.first?.week ?? "")))
        }
        if let paused = r.paused { return Headline("Paused", paused.isEmpty ? "Switchboard" : paused, .none, "pause.fill", Dive(pane: .flow)) }
        if let h = Self.named(r.system.filter { $0.sev == .warn }, .warn, "jobs off", "calendar.badge.exclamationmark") { return h }
        if r.outcomes == nil {
            if verifying { return Headline("Checking", "", .none, "moon.stars.fill", Dive(pane: .flow)) }
            if verifyError != nil { return Headline("Not checked", "", .warn, "questionmark", Dive(pane: .flow), fact: verifyError) }
        }
        return Headline("All is well", "", .ok, "moon.stars.fill", Dive(pane: .flow))
    }
}
