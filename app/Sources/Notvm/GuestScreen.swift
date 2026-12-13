import SwiftUI

extension Color {
    /// A colour written as the website writes it, 0xRRGGBB.
    init(hex: UInt32, opacity: Double = 1) {
        self.init(.sRGB, red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255,
                  blue: Double(hex & 0xFF) / 255, opacity: opacity)
    }
}

/// What the laptop on the welcome's stage shows. Every screen is drawn, because the app carries no pictures, and none
/// of them has a logo: a system is told by its colours and its shapes.
struct GuestScreen: Hashable {
    enum Mode: Hashable {
        /// Black, as a laptop that is off or asleep.
        case off
        case desktop
        /// A maker's name as it starts, as plain words.
        case splash(String)
        /// The desktop with two windows open on it.
        case windows
    }

    var system: Machine.System
    var mode: Mode
}

/// How a new screen takes the place of the one before.
enum ScreenEntry: Equatable {
    /// Lit up from black, as a machine powering on.
    case power
    /// Poured in from a point on the bottom edge, a fraction of the way across.
    case pour(Double)
    /// At once, as a machine restarting.
    case cut

    func transition(reduceMotion: Bool) -> AnyTransition {
        if reduceMotion { return .asymmetric(insertion: .opacity, removal: .hold) }
        switch self {
        case .power:
            return .asymmetric(insertion: .modifier(active: PowerOn(lit: 0), identity: PowerOn(lit: 1)), removal: .hold)
        case .pour(let from):
            return .asymmetric(
                insertion: .modifier(active: Pour(progress: 0, from: from), identity: Pour(progress: 1, from: from)),
                removal: .hold)
        case .cut:
            return .identity
        }
    }
}

extension AnyTransition {
    /// Stays as it was, beneath what replaces it, until that has finished arriving.
    fileprivate static var hold: AnyTransition { .modifier(active: Hold(progress: 1), identity: Hold(progress: 0)) }
}

/// Does nothing to the view but take as long as the animation, so that a screen going away is still drawn under the
/// one coming in.
private struct Hold: ViewModifier, Animatable {
    var progress: Double
    var animatableData: Double {
        get { progress }
        set { progress = newValue }
    }

    func body(content: Content) -> some View { content.zIndex(-1) }
}

/// From black and a little too bright, to the picture as it is.
private struct PowerOn: ViewModifier, Animatable {
    var lit: Double
    var animatableData: Double {
        get { lit }
        set { lit = newValue }
    }

    func body(content: Content) -> some View {
        content.brightness(0.3 * (1 - lit)).opacity(lit)
    }
}

/// A circle growing from the bottom edge, with the picture inside it settling from a little too large.
private struct Pour: ViewModifier, Animatable {
    var progress: Double
    var from: Double
    var animatableData: Double {
        get { progress }
        set { progress = newValue }
    }

    func body(content: Content) -> some View {
        content
            .scaleEffect(1.08 - 0.08 * progress, anchor: UnitPoint(x: from, y: 1))
            .clipShape(PourCircle(progress: progress, from: from))
    }
}

private struct PourCircle: Shape {
    var progress: Double
    var from: Double

    func path(in rect: CGRect) -> Path {
        let radius = progress * 1.6 * hypot(rect.width, rect.height)
        let centre = CGPoint(x: rect.minX + from * rect.width, y: rect.maxY)
        return Path(ellipseIn: CGRect(x: centre.x - radius, y: centre.y - radius, width: radius * 2, height: radius * 2))
    }
}

/// The screen inside the laptop's bezel: one drawn screen, and the one before it while the new one arrives.
struct ScreenContent: View {
    var screen: GuestScreen
    var entry: ScreenEntry
    var size: CGSize
    var visible: CGRect?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack {
            Color.black
            GuestScreenView(screen: screen, size: size, visible: visible)
                .id(screen)
                .transition(entry.transition(reduceMotion: reduceMotion))
        }
        .frame(width: size.width, height: size.height)
        .clipped()
    }
}

