import Foundation

extension Machine {
    /// How what is pasted and typed reaches a machine that does not have a US keyboard.
    struct Keyboard: Codable, Equatable {
        /// The layout chosen inside the machine, by the name `--guest-layout` takes. Nil is US.
        var layout: String?
        /// Send what a key types on the Mac rather than the key's place (`--keys-by-character`).
        var byCharacter: Bool?

        /// The layouts `notvm` knows, for a machine running `system`.
        static func layouts(for system: System) -> [(id: String, name: String)] {
            let windows = system == .windows
            return [
                ("us", String(localized: "US")), ("gb", String(localized: "British")), ("de", String(localized: "German")),
                (windows ? "fr-windows" : "fr", String(localized: "French")),
                (windows ? "es-windows" : "es", String(localized: "Spanish")), ("jp", String(localized: "Japanese")),
            ]
        }
    }

    /// The game controller a machine is given: none, the ordinary (HID) one, or an XInput one.
    enum GamePad: CaseIterable { case none, ordinary, xinput }

    var gamePad: GamePad {
        get { gamepad != true ? .none : xinputGamepad == true ? .xinput : .ordinary }
        set { (gamepad, xinputGamepad) = (newValue == .none ? nil : true, newValue == .xinput ? true : nil) }
    }

    /// A touchpad is a USB device that says it is virtual, so `notvm` starts neither of these with one.
    var canHaveTouchpad: Bool { hasUSB && !hidden }
    /// Whether the machine can have a USB gamepad: a hidden one cannot, as the gamepad says it is virtual.
    var canHaveGamepad: Bool { hasUSB && !hidden }
    /// Only Linux, and whatever else has its driver, can use the reader notvm makes; Windows cannot.
    var canHaveFingerprintReader: Bool { hasUSB && system != .windows }

    /// What `notvm` is told about the keyboard, the game controller and the fingerprint reader.
    var inputOptions: [String] {
        var options: [String] = []
        if let layout = keyboard?.layout, layout != "us" { options += ["--guest-layout", layout] }
        if keyboard?.byCharacter == true { options.append("--keys-by-character") }
        if gamepad == true, canHaveGamepad {
            options += xinputGamepad == true ? ["--gamepad-kind", "xinput"] : ["--gamepad"]
        }
        if fingerprint == true, canHaveFingerprintReader { options.append("--fingerprint") }
        return options
    }
}
