import Foundation

// Every sound, placed on the same times the picture reads (At), and the marks the score is built
// on. `NotvmFilm --cues cues.json` writes it; audio/make_sound.py plays it.

struct Cue: Codable {
  var t: Double
  var kind: String
  var dur: Double = 0
  var pan: Double = 0
  var pitch: Double = 0
  var gain: Double = 1
}

struct CueSheet: Codable {
  var length: Double
  var cues: [Cue]
  var marks: [String: Double]
  var keys: [Double]
  var names: [Double]
  var silences: [[Double]]
}

enum Cues {
  static func all() -> [Cue] {
    var out: [Cue] = []
    func add(_ t: Double, _ kind: String, dur: Double = 0, pan: Double = 0, pitch: Double = 0, gain: Double = 1) {
      out.append(Cue(t: t, kind: kind, dur: dur, pan: pan, pitch: pitch, gain: gain))
    }
    /// One click per character, at the moment the picture shows it.
    func typing(_ text: String, from: Double, to: Double, gain: Double) {
      let chars = Array(text)
      for (i, ch) in chars.enumerated() {
        let t = from + Double(i + 1) / Double(chars.count) * (to - from)
        add(t, ch == " " ? "space" : "key", pitch: Double((i * 7) % 5) - 2, gain: gain)
      }
    }

    // this is not a laptop
    add(At.this, "boom", pitch: 0)
    add(At.isWord, "boom", pitch: 3)
    add(At.not, "boom", pitch: 7)
    add(At.strike, "slash", pan: 0.2)
    add(At.aLaptop, "hit", gain: 0.9)
    add(At.shrink - 0.04, "rise", dur: 0.6, gain: 0.55)
    add(At.open, "lid", dur: 0.55, gain: 0.7)
    add(At.wake, "wake", gain: 0.8)
    add(At.lights, "down", dur: 0.55, gain: 0.55)

    // it just thinks it is
    add(At.drop, "impact")
    add(At.drop + 0.5, "shimmer", dur: 1.0, gain: 0.45)
    add(At.linux, "hit", gain: 0.55)
    add(At.windows - 0.05, "wipe", dur: 0.34, gain: 0.9)
    add(At.windows, "hit", gain: 0.55)
    add(At.silicon, "hit", gain: 0.65)
    add(At.silicon, "shimmer", dur: 0.7, gain: 0.3)

    // inside, it's a ...
    add(At.inside, "pop", gain: 0.6)
    for (i, t) in At.names.enumerated() {
      add(t, "flick", pitch: [0, 3, 5, 7, 10][i], gain: i == 0 ? 0.6 : 0.95)
    }
    add(At.custom, "pop", pitch: 7, gain: 0.8)
    typing("whatever you type.", from: At.typeFrom, to: At.typeTo, gain: 0.55)

    // systemd-detect-virt
    typing(Detect.command, from: At.command + 0.02, to: At.typed, gain: 0.8)
    add(At.enter, "enter")
    add(At.none - 0.5, "reverse", dur: 0.375, gain: 0.8)
    add(At.none, "impact", gain: 1.1)
    add(At.none, "slam")
    add(At.noneNote, "tick", pitch: 5, gain: 0.8)
    add(At.noneSweep, "shimmer", dur: 0.8, gain: 0.45)

    // close it
    add(At.close, "hit", gain: 0.5)
    add(At.shut, "down", dur: 0.26, gain: 0.7)
    add(At.slam, "shut")
    add(At.slam + 0.82, "breath", dur: 0.6, gain: 0.7)
    add(At.resume, "impact", gain: 0.9)
    add(At.resume, "chirp", dur: At.counted - At.resume, gain: 0.8)
    add(At.counted, "bell", pitch: 12, gain: 0.8)
    add(At.still, "pop", pitch: 3, gain: 0.6)

    // try that with a real laptop
    add(At.tryThat, "hit", gain: 0.7)
    add(At.realLaptop, "hit", gain: 0.85)
    add(At.snapshot, "shutter")
    add(At.peel, "swish", dur: 0.3, pan: 0.6, gain: 0.7)
    add(At.goBack, "glitch", dur: 0.3, gain: 0.8)
    add(At.goBack + 0.08, "alert", gain: 0.9)
    add(At.restore, "rewind", dur: 0.25, gain: 0.8)
    add(At.restore + 0.24, "clack", pitch: 2, gain: 0.9)
    add(At.clone, "swish", dur: 0.25, gain: 0.6)
    add(At.clone3, "clone", pitch: 0, gain: 0.9)
    add(At.clone9, "clone", pitch: 7, gain: 0.9)

    // immersive
    for (i, t) in At.keys.enumerated() { add(t, "keycap", pan: Double(i - 1) * 0.5, pitch: [0, 3, 7][i]) }
    add(At.press, "press")
    add(At.immersive, "impact", gain: 1.0)
    add(At.zoomFrom - 0.02, "zoom", dur: At.full - At.zoomFrom, gain: 0.95)
    add(At.full, "land", gain: 0.9)
    add(At.cmdTab, "pop", pitch: 10, gain: 0.8)

    // speed
    for (i, t) in [At.reads, At.disk, At.boot, At.writes].enumerated() {
      add(t, "hit", gain: 0.7)
      add(t, "count", dur: 0.42, pitch: Double(i), gain: 0.75)
      add(t + 0.02, "swish", dur: 0.35, pan: -0.5, gain: 0.35)
    }
    add(At.slower, "slam", gain: 1.0)
    add(At.slower, "boom", pitch: -2)
    add(At.purpose, "hit", gain: 0.9)
    add(At.purpose, "shimmer", dur: 0.5, gain: 0.25)
    for i in 0..<7 { add(At.safe + 0.07 * Double(i) + (i >= 4 ? 0.02 : 0), "softtick", pitch: Double(i), gain: 0.55) }
    add(At.safe + 0.45, "tick", pitch: 0, gain: 0.6)

    // made
    add(At.scratch, "draw", dur: 0.55, gain: 0.8)
    add(At.scratch + 0.5, "bell", pitch: 7, gain: 0.6)
    add(At.rust, "hit", gain: 0.8)
    add(At.free, "hit", gain: 0.85)
    add(At.openSource, "hit", gain: 0.8)
    add(At.doors, "doors", dur: At.bento - At.doors, gain: 0.9)

    // everything
    for (i, tile) in Bento.tiles.enumerated() {
      let pan = Double((tile.rect.midX - 960) / 960) * 0.8
      add(At.bento + Double(i) * At.tileStep, "tile", pan: pan, pitch: Double(i), gain: 0.8)
    }
    add(At.bentoSweep, "shimmer", dur: 0.95, gain: 0.6)
    add(At.collapse, "suck", dur: At.end - At.collapse - 0.12, gain: 0.9)

    // end
    add(At.end, "logo")
    for i in 0..<5 { add(At.wordmark + 0.045 * Double(i), "softtick", pitch: Double(i * 2), gain: 0.55) }
    add(At.brew, "pop", pitch: 3, gain: 0.6)
    typing(EndCard.brew, from: At.brewFrom, to: At.brewTo, gain: 0.45)
    add(At.url, "bell", pitch: 12, gain: 0.55)

    return out.sorted { $0.t < $1.t }
  }