/// One screen, drawn to `size`.
struct GuestScreenView: View {
    var screen: GuestScreen
    var size: CGSize
    /// The part of the screen that can be seen, in the screen's own points, when that is not all of it: its bars,
    /// windows and dock are laid out in this part, so that none is cut off when the screen is larger than what shows
    /// it, as when the laptop's screen grows past the edges of the welcome. Its wallpaper still fills the whole screen.
    var visible: CGRect?

    var body: some View {
        let area = visible ?? CGRect(origin: .zero, size: size)
        switch screen.mode {
        case .off:
            Color.black
        case .splash(let maker):
            MakerSplash(maker: maker, size: size, area: area)
        case .desktop:
            desktop(terminal: true, area: area)
        case .windows:
            // The terminal is one of the two windows here, at a place of its own, rather than left under them.
            desktop(terminal: false, area: area).overlay { AppWindows(system: screen.system, size: size, area: area) }
        }
    }

    @ViewBuilder
    private func desktop(terminal: Bool, area: CGRect) -> some View {
        switch screen.system {
        case .linux: LinuxDesktop(size: size, area: area, showsTerminal: terminal)
        case .windows: WindowsDesktop(size: size, area: area)
        case .macos: MacDesktop(size: size, area: area)
        case .custom: FirmwareScreen(size: size, area: area)
        }
    }
}

/// A desktop with a bar along the top, a terminal, and a dock: Linux as most people first see it.
private struct LinuxDesktop: View {
    let size: CGSize
    let area: CGRect
    var showsTerminal = true

    var body: some View {
        let h = area.height, w = area.width
        let bar = area.minY + h * 0.06
        ZStack(alignment: .topLeading) {
            MeshGradient(
                width: 3, height: 3,
                points: [[0, 0], [0.5, 0], [1, 0], [0, 0.5], [0.42, 0.55], [1, 0.45], [0, 1], [0.5, 1], [1, 1]],
                colors: [
                    Color(hex: 0x2A1660), Color(hex: 0x6B3FD1), Color(hex: 0x2F9BFF),
                    Color(hex: 0x9A5BFF), Color(hex: 0x3B2196), Color(hex: 0x1E5FC0),
                    Color(hex: 0xFF5FA2), Color(hex: 0xFF7A59), Color(hex: 0x5A2BB0),
                ])
            // The bar runs from the screen's top edge; its words sit in the part that can be seen.
            Rectangle()
                .fill(.black.opacity(0.82))
                .frame(width: size.width, height: bar)
            // Beside the notch rather than under it.
            HStack(spacing: w * 0.012) {
                Text(verbatim: "Activities")
                Spacer()
                Text(verbatim: "Mon 9:41")
                Image(systemName: "wifi")
                Image(systemName: "battery.75percent")
            }
            .font(.system(size: h * 0.032, weight: .semibold))
            .foregroundStyle(.white.opacity(0.92))
            .padding(.horizontal, w * 0.025)
            .frame(width: w, height: h * 0.06)
            .position(x: area.midX, y: bar - h * 0.03)
            if showsTerminal {
                Terminal(system: .linux, size: CGSize(width: w * 0.5, height: h * 0.42))
                    .position(x: area.minX + w * 0.36, y: area.minY + h * 0.42)
            }
            Capsule()
                .fill(.black.opacity(0.45))
                .frame(width: w * 0.34, height: h * 0.085)
                .overlay {
                    HStack(spacing: w * 0.012) {
                        ForEach([0x2F9BFF, 0xFF7A59, 0x34C759, 0x9A5BFF, 0xF5F5F7] as [UInt32], id: \.self) {
                            RoundedRectangle(cornerRadius: h * 0.014).fill(Color(hex: $0)).frame(width: h * 0.055, height: h * 0.055)
                        }
                    }
                }
                .position(x: area.midX, y: area.minY + h * 0.92)
        }
        .frame(width: size.width, height: size.height)
    }
}

/// A terminal window that has been asked what it runs on, in each system's own words.
private struct Terminal: View {
    let system: Machine.System
    let size: CGSize

