import Foundation

struct Cue: Encodable {
  let t: Double
  let kind: String
  var dur: Double = 0
  var pan: Double = 0
  var pitch: Double = 0
  var gain: Double = 1
}

enum Cues {
  static func all() -> [Cue] { [] }
  static func write(_ path: String) throws {}
}
