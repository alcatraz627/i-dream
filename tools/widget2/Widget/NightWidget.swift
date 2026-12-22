import SwiftUI
import WidgetKit

// The desktop widget: is anything waiting on me, and when does it run next?
// The app writes the file it reads, only when the answer changed.

let app = "dev.i-dream.bar"

struct NightEntry: TimelineEntry {
    let date: Date
    var state: NightState?
    var cost: AppCost?

    static func now(_ date: Date = Date()) -> NightEntry {
        NightEntry(date: date, state: WidgetFiles.state("i-dream", as: NightState.self, while: app)?.value, cost: WidgetFiles.cost(of: app))
    }
}

struct NightProvider: TimelineProvider {
    func placeholder(in context: Context) -> NightEntry { NightEntry(date: Date()) }
    func getSnapshot(in context: Context, completion: @escaping (NightEntry) -> Void) { completion(.now()) }
    func getTimeline(in context: Context, completion: @escaping (Timeline<NightEntry>) -> Void) {
        // The app asks for a redraw when the headline changes. This is for the
        // time of the next run and the cost.
        completion(Timeline(entries: [.now()], policy: .after(Date().addingTimeInterval(1800))))
    }
}

struct NightView: View {
    let family: WidgetFamily
    let entry: NightEntry
    static let pale = Color(red: 0.80, green: 0.73, blue: 0.97)

    var body: some View {
        content
            .foregroundStyle(.white)
            .environment(\.colorScheme, .dark)
            .containerBackground(for: .widget) { Sky.colors }
    }

