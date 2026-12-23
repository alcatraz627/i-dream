import AppKit
import SwiftUI

/// How things move in every app: two speeds, one curve and one spring. With
/// Reduce Motion on nothing slides; it is simply in its new place.
///
/// An app takes it under the name it likes, `typealias Motion = KitMotion`, and
/// adds what only it has in an extension. `--slow 8` on the command line
/// stretches everything, to photograph a change on its way, and `--still` holds
/// everything in place, to measure what motion costs.
public enum KitMotion {
    public static let fastTime = 0.13 * slowed, slowTime = 0.26 * slowed
    private static let slowed: Double = {
        let all = CommandLine.arguments
        return all.firstIndex(of: "--slow").flatMap { all.indices.contains($0 + 1) ? Double(all[$0 + 1]) : nil } ?? 1
    }()
    private static let held = CommandLine.arguments.contains("--still")
    public static var still: Bool { held || NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }

    /// A press, a hover, a value changing where it stands.
    public static var fast: Animation? { still ? nil : .timingCurve(0.2, 0, 0, 1, duration: fastTime) }
    /// Something opened, closed, or arrived.
    public static var slow: Animation? { still ? nil : .timingCurve(0.2, 0, 0, 1, duration: slowTime) }
    /// Anything that travels: a row to a new rank, a box to a new place.
    public static var move: Animation? { still ? nil : .spring(response: 0.3 * slowed, dampingFraction: 0.85) }
    /// The one loop: grey shapes while a first reading is awaited. Stop it with
    /// the window, or it goes on costing out of sight.
    public static var breathe: Animation? { still ? nil : .easeInOut(duration: 0.8).repeatForever(autoreverses: true) }
}

/// A control that gives a little under the pointer when pressed.
public struct KitPressStyle: ButtonStyle {
    let depth: CGFloat
    public init(depth: CGFloat = 0.96) { self.depth = depth }
    public func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed && !KitMotion.still ? depth : 1)
            .opacity(configuration.isPressed ? 0.85 : 1)
            .animation(KitMotion.fast, value: configuration.isPressed)
    }
}
