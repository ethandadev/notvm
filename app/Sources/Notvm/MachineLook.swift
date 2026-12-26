import AppKit
import SwiftUI

/// The colour and symbol a person gives a machine to tell it from the others at a glance.
enum MachineLook {
    struct Accent: Identifiable, Equatable {
        let id: String
        let label: LocalizedStringResource
        /// sRGB, as 0xRRGGBB.
        let hex: UInt32

        var colour: Color { Color(red: Double(hex >> 16 & 255) / 255, green: Double(hex >> 8 & 255) / 255, blue: Double(hex & 255) / 255) }
        var nsColour: NSColor { NSColor(colour) }
    }

    /// Mid-tones, picked to be seen as a symbol or a stripe on the window of the light appearance and of the dark: at
    /// least 3:1 against both, which is what WCAG asks of what is not text (`ink` reads on them as text).
    static let accents: [Accent] = [
        Accent(id: "red", label: "Red", hex: 0xD93A3A),
        Accent(id: "orange", label: "Orange", hex: 0xC25E00),
        Accent(id: "yellow", label: "Yellow", hex: 0x9A7B00),
        Accent(id: "green", label: "Green", hex: 0x2E8B3E),
        Accent(id: "mint", label: "Mint", hex: 0x1F8A70),
        Accent(id: "teal", label: "Teal", hex: 0x1B8A9A),
        Accent(id: "blue", label: "Blue", hex: 0x2F6FDE),
        Accent(id: "indigo", label: "Indigo", hex: 0x5B5BD6),
        Accent(id: "purple", label: "Purple", hex: 0x9B4FD0),
        Accent(id: "pink", label: "Pink", hex: 0xD0447E),
        Accent(id: "graphite", label: "Graphite", hex: 0x6E7480),
    ]

    /// The window behind them, light and dark.
    static let paper: UInt32 = 0xFFFFFF
    static let night: UInt32 = 0x1E1E1E

    /// The symbols offered, which are those of SF Symbols that every Mac this app runs on has.
    static let glyphs: [(name: String, label: LocalizedStringResource)] = [
        ("desktopcomputer", "Desktop"), ("laptopcomputer", "Laptop"), ("server.rack", "Server"),
        ("terminal", "Terminal"), ("gamecontroller", "Games"), ("hammer", "Work"), ("flask", "Experiments"),
        ("shield", "Safe"), ("globe", "Web"), ("briefcase", "Office"), ("paintbrush", "Design"), ("leaf", "Leaf"),
        ("flame", "Flame"), ("star", "Star"), ("bolt", "Bolt"), ("cube", "Cube"),
    ]

    static func accent(_ id: String?) -> Accent? { accents.first { $0.id == id } }

    static func glyph(_ name: String?) -> String? { glyphs.first { $0.name == name }?.name }

    /// How bright a colour is to the eye, from 0 to 1 (WCAG's relative luminance).
    static func luminance(_ hex: UInt32) -> Double {
        func linear(_ byte: UInt32) -> Double {
            let value = Double(byte & 255) / 255
            return value <= 0.04045 ? value / 12.92 : pow((value + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * linear(hex >> 16) + 0.7152 * linear(hex >> 8) + 0.0722 * linear(hex)
    }

    /// WCAG's contrast ratio of two colours, from 1 to 21.
    static func contrast(_ a: UInt32, _ b: UInt32) -> Double {
        let (first, second) = (luminance(a), luminance(b))
        return (max(first, second) + 0.05) / (min(first, second) + 0.05)
    }

    /// Whether words on `hex` read better in white than in black.
    static func whiteInk(on hex: UInt32) -> Bool { contrast(hex, 0xFFFFFF) >= contrast(hex, 0x000000) }

    /// The symbol drawn in the colour, for a menu, which shows what it is given as it is.
    static func menuImage(symbol: String, accent: Accent?) -> NSImage? {
        guard let image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil) else { return nil }
        guard let accent else { return image }
        let coloured = image.withSymbolConfiguration(NSImage.SymbolConfiguration(paletteColors: [accent.nsColour]))
        coloured?.isTemplate = false
        return coloured
    }
}

extension Machine {
    /// The colour the machine was given, if it was given one.
    var accentColour: MachineLook.Accent? { MachineLook.accent(accent) }

    /// The symbol that stands for the machine: the one it was given, or that of its system.
    var symbolName: String { MachineLook.glyph(glyph) ?? symbol(system) }
}

/// The choice of a colour and a symbol, on a machine's General page.
struct LookPicker: View {
    @Binding var machine: Machine

    var body: some View {
        LabeledContent("Color") {
            HStack(spacing: 4) {
                swatch(nil)
                ForEach(MachineLook.accents) { swatch($0) }
            }
        }
        Picker("Symbol", selection: Binding { MachineLook.glyph(machine.glyph) ?? "" } set: { machine.glyph = $0.isEmpty ? nil : $0 }) {
            Label("Match the system", systemImage: symbol(machine.system)).tag("")
            ForEach(MachineLook.glyphs, id: \.name) { glyph in
                Label { Text(glyph.label) } icon: { Image(systemName: glyph.name) }.tag(glyph.name)
            }
        }
    }

    private func swatch(_ accent: MachineLook.Accent?) -> some View {
        let chosen = machine.accentColour == accent
        return Button {
            machine.accent = accent?.id
        } label: {
            ZStack {
                Circle().fill(accent?.colour ?? Color.clear)
                Circle().strokeBorder(accent == nil ? Color.secondary : Color.clear, lineWidth: 1)
                if accent == nil {
                    Image(systemName: "slash.circle").font(.system(size: 10)).foregroundStyle(.secondary)
                } else if chosen {
                    Image(systemName: "checkmark").font(.system(size: 9, weight: .bold))
                        .foregroundStyle(MachineLook.whiteInk(on: accent?.hex ?? 0) ? Color.white : Color.black)
                }
            }
            .frame(width: 18, height: 18)
            .overlay { if chosen && accent == nil { Circle().strokeBorder(Color.primary, lineWidth: 2) } }
            // The dot stays as it is; what can be hit is a little larger.
            .frame(width: 20, height: 20)
            .contentShape(.circle)
        }
        .buttonStyle(.plain)
        .help(accent.map { Text($0.label) } ?? Text("No color"))
        .accessibilityLabel(accent.map { Text($0.label) } ?? Text("No color"))
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}
