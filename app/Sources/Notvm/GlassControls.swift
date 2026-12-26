import SwiftUI

/// The welcome's ink: near black in light mode and near white in dark, as on the website.
enum Ink {
    static func primary(_ scheme: ColorScheme) -> Color { scheme == .dark ? Color(hex: 0xF5F5F7) : Color(hex: 0x1D1D1F) }
    /// Deeper than the website's grey, so that it keeps 5:1 wherever the aurora drifts under it, with the pointer drawing
    /// its first blob to the words. `AuroraContrastTests` holds it to that.
    static func muted(_ scheme: ColorScheme) -> Color { scheme == .dark ? Color(hex: 0xC8C8CD) : Color(hex: 0x3E3E43) }
    /// What sits on ink, for a chip that is picked.
    static func onInk(_ scheme: ColorScheme) -> Color { scheme == .dark ? Color(hex: 0x1D1D1F) : .white }
}

/// A row of a few choices on a track of glass, with a pill that stretches as it travels to the one picked: its
/// leading edge sets off at once and its trailing edge catches up.
struct GlassSegmentedPicker<Value: Hashable>: View {
    let label: String
    let values: [Value]
    @Binding var selection: Value
    let title: (Value) -> String
    /// Whether it takes the keyboard's focus as it appears, so that the arrow keys work at once.
    var focusOnAppear = false

    @State private var frames: [Int: CGRect] = [:]
    /// The pill's two edges, each on a spring of its own.
    @State private var left: CGFloat?
    @State private var right: CGFloat?
    @FocusState private var focused: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        HStack(spacing: 0) {
            ForEach(Array(values.enumerated()), id: \.offset) { index, value in
                Text(title(value))
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(value == selection ? Ink.primary(scheme) : Ink.muted(scheme))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity)
                    .frame(height: 30)
                    .contentShape(.capsule)
                    .onTapGesture { pick(value) }
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .named("segments")) } action: { frame in
                        frames[index] = frame
                        // The pill starts under the choice it is given, with nothing to travel from.
                        if value == selection, left == nil || right == nil { (left, right) = (frame.minX, frame.maxX) }
                    }
            }
        }
        .background(alignment: .leading) { pill }
        .coordinateSpace(.named("segments"))
        .padding(4)
        .welcomeGlass(.capsule)
        .overlay {
            Capsule().strokeBorder(Color.accentColor, lineWidth: 2).opacity(focused ? 0.8 : 0)
        }
        .focusable()
        .focusEffectDisabled()
        .focused($focused)
        .onMoveCommand { direction in
            guard let index = values.firstIndex(of: selection) else { return }
            switch direction {
            case .left where index > 0: pick(values[index - 1])
            case .right where index < values.count - 1: pick(values[index + 1])
            default: break
            }
        }
        .onChange(of: selection) { old, new in slide(from: old, to: new) }
        .task {
            guard focusOnAppear else { return }
            try? await Task.sleep(for: .milliseconds(50))
            focused = true
        }
        .accessibilityRepresentation {
            Picker(label, selection: $selection) {
                ForEach(values, id: \.self) { Text(title($0)).tag($0) }
            }
            .pickerStyle(.segmented)
        }
    }

    @ViewBuilder
    private var pill: some View {
        if let from = left, let to = right, let frame = values.firstIndex(of: selection).flatMap({ frames[$0] }) {
            Capsule()
                .fill(.white.opacity(scheme == .dark ? 0.18 : 0.88))
                .shadow(color: .black.opacity(0.12), radius: 3, y: 1)
                .contrastEdge(Capsule(style: .circular))
                .frame(width: max(to - from, 0), height: frame.height)
                .offset(x: from)
        }
    }

    private func pick(_ value: Value) {
        guard value != selection else { return }
        selection = value
    }

    /// The edge that leads, in the direction of travel, is quick and firm; the other is slower and springier.
    private func slide(from old: Value, to new: Value) {
        guard let start = values.firstIndex(of: old), let end = values.firstIndex(of: new), let target = frames[end] else { return }
        if reduceMotion {
            (left, right) = (target.minX, target.maxX)
            return
        }
        let lead = Animation.spring(duration: 0.38, bounce: 0)
        let trail = Animation.spring(duration: 0.6, bounce: 0.3)
        let rightward = end > start
        withAnimation(rightward ? trail : lead) { left = target.minX }
        withAnimation(rightward ? lead : trail) { right = target.maxX }
    }
}

/// Choices as chips of glass that wrap onto more rows. The one picked is filled with ink, which slides between them.
struct ChipRow<Value: Hashable>: View {
    let values: [Value]
    @Binding var selection: Value
    let title: (Value) -> String
    var alignment = HorizontalAlignment.center
    /// Whether it takes the keyboard's focus as it appears, so that the arrow keys work at once.
    var focusOnAppear = false

