import Testing
@testable import Notvm

@Test func theAnswerToUnpluggedSaysWhatAMachineIsTold() {
    #expect(Control.unplugged(in: "unplugged yes") == true)
    #expect(Control.unplugged(in: "unplugged no") == false)
    // A machine with no battery, and one started by an earlier notvm.
    #expect(Control.unplugged(in: "this machine has no battery") == nil)
    #expect(Control.unplugged(in: "unknown request") == nil)
}
