import Foundation

/// What the desktop widget knows about i-dream: how it is, what runs next, and
/// what the past week's cycles came to. Counts and job names only, never a
/// line of a dream. The app and its widget both compile this file.
struct NightState: Codable, Equatable {
    /// The menu's own headline and the line under it.
    var word: String
    var sub = ""
    /// 0 well, 1 a job is off, 2 a part has stopped, 3 waiting for you, 4 paused.
    var level = 0
    /// The next job to run, and when.
    var next: String?
    var nextAt: Date?
    /// The past seven days, oldest first.
    var week: [Night] = []

    /// One day's cycles, and how many of them found something.
    struct Night: Codable, Equatable {
        var useful: Int
        var all: Int
    }

    /// The part worth redrawing the widget for at once.
    var headline: String { "\(word)|\(level)" }
}
