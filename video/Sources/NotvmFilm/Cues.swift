import Foundation

// One cue list for picture and sound. Every sound effect in the score is placed from the same
// constants the chapters animate with, so `NotvmFilm --cues cues.json` hands the sound generator
// the exact frame times of every slam, clack, flip, keystroke and hit.

struct Cue: Encodable {
  let t: Double
  let kind: String
  var dur: Double = 0
  var pan: Double = 0       // -1 left ... 1 right
  var pitch: Double = 0     // semitones, relative
  var gain: Double = 1
}

enum Cues {
  static func all() -> [Cue] {
    var c: [Cue] = []
    func add(_ t: Double, _ k: String, dur: Double = 0, pan: Double = 0, pitch: Double = 0, gain: Double = 1) {
      c.append(Cue(t: t, kind: k, dur: dur, pan: pan, pitch: pitch, gain: gain))
    }
    // 00 IGNITION
    add(0.0, "whoosh_down", dur: 0.12, gain: 0.8)
    add(0.12, "thock", pitch: -5, gain: 1.0)
    add(0.12, "tone", dur: 0.38, pitch: 0)          // the 3
    add(0.4, "whoosh", dur: 0.2, pan: 0.3, gain: 0.6)
    add(0.5, "tone", dur: 0.45, pitch: 3)           // the 2
    add(0.86, "whoosh", dur: 0.3, pan: -0.3, gain: 0.7)
    add(1.0, "tone", dur: 0.45, pitch: 7)           // the 1
    add(1.5, "thock", pitch: -2)
    add(1.62, "whoosh", dur: 0.2, pan: 0.8, gain: 0.7)
    add(1.82, "clack", pitch: 2)
    add(1.92, "whoosh", dur: 0.12, pan: 0.2, gain: 0.6)
    add(2.0, "impact", gain: 0.8)
    add(2.5, "scrape", dur: 0.36, gain: 0.5)
    add(2.86, "swell", dur: 0.3, gain: 0.6)
    for i in 0..<5 { add(3.02 + 0.04 * Double(i), "pop", pitch: Double(i * 2), gain: 0.7) }
    add(3.5, "riser", dur: 0.5, gain: 0.9)
    // 01 DISGUISE
    add(4.0, "impact", gain: 1.0)
    add(4.45, "whoosh", dur: 0.15, pan: -0.4, gain: 0.8)
    add(Dis.splitAt, "rip", dur: 0.44, gain: 0.8)
    add(4.8, "whoosh", dur: 0.3, pan: 0.6, gain: 0.6)
    add(5.0, "ratchet", dur: 0.5, pan: -0.15, gain: 0.5)
    add(5.5, "clack", pitch: 0)
    add(5.5, "zip", dur: 0.16, gain: 0.4)
    add(5.6, "ratchet", dur: 0.4, pan: 0.0, gain: 0.5)
    add(6.0, "clack", pitch: 3)
    add(6.0, "shuffle", dur: 0.5, gain: 0.35)
    for i in 0..<8 { add(6.5 - Double(7 - i) / 24, "tick", pitch: Double(i), gain: 0.5) }
    add(6.5, "pop", pitch: 12, gain: 0.9)
    for (i, f) in Dis.flips.enumerated() { add(f - 0.11, "flap", dur: 0.22, pan: i % 2 == 0 ? 0.4 : -0.4, gain: 0.7) }
    add(8.12, "zip_down", dur: 0.18, gain: 0.6)
    let cmd = Array(Dis.command)
    for i in 2..<cmd.count where cmd[i] != " " { add(Dis.typeAt + Double(i - 2) / Dis.cps, "key", pitch: Double(i % 5), gain: 0.55) }
    add(Dis.returnAt, "enter", gain: 0.9)
    add(Dis.returnAt + 0.05, "suck", dur: 0.45, gain: 0.8)
    add(Dis.eruptAt, "impact", gain: 1.0)
    add(10.0, "glass", pitch: 0, gain: 0.7)
    add(10.0, "whirr", dur: 1.0, gain: 0.5)
    add(10.5, "fall", dur: 0.5, pan: -0.5, gain: 0.5)
    add(10.55, "fall", dur: 0.45, pan: 0.5, gain: 0.5)
    add(10.7, "riser", dur: 0.3, gain: 0.7)
    // 02 TWO WORLDS
    add(11.0, "split", dur: 0.42, gain: 0.9)
    add(TW.swapAt, "whoosh", dur: TW.swapDur, pan: -0.6, gain: 0.5)
    add(TW.swapAt, "whoosh", dur: TW.swapDur, pan: 0.6, gain: 0.5)
    add(TW.swapAt + TW.swapDur, "thock", pitch: 2, gain: 0.7)
    add(11.9, "whoosh", dur: 0.1, gain: 0.5)
    add(12.0, "impact", gain: 0.6)
    add(TW.morphAt, "shimmer", dur: 0.5, gain: 0.5)
    add(TW.flyAt, "whoosh", dur: TW.flyDur, pan: 0.3, gain: 0.9)
    add(13.45, "whoosh", dur: 0.36, pan: -0.5, gain: 0.45)
    add(13.81, "plop", gain: 0.8)
    add(13.98, "whoosh", dur: 0.24, pan: -0.6, gain: 0.4)
    add(14.2, "trickle", dur: 0.32, gain: 0.5)
    add(14.5, "keycap", gain: 1.0)
    add(14.75, "keycap", pitch: 3, gain: 1.0)
    add(15.0, "key", pitch: 7, gain: 0.8)
    add(15.25, "key", pitch: 9, gain: 0.8)
    add(15.5, "whoosh", dur: 0.22, gain: 0.4)
    add(TW.pullAt, "pullback", dur: 1.0, gain: 0.9)
    // 03 SUSPEND
    add(Sus.slam - 0.12, "whoosh_down", dur: 0.12, gain: 0.7)
    add(Sus.slam, "slam", gain: 1.0)
    add(Sus.stand, "whoosh", dur: 0.25, gain: 0.6)
    add(Sus.slow, "tape_stop", dur: 0.25, gain: 0.7)
    add(Sus.hit, "impact", gain: 1.0)
    add(Sus.hit, "chirp", dur: 0.4, gain: 0.6)
    add(Sus.hit + eighth / 2, "pop", pitch: 7, gain: 0.7)
    add(Sus.reform, "glass", pitch: 7, gain: 0.8)
    add(Sus.reform, "whoosh", dur: 0.3, gain: 0.6)
    for d in Sus.drum {
      if d.1 { add(d.0, "swish", dur: 0.1, gain: 0.6) } else { add(d.0, "slam", gain: 0.75) }
    }
    add(Sus.sink, "whoosh_down", dur: 0.4, gain: 0.6)
    add(Sus.stretch, "zip", dur: 0.4, gain: 0.6)
    add(Sus.ticks, "ticks", dur: 0.35, gain: 0.4)
    // 04 SNAPSHOT
    for k in Snap.keys { add(k, "shutter", gain: 0.9) }
    add(Snap.fail, "glitch", dur: 0.25, gain: 0.8)
    add(Snap.fail + 0.25, "shatter", gain: 0.9)
    add(Snap.rewind, "rewind", dur: Snap.rewindDur, gain: 0.9)
    add(Snap.restore - 0.25, "suck", dur: 0.25, gain: 0.6)
    add(Snap.restore, "glass", pitch: 5, gain: 0.7)
    add(Snap.fold, "clack", pitch: 5, gain: 0.7)
    for (i, s) in Snap.stages.enumerated() { add(s.0, "clone", dur: 0.3, pan: 0.4, pitch: Double(i * 2), gain: 0.7) }
    for i in 0..<14 { add(Snap.fall + 0.1 + 0.022 * Double(i), "tick", pitch: Double(-6 + (i * 5) % 9), gain: 0.45) }
    add(28.375, "swell", dur: 0.12, gain: 0.5)
    // 05 SPEED
    add(28.5, "impact", gain: 1.0)
    add(Spd.race, "riser", dur: 0.4, gain: 0.6)
    add(Spd.race, "ratchet", dur: 0.5, gain: 0.4)
    add(Spd.lock, "clack", pitch: 4, gain: 0.9)
    add(Spd.lanes, "whoosh", dur: 0.22, gain: 0.7)
    add(Spd.lanes + 0.08, "jet", dur: 0.5, gain: 0.8)
    add(Spd.five, "impact", gain: 0.9)
    add(Spd.spin, "whirr", dur: 0.4, gain: 0.5)
    add(Spd.shatter, "shatter", gain: 0.8)
    add(Spd.chip, "clack", pitch: 7, gain: 0.8)
    for (i, h) in Spd.hops.enumerated() { add(h, "blip", pitch: Double([0, 3, 5, 7, 10, 12][i]), gain: 0.6) }
    add(Spd.tilt, "whoosh", dur: 0.4, gain: 0.5)
    add(Spd.slide, "whoosh", dur: 0.5, pan: 0.5, gain: 0.6)
    // 06 DASHBOARD
    for card in Dash.cards where card.arrive >= 34.5 { add(card.arrive, "card", pan: Double((card.rect.midX - 960) / 960), gain: 0.7) }
    add(36.0, "toggle", gain: 0.9)
    add(36.5, "pop", pitch: 9, gain: 0.6)
    for i in 0..<7 { add(Dash.flipAt + 0.05 * Double(i), "flap", dur: 0.15, pan: -0.8 + 0.27 * Double(i), gain: 0.45) }
    add(Dash.collapse, "suck", dur: 0.5, gain: 0.9)
    add(Dash.swirl, "whirr", dur: 0.5, gain: 0.5)
    add(Dash.strike - 0.09, "whoosh", dur: 0.09, pan: 0.5, gain: 0.8)
    add(Dash.strike, "logo", gain: 1.0)
    // 07 NOTVM
    add(Fin.rise, "whoosh", dur: 0.3, gain: 0.5)
    for i in 0..<5 { add(Fin.rise + 0.04 * Double(i), "pop", pitch: Double(i * 2), gain: 0.55) }
    add(Fin.bar, "zip", dur: 0.3, gain: 0.5)
    let line = Array(Fin.install)
    for i in 0..<line.count where line[i] != " " { add(Fin.typeAt + Double(i) / Fin.cps, "key", pitch: Double(i % 5), gain: 0.45) }
    add(Fin.enter, "enter", gain: 0.9)
    add(Fin.enter, "glass", pitch: 12, gain: 0.6)
    add(Fin.url, "swish", dur: 0.3, gain: 0.4)
    add(Fin.flick, "glass", pitch: 19, gain: 0.5)
    return c.sorted { $0.t < $1.t }
  }

  static func write(_ path: String) throws {
    let enc = JSONEncoder()
    enc.outputFormatting = [.prettyPrinted, .sortedKeys]
    let doc: [String: AnyEncodable] = [
      "bpm": AnyEncodable(bpm), "length": AnyEncodable(filmLength), "cues": AnyEncodable(all()),
      "silence": AnyEncodable([Sus.slow, Sus.hit]),
    ]
    try enc.encode(doc).write(to: URL(fileURLWithPath: path))
  }
}

struct AnyEncodable: Encodable {
  let value: Encodable
  init(_ v: Encodable) { value = v }
  func encode(to e: Swift.Encoder) throws { try value.encode(to: e) }
}
