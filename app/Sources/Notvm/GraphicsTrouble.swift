import Foundation

/// What has been said of a machine's 3D in this run of it, so that each thing is said once.
struct GraphicsTrouble: Equatable {}

extension Library {
    /// Look for trouble with a running machine's 3D in the end of its log, `console`. Says nothing yet.
    func lookForGraphicsTrouble(in console: String, of id: UUID) {}
}