    /// What was typed and what came back. On Windows it asks for the machine's name, which a laptop's own would be.
    private var lines: (String, String, String) {
        switch system {
        case .windows: ("PS C:\\> hostname", "LAPTOP-7Q2K9F", "PS C:\\> ▍")
        case .macos: ("% uname -m", "arm64", "% ▍")
        default: ("$ uname -m", "aarch64", "$ ▍")
        }
    }

    var body: some View {
        let h = size.height
        let green = Color(hex: 0x8AE68A)
        VStack(alignment: .leading, spacing: 0) {
            TitleBar(system: system, height: h * 0.14, dark: true)
            VStack(alignment: .leading, spacing: h * 0.04) {
                Text(verbatim: lines.0).foregroundStyle(green)
                Text(verbatim: lines.1).foregroundStyle(.white.opacity(0.9))
                Text(verbatim: lines.2).foregroundStyle(green)
            }
            .font(.system(size: h * 0.1, weight: .medium, design: .monospaced))
            .lineLimit(1)
            .padding(h * 0.07)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(Color(hex: 0x161619, opacity: 0.94))
        }
        .frame(width: size.width, height: size.height)
        .clipShape(.rect(cornerRadius: h * 0.05))
        .overlay(RoundedRectangle(cornerRadius: h * 0.05).strokeBorder(.white.opacity(0.14), lineWidth: 0.5))
        .shadow(color: .black.opacity(0.35), radius: h * 0.06, y: h * 0.03)
    }
}

/// The top of a window as each system draws it: three coloured buttons on the left on a Mac, three glyphs on the right
/// on Windows, and three quiet dots on the right on Linux.
private struct TitleBar: View {
    let system: Machine.System
    var title: String?
    let height: Double
    let dark: Bool

    var body: some View {
        let ink = dark ? Color.white.opacity(0.28) : Color.black.opacity(0.22)
        ZStack {
            if let title {
                Text(verbatim: title)
                    .font(.system(size: height * 0.42, weight: .semibold))
                    .foregroundStyle(dark ? Color.white.opacity(0.6) : Color.black.opacity(0.55))
            }
            HStack(spacing: height * 0.25) {
                switch system {
                case .macos:
                    ForEach([0xFF5F57, 0xFEBC2E, 0x28C840] as [UInt32], id: \.self) {
                        Circle().fill(Color(hex: $0)).frame(width: height * 0.36)
                    }
                    Spacer()
                case .windows:
                    Spacer()
                    ForEach(["minus", "square", "xmark"], id: \.self) {
                        Image(systemName: $0)
                            .font(.system(size: height * 0.32, weight: .regular))
                            .foregroundStyle(dark ? Color.white.opacity(0.7) : Color.black.opacity(0.6))
                            .frame(width: height * 0.6)
                    }
                default:
                    Spacer()
                    ForEach(0..<3, id: \.self) { _ in Circle().fill(ink).frame(width: height * 0.36) }
                }
            }
            .padding(.horizontal, height * 0.36)
        }
        .frame(height: height)
        .frame(maxWidth: .infinity)
        .background(dark ? Color(hex: 0x2B2B30) : Color(hex: 0xEDEDF0))
    }
}

/// Deep blue with a bloom of light, and a taskbar of six tiles along the bottom.
private struct WindowsDesktop: View {
    let size: CGSize
    let area: CGRect

