import AVKit
import SwiftUI
@preconcurrency import UserNotifications

extension Settings {
    static let onboarded = "onboarded"
    static let notify = "notifyWhenStopped"
}

/// What the app shows the first time it opens, and from Help, Settings and the command palette any time after: one
/// laptop on a stage, which is told what it is and what it runs, and is then made.
struct OnboardingView: View {
    enum Step: Int, CaseIterable {
        case hello, system, disguise, suspend, habits, ready

        /// The step `by` away, never past the first or the last.
        func moved(by: Int) -> Step {
            Step(rawValue: min(max(rawValue + by, 0), Step.allCases.count - 1)) ?? self
        }
    }

    /// What a picture of the welcome starts with, beyond its step.
    struct Preset {
        var asleep = false
        var revealed = false
        /// The row of the card the lens rests over.
        var lensRow: Int?
        var peeking = false
        var banner = false
        var zoomed = false
        /// How far the zoom has gone, for a picture of a moment on its way: 0 is where it starts, and 1 is `zoomed`.
        var zoom: Double?
        /// The zoom's last frame, where the full-size screen has taken the laptop's place.
        var covered = false
        /// The file the welcome has been given, for a system installed from one.
        var image: URL?
        /// The last step's button, worded as a long translation might word it, to see the footer bear it.
        var primary: String?
        /// The film showing over the first step.
        var watching = false
    }

    /// How the suspend button has last been used.
    enum Nap { case first, suspended, resumed }

    /// The switches of the fifth step, each of which plays a scene of its own.
    private enum Habit { case menuBar, keepAwake, notify }

    /// Called as the welcome closes from its last button, so that the New Machine form opens once it has gone.
    let onMake: () -> Void

