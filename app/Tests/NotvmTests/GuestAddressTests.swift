import Testing

@testable import Notvm

struct GuestAddressTests {
    @Test func theAnswerOfAMachineIsRead() throws {
        let nat = try #require(GuestAddress("address 10.0.2.15 nat joined=12"))
        #expect(nat.address == "10.0.2.15")
        #expect(nat.reach == .nat)
        #expect(nat.joinedWords == "Joined the network after 12 s")
        let resumed = try #require(GuestAddress("address 192.168.1.40 bridged"))
        #expect(resumed.reach == .bridged)
        #expect(resumed.joinedWords == nil)
        #expect(GuestAddress("address 192.168.50.2 machines")?.reach == .machines)
    }

    @Test func anythingElseIsNoAddress() {
        for answer in ["", "ok", "unknown request", "address none", "this machine has no network",
                       "address 10.0.2.15", "address example nat", "address 10.0.2.15 far",
                       "address 10.0.2.15 nat joined=", "address 10.0.2.15 nat joined=-1",
                       "address 10.0.2.15 nat more"] {
            #expect(GuestAddress(answer) == nil, "\(answer)")
        }
    }

    @Test func eachPlaceHasASentenceOfItsOwnAndNoneSaysReady() throws {
        let uses = try ["nat", "bridged", "machines"].map { try #require(GuestAddress("address 10.0.0.1 \($0)")).use }
        #expect(Set(uses).count == 3)
        #expect(!uses.contains { $0.localizedCaseInsensitiveContains("ready") })
    }
}