    @ViewBuilder private var content: some View {
        if let s = entry.state {
            ZStack(alignment: .topTrailing) {
                Moon().fill(LinearGradient(colors: [Color(red: 0.96, green: 0.93, blue: 1), Self.pale], startPoint: .topLeading, endPoint: .bottomTrailing))
                    .frame(width: 26, height: 26).shadow(color: Self.pale.opacity(0.6), radius: 7).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 5) {
                        Image(systemName: symbol(s.level)).font(.system(size: 11, weight: .semibold)).foregroundStyle(tint(s.level))
                        Text(s.word).font(.system(size: 13, weight: .semibold)).lineLimit(1).minimumScaleFactor(0.75)
                    }
                    .padding(.trailing, 30)
                    if family != .systemSmall, !s.sub.isEmpty { Text(s.sub).font(.system(size: 10.5)).foregroundStyle(.white.opacity(0.7)).lineLimit(1).padding(.trailing, 30) }
                    Sky(week: s.week, days: family != .systemSmall)
                    if family == .systemSmall { next(s) } else {
                        HStack(spacing: 8) { next(s); Spacer(minLength: 0); WidgetFoot(cost: entry.cost).fixedSize() }
                    }
                }
            }
        } else {
            VStack(spacing: 7) {
                Moon().fill(Self.pale.opacity(0.5)).frame(width: 28, height: 28).accessibilityHidden(true)
                Text("i-dream's menu is not running").font(.system(size: 11, weight: .medium)).foregroundStyle(.white.opacity(0.75)).multilineTextAlignment(.center)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    @ViewBuilder private func next(_ s: NightState) -> some View {
        if let n = s.next, let at = s.nextAt {
            HStack(spacing: 4) {
                Text(n).fontWeight(.medium).lineLimit(1)
                Text(at > entry.date ? Self.when(at, entry.date, short: family == .systemSmall) : "due").foregroundStyle(.white.opacity(0.7)).fixedSize()
                Spacer(minLength: 0)
            }
            .font(.system(size: 10.5))
        }
    }

    /// "at 4:30 AM", "tomorrow at 4:30 AM", "Fri at 4:30 AM".
    static func when(_ at: Date, _ now: Date, short: Bool) -> String {
        let c = Calendar.current, time = at.formatted(date: .omitted, time: .shortened)
        if c.isDate(at, inSameDayAs: now) { return "at \(time)" }
        if !short, let t = c.date(byAdding: .day, value: 1, to: now), c.isDate(at, inSameDayAs: t) { return "tomorrow, \(time)" }
        return "\(at.formatted(.dateTime.weekday(.abbreviated))), \(time)"
    }

    private func symbol(_ level: Int) -> String { ["checkmark.circle.fill", "eye.fill", "exclamationmark.triangle.fill", "tray.full.fill", "pause.circle.fill"][min(max(level, 0), 4)] }
    private func tint(_ level: Int) -> Color { [Self.pale, .yellow, Color(red: 1, green: 0.45, blue: 0.42), Color(red: 1, green: 0.78, blue: 0.35), .white.opacity(0.7)][min(max(level, 0), 4)] }
}

/// The week as a night sky: a part of it for each day, a star for every cycle
/// that found something, joined up, and a faint one for every cycle that did not.
struct Sky: View {
    let week: [NightState.Night]
    let days: Bool
    static let colors = LinearGradient(colors: [Color(red: 0.23, green: 0.16, blue: 0.42), Color(red: 0.08, green: 0.06, blue: 0.16)], startPoint: .top, endPoint: .bottom)

    var body: some View {
        VStack(spacing: 2) {
            Canvas { c, size in
                guard !week.isEmpty else { return }
                let w = size.width / CGFloat(week.count)
                for (i, n) in week.enumerated() {
                    // More than this cannot be told apart in a column.
                    let shown = min(n.all, 24), lit = n.all > 0 ? Int((Double(n.useful) / Double(n.all) * Double(shown)).rounded()) : 0
                    // Two steady steps that never repeat spread the stars evenly.
                    func place(_ k: Int) -> CGPoint {
                        let a = (Double(k + 1) * 0.7549 + Double(i) * 0.37).truncatingRemainder(dividingBy: 1)
                        let b = (Double(k + 1) * 0.5698 + Double(i) * 0.61).truncatingRemainder(dividingBy: 1)
                        return CGPoint(x: (CGFloat(i) + 0.12 + 0.76 * a) * w, y: 3 + (size.height - 6) * b)
                    }
                    let bright = (0..<lit).map(place).sorted { $0.y < $1.y }
                    var line = Path()
                    line.addLines(bright)
                    c.stroke(line, with: .color(NightView.pale.opacity(0.3)), lineWidth: 0.6)
                    for k in lit..<max(shown, lit) { let q = place(k); c.fill(dot(q, 0.9), with: .color(.white.opacity(0.32))) }
                    for (k, q) in bright.enumerated() {
                        let r: CGFloat = [1.9, 1.15, 1.4][k % 3]
                        if k % 3 == 0 { c.fill(dot(q, 4.2), with: .radialGradient(Gradient(colors: [NightView.pale.opacity(0.55), .clear]), center: q, startRadius: 0, endRadius: 4.2)) }
                        c.fill(dot(q, r), with: .color(.white))
                    }
                }
            }
            if days, !week.isEmpty {
                HStack(spacing: 0) {
                    ForEach(week.indices, id: \.self) { i in
                        Text(Calendar.current.date(byAdding: .day, value: i - week.count + 1, to: Date())!.formatted(.dateTime.weekday(.narrow)))
                            .font(.system(size: 8.5, weight: .medium)).foregroundStyle(.white.opacity(i == week.count - 1 ? 0.95 : 0.6)).frame(maxWidth: .infinity)
                    }
                }
            }
        }
        .accessibilityElement()
        .accessibilityLabel("\(week.reduce(0) { $0 + $1.useful }) of \(week.reduce(0) { $0 + $1.all }) cycles found something this week")
    }
}

private func dot(_ at: CGPoint, _ r: CGFloat) -> Path { Path(ellipseIn: CGRect(x: at.x - r, y: at.y - r, width: 2 * r, height: 2 * r)) }

/// The crescent from the app's icon.
struct Moon: Shape {
    func path(in r: CGRect) -> Path {
        Path(ellipseIn: r).subtracting(Path(ellipseIn: r.offsetBy(dx: r.width * 0.32, dy: -r.height * 0.18)))
    }
}

struct Sized: View {
    @Environment(\.widgetFamily) private var family
    let entry: NightEntry
    var body: some View { NightView(family: family, entry: entry) }
}

struct NightWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "\(app).night", provider: NightProvider()) { Sized(entry: $0) }
            .configurationDisplayName("Dreaming")
            .description("What waits for you, what runs next, and the week as a night sky.")
            .supportedFamilies([.systemSmall, .systemMedium])
    }
}

#if !WIDGET_PREVIEW
@main
struct NightWidgets: WidgetBundle {
    var body: some Widget { NightWidget() }
}
#endif