    @Environment(Library.self) private var library
    @Environment(\.dismiss) private var dismiss
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.stillFrame) private var stillFrame
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var image: URL?
    @State private var choosingImage = false
    @AppStorage(Settings.onboarded) private var onboarded = false
    @AppStorage(Settings.model) private var model = ""
    @AppStorage(Settings.menuBar) private var menuBar = true
    @AppStorage(Settings.keepAwake) private var keepAwake = false
    @AppStorage(Settings.notify) private var notify = true

    @State private var step: Step
    /// Which way the pages move, settled before the step changes so that the page leaving knows it too.
    @State private var forward = true
    @State private var request: Request?
    @State private var pick: Pick?
    @State private var entering: Bool
    @State private var powered: Bool
    @State private var entry = ScreenEntry.power
    @State private var asleep: Bool
    @State private var nap: Nap
    @State private var reveal: Bool
    @State private var swept = false
    @State private var zooming: Bool
    /// How far the zoom has gone, from 0 to 1: always all the way, but for a picture of a moment on its way.
    private let zoomProgress: Double
    /// How far the laptop's screen is shown bare, without its notch and glare, as it becomes the welcome.
    @State private var bare: Double
    @State private var covering = false
    @State private var chromeShown = 1.0
    @State private var auroraShown: Double
    /// Made once for each welcome, so that the card's serial number stays the same between laptops.
    @State private var serial = "PF" + UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(6)
    @State private var pointer = Pointer()
    @State private var peeking: Bool
    @State private var banner: Bool
    /// The awake light while its scene plays; otherwise it follows the switch.
    @State private var awakeScene: Double?
    @State private var dimmed = 0.0
    @State private var scenes: [Habit: Task<Void, Never>] = [:]
    @State private var entrance: Task<Void, Never>?
    private let restingRow: Int?
    private let presetPrimary: String?
    /// The film the first step offers, if the app carries one.
    private let film: URL?
    @State private var screening = FilmScreening()
    /// The installer the last step asked about, so that leaving calls that off again.
    @State private var lookedUp: Installer?
    /// While a file is dragged over the welcome.
    @State private var dropping = false
    private let presetWatching: Bool
    /// Whether the film opens as the welcome appears, rather than when its button is pressed.
    private let opensFilm: Bool

    init(onMake: @escaping () -> Void = {}, step: Step = .hello, preset: Preset = Preset(),
         film: URL? = FilmScreening.bundled, opensFilm: Bool = true) {
        self.onMake = onMake
        _image = State(initialValue: preset.image)
        self.film = film
        self.opensFilm = opensFilm
        presetWatching = preset.watching
        _step = State(initialValue: step)
        _entering = State(initialValue: step == .hello)
        _powered = State(initialValue: step != .hello)
        _asleep = State(initialValue: preset.asleep)
        _nap = State(initialValue: preset.asleep ? .suspended : .first)
        _reveal = State(initialValue: preset.revealed)
        _peeking = State(initialValue: preset.peeking)
        _banner = State(initialValue: preset.banner)
        let zoomed = preset.zoomed || preset.covered || preset.zoom != nil
        _zooming = State(initialValue: zoomed)
        zoomProgress = min(max(preset.zoom ?? 1, 0), 1)
        // The notch and the glare fade over the zoom's second half, as `make()` fades them.
        _bare = State(initialValue: zoomed ? min(max((zoomProgress - 0.5) / 0.42, 0), 1) : 0)
        _covering = State(initialValue: preset.covered)
        _chromeShown = State(initialValue: zoomed ? 0 : 1)
        _auroraShown = State(initialValue: zoomed || step == .hello ? 0 : 1)
        restingRow = preset.lensRow
        presetPrimary = preset.primary
    }

    /// Where the laptop stands and whether it is shut, which under Reduce Motion is what makes it a new laptop.
    private struct Station: Hashable {
        let step: Step
        let asleep: Bool
    }

    private struct Request: Equatable {
        let to: Step
        let id = UUID()
    }

    // MARK: What is shown

    private var system: Machine.System { library.preferredSystem }
    /// Whether the machine is installed from a file of the user's own, which the welcome has to be given before it makes one.
    private var needsFile: Bool { currentPick.installer == nil }
    private var canMake: Bool {
        if presetPrimary != nil { return true }
        return switch readiness {
        case .form: !needsFile || image != nil
        case .looking: false
        case .offered(_, let fits): fits
        case .coming: true
        }
    }

    /// What the last step's button does.
    enum Readiness: Equatable {
        /// Opens New Machine: for an image of the user's own, and when the download could not be looked up.
        case form
        /// Waits to hear how large the download is.
        case looking
        /// Downloads what was found and makes the machine, if it fits.
        case offered(Downloads.Offer, fits: Bool)
        /// Goes to the download that is already coming.
        case coming
    }

    private var readiness: Readiness {
        guard let installer = currentPick.installer else { return .form }
        return switch library.downloads.states[installer.id] {
        case nil, .finding: .looking
        case .offered(let offer): .offered(offer, fits: library.downloads.shortfall(of: offer, for: installer) == nil)
        case .fetching, .checking: .coming
        case .failed: .form
        }
    }

    /// The installer to ask about: the pick's, once the last step shows.
    private var asking: Installer? { step == .ready ? currentPick.installer : nil }
    private var currentPick: Pick {
        pick ?? Pick(installerID: library.preferredInstaller, system: system) ?? Pick.standard(for: system)
    }
    private var still: Bool { reduceMotion || stillFrame }
    private var watching: Bool { screening.player != nil || presetWatching }

    var body: some View {
        ZStack(alignment: .topLeading) {
            stage
                .accessibilityHidden(true, isEnabled: watching)
            // Once Make is pressed nothing is left to press: a hidden button, or its key, would close the welcome
            // under the zoom and leave the New Machine form to open some other time.
            page
                .id(step)
                .transition(pageTransition)
                .opacity(chromeShown)
                .allowsHitTesting(!zooming && !covering)
                .disabled(zooming || covering || watching)
                .accessibilityHidden(true, isEnabled: watching)
            chrome
                .opacity(chromeShown)
                .allowsHitTesting(!zooming && !covering)
                .disabled(zooming || covering || watching)
                .accessibilityHidden(true, isEnabled: watching)
            if covering { cover }
            // Over everything, with what is under it disabled, so that Escape and Return are the film's alone.
            if watching {
                FilmScreen(player: screening.player, done: closeFilm)
                    .transition(reduceMotion ? .opacity : .opacity.combined(with: .scale(scale: 0.96)))
                    .zIndex(1)
            }
        }
        .frame(width: 720, height: 540)
        .background {
            OnboardingBackdrop(drifting: (step == .hello || step == .ready) && !zooming && !watching,
                               strength: step == .hello || step == .ready ? 1 : 0.55,
                               shown: stillFrame && !zooming ? 1 : auroraShown)
        }
        .clipped()
        .coordinateSpace(.named(Pointer.space))
        .onContinuousHover(coordinateSpace: .named(Pointer.space)) { phase in
            switch phase {
            case .active(let point): pointer.move(to: point)
            case .ended: pointer.move(to: nil)
            }
        }
        .environment(pointer)
        .tracksWindowLiveness()
        .presentationBackground { OnboardingBackdrop.Base() }
        .presentationSizing(.fitted)
        .interactiveDismissDisabled(watching)
        .fileImporter(isPresented: $choosingImage, allowedContentTypes: [.data, .diskImage]) { result in
            if case .success(let url) = result { image = url }
        }
        .onKeyPress { _ in
            pointer.touched()
            return .ignored
        }
        .onChange(of: request) { _, request in
            guard let request else { return }
            withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : .travel) {
                asleep = false
                entry = .power
                step = request.to
            }
        }
        .overlay {
            if dropping {
                DropHighlight(words: String(localized: "Drop to install from this file")).transition(.opacity)
            }
        }
        .animation(reduceMotion ? nil : .flow, value: dropping)
        .dropDestination(for: URL.self) { urls, _ in take(urls) } isTargeted: {
            dropping = $0 && !watching && !zooming && !covering
        }
        // The film ends by itself, back to the welcome it was watched from.
        .onReceive(NotificationCenter.default.publisher(for: AVPlayerItem.didPlayToEndTimeNotification)
            .receive(on: RunLoop.main)) { ended in
            if let item = ended.object as? AVPlayerItem, item === screening.player?.currentItem { closeFilm() }
        }
        .onAppear(perform: arrive)
        // An image opened from the Finder is one dropped on the welcome. While the film plays it waits, and New Machine
        // takes it after the welcome.
        .onChange(of: library.openedImage, initial: true) {
            if let url = library.openedImage, take([url]) { library.openedImage = nil }
        }
        .onDisappear(perform: leave)
        .task(id: asking?.id) { lookUp() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            library.downloads.measure(library)
        }
    }

    /// The aurora, behind, is the backdrop's. Here: the laptop and what plays around it.
    private var stage: some View {
        ZStack(alignment: .topLeading) {
            if step == .habits {
                let pose = station(for: .habits)
                AwakeLight(amount: awakeScene ?? (keepAwake ? 0.8 : 0))
                    .position(x: pose.x, y: pose.y + pose.width * 0.12)
                    .transition(.opacity)
            }
            Laptop(pose: shownPose, screen: shownScreen, entry: entry, lean: leanAmount,
                   sleeping: asleep && step == .suspend, label: laptopLabel, stage: Self.stage, bare: bare)
                .frame(width: 720, height: 540)
                // Under Reduce Motion the laptop never travels, turns or shuts on screen: each place and pose is a
                // laptop of its own, and one fades into the next.
                .id(reduceMotion ? AnyHashable(Station(step: step, asleep: asleep && step == .suspend)) : AnyHashable(0))
                .transition(.opacity)
            Color.black.opacity(dimmed).allowsHitTesting(false)
        }
        .frame(width: 720, height: 540)
    }

    @ViewBuilder
    private var page: some View {
        switch step {
        case .hello:
            HelloPage()
        case .system:
            SystemPage(system: systemChoice, pick: pickChoice)
        case .disguise:
            DisguisePage(model: modelChoice, system: system, serial: serial, revealed: $reveal, swept: $swept,
                         restingRow: restingRow)
        case .suspend:
            SuspendPage(asleep: asleep, nap: nap, memory: Settings.newMemory, toggle: toggleNap)
        case .habits:
            HabitsPage(menuBar: habit(.menuBar, $menuBar), keepAwake: habit(.keepAwake, $keepAwake),
                       notify: habit(.notify, $notify), peeking: peeking, banner: banner, machine: Self.machineName(system: system, pick: currentPick))
        case .ready:
            ReadyPage(summary: Self.summary(chip: model, system: system, pick: currentPick), needsFile: needsFile,
                      file: image, windows: system == .windows, choose: { choosingImage = true }, getARM64: getARM64,
                      installer: currentPick.installer, readiness: readiness, changeDetails: make)
        }
    }

    private var chrome: some View {
        VStack(spacing: 0) {
            HStack {
                Spacer()
                if step != .ready {
                    // The welcome's own muted ink, which stays readable over the aurora, where the system's
                    // secondary colour does not.
                    Button("Skip", action: close)
                        .actionButton(.plain)
                        .foregroundStyle(contrast == .increased ? Ink.primary(scheme) : Ink.muted(scheme))
                        .keyboardShortcut(.cancelAction)
                }
            }
            .padding(.horizontal, 18)
            .frame(height: 44)
            Spacer(minLength: 0)
            OnboardingFooter(
                step: step, primary: primaryTitle, canGoOn: step != .ready || canMake, back: { go(by: -1) }, next: primary,
                notNow: step == .ready ? close : nil, magnetic: step == .hello || step == .ready,
                watch: step == .hello && film != nil ? watchFilm : nil)
                .padding(.horizontal, 20)
                .frame(height: 64)
        }
        .frame(width: 720, height: 540)
    }

    private var primaryTitle: String {
        switch step {
        case .hello: String(localized: "Show Me")
        case .ready: presetPrimary ?? Self.readyTitle(readiness, system: system, pick: currentPick)
        default: String(localized: "Continue")
        }
    }

    private var pageTransition: AnyTransition {
        if reduceMotion { return .opacity }
        let shift: CGFloat = forward ? 28 : -28
        return .asymmetric(
            insertion: .modifier(active: PageShift(x: shift, blur: 6, opacity: 0), identity: PageShift(x: 0, blur: 0, opacity: 1)),
            removal: .modifier(active: PageShift(x: -shift, blur: 6, opacity: 0), identity: PageShift(x: 0, blur: 0, opacity: 1)))
    }

    // MARK: The laptop

    /// Where the laptop stands on each step.
    private func station(for step: Step) -> LaptopPose {
        switch step {
        case .hello: return LaptopPose(width: 280, x: 360, y: 326)
        case .system: return LaptopPose(width: 250, x: 360, y: 194)
        case .disguise: return LaptopPose(pitch: -8, yaw: 16, width: 194, x: 134, y: 250)
        case .suspend:
            // Shut, the laptop lies at the height of its keyboard and nearer, so it is placed higher to stay put.
            return asleep
                ? LaptopPose(opening: 0, pitch: -28, yaw: -20, width: 280, x: 360, y: 126, lift: -10)
                : LaptopPose(width: 280, x: 360, y: 218)
        case .habits: return LaptopPose(width: 186, x: 360, y: 210)
        case .ready:
            let resting = LaptopPose(width: 240, x: 360, y: 318)
            guard zooming else { return resting }
            guard zoomProgress < 1 else { return zoomed }
            var pose = resting
            pose.animatableData += (zoomed.animatableData - resting.animatableData).scaled(by: zoomProgress)
            return pose
        }
    }

    /// The welcome's size, which is the stage's.
    static let stage = CGSize(width: 720, height: 540)

    /// The laptop's lid as it is at the end of the zoom, alone, drawn in the same place by the same means, with its
    /// screen's bars and dock in the part the welcome shows: the very picture the zoom ends on, so that it takes the
    /// laptop's place without a visible change, and the welcome closes on it.
    private var cover: some View {
        BareLid(pose: zoomed, screen: GuestScreen(system: system, mode: .desktop), stage: Self.stage)
            .transition(.opacity)
            .accessibilityHidden(true)
    }

    /// Square on, with its screen grown past the edges of the welcome. The laptop is made larger rather than scaled
    /// up, so that its screen is laid out again at the size it is seen and stays sharp; the camera stands off in
    /// proportion to the width, so the picture is the same as scaling it.
    private var zoomed: LaptopPose {
        var pose = LaptopPose(opening: 90, pitch: 0, yaw: 0, width: 240, x: 360, y: 270)
        let screen = pose.screenSize
        let grown = max(720 * 1.02 / screen.width, 540 * 1.02 / screen.height)
        pose.width *= grown
        // The screen sits a little above the middle of the lid, by the difference of its top and bottom borders.
        pose.y = 270 + 0.0035 * pose.lidHeight
        return pose
    }

    private var shownPose: LaptopPose {
        guard entering, step == .hello, !still else { return station(for: step) }
        var pose = station(for: .hello)
        (pose.opening, pose.pitch, pose.yaw) = (0, -24, -26)
        return pose
    }

    private var shownScreen: GuestScreen {
        switch step {
        case .hello: GuestScreen(system: system, mode: powered || still ? .desktop : .off)
        case .disguise: GuestScreen(system: system, mode: .splash(Nameplate.forChip(model).splash))
        case .suspend: GuestScreen(system: system, mode: system == .custom ? .desktop : .windows)
        default: GuestScreen(system: system, mode: .desktop)
        }
    }

    private var leanAmount: Double {
        if zooming || covering { return 0 }
        switch step {
        case .hello, .ready: return 1
        case .system, .habits: return 0.6
        case .disguise: return 6.0 / 14
        case .suspend: return asleep ? 0 : 0.4
        }
    }

    private var laptopLabel: String {
        if step == .suspend && asleep { return String(localized: "A laptop with its lid closed") }
        switch shownScreen.mode {
        case .off: return String(localized: "A laptop with its screen off")
        case .splash(let maker): return String(localized: "A laptop starting up, showing the name \(maker)")
        case .desktop, .windows:
            switch system {
            case .linux: return String(localized: "A laptop showing a Linux desktop")
            case .windows: return String(localized: "A laptop showing a Windows desktop")
            case .macos: return String(localized: "A laptop showing a macOS desktop")
            case .custom: return String(localized: "A laptop showing its firmware")
            }
        }
    }

    // MARK: Choices, written as they are made

    /// The system, which pours its desktop into the screen from below its own segment.
    private var systemChoice: Binding<Machine.System> {
        Binding { system } set: { new in
            guard new != system else { return }
            pointer.touched()
            let index = Self.systems.firstIndex(of: new) ?? 0
            entry = .pour(0.2 + 0.2 * Double(index))
            withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : .timingCurve(0.2, 0.8, 0.2, 1, duration: 0.9)) {
                library.preferredSystem = new
            }
            withAnimation(reduceMotion ? nil : .flow) { setPick(Pick.standard(for: new)) }
        }
    }

    private var pickChoice: Binding<Pick> {
        Binding { currentPick } set: { new in
            pointer.touched()
            setPick(new)
        }
    }

    /// The laptop new machines pass for. The screen restarts at once to the new maker's name.
    private var modelChoice: Binding<String> {
        Binding { model } set: { new in
            pointer.touched()
            entry = .cut
            model = new
        }
    }

    /// From the warning under an Intel image: the download that notvm has for the system, or where Microsoft keeps its own.
    private func getARM64() {
        let fetched = Pick.standard(for: system)
        guard fetched.installer != nil else { return library.getARM64Installer(for: system) }
        image = nil
        withAnimation(reduceMotion ? nil : .flow) { setPick(fetched) }
    }

    /// What can be dropped on the welcome to make a machine of: an installer, or another program's disk.
    static let droppable: Set<String> = ["iso", "ipsw", "img", "qcow2", "vmdk", "vhd", "vhdx", "vdi"]

    /// The first of `urls` the welcome can take, and the system its name says it is.
    static func dropped(_ urls: [URL]) -> (file: URL, system: Machine.System)? {
        guard let file = urls.first(where: { $0.isFileURL && droppable.contains($0.pathExtension.lowercased()) })
        else { return nil }
        return (file, .guess(from: file.lastPathComponent))
    }

    /// A file dropped on the welcome is what the machine is made from, which the last step then shows.
    private func take(_ urls: [URL]) -> Bool {
        guard !watching, !zooming, !covering else { return false }
        // A machine of UTM's or Parallels' is brought over as it is, with nothing left to set up.
        if let bundle = urls.first(where: ForeignBundle.looks) {
            Task { if let id = await library.importBundle(bundle) { library.page = .machine(id) } }
            onboarded = true
            forgetLookUp()
            dismiss()
            return true
        }
        guard let found = Self.dropped(urls) else { return false }
        pointer.touched()
        image = found.file
        withAnimation(reduceMotion ? nil : .flow) {
            library.preferredSystem = found.system
            setPick(.ownImage)
        }
        if step != .ready {
            forward = true
            request = Request(to: .ready)
        }
        return true
    }

    private func setPick(_ new: Pick) {
        pick = new
        library.preferredInstaller = new.installer?.id
    }

    /// A switch of the fifth step, which plays its scene when it is changed, and only then.
    private func habit(_ which: Habit, _ setting: Binding<Bool>) -> Binding<Bool> {
        Binding { setting.wrappedValue } set: { on in
            pointer.touched()
            withAnimation(reduceMotion ? nil : .flow) { setting.wrappedValue = on }
            play(which, on: on)
            // The system's question comes when the switch is turned on, not when the step is left.
            if which == .notify, on { askToNotify() }
        }
    }

    // MARK: Moving between steps

    private func primary() {
        switch step {
        case .ready:
            switch readiness {
            case .form: make()
            case .looking: break
            case .offered: makeNow()
            case .coming: showDownload()
            }
        default: go(by: 1)
        }
    }

    private func go(by: Int) {
        let next = step.moved(by: by)
        guard next != step, !zooming, !covering else { return }
        pointer.touched()
        forward = by > 0
        request = Request(to: next)
    }

    private func close() {
        guard !zooming, !covering else { return }
        onboarded = true
        // Skipping keeps what was chosen: the system as it was picked, and the installer once the second step has been
        // seen, so that an empty library offers to go on with it.
        if step.rawValue > Step.system.rawValue || pick != nil { library.preferredInstaller = currentPick.installer?.id }
        forgetLookUp()
        dismiss()
    }

    /// Ask how large the pick's download is, for the last step's button. Nothing of it is fetched.
    private func lookUp() {
        if lookedUp != asking { forgetLookUp() }
        guard let installer = asking, !stillFrame else { return }
        let downloads = library.downloads
        downloads.measure(library)
        switch downloads.states[installer.id] {
        case nil: break
        // Asked again on coming back, unless it was a download that failed, which keeps its own card.
        case .failed where downloads.asked[installer.id] == nil: break
        default: return
        }
        lookedUp = installer
        downloads.find(installer, into: library)
    }

    /// Call off what the last step asked, and take back what it was answered.
    private func forgetLookUp() {
        guard let installer = lookedUp else { return }
        lookedUp = nil
        switch library.downloads.states[installer.id] {
        case .finding, .offered: library.downloads.cancel(installer)
        default: break
        }
    }

    /// The machine the button names, made with the usual settings once its download is in, which All Machines shows.
    private func makeNow() {
        guard !zooming, !covering, let installer = currentPick.installer else { return }
        // Refused when the room has gone since it was offered: the welcome stays, and says so.
        guard library.downloads.download(installer, into: library) else { return }
        onboarded = true
        library.preferredInstaller = nil
        lookedUp = nil
        library.page = .overview
        zoom(then: {})
    }

    private func showDownload() {
        onboarded = true
        // It is on its way: nothing is left for a later New Machine to take up.
        library.preferredInstaller = nil
        library.page = .overview
        dismiss()
    }

    /// The screen fills the welcome, and the New Machine form takes its place.
    private func make() {
        guard !zooming, !covering else { return }
        onboarded = true
        // The form takes over the offer.
        lookedUp = nil
        // Written here as well as as it is picked, so that the form makes what is shown even when the second step
        // was never touched. It is not written as the welcome opens: a welcome closed with Skip leaves the next New
        // Machine plain.
        library.preferredInstaller = currentPick.installer?.id
        FirstImage.shared.url = needsFile ? image : nil
        zoom(then: onMake)
    }

    /// The laptop's screen grows to fill the welcome, which then closes on `then`.
    private func zoom(then: @escaping () -> Void) {
        if reduceMotion {
            withAnimation(.easeInOut(duration: 0.2), completionCriteria: .logicallyComplete) { covering = true } completion: {
                then()
                dismiss()
            }
            return
        }
        withAnimation(.easeOut(duration: 0.3)) {
            chromeShown = 0
            auroraShown = 0
        }
        // The notch and the glare belong to the laptop, so they fade as its screen grows to become the welcome.
        withAnimation(.easeInOut(duration: 0.25).delay(0.3)) { bare = 1 }
        withAnimation(.timingCurve(0.6, 0, 0.2, 1, duration: 0.6), completionCriteria: .logicallyComplete) {
            zooming = true
        } completion: {
            // The zoom ends on exactly the picture the cover is, which takes its place unseen as the welcome closes.
            withTransaction(Transaction(animation: nil)) { covering = true }
            then()
            dismiss()
        }
    }

    // MARK: Arriving and leaving

    private func arrive() {
        pointer.touched()
        // By itself only the first time: later openings offer it.
        if opensFilm, !onboarded, step == .hello, !stillFrame, !presetWatching {
            watchFilm(playing: FilmScreening.playsByItself(reduceMotion: reduceMotion,
                                                           voiceOver: NSWorkspace.shared.isVoiceOverEnabled))
        }
        guard step == .hello, entering, !stillFrame else { return }
        if reduceMotion {
            withAnimation(.easeOut(duration: 0.2)) {
                entering = false
                powered = true
                auroraShown = 1
            }
            return
        }
        withAnimation(.easeOut(duration: 0.8)) { auroraShown = 1 }
        entrance = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(350))
            guard !Task.isCancelled else { return }
            withAnimation(.spring(duration: 1.25, bounce: 0.16)) { entering = false }
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled else { return }
            entry = .power
            withAnimation(.easeOut(duration: 0.35)) { powered = true }
        }
    }

    private func leave() {
        forgetLookUp()
        // Closed by any means at all, the welcome counts as seen; every choice in it has already been written.
        onboarded = true
        entrance?.cancel()
        scenes.values.forEach { $0.cancel() }
        screening.stop()
        pointer.stop()
    }

    // MARK: The film

    private var filmMotion: Animation { reduceMotion ? .easeInOut(duration: 0.2) : .flow }

    private func watchFilm() { watchFilm(playing: true) }

    private func watchFilm(playing: Bool) {
        guard let film, !zooming, !covering else { return }
        pointer.touched()
        withAnimation(filmMotion) { screening.start(film, playing: playing) }
    }

    private func closeFilm() {
        pointer.touched()
        withAnimation(filmMotion) { screening.stop() }
    }

    // MARK: Suspend and resume

    private func toggleNap() {
        pointer.touched()
        let sleeping = !asleep
        withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.8, bounce: 0.1)) {
            asleep = sleeping
            nap = sleeping ? .suspended : .resumed
        }
        AccessibilityNotification.Announcement(SuspendPage.status(nap)).post()
    }

    // MARK: Scenes of the fifth step

    private func play(_ which: Habit, on: Bool) {
        scenes[which]?.cancel()
        switch which {
        case .menuBar:
            withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : .flow) { peeking = false }
            guard on, !reduceMotion else { return }
            scenes[which] = Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(200))
                guard !Task.isCancelled else { return }
                withAnimation(.flow) { peeking = true }
                try? await Task.sleep(for: .milliseconds(1600))
                guard !Task.isCancelled else { return }
                withAnimation(.flow) { peeking = false }
            }
        case .keepAwake:
            if reduceMotion {
                awakeScene = nil
                return
            }
            scenes[which] = Task { @MainActor in
                if on {
                    withAnimation(.easeOut(duration: 0.3)) { awakeScene = 1 }
                    try? await Task.sleep(for: .milliseconds(300))
                    guard !Task.isCancelled else { return }
                    withAnimation(.easeInOut(duration: 0.5)) { awakeScene = 0.8 }
                    try? await Task.sleep(for: .milliseconds(500))
                } else {
                    withAnimation(.easeOut(duration: 0.4)) { awakeScene = 0 }
                    withAnimation(.easeInOut(duration: 0.9)) { dimmed = 0.35 }
                    try? await Task.sleep(for: .milliseconds(1500))
                    guard !Task.isCancelled else { return }
                    withAnimation(.easeInOut(duration: 0.5)) { dimmed = 0 }
                    try? await Task.sleep(for: .milliseconds(500))
                }
                guard !Task.isCancelled else { return }
                awakeScene = nil
            }
            if !on { return }
            withAnimation(.easeInOut(duration: 0.3)) { dimmed = 0 }
        case .notify:
            withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : .flow) { banner = false }
            guard on else { return }
            scenes[which] = Task { @MainActor in
                try? await Task.sleep(for: .milliseconds(150))
                guard !Task.isCancelled else { return }
                withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : .flow) { banner = true }
                AccessibilityNotification.Announcement(String(localized: """
                    A notification: \(Self.machineName(system: system, pick: currentPick)). The machine has stopped.
                    """)).post()
                try? await Task.sleep(for: .milliseconds(2400))
                guard !Task.isCancelled else { return }
                withAnimation(reduceMotion ? .easeInOut(duration: 0.2) : .flow) { banner = false }
            }
        }
    }

    /// The system asks, in context, the first time someone wants to be told and has not yet been asked.
    private func askToNotify() {
        guard Bundle.main.bundleIdentifier != nil else { return }
        Task { @MainActor in
            let center = UNUserNotificationCenter.current()
            guard await center.notificationSettings().authorizationStatus == .notDetermined else { return }
            _ = try? await center.requestAuthorization(options: [.alert, .sound])
        }
    }
}

