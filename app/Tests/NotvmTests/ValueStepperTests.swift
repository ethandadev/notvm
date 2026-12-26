import Testing

@testable import Notvm

@Test func aStepStopsAtTheEndsOfItsRange() {
    var value = 2
    for _ in 1...3 { value = ValueStepper<Int>.stepped(value, by: 2, in: 2...8) }
    #expect(value == 8)
    #expect(ValueStepper<Int>.stepped(8, by: 2, in: 2...8) == 8)
    #expect(ValueStepper<Int>.stepped(2, by: -2, in: 2...8) == 2)
}

@Test func aValueOffTheStepsIsNotTakenPastAnEnd() {
    #expect(ValueStepper<Int>.stepped(7, by: 2, in: 2...8) == 8)
    #expect(ValueStepper<Int>.stepped(3, by: -2, in: 2...8) == 2)
    #expect(ValueStepper<Int>.stepped(100, by: -2, in: 2...8) == 8)
}
