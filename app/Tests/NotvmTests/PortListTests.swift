import Testing

@testable import Notvm

@Test func aTypedPortIsCheckedBeforeItIsAdded() {
    func problem(_ host: String, _ guest: String, forward: String = "2222:22", live: [PortList.Pair]? = nil) -> String? {
        PortList.problem(host: host, guest: guest, forward: forward, live: live)
    }
    #expect(problem("8080", "80") == nil)
    #expect(problem(" 1 ", "65535") == nil)
    for (host, guest) in [("0", "80"), ("65536", "80"), ("80", "0"), ("", "80"), ("80", "x"), ("-1", "22")] {
        #expect(problem(host, guest) == "Ports are numbers from 1 to 65535.", "\(host):\(guest)")
    }
    #expect(problem("2222", "80") == "Port 2222 of this Mac is already forwarded.")
    #expect(problem("2222", "22") != nil)
    // Taken away while the machine runs: the Mac's port is taken until it starts again, save for the same forwarding.
    let open = [PortList.Pair(host: 9000, guest: 90)]
    #expect(problem("9000", "91", live: open) == "Port 9000 of this Mac is still open until the next start.")
    #expect(problem("9000", "90", live: open) == nil)
}

@Test func portsAreAddedAndTakenAwayAndTheRestStays() {
    let pair = PortList.Pair(host: 8080, guest: 80)
    #expect(PortList.adding(pair, to: "") == "8080:80")
    #expect(PortList.adding(pair, to: "2222:22, ") == "2222:22, 8080:80")
    #expect(PortList.removing(pair, from: "2222:22, 8080:80 nonsense") == "2222:22, nonsense")
    #expect(PortList.removing(pair, from: "8080:80") == "")

    let rows = PortList.rows(forward: "2222:22, 8080:80",
                             live: [.init(host: 2222, guest: 22), .init(host: 5000, guest: 5000)])
    #expect(rows.map(\.id) == ["2222:22", "8080:80", "5000:5000"])
    #expect(rows.map(\.kept) == [true, true, false])
    #expect(rows.map(\.open) == [true, false, true])
    #expect(PortList.rows(forward: "2222:22", live: nil).map(\.open) == [false])
}

@Test func onlyTheUsualWebPortsAreOfferedToTheBrowser() {
    func address(_ guest: Int) -> String? { PortList.web(.init(host: 9999, guest: guest))?.absoluteString }
    for guest in [80, 3000, 5000, 8000, 8080, 8888] { #expect(address(guest) == "http://127.0.0.1:9999") }
    for guest in [443, 8443] { #expect(address(guest) == "https://127.0.0.1:9999") }
    for guest in [22, 25, 3306, 5432, 5900, 81] { #expect(address(guest) == nil) }
}