/// A page arriving from one side and leaving by the other, through a blur.
private struct PageShift: ViewModifier {
    var x: CGFloat
    var blur: CGFloat
    var opacity: Double

    func body(content: Content) -> some View {
        content.offset(x: x).blur(radius: blur).opacity(opacity)
    }
}

/// Back, where the welcome is up to, and what comes next.
struct OnboardingFooter: View {
    let step: OnboardingView.Step
    let primary: String
    var canGoOn = true
    let back: () -> Void
    let next: () -> Void
    var notNow: (() -> Void)?
    var magnetic = false
    /// Plays the film, from the place Back takes on the later steps.
    var watch: (() -> Void)?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        FooterLayout {
            // The quiet ways out on the leading side, and only the way on at the trailing, so that the marks between
            // them stand alone in the middle.
            HStack(spacing: 18) {
                ZStack(alignment: .leading) {
                    Button("Back", action: back)
                        .actionButton(.glass)
                        .controlSize(.large)
                        .keyboardShortcut("[", modifiers: .command)
                        .opacity(step == .hello ? 0 : 1)
                        .disabled(step == .hello)
                    if let watch {
                        FilmButton(action: watch)
                            .transition(.opacity)
                    }
                }
                if let notNow {
                    // As quiet as Skip on the steps before, whose place it takes.
                    Button("Not Now", action: notNow)
                        .actionButton(.plain)
                        .foregroundStyle(contrast == .increased ? Ink.primary(scheme) : Ink.muted(scheme))
                        .controlSize(.large)
                        .keyboardShortcut(.cancelAction)
                        .transition(.opacity)
                }
            }
            StepMarks(current: step)
            Group {
                if magnetic {
                    primaryButton.magnet()
                } else {
                    primaryButton
                }
            }
        }
        .animation(reduceMotion ? nil : .flow, value: step)
        .animation(reduceMotion ? nil : .flow, value: primary)
    }

    private var primaryButton: some View {
        Button(action: next) {
            Text(primary).contentTransition(.opacity)
        }
        .actionButton(.prominent)
        .controlSize(.large)
        .keyboardShortcut(.defaultAction)
        .disabled(!canGoOn)
    }
}

