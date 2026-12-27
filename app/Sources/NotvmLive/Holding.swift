import Foundation

/// How long a frozen picture stays: while the shortcut is held down, or, after a short press, until it is ended.
struct Holding: Equatable {
    /// A press shorter than this is a press, not a hold.
    static let short: TimeInterval = 0.4

    private enum State: Equatable {
        /// The shortcut's key has been down since then.
        case down(since: TimeInterval)
        case staying
    }

    private var state: State

    /// `since` is when the shortcut went down, or nil when the picture was asked for from a menu.
    init(since: TimeInterval?) { state = since.map(State.down) ?? .staying }

    var isDown: Bool { state != .staying }

    /// The shortcut's key came up. Says whether the picture is to go: not after a short press, nor when something was
    /// taken hold of (`engaged`), which would be lost before it could be copied.
    mutating func keyUp(at time: TimeInterval, engaged: Bool) -> Bool {
        guard case .down(let since) = state else { return false }
        state = .staying
        return time - since >= Self.short && !engaged
    }
}