  static func sheet() -> CueSheet {
    CueSheet(
      length: Film.length,
      cues: all(),
      marks: [
        "aLaptop": At.aLaptop, "drop": At.drop, "inside": At.inside, "custom": At.custom, "command": At.command,
        "none": At.none, "close": At.close, "slam": At.slam, "resume": At.resume, "tryThat": At.tryThat,
        "snapshot": At.snapshot, "goBack": At.goBack, "restore": At.restore, "clone": At.clone,
        "keys": At.keys[0], "immersive": At.immersive, "full": At.full, "reads": At.reads, "writes": At.writes,
        "slower": At.slower, "purpose": At.purpose, "safe": At.safe, "scratch": At.scratch, "rust": At.rust,
        "doors": At.doors, "bento": At.bento, "collapse": At.collapse, "end": At.end, "url": At.url,
      ],
      keys: At.keys,
      names: At.names,
      // nothing at all just before the big hits
      silences: [[At.drop - 0.125, At.drop], [At.none - 0.125, At.none], [At.resume - 0.2, At.resume],
                 [At.immersive - 0.125, At.immersive], [At.slower - 0.125, At.slower], [At.end - 0.125, At.end]])
  }

  static func write(_ path: String) throws {
    let enc = JSONEncoder()
    enc.outputFormatting = [.prettyPrinted, .sortedKeys]
    try enc.encode(sheet()).write(to: URL(fileURLWithPath: path))
  }
}