/// Lays out the footer's three parts: the leading buttons, the step marks in the very middle, and the trailing
/// button. The marks keep `clearance` from the buttons on either side; where a long button, in some language, would
/// come nearer, they rise to sit above the buttons instead, still in the middle, and move there as any change does.
struct FooterLayout: Layout {
    static let clearance = 32.0
    /// How far above the middle of the row the marks sit when they rise.
    static let lift = 30.0

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
        let width = proposal.width ?? sizes.reduce(0) { $0 + $1.width } + 2 * Self.clearance
        return CGSize(width: width, height: proposal.height ?? (sizes.map(\.height).max() ?? 0))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        guard subviews.count == 3 else { return }
        let (leading, marks, trailing) = (subviews[0], subviews[1], subviews[2])
        let sizes = [leading, marks, trailing].map { $0.sizeThatFits(.unspecified) }
        leading.place(at: CGPoint(x: bounds.minX, y: bounds.midY), anchor: .leading, proposal: .unspecified)
        trailing.place(at: CGPoint(x: bounds.maxX, y: bounds.midY), anchor: .trailing, proposal: .unspecified)
        let rises = Self.crowded(width: bounds.width, leading: sizes[0].width, marks: sizes[1].width,
                                 trailing: sizes[2].width)
        marks.place(at: CGPoint(x: bounds.midX, y: bounds.midY - (rises ? Self.lift : 0)), anchor: .center,
                    proposal: .unspecified)
    }

    /// Whether either side would come within `clearance` of the marks, were they in the row.
    static func crowded(width: Double, leading: Double, marks: Double, trailing: Double) -> Bool {
        let room = (width - marks) / 2 - clearance
        return leading > room || trailing > room
    }
}

