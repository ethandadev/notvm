import SwiftUI

/// What a sparkline draws, from the usage the library keeps a second apart (`Library.history`, which is already a
/// ring of the last `Library.historyLength` samples). Pure, so that it can be tested.
enum SparklineData {
    /// The last `limit` samples, as shares of the machine's processors and of its memory, each between 0 and 1.
    static func shares(of history: [Usage], cpus: Int, memoryBytes: UInt64, limit: Int = 30)
        -> (cpu: [Double], memory: [Double]) {
        let recent = history.suffix(max(0, limit))
        let cores = Double(max(1, cpus))
        let memory = Double(max(1, memoryBytes))
        return (recent.map { clamp($0.cores / cores) }, recent.map { clamp(Double($0.memory) / memory) })
    }

    /// Points for a line in a unit square, oldest at the left. The line grows from the right while it has few samples.
    static func points(_ shares: [Double], capacity: Int) -> [CGPoint] {
        guard capacity > 1, !shares.isEmpty else { return [] }
        let shown = shares.suffix(capacity)
        let first = capacity - shown.count
        return shown.enumerated().map { place, share in
            CGPoint(x: Double(first + place) / Double(capacity - 1), y: 1 - clamp(share))
        }
    }

    /// What the line says in words, from the newest sample of each: the share of the processors, and of the memory.
    static func spoken(cpu: [Double], memory: [Double]) -> String {
        guard let cores = cpu.last, let held = memory.last else { return "" }
        let percent = { (share: Double) in Int((clamp(share) * 100).rounded()) }
        return String(localized: "Processor \(percent(cores)) percent, memory \(percent(held)) percent")
    }

    private static func clamp(_ value: Double) -> Double { min(1, max(0, value.isFinite ? value : 0)) }
}

/// A small line of processor use, with the memory held beneath it, over the last half minute.
struct UsageSparkline: View {
    @Environment(Library.self) private var library
    let machine: Machine
    var capacity = 30

    var body: some View {
        let shares = SparklineData.shares(of: library.history[machine.id] ?? [], cpus: machine.cpus,
                                          memoryBytes: UInt64(machine.memoryGB) * 1_073_741_824, limit: capacity)
        if shares.cpu.count > 1 {
            ZStack {
                line(shares.memory).stroke(.secondary.opacity(0.6), style: .init(lineWidth: 1, lineJoin: .round))
                line(shares.cpu).stroke(Color.accentColor, style: .init(lineWidth: 1.5, lineJoin: .round))
            }
            .frame(width: 64, height: 18)
            .accessibilityElement()
            .accessibilityLabel("Processor and memory use, last half minute")
            .accessibilityValue(SparklineData.spoken(cpu: shares.cpu, memory: shares.memory))
            .help("Processor use, with memory beneath it, over the last half minute")
        }
    }

    private func line(_ shares: [Double]) -> some Shape {
        SparkShape(points: SparklineData.points(shares, capacity: capacity))
    }
}

private struct SparkShape: Shape {
    let points: [CGPoint]

    func path(in rect: CGRect) -> Path {
        var path = Path()
        for (place, point) in points.enumerated() {
            let spot = CGPoint(x: rect.minX + point.x * rect.width, y: rect.minY + point.y * rect.height)
            if place == 0 { path.move(to: spot) } else { path.addLine(to: spot) }
        }
        return path
    }
}

extension SparklineData {
    /// The same two lines as a small template image, for a menu, which draws what it is given and not a view.
    @MainActor
    static func menuImage(cpu: [Double], memory: [Double], capacity: Int = 30, size: CGSize = .init(width: 56, height: 14))
        -> NSImage? {
        guard cpu.count > 1 else { return nil }
        let image = NSImage(size: size, flipped: true) { rect in
            func stroke(_ shares: [Double], alpha: CGFloat, width: CGFloat) {
                let points = points(shares, capacity: capacity)
                guard let first = points.first else { return }
                let inner = rect.insetBy(dx: 1, dy: 1)
                let path = NSBezierPath()
                func spot(_ p: CGPoint) -> NSPoint {
                    NSPoint(x: inner.minX + p.x * inner.width, y: inner.minY + p.y * inner.height)
                }
                path.move(to: spot(first))
                for point in points.dropFirst() { path.line(to: spot(point)) }
                path.lineWidth = width
                path.lineJoinStyle = .round
                NSColor.black.withAlphaComponent(alpha).setStroke()
                path.stroke()
            }
            stroke(memory, alpha: 0.35, width: 1)
            stroke(cpu, alpha: 1, width: 1.5)
            return true
        }
        image.isTemplate = true
        return image
    }
}
