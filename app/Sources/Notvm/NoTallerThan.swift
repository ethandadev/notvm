import AppKit
import SwiftUI

/// As tall as all that is in it, and no taller than `most`: a form given less than it needs scrolls.
struct NoTallerThan: Layout {
    var most: CGFloat

    /// What a window with a title bar and a toolbar leaves of the screen.
    static var screen: CGFloat { (NSScreen.main?.visibleFrame.height ?? 800) - 80 }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let all = subviews.first?.sizeThatFits(ProposedViewSize(width: proposal.width, height: nil)) ?? .zero
        return CGSize(width: all.width, height: min(all.height, most))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }
}
