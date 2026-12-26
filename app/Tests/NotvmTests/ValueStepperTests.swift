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

@Test func theDiskSizesDrivesAreSoldInCanAllBeReached() {
    func step(_ from: Int, _ by: Int) -> Int {
        ValueStepper<DiskChoice>.stepped(DiskChoice(gigabytes: from), by: by, in: DiskChoice.all).gigabytes
    }
    #expect(step(500, 1) == 1000)
    #expect(step(500, -1) == 250)
    #expect(step(1000, 1) == 1000)
    #expect(step(16, -1) == 16)
    // What fits on a small drive, or was chosen in an earlier version.
    #expect(step(48, 1) == 64)
    #expect(step(48, -1) == 32)
    #expect(step(1024, -1) == 1000)
}
