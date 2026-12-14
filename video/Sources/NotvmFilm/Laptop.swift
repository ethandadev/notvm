import SwiftUI
import simd

// The laptop from the site and the app icon, in 3D: a lid with a screen and a back, hinged to a
// deck with keys and a trackpad, two sides and a front edge with the sleep light. The faces are
// textured quads posed in camera space and drawn back to front.

struct Pose: Sendable {
  var lid: Double          // degrees: -90 shut, 0 upright, positive leans back
  var pitch: Double        // negative looks down on it
  var yaw: Double
  var zoom: Double         // 1 = about 900 px wide
  var cx: Double
  var cy: Double           // the hinge
  var persp: Double = 2600

  static func blend(_ a: Pose, _ b: Pose, _ f: Double) -> Pose {
    Pose(lid: mix(a.lid, b.lid, f), pitch: mix(a.pitch, b.pitch, f), yaw: mix(a.yaw, b.yaw, f), zoom: mix(a.zoom, b.zoom, f),
         cx: mix(a.cx, b.cx, f), cy: mix(a.cy, b.cy, f), persp: mix(a.persp, b.persp, f))
  }
}

/// Laptop geometry in face-local units: the lid is L wide so that the screen is 1940 wide.
enum Mac {
  static let L: Double = 1940 / 0.972
  static let H: Double = 0.645 * L
  static let D: Double = 0.64 * L
  static let T: Double = 0.017 * L
  static let screenW: Double = 1940
  static let screenH: Double = 0.955 * H
  static let screenX: Double = 0.014 * L
  static let screenY: Double = 0.019 * H
}

/// Where everything is for one pose. `mirror` reflects the model in the floor under it.
struct Rig {
  let pose: Pose
  let s: Double
  let cam: Camera
  let mirror: Bool

  init(_ p: Pose, mirror: Bool = false) {
    pose = p
    self.mirror = mirror
    s = p.zoom * 900 / Mac.L
    cam = Camera(d: p.persp, ox: p.cx, oy: p.cy - 0.32 * Mac.H * s)
  }

  /// Model space (hinge at the origin) to camera space.
  func world(_ m0: V3) -> V3 {
    var m = m0
    if mirror { m.y = 2 * 1.2 * Mac.T - m.y }
    let r = rotX(rotY(m, pose.yaw), pose.pitch)
    return V3(r.x * s + pose.cx, r.y * s + pose.cy, r.z * s)
  }
  func lidPoint(_ p: V3) -> V3 { let r = rotX(p, pose.lid); return V3(r.x, r.y - Mac.T / 2, r.z) }

  func face(_ o: V3, _ u: V3, _ v: V3) -> Face {
    let wo = world(o)
    return Face(o: wo, u: world(o + u) - wo, v: world(o + v) - wo)
  }
  func lidFace(_ o: V3, _ u: V3, _ v: V3) -> Face {
    let lo = lidPoint(o)
    return face(lo, lidPoint(o + u) - lo, lidPoint(o + v) - lo)
  }

  var lidFront: Face { lidFace(V3(-Mac.L / 2, -Mac.H, 0), V3(1, 0, 0), V3(0, 1, 0)) }
  var lidBack: Face { lidFace(V3(Mac.L / 2, -Mac.H, -Mac.T / 2), V3(-1, 0, 0), V3(0, 1, 0)) }
  var lidTop: Face { lidFace(V3(-0.48 * Mac.L, -Mac.H, 0), V3(1, 0, 0), V3(0, 0, -1)) }
  var lidLeft: Face { lidFace(V3(-Mac.L / 2, -Mac.H, -Mac.T / 2), V3(0, 0, 1), V3(0, 1, 0)) }
  var lidRight: Face { lidFace(V3(Mac.L / 2, -Mac.H, 0), V3(0, 0, -1), V3(0, 1, 0)) }
  var screen: Face { lidFace(V3(-Mac.L / 2 + Mac.screenX, -Mac.H + Mac.screenY, 0), V3(1, 0, 0), V3(0, 1, 0)) }
  var deckTop: Face { face(V3(-Mac.L / 2, 0, 0), V3(1, 0, 0), V3(0, 0, 1)) }
  var floor: Face { face(V3(-0.57 * Mac.L, 1.2 * Mac.T, -0.08 * Mac.D), V3(1, 0, 0), V3(0, 0, 1)) }
  var edge: Face { face(V3(-0.495 * Mac.L, 0, Mac.D), V3(1, 0, 0), V3(0, 1, 0)) }
  var sideLeft: Face { face(V3(-Mac.L / 2, 0, 0), V3(0, 0, 1), V3(0, 1, 0)) }
  var sideRight: Face { face(V3(Mac.L / 2, 0, 0.976 * Mac.D), V3(0, 0, -1), V3(0, 1, 0)) }