/// Six marks, one for each step: the current one long and tinted, the ones passed darker than the ones to come.
struct StepMarks: View {
    let current: OnboardingView.Step
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        HStack(spacing: 6) {
            ForEach(OnboardingView.Step.allCases, id: \.self) { step in
                Capsule()
                    .fill(step == current ? AnyShapeStyle(.tint)
                          : step.rawValue < current.rawValue ? AnyShapeStyle(.primary.opacity(0.45))
                          : AnyShapeStyle(.secondary.opacity(0.25)))
                    .frame(width: step == current ? 22 : 7, height: 7)
            }
        }
        .animation(reduceMotion ? nil : .flow, value: current)
        .accessibilityHidden(true)
    }
}

// MARK: - Copy

/// What the first machine is installed from.
enum Pick: Hashable, CaseIterable {
    case debian, ubuntu, fedora, alpine, arch, newestMac, ownImage

    /// The installer notvm fetches, or nil for an image of the user's own.
    var installer: Installer? {
        switch self {
        case .debian: Installer.all.first { $0.name.hasPrefix("Debian") }
        case .ubuntu: Installer.all.first { $0.name.hasPrefix("Ubuntu") }
        case .fedora: Installer.all.first { $0.name.hasPrefix("Fedora") }
        case .alpine: Installer.all.first { $0.name.hasPrefix("Alpine") }
        case .arch: Installer.all.first { $0.name.hasPrefix("Arch") }
        case .newestMac: Installer.macos
        case .ownImage: nil
        }
    }

