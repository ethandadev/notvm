import Testing

@testable import Notvm

private let titles = ["Start Arch Linux", "Start Windows 11", "New Machine", "Wi-Fi", "Arch Linux"]

private func found(_ query: String) -> [String] {
    PaletteSearch.matches(query, in: titles).map { titles[$0] }
}

@Test func anEmptyQueryListsEverythingInOrder() {
    #expect(found("") == titles)
    #expect(found("   ") == titles)
}

@Test func everyWordOfAQueryMustBeThere() {
    #expect(found("start win") == ["Start Windows 11"])
    #expect(found("win start") == ["Start Windows 11"])
    #expect(found("start mac") == [])
}

@Test func whatBeginsWithTheQueryComesFirst() {
    #expect(found("arch") == ["Arch Linux", "Start Arch Linux"])
}

@Test func initialsFindATitle() {
    #expect(found("nm") == ["New Machine"])
    #expect(found("sal") == ["Start Arch Linux"])
}

@Test func caseAndPunctuationDoNotMatter() {
    #expect(found("WIFI") == ["Wi-Fi"])
}

@Test func theResultCountIsInflectedNotShownAsMarkdown() {
    #expect(String(PaletteSearch.resultCount(1).characters) == "1 result")
    #expect(String(PaletteSearch.resultCount(3).characters) == "3 results")
}
