import Foundation
import Testing

@testable import Notvm

@Test(arguments: [false, true], [false, true])
func theMacIsKeptAwakeForARunningMachineWhenAsked(onlyPluggedIn: Bool, onBattery: Bool) {
    for running in [false, true] {
        for asked in [false, true] {
            let wanted = KeepAwake.isWanted(running: running, asked: asked, onlyPluggedIn: onlyPluggedIn,
                                            onBattery: onBattery)
            #expect(wanted == (running && asked && !(onlyPluggedIn && onBattery)))
        }
    }
}

@Test func theBatteryIsReadOnlyWhenTheAnswerTurnsOnIt() {
    var reads = 0
    func read() -> Bool {
        reads += 1
        return true
    }
    // Running, asked, only when plugged in.
    let settled = [(false, true, true), (true, false, true), (true, true, false), (false, false, false)]
    for (running, asked, only) in settled {
        _ = KeepAwake.isWanted(running: running, asked: asked, onlyPluggedIn: only, onBattery: read())
    }
    #expect(reads == 0)
    #expect(!KeepAwake.isWanted(running: true, asked: true, onlyPluggedIn: true, onBattery: read()))
    #expect(reads == 1)
}

@Test func resetAllSettingsPutsOnlyWhenPluggedInBack() {
    let defaults = MemoryDefaults()
    defaults.set(true, forKey: Settings.keepAwakePluggedIn)
    Settings.reset(in: defaults)
    #expect(!defaults.bool(forKey: Settings.keepAwakePluggedIn))
    #expect(defaults.object(forKey: Settings.keepAwakePluggedIn) == nil)
}