    var body: some View {
        let h = area.height, w = area.width
        let blue = Color(red: 47 / 255, green: 155 / 255, blue: 1)
        ZStack {
            Color(hex: 0x0B1F4A)
            ForEach([(-28.0, 0.0), (32.0, 0.06)], id: \.0) { angle, shift in
                Ellipse()
                    .fill(RadialGradient(colors: [blue.opacity(0.85), blue.opacity(0.25), .clear], center: .center,
                                         startRadius: 0, endRadius: w * 0.3))
                    .frame(width: w * 0.62, height: h * 0.42)
                    .rotationEffect(.degrees(angle))
                    .offset(x: w * shift + area.midX - size.width / 2, y: -h * 0.04 + area.midY - size.height / 2)
            }
            HStack(spacing: w * 0.014) {
                ForEach(0..<6, id: \.self) { index in
                    RoundedRectangle(cornerRadius: h * 0.012)
                        .fill(index == 0 ? Color.white.opacity(0.0) : Self.tiles[index - 1])
                        .frame(width: h * 0.045, height: h * 0.045)
                        .overlay {
                            if index == 0 {
                                Image(systemName: "square.grid.2x2.fill")
                                    .font(.system(size: h * 0.04))
                                    .foregroundStyle(blue)
                            }
                        }
                }
            }
            .frame(width: w * 0.42, height: h * 0.07)
            .background(.white.opacity(0.14), in: .rect(cornerRadius: h * 0.018))
            .position(x: area.midX, y: area.maxY - h * 0.055)
        }
        .frame(width: size.width, height: size.height)
    }

    private static let tiles: [Color] = [
        Color(hex: 0xF5C04A), Color(hex: 0x2F9BFF), Color(hex: 0x34C759), Color(hex: 0xFF7A59), Color(hex: 0xD9D9E0),
    ]
}

/// Warm colour, a bar of words along the top and a dock of six tiles: a Mac inside the Mac, without its mark.
private struct MacDesktop: View {
    let size: CGSize
    let area: CGRect

    var body: some View {
        let h = area.height, w = area.width
        let bar = area.minY + h * 0.05
        ZStack(alignment: .topLeading) {
            MeshGradient(
                width: 3, height: 3,
                points: [[0, 0], [0.5, 0], [1, 0], [0, 0.5], [0.6, 0.5], [1, 0.5], [0, 1], [0.5, 1], [1, 1]],
                colors: [
                    Color(hex: 0xFF9A6B), Color(hex: 0xFF7A59), Color(hex: 0xFF5FA2),
                    Color(hex: 0xFF6F7D), Color(hex: 0xE2549A), Color(hex: 0x9A5BFF),
                    Color(hex: 0xC4478F), Color(hex: 0x8A4BE0), Color(hex: 0x4B2FA8),
                ])
            Rectangle()
                .fill(.white.opacity(0.2))
                .frame(width: size.width, height: bar)
            HStack(spacing: w * 0.025) {
                Text(verbatim: "Finder").fontWeight(.bold)
                ForEach(["File", "Edit", "View", "Go"], id: \.self) { Text(verbatim: $0) }
                Spacer()
                Text(verbatim: "Mon 9:41")
            }
            .font(.system(size: h * 0.032))
            .foregroundStyle(.white)
            .padding(.horizontal, w * 0.03)
            .frame(width: w, height: h * 0.05)
            .position(x: area.midX, y: bar - h * 0.025)
            HStack(spacing: w * 0.012) {
                ForEach([0x2F9BFF, 0x34C759, 0xF5C04A, 0xFF5F57, 0x9A5BFF, 0xF5F5F7] as [UInt32], id: \.self) {
                    RoundedRectangle(cornerRadius: h * 0.016).fill(Color(hex: $0)).frame(width: h * 0.065, height: h * 0.065)
                }
            }
            .padding(h * 0.016)
            .background(.white.opacity(0.28), in: .rect(cornerRadius: h * 0.03))
            .overlay(RoundedRectangle(cornerRadius: h * 0.03).strokeBorder(.white.opacity(0.45), lineWidth: 0.6))
            .fixedSize()
            .position(x: area.midX, y: area.maxY - h * 0.025 - h * 0.0485)
        }
        .frame(width: size.width, height: size.height)
    }
}

/// What a machine with nothing on its disk yet says, in notvm's own firmware.
private struct FirmwareScreen: View {
    let size: CGSize
    let area: CGRect

