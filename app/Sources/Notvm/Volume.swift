import SwiftUI

/// The volumes on their way to running machines.
@MainActor
@Observable
final class Volumes {
    /// What was asked for and the machine has not said back yet.
    var asked: [UUID: Int] = [:]
    @ObservationIgnored var sending: [UUID: Task<Void, Never>] = [:]
    /// The process each machine's kept volume was last given to.
    @ObservationIgnored var given: [UUID: Int32] = [:]
}

extension Library {
    /// How loud a running machine is on the Mac, in percent. Nil for one that cannot say, such as one an earlier notvm
    /// runs, or with no sound.
    func volume(of id: UUID) -> Int? {
        guard running.contains(id), let said = statuses[id]?.volume else { return nil }
        return volumes.asked[id] ?? said
    }

    /// Turn a running machine up or down, and keep that for its next run. While a slider is dragged only the latest
    /// figure is sent. A machine that does not answer is left as it is, with nothing said: the slider shows it.
    @discardableResult
    func setVolume(_ percent: Int, of id: UUID) -> Task<Void, Never>? {
        guard machines.contains(where: { $0.id == id }) else { return nil }
        volumes.asked[id] = min(max(percent, 0), 100)
        if let sending = volumes.sending[id] { return sending }
        let task = Task {
            var sent: Int?
            while let wanted = volumes.asked[id], wanted != sent, let disk = machines.first(where: { $0.id == id })?.disk {
                guard await control(disk, "volume \(wanted)", 2000) == "ok" else {
                    volumes.asked[id] = nil
                    break
                }
                sent = wanted
                // Written once the slider has come to rest.
                try? await Task.sleep(for: .milliseconds(300))
            }
            if let sent, var machine = machines.first(where: { $0.id == id }) {
                machine.volume = sent == 100 ? nil : sent
                update(machine)
            }
            volumes.sending[id] = nil
            refresh()
        }
        volumes.sending[id] = task
        return task
    }

    /// Give each run of a machine the volume kept for it: a new one starts at full.
    func tickVolumes() {
        for id in running {
            guard let status = statuses[id], let said = status.volume else { continue }
            if volumes.asked[id] == said, volumes.sending[id] == nil { volumes.asked[id] = nil }
            guard volumes.given[id] != status.pid else { continue }
            volumes.given[id] = status.pid
            if let kept = machines.first(where: { $0.id == id })?.volume, kept != said { setVolume(kept, of: id) }
        }
        for id in volumes.given.keys where !running.contains(id) { (volumes.given[id], volumes.asked[id]) = (nil, nil) }
    }
}

/// The volume on a running machine's page, beside its mute button. Nothing for a machine that does not say it.
struct VolumeSection: View {
    @Environment(Library.self) private var library
    let machine: UUID

    var body: some View {
        if let volume = library.volume(of: machine) {
            Section {
                LabeledContent("Volume on this Mac") {
                    HStack(spacing: Space.small) {
                        MuteButton(library: library, machine: machine)
                            .labelStyle(.iconOnly)
                            .buttonStyle(.borderless)
                        Slider(value: Binding(get: { Double(volume) },
                                              set: { library.setVolume(Int($0.rounded()), of: machine) }), in: 0...100)
                            .labelsHidden()
                            .frame(maxWidth: 220)
                            .accessibilityLabel("Volume on this Mac")
                            .accessibilityValue(Text(Double(volume) / 100, format: .percent))
                        Text(Double(volume) / 100, format: .percent)
                            .monospacedDigit()
                            .frame(width: 44, alignment: .trailing)
                            .accessibilityHidden(true)
                    }
                }
            }
        }
    }
}

/// The same in steps, beside Mute in the More menu.
struct VolumeMenu: View {
    let library: Library
    let machine: UUID

    static let steps = [100, 75, 50, 25, 10, 0]

    var body: some View {
        if let volume = library.volume(of: machine) {
            Picker("Volume", systemImage: "speaker.wave.3",
                   selection: Binding(get: { volume }, set: { library.setVolume($0, of: machine) })) {
                // One set on the slider is in the list too, so that it is ticked.
                ForEach(Set(Self.steps + [volume]).sorted(by: >), id: \.self) { step in
                    Text(Double(step) / 100, format: .percent).tag(step)
                }
            }
            .pickerStyle(.menu)
        }
    }
}
