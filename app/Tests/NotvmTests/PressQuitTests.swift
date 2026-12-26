import AppKit
import ObjectiveC
import Testing

@testable import Notvm

/// Stands in for the loop a modal question runs, which would put it on the screen: the button that says `answer` is
/// pressed, and what AppKit then ends the loop with is what `runModal` answers.
@MainActor
private enum Question {
    static var answer = ""
    static var ended: NSApplication.ModalResponse?

    /// Run `body`, answering each question it asks. All on the main actor without a pause, so no other test sees it.
    static func answered<T>(with button: String, _ body: () -> T) -> T {
        answer = button
        let run: @convention(block) (NSAlert) -> Int = { alert in
            MainActor.assumeIsolated {
                alert.layout()
                ended = nil
                guard let button = alert.buttons.first(where: { $0.title == answer }) else {
                    Issue.record("no button \(answer) in “\(alert.messageText)”")
                    return NSApplication.ModalResponse.cancel.rawValue
                }
                button.performClick(nil)
                #expect(ended != nil, "\(answer) did not end the question")
                return (ended ?? .cancel).rawValue
            }
        }
        let stop: @convention(block) (NSApplication, Int) -> Void = { _, code in
            MainActor.assumeIsolated { ended = .init(rawValue: code) }
        }
        let undo = [replace(NSAlert.self, "runModal", with: run),
                    replace(NSApplication.self, "stopModalWithCode:", with: stop)]
        defer { undo.forEach { $0() } }
        return body()
    }

    /// Put `block` in place of a method, and give what puts the method back.
    static func replace(_ type: AnyClass, _ name: String, with block: Any) -> () -> Void {
        let method = class_getInstanceMethod(type, NSSelectorFromString(name))!
        let old = method_setImplementation(method, imp_implementationWithBlock(block))
        return { method_setImplementation(method, old) }
    }
}

extension PressTests {
    @Test func theQuestionBeforeQuittingDoesWhatItsButtonsSay() async throws {
        // What would let the app go, or keep it, once a question has been answered "later".
        var replies: [Bool] = []
        let reply: @convention(block) (NSApplication, Bool) -> Void = { _, yes in
            MainActor.assumeIsolated { replies.append(yes) }
        }
        let undo = Question.replace(NSApplication.self, "replyToApplicationShouldTerminate:", with: reply)
        defer { undo() }

        for button in ["Cancel", "Leave Running", "Shut Down and Quit"] {
            let keep = try Keep("press-quit")
            keep.library.stillLife = true
            let machine = try keep.add(Machine(name: "Debian", system: .linux,
                                               disk: try keep.file("a.img", in: keep.disks).path))
            keep.library.pose(machine.id, .init(running: true, pid: .max))
            var pressed: [UUID] = []
            keep.library.powerButton = { library, id in
                pressed.append(id)
                // It turns off, as two looks at the machines then find.
                Task {
                    library.apply([:])
                    library.apply([:])
                }
            }
            let delegate = AppDelegate()
            delegate.library = keep.library
            replies = []
            let result = Question.answered(with: button) { delegate.applicationShouldTerminate(NSApplication.shared) }
            switch button {
            case "Cancel":
                #expect(result == .terminateCancel && pressed.isEmpty)
            case "Leave Running":
                #expect(result == .terminateNow && pressed.isEmpty)
            default:
                #expect(result == .terminateLater)
                try await until("the app to be let go") { !replies.isEmpty }
                #expect(replies == [true] && pressed == [machine.id])
            }
        }
    }
}
