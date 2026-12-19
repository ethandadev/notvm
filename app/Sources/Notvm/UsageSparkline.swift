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