  func point(_ f: Face, _ x: Double, _ y: Double) -> CGPoint { cam.project(f.point(x, y)) }
  func screenPoint(_ x: Double, _ y: Double) -> CGPoint { cam.project(screen.point(x, y)) }
  var sleepLight: CGPoint { point(edge, 0.495 * Mac.L, Mac.T * 0.3) }
}

extension Face {
  /// The homography from face-local units to the frame.
  func matrix(_ cam: Camera) -> simd_float3x3 {
    let p = projection(cam)
    return simd_float3x3(SIMD3(Float(p.m11), Float(p.m12), Float(p.m13)),
                         SIMD3(Float(p.m21), Float(p.m22), Float(p.m23)),
                         SIMD3(Float(p.m31), Float(p.m32), Float(p.m33)))
  }
}

/// A laptop to draw: its pose, what its screen shows, and its lights.
struct MacState {
  var pose: Pose
  var screen: ((Canvas) -> Void)? = nil   // draws in screen pixels, 1940 x 1229
  var brightness = 1.0
  var sleep = 0.0
  var glare = 0.11
  var reflection = 0.0
  var shadow = 0.0
}

extension Canvas {
  func laptop(_ s: MacState) {
    let rig = Rig(s.pose)
    if s.shadow > 0.001 {
      group {
        concat(rig.floor.matrix(rig.cam))
        let w = CGFloat(1.14 * Mac.L), d = CGFloat(1.16 * Mac.D)
        scale(1, d / w, about: CGPoint(x: w / 2, y: d / 2))
        circle(CGPoint(x: w / 2, y: d / 2), w / 2,
               .radial(CGPoint(x: w / 2, y: d / 2), 0, w / 2, [.black.alpha(0.34 * s.shadow), .black.alpha(0.2 * s.shadow), .black.alpha(0)], [0, 0.55, 1, 1]))
      }
    }
    if s.reflection > 0.001 {
      let m = Rig(s.pose, mirror: true)
      let foot = rig.point(rig.edge, 0.495 * Mac.L, Mac.T * 1.2)
      // the fade is in frame pixels, so it goes through whatever transform the shot is under
      let y0 = mapPoint(foot).y
      let y1 = mapPoint(CGPoint(x: foot.x, y: foot.y + 210 * s.pose.zoom)).y
      layer(blur: 2.5) {
        fade = SIMD4(Float(y0), Float(y1), Float(s.reflection), 0)
        macBody(m, s)
      }
    }
    macBody(rig, s)
    if s.sleep > 0.003 {
      let p = rig.sleepLight
      let k = CGFloat(s.pose.zoom)
      group {
        additive = true
        rect(CGRect(x: p.x - 70 * k, y: p.y - 14 * k, width: 140 * k, height: 28 * k), radius: 14 * k,
             .solid(RGBA.rgb(80, 165, 255, 0.55 * s.sleep)), soft: 15 * k)
        rect(CGRect(x: p.x - 44 * k, y: p.y - 6 * k, width: 88 * k, height: 12 * k), radius: 6 * k,
             .solid(.white.alpha(0.85 * s.sleep)), soft: 5 * k)
        rect(CGRect(x: p.x - 30 * k, y: p.y - 2.5 * k, width: 60 * k, height: 5 * k), radius: 2.5 * k,
             .solid(.white.alpha(s.sleep)))
      }
    }
  }