    /// The choice an installer's id stands for, if it is one of the system's.
    init?(installerID: String?, system: Machine.System) {
        guard let installerID,
              let pick = Pick.choices(for: system).first(where: { $0.installer?.id == installerID }) else { return nil }
        self = pick
    }

    /// What each system offers, in order. Windows has no lasting download address, and Custom is for systems notvm
    /// knows nothing of, so each is installed from an image of the user's own, which is still said, as a choice of
    /// one, so that every system's step has the same shape.
    static func choices(for system: Machine.System) -> [Pick] {
        switch system {
        case .linux: [.debian, .ubuntu, .fedora, .alpine, .arch, .ownImage]
        case .macos: [.newestMac, .ownImage]
        case .windows, .custom: [.ownImage]
        }
    }

    /// What a system starts with when it is picked.
    static func standard(for system: Machine.System) -> Pick {
        choices(for: system).first ?? .ownImage
    }

    var title: String {
        switch self {
        case .debian: String(localized: "Debian")
        case .ubuntu: String(localized: "Ubuntu Server")
        case .fedora: String(localized: "Fedora Server")
        case .alpine: String(localized: "Alpine")
        case .arch: String(localized: "Arch (advanced)")
        case .newestMac: String(localized: "Newest macOS")
        case .ownImage: String(localized: "My own image")
        }
    }
}

