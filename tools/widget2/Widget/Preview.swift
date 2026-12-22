import SwiftUI
import WidgetKit

/// Draws the widget to pictures, in each state. It is a night sky in both
/// looks, so the two are the same on purpose.
@main
struct Preview {
    @MainActor static func main() {
        let out = CommandLine.arguments.dropFirst().first ?? "."
        let cost = AppCost(id: "a", name: "i-dream", cpu: 0.02, mem: 110, hours: [.init(h: 1, c: 72, w: 0, s: 3600)])
        let week = [(9, 14), (12, 15), (4, 13), (0, 0), (11, 12), (7, 16), (3, 5)].map { NightState.Night(useful: $0.0, all: $0.1) }
        let soon = Date().addingTimeInterval(3600 * 26)
        let all: [(String, NightState?)] = [
            ("well", .init(word: "All is well", sub: "Nothing needs you", next: "Weekly page", nextAt: soon, week: week)),
            ("you", .init(word: "6 items for you", sub: "On the weekly page", level: 3, next: "Nightly pass", nextAt: Date().addingTimeInterval(1500), week: week)),
            ("broken", .init(word: "2 things broken", sub: "6 items for you too", level: 2, next: "Nightly pass", nextAt: soon, week: week)),
            ("quiet", .init(word: "Paused", sub: "In Switchboard", level: 4, week: week.map { _ in .init(useful: 0, all: 0) })),
            ("none", nil),
        ]
        for (n, s) in all {
            WidgetShots.draw(n, [.systemSmall, .systemMedium], to: out) { f in
                NightView(family: f, entry: .init(date: Date(), state: s, cost: cost)).padding(16).background(Sky.colors).padding(-16)
            }
        }
    }
}
