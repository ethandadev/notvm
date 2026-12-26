import SwiftUI

/// How things move in the app. One spring everywhere, so that the whole of it feels like one object, and nothing that
/// changes place or size where the Mac is asked to reduce motion.
extension Animation {
    /// What follows a click: quick off the mark, settling softly.
    static let flow = Animation.spring(duration: 0.45, bounce: 0.16)
    /// What follows the pointer, which has to keep up with it.
    static let follow = Animation.spring(duration: 0.3, bounce: 0.1)
    /// A whole object moving to a new place on the stage: slower than `flow`, because it is larger and further.
    static let travel = Animation.spring(duration: 0.8, bounce: 0.12)
    /// Words coming up into place: fast at first, with a long, soft landing.
    static let rise = Animation.timingCurve(0.2, 0.8, 0.2, 1, duration: 1.1)
    /// One thing coming to be seen, or going, where it is.
    static let fade = Animation.easeOut(duration: 0.2)
    /// A picture changing its light or colour, unhurried.
    static let settle = Animation.smooth(duration: 0.6)

    /// The curve for anything that changes place or size, or nil where motion is to be reduced.
    static func moves(_ curve: Animation = .flow, still: Bool) -> Animation? { still ? nil : curve }
}

extension AnyTransition {
    /// One page or section giving way to another.
    static var rise: AnyTransition {
        .asymmetric(insertion: .opacity.combined(with: .offset(y: 14)), removal: .opacity)
    }

    /// One tab's page giving way to another's: the new one comes in from the side its tab is on. The old one is gone
    /// quickly, so that two pages of words are not read one through the other.
    static func sideways(forward: Bool) -> AnyTransition {
        .asymmetric(insertion: .opacity.combined(with: .offset(x: forward ? 24 : -24)),
                    removal: .opacity.animation(.easeOut(duration: 0.12)))
    }

    /// `transition`, or only a fade where motion is to be reduced.
    static func moving(_ transition: AnyTransition, still: Bool) -> AnyTransition {
        still ? .opacity.animation(.fade) : transition
    }
}
