import SwiftUI

/// A row of a form that steps through a number: what it is on the left, the value on the right beside its two buttons.
/// A Stepper's own label puts the value next to the name, far from the arrows that change it.
struct ValueStepper<Value: Strideable>: View {
    let title: LocalizedStringKey
    /// The value as it is read, such as "4 of 10".
    let shown: String
    @Binding var value: Value
    let range: ClosedRange<Value>
    var step: Value.Stride = 1

    var body: some View {
        LabeledContent(title) {
            HStack(spacing: 8) {
                // VoiceOver reads it as the stepper's value.
                Text(shown).foregroundStyle(.secondary).monospacedDigit().accessibilityHidden(true)
                RoundStep(title: title, shown: shown, value: $value, range: range, step: step)
            }
        }
    }

    /// Where `value` goes by `step`: no further than the ends of `range`, and into it from outside.
    nonisolated static func stepped(_ value: Value, by step: Value.Stride, in range: ClosedRange<Value>) -> Value {
        min(max(value.advanced(by: step), range.lowerBound), range.upperBound)
    }
}

/// Minus and plus in one capsule. The system's Stepper has no shape to choose.
private struct RoundStep<Value: Strideable>: View {
    let title: LocalizedStringKey
    let shown: String
    @Binding var value: Value
    let range: ClosedRange<Value>
    let step: Value.Stride
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        HStack(spacing: 0) {
            side("minus", by: -step, atEnd: value <= range.lowerBound)
            Color(nsColor: .separatorColor).frame(width: 1, height: 12)
            side("plus", by: step, atEnd: value >= range.upperBound)
        }
        // Fainter under Increase Contrast, where the full fill comes out too dark and the edge tells it apart.
        .background(.quaternary.opacity(contrast == .increased ? 0.4 : 0.8))
        .clipShape(Capsule(style: .circular))
        .contrastEdge(Capsule(style: .circular))
        .contentShape(.focusEffect, Capsule(style: .circular))
        // As a stepper is: the keyboard comes here only with Keyboard navigation on, and never by a click, after
        // which the arrows would change the value while meaning to scroll the page.
        .focusable(interactions: .activate)
        .onMoveCommand { direction in
            guard enabled else { return }
            switch direction {
            case .up, .right: move(by: step)
            case .down, .left: move(by: -step)
            @unknown default: break
            }
        }
        // One control that VoiceOver can adjust, as a stepper is.
        .accessibilityRepresentation {
            Stepper(title, value: $value, in: range, step: step).accessibilityValue(shown)
        }
    }

    private func side(_ symbol: String, by step: Value.Stride, atEnd: Bool) -> some View {
        Button { move(by: step) } label: {
            Image(systemName: symbol)
                .font(.system(size: 11, weight: .semibold))
                .opacity(atEnd || !enabled ? 0.35 : 1)
                .frame(width: 32, height: 24)
                .contentShape(.rect)
        }
        .buttonStyle(StepSide())
        .buttonRepeatBehavior(.enabled)
        .disabled(atEnd)
    }

    private func move(by step: Value.Stride) {
        value = ValueStepper<Value>.stepped(value, by: step, in: range)
    }
}

/// Lights the half that is pressed. The capsule round both halves clips it.
private struct StepSide: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.background(Color.primary.opacity(configuration.isPressed ? 0.08 : 0))
    }
}
