import SwiftUI

/// A menu bar drawn on the welcome's stage, to show where notvm's own menu goes. It is a picture: nothing in it can be
/// clicked, and its clock does not tick.
struct MockMenuBar: View {
    /// Whether notvm's item is in it.
    var showsItem: Bool
    /// Whether the item's menu has dropped down, to show what it holds.
    var peeking: Bool
    var machine: String
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// How wide the bar is, and how tall.
    static let width = 636.0
    static let height = 24.0
    /// How far in from the bar's ends a menu or a notification stops, as on a real screen.
    static let inset = 8.0

    var body: some View {
        HStack(spacing: 14) {
            Text(verbatim: "notvm").font(.system(size: 12, weight: .semibold)).foregroundStyle(Ink.primary(scheme))
            ForEach(["File", "Edit", "View", "Window", "Help"], id: \.self) {
                Text(LocalizedStringKey($0)).font(.system(size: 12)).foregroundStyle(Ink.muted(scheme))
            }
            Spacer()
            if showsItem {
                Image(systemName: "notequal")
                    .font(.system(size: 12, weight: .bold))
                    .foregroundStyle(Ink.primary(scheme))
                    .transition(reduceMotion ? .opacity : .scale(scale: 0.6).combined(with: .opacity))
            }
            Image(systemName: "wifi").font(.system(size: 11, weight: .semibold)).foregroundStyle(Ink.primary(scheme))
            Text(verbatim: "Mon 9:41").font(.system(size: 12, weight: .medium)).foregroundStyle(Ink.primary(scheme))
        }
        .padding(.horizontal, 14)
        .frame(width: Self.width, height: Self.height)
        .background {
            if reduceTransparency { Capsule().fill(scheme == .dark ? Color(hex: 0x2A2A2E) : .white) }
        }
        .welcomeGlass(.capsule)
        // The item's menu drops from just under the bar and, as a real one does near the edge of the screen, keeps
        // clear of the bar's end rather than running past it.
        .overlay(alignment: .topTrailing) {
            if showsItem && peeking {
                Peek(machine: machine)
                    .padding(.trailing, Self.inset)
                    .offset(y: Self.height + 4)
                    .transition(reduceMotion ? .opacity : .scale(scale: 0.9, anchor: .top).combined(with: .opacity))
            }
        }
        .accessibilityHidden(true)
    }
}

/// What notvm's menu bar item shows: the machine, running.
private struct Peek: View {
    let machine: String
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(machine).font(.system(size: 12, weight: .semibold)).foregroundStyle(Ink.primary(scheme)).lineLimit(1)
            HStack(spacing: 5) {
                Circle().fill(.green).frame(width: 6, height: 6)
                Text("Running").font(.system(size: 11)).foregroundStyle(Ink.muted(scheme))
            }
        }
        .padding(10)
        .frame(width: 170, alignment: .leading)
        .welcomeGlass(.rect(cornerRadius: 12))
        .fixedSize()
    }
}

/// The notification notvm posts when a machine stops, drawn as it appears at the top right of the screen.
struct MockNotification: View {
    let machine: String
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    var body: some View {
        HStack(spacing: 10) {
            RoundedRectangle(cornerRadius: 7)
                .fill(Color(hex: 0x0071E3))
                .frame(width: 30, height: 30)
                .overlay {
                    Image(systemName: "notequal").font(.system(size: 14, weight: .bold)).foregroundStyle(.white)
                }
            VStack(alignment: .leading, spacing: 1) {
                Text(machine).font(.system(size: 12, weight: .semibold)).foregroundStyle(Ink.primary(scheme))
                Text("The machine has stopped.").font(.system(size: 12)).foregroundStyle(Ink.muted(scheme))
            }
            .lineLimit(1)
        }
        // As wide as its words, so that they are never cut short.
        .padding(.horizontal, 12)
        .frame(height: 52)
        .fixedSize()
        .background {
            if reduceTransparency {
                RoundedRectangle(cornerRadius: 14).fill(scheme == .dark ? Color(hex: 0x2A2A2E) : .white)
            }
        }
        .welcomeGlass(.rect(cornerRadius: 14))
    }
}

/// A warm light behind the laptop, for a Mac that is kept awake: a halo that shows beyond its edges.
struct AwakeLight: View {
    var amount: Double
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        // White on the paper of light mode cannot be seen, so a warm yellow is used there. On the dark stage, white
        // added to what is behind reads as light; with Increase Contrast it is laid on plainly instead.
        let dark = scheme == .dark
        let colour = dark ? Color.white : Color(red: 1, green: 0.84, blue: 0.45)
        let peak = dark ? 0.45 : 0.55
        // Most of the light is held out to about the laptop's edges, which hide the middle, so that the halo past them
        // is what is seen.
        RadialGradient(stops: [
            .init(color: colour.opacity(peak), location: 0),
            .init(color: colour.opacity(peak * 0.85), location: 0.45),
            .init(color: colour.opacity(0.15), location: 0.75),
            .init(color: colour.opacity(0), location: 1),
        ], center: .center, startRadius: 0, endRadius: 210)
            .frame(width: 440, height: 420)
            .blendMode(dark && contrast != .increased ? .plusLighter : .normal)
            .opacity(amount)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

/// How much of the Mac's memory the machine holds, which falls to nothing while it is suspended.
struct MemoryCapsule: View {
    var gigabytes: Int
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "memorychip").font(.system(size: 12, weight: .semibold)).foregroundStyle(Ink.muted(scheme))
            Text("Memory in use").font(.system(size: 12)).foregroundStyle(Ink.muted(scheme))
            Text("\(gigabytes) GB")
                .font(.system(size: 13, weight: .semibold))
                .monospacedDigit()
                .foregroundStyle(Ink.primary(scheme))
                .contentTransition(reduceMotion ? .identity : .numericText(countsDown: gigabytes == 0))
        }
        .padding(.horizontal, 14)
        .frame(height: 32)
        .welcomeGlass(.capsule)
        .accessibilityElement(children: .combine)
    }
}

/// The light on the front edge that breathes while the laptop sleeps: white at its core, with a blue glow.
struct SleepLight: View {
    let width: Double
    @Environment(\.welcomeLive) private var live
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.stillFrame) private var stillFrame
    /// Optional, so that a laptop drawn outside the welcome can do without one.
    @Environment(Pointer.self) private var pointer: Pointer?

    var body: some View {
        let light = Capsule()
            .fill(.white)
            .frame(width: width, height: 2)
            .shadow(color: Color(red: 80 / 255, green: 170 / 255, blue: 1), radius: 6)
            .shadow(color: .white.opacity(0.9), radius: 2)
        if reduceMotion || stillFrame || !live || pointer?.idle == true {
            light.opacity(reduceMotion ? 0.7 : 1)
        } else {
            // Only while it is asleep on this step, the window can be seen and something was touched a moment ago:
            // the one repeating animation there is.
            PhaseAnimator([1.0, 0.25]) { level in
                light.opacity(level)
            } animation: { _ in .easeInOut(duration: 1.5) }
        }
    }
}
