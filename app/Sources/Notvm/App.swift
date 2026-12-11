import SwiftUI
import UniformTypeIdentifiers

@main
struct NotvmApp: App {
    @State private var library = Library()
    @State private var wifi = WiFi()
    @State private var bluetooth = Bluetooth()

    var body: some Scene {
        Window("notvm", id: "main") {
            ContentView()
                .environment(library)
                .environment(wifi)
                .environment(bluetooth)
                .frame(minWidth: 780, minHeight: 520)
        }
        .defaultSize(width: 940, height: 660)
    }
}

enum Page: Hashable {
    case machine(UUID)
    case wifi
    case bluetooth
}

struct ContentView: View {
    @Environment(Library.self) private var library
    @State private var page: Page?
    @State private var adding = false
    @State private var creating = false

    var body: some View {
        @Bindable var library = library
        NavigationSplitView {
            List(selection: $page) {
                Section("Machines") {
                    ForEach(library.machines) { machine in
                        HStack {
                            Label(machine.name, systemImage: symbol(machine.system))
                            Spacer()
                            if library.running.contains(machine.id) {
                                Circle().fill(.green).frame(width: 7, height: 7).accessibilityLabel("Running")
                            }
                        }
                        .tag(Page.machine(machine.id))
                    }
                }
                Section("Connections") {
                    Label("Wi-Fi", systemImage: "wifi").tag(Page.wifi)
                    Label("Bluetooth", systemImage: "dot.radiowaves.left.and.right").tag(Page.bluetooth)
                }
            }
            .navigationSplitViewColumnWidth(min: 190, ideal: 220)
            .toolbar {
                Menu("Add a machine", systemImage: "plus") {
                    Button("New machine…") { creating = true }
                    Button("Use an existing disk…") { adding = true }
                }
            }
        } detail: {
            switch page {
            case .machine(let id):
                if let machine = library.machines.first(where: { $0.id == id }) {
                    MachineView(machine: machine) { page = .machine($0) }.id(id)
                } else {
                    empty
                }
            case .wifi: WiFiView()
            case .bluetooth: BluetoothView()
            case nil: empty
            }
        }
        .onAppear { page = page ?? library.machines.first.map { .machine($0.id) } }
        .fileImporter(isPresented: $adding, allowedContentTypes: [.data, .diskImage]) { result in
            if case .success(let url) = result { page = .machine(library.add(disk: url)) }
        }
        .sheet(isPresented: $creating) {
            NewMachineView { page = .machine($0) }
        }
        .alert("notvm", isPresented: Binding(get: { library.problem != nil }, set: { if !$0 { library.problem = nil } })) {
        } message: {
            Text(library.problem ?? "")
        }
    }

    private var empty: some View {
        ContentUnavailableView {
            Label("No machine", systemImage: "desktopcomputer")
        } description: {
            Text("Make a new machine, or add a disk image that holds an arm64 system.")
        } actions: {
            Button("New machine…") { creating = true }
            Button("Use an existing disk…") { adding = true }
        }
    }
}

func symbol(_ system: Machine.System) -> String {
    switch system {
    case .windows: "macwindow"
    case .linux: "terminal"
    case .custom: "cpu"
    }
}