/// An installer file chosen in the welcome, which the New Machine form that follows it picks up.
@MainActor
final class FirstImage {
    static let shared = FirstImage()
    var url: URL?

    func take() -> URL? {
        defer { url = nil }
        return url
    }
}

extension OnboardingView {
    /// What an empty library offers after the welcome was left with a choice made, or nil when none was.
    static func continuing(system: Machine.System, installerID: String?) -> String? {
        let pick = Pick(installerID: installerID, system: system)
        guard pick != nil || system != .linux else { return nil }
        let name = pick.map { $0 == .ownImage ? systemTitle(system) : $0.title } ?? systemTitle(system)
        return String(localized: "Continue Setting Up \(name)")
    }

    /// The systems in the welcome's own order, which is not the order they are declared in.
    static let systems: [Machine.System] = [.linux, .windows, .macos, .custom]

    static func systemTitle(_ system: Machine.System) -> String {
        switch system {
        case .linux: String(localized: "Linux")
        case .windows: String(localized: "Windows")
        case .macos: String(localized: "macOS")
        case .custom: String(localized: "Custom")
        }
    }

    /// The laptops a machine can pass for, by the id `Settings.model` keeps: empty for notvm's own ThinkPad.
    static let chips = ["", "Dell XPS 15", "HP EliteBook 840", "ASUS Zenbook 14", "Framework Laptop 13"]