  private func macBody(_ r: Rig, _ s: MacState) {
    let cam = r.cam
    func shows(_ f: Face, _ w: Double, _ h: Double) -> Bool { f.facing(cam, w: w, h: h) != r.mirror }
    func onFace(_ f: Face, _ body: () -> Void) { group { concat(f.matrix(cam)); body() } }
    func metal(_ f: Face, _ w: Double, _ h: Double, _ a: UInt32, _ b: UInt32, horizontal: Bool = false, from top: Double = 0) {
      onFace(f) {
        rect(CGRect(x: 0, y: top, width: w, height: h - top),
             .linear(.zero, horizontal ? CGPoint(x: w, y: 0) : CGPoint(x: 0, y: h), [.hex(a), .hex(b)]))
      }
    }
    let sideL = r.sideLeft, sideR = r.sideRight
    if shows(sideL, 0.976 * Mac.D, Mac.T) { metal(sideL, 0.976 * Mac.D, Mac.T, 0xcfd1d9, 0x8b8d97) }
    if shows(sideR, 0.976 * Mac.D, Mac.T) { metal(sideR, 0.976 * Mac.D, Mac.T, 0xcfd1d9, 0x8b8d97) }
    let edge = r.edge
    if shows(edge, 0.99 * Mac.L, Mac.T) {
      onFace(edge) { image(Art.edge.tex, CGRect(x: 0, y: 0, width: 0.99 * Mac.L, height: Mac.T)) }
    }
    let deck = r.deckTop
    if shows(deck, Mac.L, Mac.D) {
      onFace(deck) { image(Art.deck.tex, CGRect(x: 0, y: 0, width: Mac.L, height: Mac.D)) }
    }
    let lidL = r.lidLeft, lidR = r.lidRight
    // the sides stop where the lid's rounded corners begin, or a sliver of metal sticks up past them
    let corner = 0.03 * Mac.H
    if shows(lidL, Mac.T / 2, Mac.H) { metal(lidL, Mac.T / 2, Mac.H, 0xd6d8df, 0xa9abb5, horizontal: true, from: corner) }
    if shows(lidR, Mac.T / 2, Mac.H) { metal(lidR, Mac.T / 2, Mac.H, 0xd6d8df, 0xa9abb5, horizontal: true, from: corner) }
    let front = r.lidFront
    if shows(front, Mac.L, Mac.H) {
      onFace(front) { image(Art.lidFront.tex, CGRect(x: 0, y: 0, width: Mac.L, height: Mac.H)) }
      let sc = r.screen
      var quad = sc.corners(cam, w: Mac.screenW, h: Mac.screenH).map { mapPoint($0) }
      if r.mirror { quad.reverse() }
      onFace(sc) {
        clipQuad = quad.map { SIMD2(Float($0.x), Float($0.y)) }
        let W = CGFloat(Mac.screenW), H = CGFloat(Mac.screenH)
        fill(CGRect(x: 0, y: 0, width: W, height: H), .black)
        s.screen?(self)
        if s.brightness < 0.999 { fill(CGRect(x: -2, y: -2, width: W + 4, height: H + 4), .black.alpha(1 - s.brightness)) }
        if s.glare > 0.001 {
          rect(CGRect(x: 0, y: 0, width: W, height: H),
               .radial(CGPoint(x: W * 0.28, y: -H * 0.1), 0, W * 0.7, [.white.alpha(s.glare), .white.alpha(0)]))
        }
      }
    } else {
      onFace(r.lidBack) { image(Art.lidBack.tex, CGRect(x: 0, y: 0, width: Mac.L, height: Mac.H)) }
    }
    metal(r.lidTop, 0.96 * Mac.L, Mac.T / 2, 0xc4c6ce, 0xb0b2bb)
  }
}
