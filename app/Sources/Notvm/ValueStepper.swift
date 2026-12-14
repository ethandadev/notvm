import SwiftUI

/// A row of a form that steps through a number: what it is on the left, the value on the right beside the arrows.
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
                Stepper(title, value: $value, in: range, step: step)
                    .labelsHidden()
                    .accessibilityValue(shown)
            }
        }
    }
}
