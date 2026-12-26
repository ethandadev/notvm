import Testing

@testable import Notvm

@Test func theAnswerToMuteSaysWhetherAMachineIsMuted() {
    #expect(Control.muted(in: "muted yes") == true)
    #expect(Control.muted(in: "muted no") == false)
    #expect(Control.muted(in: "unknown request") == nil)
    #expect(Control.muted(in: "this machine has no sound card") == nil)
}
