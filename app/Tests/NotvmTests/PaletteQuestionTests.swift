import Foundation
import SwiftUI
import Testing

@testable import Notvm

@Test(arguments: [
    "are you a vm", "Are You A VM?", "is this a vm", "is it a vm?", "am i a vm", "are you a virtual machine",
    "are you real", "is this real?!", "  are   you a V.M.  ", "àre yóu reál", "r u a vm", "are you actually a vm",
    "is this a real computer", "are you real or not", "am I in a virtual machine",
])
func theQuestionIsTold(_ words: String) {
    #expect(PaletteQuestion.asks(words))
}

@Test(arguments: [
    "", "vm", "real", "virtual machine", "are you", "are you a", "a vm", "new vm", "are you ready", "is this a video",
    "open are you a vm", "are you a vm settings", "start Are You A VM 2", "areyouavm", "are you really",
])
func nearMissesAreSearchesLikeAnyOther(_ words: String) {
    #expect(!PaletteQuestion.asks(words))
}
