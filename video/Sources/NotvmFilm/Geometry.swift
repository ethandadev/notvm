import SwiftUI

// A small 3D kit: points, rotations, a perspective camera, and the homography that maps a flat
// face (a SwiftUI view in its own coordinates) onto the frame.

struct V3: Sendable {
  var x, y, z: Double
  init(_ x: Double, _ y: Double, _ z: Double) { self.x = x; self.y = y; self.z = z }
  static func + (a: V3, b: V3) -> V3 { V3(a.x + b.x, a.y + b.y, a.z + b.z) }
  static func - (a: V3, b: V3) -> V3 { V3(a.x - b.x, a.y - b.y, a.z - b.z) }
  static func * (a: V3, s: Double) -> V3 { V3(a.x * s, a.y * s, a.z * s) }
  func dot(_ b: V3) -> Double { x * b.x + y * b.y + z * b.z }
  func cross(_ b: V3) -> V3 { V3(y * b.z - z * b.y, z * b.x - x * b.z, x * b.y - y * b.x) }
  var length: Double { sqrt(dot(self)) }
  var normalized: V3 { let l = length; return l > 0 ? self * (1 / l) : self }
}

/// CSS conventions: x right, y down, z toward the viewer. Angles in degrees.
@inline(__always) func rotX(_ p: V3, _ deg: Double) -> V3 {
  let a = deg * .pi / 180, c = cos(a), s = sin(a)
  return V3(p.x, p.y * c - p.z * s, p.y * s + p.z * c)
}
@inline(__always) func rotY(_ p: V3, _ deg: Double) -> V3 {
  let a = deg * .pi / 180, c = cos(a), s = sin(a)
  return V3(p.x * c + p.z * s, p.y, -p.x * s + p.z * c)
}

/// A perspective camera like CSS `perspective` with a perspective origin.
struct Camera: Sendable {
  var d: Double          // perspective distance in px
  var ox: Double, oy: Double
  func project(_ p: V3) -> CGPoint {
    let s = d / (d - p.z)
    return CGPoint(x: ox + (p.x - ox) * s, y: oy + (p.y - oy) * s)
  }
}

/// A flat face in camera space: origin plus one vector per local unit along x and y.
struct Face: Sendable {
  var o: V3, u: V3, v: V3
  func point(_ x: Double, _ y: Double) -> V3 { o + u * x + v * y }

  /// Homography from face-local coordinates to frame coordinates, as SwiftUI wants it.
  func projection(_ cam: Camera) -> ProjectionTransform {
    let d = cam.d, ox = cam.ox, oy = cam.oy
    var p = ProjectionTransform()
    let n = d - o.z
    p.m11 = CGFloat((d * u.x - ox * u.z) / n); p.m12 = CGFloat((d * u.y - oy * u.z) / n); p.m13 = CGFloat(-u.z / n)
    p.m21 = CGFloat((d * v.x - ox * v.z) / n); p.m22 = CGFloat((d * v.y - oy * v.z) / n); p.m23 = CGFloat(-v.z / n)
    p.m31 = CGFloat((d * o.x - ox * o.z) / n); p.m32 = CGFloat((d * o.y - oy * o.z) / n); p.m33 = 1
    return p
  }

  /// True when the face's front (its +z before posing) points at the camera.
  func facing(_ cam: Camera, w: Double, h: Double) -> Bool {
    let a = cam.project(point(0, 0)), b = cam.project(point(w, 0)), c = cam.project(point(0, h))
    let cross = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
    return cross > 0
  }

  func corners(_ cam: Camera, w: Double, h: Double) -> [CGPoint] {
    [cam.project(point(0, 0)), cam.project(point(w, 0)), cam.project(point(w, h)), cam.project(point(0, h))]
  }
}

// MARK: - Quaternions, for flying a card off a screen and back

struct Quat: Sendable {
  var w, x, y, z: Double
  static let identity = Quat(w: 1, x: 0, y: 0, z: 0)

  /// From an orthonormal basis (columns are where x, y, z point).
  static func basis(_ ax: V3, _ ay: V3, _ az: V3) -> Quat {
    let m00 = ax.x, m11 = ay.y, m22 = az.z
    let tr = m00 + m11 + m22
    if tr > 0 {
      let s = sqrt(tr + 1) * 2
      return Quat(w: 0.25 * s, x: (ay.z - az.y) / s, y: (az.x - ax.z) / s, z: (ax.y - ay.x) / s)
    } else if m00 > m11 && m00 > m22 {
      let s = sqrt(1 + m00 - m11 - m22) * 2
      return Quat(w: (ay.z - az.y) / s, x: 0.25 * s, y: (ay.x + ax.y) / s, z: (az.x + ax.z) / s)
    } else if m11 > m22 {
      let s = sqrt(1 + m11 - m00 - m22) * 2
      return Quat(w: (az.x - ax.z) / s, x: (ay.x + ax.y) / s, y: 0.25 * s, z: (az.y + ay.z) / s)
    } else {
      let s = sqrt(1 + m22 - m00 - m11) * 2
      return Quat(w: (ax.y - ay.x) / s, x: (az.x + ax.z) / s, y: (az.y + ay.z) / s, z: 0.25 * s)
    }
  }

  func rotate(_ p: V3) -> V3 {
    let q = V3(x, y, z)
    let t = q.cross(p) * 2
    return p + t * w + q.cross(t)
  }

  static func slerp(_ a: Quat, _ bIn: Quat, _ t: Double) -> Quat {
    var b = bIn
    var cosom = a.w * b.w + a.x * b.x + a.y * b.y + a.z * b.z
    if cosom < 0 { cosom = -cosom; b = Quat(w: -b.w, x: -b.x, y: -b.y, z: -b.z) }
    var s0 = 1 - t, s1 = t
    if 1 - cosom > 1e-6 {
      let om = acos(min(1, cosom)), sinom = sin(om)
      s0 = sin((1 - t) * om) / sinom
      s1 = sin(t * om) / sinom
    }
    let q = Quat(w: s0 * a.w + s1 * b.w, x: s0 * a.x + s1 * b.x, y: s0 * a.y + s1 * b.y, z: s0 * a.z + s1 * b.z)
    let n = sqrt(q.w * q.w + q.x * q.x + q.y * q.y + q.z * q.z)
    return Quat(w: q.w / n, x: q.x / n, y: q.y / n, z: q.z / n)
  }
}

/// A plane pose for a card: centre, orientation and the size of one local unit.
struct PlanePose: Sendable {
  var center: V3, rot: Quat, scale: Double

  /// The pose of a w×h face, given as a Face, measured at its centre.
  static func of(_ f: Face, w: Double, h: Double) -> PlanePose {
    let c = f.point(w / 2, h / 2)
    let ul = f.u.length
    return PlanePose(center: c, rot: Quat.basis(f.u.normalized, f.v.normalized, f.u.cross(f.v).normalized), scale: ul)
  }

  func face(w: Double, h: Double) -> Face {
    let u = rot.rotate(V3(1, 0, 0)) * scale, v = rot.rotate(V3(0, 1, 0)) * scale
    return Face(o: center - u * (w / 2) - v * (h / 2), u: u, v: v)
  }

  static func lerp(_ a: PlanePose, _ b: PlanePose, move: Double, turn: Double, grow: Double) -> PlanePose {
    PlanePose(center: a.center + (b.center - a.center) * move, rot: Quat.slerp(a.rot, b.rot, turn), scale: mix(a.scale, b.scale, grow))
  }
}