    static func chipTitle(_ chip: String) -> String {
        switch chip {
        case "Dell XPS 15": String(localized: "Dell XPS")
        case "HP EliteBook 840": String(localized: "EliteBook")
        case "ASUS Zenbook 14": String(localized: "Zenbook")
        case "Framework Laptop 13": String(localized: "Framework")
        default: String(localized: "ThinkPad")
        }
    }

    /// The third step's headline. Whole sentences, so that "a" and "an" are right in every language.
    static func headline(chip: String) -> String {
        switch chip {
        case "Dell XPS 15": String(localized: "It thinks it’s a Dell XPS.")
        case "HP EliteBook 840": String(localized: "It thinks it’s an EliteBook.")
        case "ASUS Zenbook 14": String(localized: "It thinks it’s a Zenbook.")
        case "Framework Laptop 13": String(localized: "It thinks it’s a Framework.")
        default: String(localized: "It thinks it’s a ThinkPad.")
        }
    }

    /// What the choice needs, said before it is made.
    static func needs(system: Machine.System, pick: Pick) -> String {
        switch (system, pick) {
        case (.linux, .debian):
            String(localized: "A small download. Its installer asks a few questions, then it’s yours.")
        case (.linux, .ubuntu):
            String(localized: "It starts at a command line. Add a desktop later if you want one.")
        case (.linux, .fedora):
            String(localized: "A small download that fetches the rest as it installs. It starts at a command line.")
        case (.linux, .alpine):
            String(localized: "Tiny and quick. It starts at a command line.")
        case (.linux, .arch):
            String(localized: """
                For experienced users: Arch Linux ARM through Archboot, a community installer. It starts at a command \
                line.
                """)
        case (.linux, _):
            String(localized: "Any ARM64 Linux installer (.iso) works. You choose it in the next window.")
        case (.windows, _):
            String(localized: """
                Bring an ARM64 Windows 11 image (.iso) and a license of your own. The machine has what Windows 11 \
                checks for.
                """)
        case (.macos, .newestMac):
            String(localized: """
                Downloads the newest macOS for this Mac. It installs the first time the machine starts, and needs \
                64 GB of disk.
                """)
        case (.macos, _):
            String(localized: "Choose a restore image (.ipsw) in the next window. It needs 64 GB of disk.")
        case (.custom, _):
            String(localized: "You choose each part yourself. For other ARM64 systems, and not tested.")
        }
    }

    /// The last step's button: what it makes, by name.
    static func primaryTitle(system: Machine.System, pick: Pick) -> String {
        switch (system, pick) {
        case (.linux, .debian): String(localized: "Make a Debian Machine")
        case (.linux, .ubuntu): String(localized: "Make an Ubuntu Machine")
        case (.linux, .fedora): String(localized: "Make a Fedora Machine")
        case (.linux, .alpine): String(localized: "Make an Alpine Machine")
        case (.linux, .arch): String(localized: "Make an Arch Linux Machine")
        case (.linux, _): String(localized: "Make a Linux Machine")
        case (.windows, _): String(localized: "Make a Windows Machine")
        case (.macos, _): String(localized: "Make a macOS Machine")
        case (.custom, _): String(localized: "Make a Machine")
        }
    }

    /// The last step's button, by what it does: a download says its size before it is begun.
    static func readyTitle(_ readiness: Readiness, system: Machine.System, pick: Pick) -> String {
        switch readiness {
        case .form: primaryTitle(system: system, pick: pick)
        case .looking: String(localized: "Looking up the newest installer…")
        case .offered(let offer, _):
            if offer.kept {
                String(localized: "Make")
            } else if let size = offer.size {
                String(localized: "Download \(size) and Make")
            } else {
                String(localized: "Download and Make")
            }
        case .coming: String(localized: "Show the Download")
        }
    }

    /// One line of what the user is about to get.
    static func summary(chip: String, system: Machine.System, pick: Pick) -> String {
        if system == .macos { return String(localized: "A second Mac that runs macOS.") }
        let laptop = switch chip {
        case "Dell XPS 15": String(localized: "A Dell XPS")
        case "HP EliteBook 840": String(localized: "An EliteBook")
        case "ASUS Zenbook 14": String(localized: "A Zenbook")
        case "Framework Laptop 13": String(localized: "A Framework")
        default: String(localized: "A ThinkPad")
        }
        let runs = switch (system, pick) {
        case (.linux, .debian): String(localized: "Debian")
        case (.linux, .ubuntu): String(localized: "Ubuntu Server")
        case (.linux, .fedora): String(localized: "Fedora Server")
        case (.linux, .alpine): String(localized: "Alpine Linux")
        case (.linux, .arch): String(localized: "Arch Linux ARM")
        case (.windows, _): String(localized: "Windows 11")
        case (.custom, _): String(localized: "a system you choose")
        default: String(localized: "Linux")
        }
        return String(localized: "\(laptop) that runs \(runs).")
    }

    /// What the machine is called in the fifth step's scenes, as the New Machine form will name it.
    static func machineName(system: Machine.System, pick: Pick) -> String {
        if let installer = pick.installer, installer.system == system { return installer.shortName }
        return switch system {
        case .linux: String(localized: "Linux machine")
        case .windows: String(localized: "Windows machine")
        case .macos: String(localized: "macOS machine")
        case .custom: String(localized: "New machine")
        }
    }
}