    @Namespace private var space
    @State private var hovered: Value?
    @FocusState private var focused: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        GlassEffectContainer(spacing: 8) {
            Flow(spacing: 5, alignment: alignment) {
                ForEach(values, id: \.self) { value in chip(value) }
            }
        }
        .padding(2)
        .overlay {
            RoundedRectangle(cornerRadius: 18).strokeBorder(Color.accentColor, lineWidth: 2).opacity(focused ? 0.8 : 0)
        }
        .focusable()
        .focusEffectDisabled()
        .focused($focused)
        .onMoveCommand { direction in
            guard let index = values.firstIndex(of: selection) else { return }
            switch direction {
            case .left where index > 0: pick(values[index - 1])
            case .right where index < values.count - 1: pick(values[index + 1])
            default: break
            }
        }
        .task {
            guard focusOnAppear else { return }
            try? await Task.sleep(for: .milliseconds(50))
            focused = true
        }
        .accessibilityElement(children: .contain)
    }

    private func chip(_ value: Value) -> some View {
        let picked = value == selection
        return Text(title(value))
            .font(.system(size: 12, weight: .semibold))
            .lineLimit(1)
            .foregroundStyle(picked ? Ink.onInk(scheme) : Ink.primary(scheme))
            .padding(.horizontal, 9)
            .frame(height: 26)
            .background {
                if picked {
                    Capsule().fill(Ink.primary(scheme)).matchedGeometryEffect(id: "ink", in: space)
                }
            }
            .welcomeGlass(.capsule, interactive: true)
            .contentShape(.capsule)
            .scaleEffect(hovered == value && !reduceMotion ? 1.05 : 1)
            .onHover { inside in
                withAnimation(.follow) { hovered = inside ? value : (hovered == value ? nil : hovered) }
            }
            .onTapGesture { pick(value) }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(title(value))
            .accessibilityAddTraits(picked ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction { pick(value) }
    }

    private func pick(_ value: Value) {
        guard value != selection else { return }
        withAnimation(reduceMotion ? nil : .flow) { selection = value }
    }
}

/// Lays its views out in rows, starting a new row when the next would not fit.
struct Flow: Layout {
    var spacing: CGFloat = 6
    var alignment = HorizontalAlignment.center

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = rows(for: subviews, width: proposal.width ?? .infinity)
        let width = rows.map(\.width).max() ?? 0
        let height = rows.map(\.height).reduce(0, +) + spacing * CGFloat(max(rows.count - 1, 0))
        return CGSize(width: proposal.width.map { min($0, width) } ?? width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for row in rows(for: subviews, width: bounds.width) {
            var x: CGFloat
            switch alignment {
            case .leading: x = bounds.minX
            case .trailing: x = bounds.maxX - row.width
            default: x = bounds.minX + (bounds.width - row.width) / 2
            }
            for index in row.indices {
                let size = subviews[index].sizeThatFits(.unspecified)
                subviews[index].place(at: CGPoint(x: x, y: y + (row.height - size.height) / 2), proposal: .unspecified)
                x += size.width + spacing
            }
            y += row.height + spacing
        }
    }

    private struct Row {
        var indices: [Int] = []
        var width: CGFloat = 0
        var height: CGFloat = 0
    }

    private func rows(for subviews: Subviews, width: CGFloat) -> [Row] {
        var rows: [Row] = []
        var row = Row()
        for (index, subview) in subviews.enumerated() {
            let size = subview.sizeThatFits(.unspecified)
            let needed = row.indices.isEmpty ? size.width : row.width + spacing + size.width
            if needed > width, !row.indices.isEmpty {
                rows.append(row)
                row = Row()
            }
            row.width = row.indices.isEmpty ? size.width : row.width + spacing + size.width
            row.height = max(row.height, size.height)
            row.indices.append(index)
        }
        if !row.indices.isEmpty { rows.append(row) }
        return rows
    }
}