    var body: some View {
        VStack(alignment: .leading, spacing: area.height * 0.03) {
            Text(verbatim: "notvm firmware")
            Text("Looking for a disk to start from…")
        }
        .font(.system(size: area.height * 0.055, design: .monospaced))
        .foregroundStyle(Color(hex: 0x9A9AA2))
        .padding(area.height * 0.08)
        .frame(width: area.width, height: area.height, alignment: .topLeading)
        .offset(x: area.minX, y: area.minY)
        .frame(width: size.width, height: size.height, alignment: .topLeading)
        .background(.black)
    }
}

/// Two windows left open, at places of their own, so that it shows when nothing has moved: the same terminal the
/// earlier steps showed, and a list half done.
private struct AppWindows: View {
    let system: Machine.System
    let size: CGSize
    let area: CGRect

    var body: some View {
        let w = area.width, h = area.height
        ZStack(alignment: .topLeading) {
            Terminal(system: system, size: CGSize(width: w * 0.46, height: h * 0.5))
                .offset(x: area.minX + w * 0.07, y: area.minY + h * 0.14)
            NotesWindow(system: system, size: CGSize(width: w * 0.42, height: h * 0.46))
                .offset(x: area.minX + w * 0.5, y: area.minY + h * 0.32)
        }
        .frame(width: size.width, height: size.height, alignment: .topLeading)
    }
}

/// A short list in a plain white window, two of its four things ticked off.
private struct NotesWindow: View {
    let system: Machine.System
    let size: CGSize

    private static let items: [(String, Bool)] = [
        ("Back up the photos", true), ("Try the new kernel", true), ("Finish the report", false), ("Call the bank", false),
    ]

    var body: some View {
        let h = size.height
        let blue = Color(hex: 0x0071E3)
        VStack(alignment: .leading, spacing: 0) {
            TitleBar(system: system, title: "Notes", height: h * 0.13, dark: false)
            VStack(alignment: .leading, spacing: h * 0.05) {
                Text(verbatim: "This week")
                    .font(.system(size: h * 0.085, weight: .bold))
                    .foregroundStyle(.black.opacity(0.85))
                    .padding(.bottom, h * 0.01)
                ForEach(Self.items, id: \.0) { item, done in
                    HStack(spacing: h * 0.04) {
                        Circle()
                            .strokeBorder(done ? blue : .black.opacity(0.3), lineWidth: h * 0.008)
                            .background(Circle().fill(done ? blue : .clear))
                            .frame(width: h * 0.055)
                        Text(verbatim: item)
                            .font(.system(size: h * 0.062))
                            .foregroundStyle(.black.opacity(done ? 0.4 : 0.75))
                            .strikethrough(done, color: .black.opacity(0.3))
                    }
                }
            }
            .lineLimit(1)
            .padding(h * 0.075)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(.white)
        }
        .frame(width: size.width, height: size.height)
        .clipShape(.rect(cornerRadius: h * 0.05))
        .overlay(RoundedRectangle(cornerRadius: h * 0.05).strokeBorder(.black.opacity(0.16), lineWidth: 0.5))
        .shadow(color: .black.opacity(0.3), radius: h * 0.06, y: h * 0.03)
    }
}

/// A maker's name in plain heavy type on black, as a laptop starting up shows it. Words only, never a logo.
struct MakerSplash: View {
    let maker: String
    let size: CGSize
    var area: CGRect?
    @State private var shown = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.stillFrame) private var stillFrame

    var body: some View {
        let on = shown || reduceMotion || stillFrame
        let area = area ?? CGRect(origin: .zero, size: size)
        ZStack {
            Color.black
            Text(verbatim: maker)
                .font(.system(size: area.width * 0.16, weight: .heavy))
                .foregroundStyle(.white)
                .lineLimit(1)
                .minimumScaleFactor(0.5)
                .padding(.horizontal, area.width * 0.06)
                .frame(width: area.width)
                .position(x: area.midX, y: area.midY)
                .opacity(on ? 1 : 0)
                .blur(radius: on ? 0 : 6)
        }
        .frame(width: size.width, height: size.height)
        .task {
            // A moment of black, as the machine restarts, before the name comes up.
            try? await Task.sleep(for: .milliseconds(100))
            withAnimation(.easeOut(duration: 0.3)) { shown = true }
        }
    }
}
