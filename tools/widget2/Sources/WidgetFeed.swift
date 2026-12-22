import Foundation

/// What the desktop widget shows: the menu's own headline, the next run and the week's dreaming.
extension NightState {
    init?(_ model: AppModel) {
        // Before the checks have answered there is no headline worth a redraw.
        guard let r = model.record, r.outcomes != nil || model.verifyError != nil else { return nil }
        let h = model.headline(r)
        self.init(word: h.title, sub: h.sub)
        level = r.paused != nil && h.sev == .none ? 4 : h.sev == .bad ? 2 : h.sev == .wait ? 3 : h.sev == .warn ? 1 : 0
        if let j = r.jobs.filter({ ($0.held ?? $0.next) != nil }).min(by: { ($0.held ?? $0.next)! < ($1.held ?? $1.next)! }) { next = j.title; nextAt = j.held ?? j.next }
        let cal = Calendar.current
        week = (0..<7).reversed().map { back in
            let day = cal.date(byAdding: .day, value: -back, to: r.now) ?? r.now
            let all = r.cycles.filter { $0.kind == "cycle" && cal.isDate($0.at, inSameDayAs: day) }
            return Night(useful: all.filter(\.produced).count, all: all.count)
        }
    }
}