/// One of the welcome's switches, as a row that flips wherever it is clicked.
struct HabitRow: View {
    let symbol: String
    let title: String
    let detail: String
    @Binding var isOn: Bool
    var tint = Color.accentColor
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.stillFrame) private var stillFrame

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: symbol)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(tint)
                .contentTransition(.symbolEffect(.replace))
                .symbolEffect(.bounce, options: .nonRepeating, value: reduceMotion ? false : isOn)
                .frame(width: 28, height: 28)
                .background(tint.opacity(0.15), in: .rect(cornerRadius: 7))
            VStack(alignment: .leading, spacing: 1) {
                Text(title).font(.system(size: 13, weight: .semibold)).foregroundStyle(Ink.primary(scheme))
                Text(detail).font(.system(size: 12)).foregroundStyle(Ink.muted(scheme))
            }
            .lineLimit(1)
            Spacer(minLength: 8)
            Group {
                if stillFrame {
                    Toggle(title, isOn: $isOn).toggleStyle(StandInSwitchStyle())
                } else {
                    Toggle(title, isOn: $isOn).toggleStyle(.switch)
                }
            }
            .labelsHidden()
            .controlSize(.small)
        }
        .padding(.horizontal, 12)
        .frame(height: 44)
        .contentShape(.rect)
        .onTapGesture { isOn.toggle() }
        .accessibilityRepresentation { Toggle(title, isOn: $isOn) }
        .accessibilityHint(detail)
    }
}

extension View {
    /// Liquid Glass in `shape`. In a picture of the welcome, which the image renderer cannot draw glass into, a pane is
    /// drawn to stand in for it, so that the picture still shows where the glass is.
    func welcomeGlass<S: Shape>(_ shape: S, interactive: Bool = false) -> some View {
        modifier(WelcomeGlass(shape: shape, interactive: interactive))
    }

    /// Liquid Glass or a plain style for a button that stands alone, or a drawn stand-in for it in a picture of the app.
    func actionButton(_ kind: ActionButtonKind) -> some View { modifier(ActionButton(kind: kind)) }
}

private struct WelcomeGlass<S: Shape>: ViewModifier {
    let shape: S
    let interactive: Bool
    @Environment(\.stillFrame) private var stillFrame
    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        if stillFrame {
            content.background {
                // Nearly solid, because without the blur of real glass anything behind would show through.
                shape.fill(scheme == .dark ? Color(white: 0.17).opacity(0.94) : Color.white.opacity(0.82))
                    .overlay(shape.stroke(.white.opacity(scheme == .dark ? 0.2 : 0.9), lineWidth: 1))
                    .shadow(color: .black.opacity(scheme == .dark ? 0.3 : 0.08), radius: 10, y: 4)
            }
        } else {
            content.glassEffect(interactive ? .regular.interactive() : .regular, in: shape)
        }
    }
}

enum ActionButtonKind { case glass, prominent, plain, link }

private struct ActionButton: ViewModifier {
    let kind: ActionButtonKind
    @Environment(\.stillFrame) private var stillFrame

    func body(content: Content) -> some View {
        if stillFrame {
            content.buttonStyle(StandInButtonStyle(kind: kind))
        } else {
            switch kind {
            case .glass: content.buttonStyle(.glass)
            case .prominent: content.buttonStyle(.glassProminent)
            case .plain: content.buttonStyle(.borderless)
            case .link: content.buttonStyle(.link)
            }
        }
    }
}

/// What a button looks like in a picture of the app: its label where it would be, on roughly its own shape.
private struct StandInButtonStyle: ButtonStyle {
    let kind: ActionButtonKind
    @Environment(\.controlSize) private var size
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        let large = size == .large || size == .extraLarge
        let extra = size == .extraLarge
        switch kind {
        case .plain, .link:
            configuration.label
                .font(.system(size: 13, weight: kind == .link ? .medium : .regular))
                .foregroundStyle(kind == .link ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(contrast == .increased ? Ink.primary(scheme) : Ink.muted(scheme)))
        case .glass, .prominent:
            configuration.label
                .font(.system(size: large ? 15 : 13, weight: .medium))
                .foregroundStyle(kind == .prominent ? .white : Ink.primary(scheme))
                .padding(.horizontal, extra ? 18 : large ? 16 : 12)
                .frame(height: extra ? 36 : large ? 32 : 26)
                .background {
                    Capsule()
                        .fill(kind == .prominent ? AnyShapeStyle(Color.accentColor)
                              : AnyShapeStyle(.white.opacity(scheme == .dark ? 0.12 : 0.75)))
                        .shadow(color: .black.opacity(0.1), radius: 6, y: 2)
                }
                .contrastEdge(Capsule(style: .circular))
                .opacity(enabled ? 1 : 0.4)
        }
    }
}

/// A switch drawn for a picture of the welcome, where the system's own cannot be.
struct StandInSwitchStyle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Capsule()
            .fill(configuration.isOn ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.secondary.opacity(0.35)))
            .frame(width: 32, height: 18)
            .overlay(alignment: configuration.isOn ? .trailing : .leading) {
                Circle().fill(.white).padding(2).shadow(color: .black.opacity(0.2), radius: 1, y: 0.5)
            }
    }
}
