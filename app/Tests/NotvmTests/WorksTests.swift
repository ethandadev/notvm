import Foundation
import Testing

@testable import Notvm

/// What says it works, works.

@Test func typingIntoAMachineThatHasDiedIsAnErrorAndNoSignal() throws {
    let input = Library.machineInput()
    #expect(fcntl(input.fileHandleForWriting.fileDescriptor, F_GETNOSIGPIPE) == 1)
    try input.fileHandleForReading.close()
    // Without the flag this write raises SIGPIPE, which ends the whole test run.
    #expect(throws: (any Error).self) { try input.fileHandleForWriting.write(contentsOf: Data("root\r".utf8)) }
}
