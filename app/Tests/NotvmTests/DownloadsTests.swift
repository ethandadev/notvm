import Foundation
import Network
import Testing
import os

@testable import Notvm

@Test func aDownloadSaysHowFarItHasGot() async throws {
    let body = Data(repeating: 7, count: 4 << 20)
    let listener = try NWListener(using: .tcp, on: .any)
    listener.newConnectionHandler = { connection in
        connection.start(queue: .global())
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { _, _, _, _ in
            let head = "HTTP/1.1 200 OK\r\nContent-Length: \(body.count)\r\nConnection: close\r\n\r\n"
            connection.send(content: Data(head.utf8) + body, isComplete: true, completion: .contentProcessed { _ in
                connection.cancel()
            })
        }
    }
    let port = await withCheckedContinuation { continuation in
        listener.stateUpdateHandler = { state in
            if case .ready = state { continuation.resume(returning: listener.port!.rawValue) }
        }
        listener.start(queue: .global())
    }
    defer { listener.cancel() }

    let told = OSAllocatedUnfairLock(initialState: [Double]())
    let file = try await Downloads.download(URL(string: "http://127.0.0.1:\(port)/image")!) { done in
        told.withLock { $0.append(done) }
    }
    defer { try? FileManager.default.removeItem(at: file) }

    #expect(try Data(contentsOf: file) == body)
    let steps = told.withLock { $0 }
    #expect(steps.last == 1)
    #expect(steps == steps.sorted())
}
