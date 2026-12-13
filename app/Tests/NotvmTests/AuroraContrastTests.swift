import Foundation
import simd
import SwiftUI
import Testing

@testable import Notvm

/// The welcome's muted words sit straight on the aurora: the lede, the subheads, the fine print, and Skip. These tests
/// follow the aurora through its whole drift, with its first blob drawn toward wherever the pointer is, and check that
/// the muted ink keeps at least 5:1 against whatever colour is under it, in light mode and in dark.
struct AuroraContrastTests {
    private static let size = CGSize(width: 720, height: 540)

    /// A colour as three gamma-encoded sRGB channels, as the drawing blends them.
    private typealias RGB = SIMD3<Double>

    private static func rgb(_ hex: UInt32) -> RGB {
        RGB(Double((hex >> 16) & 0xFF), Double((hex >> 8) & 0xFF), Double(hex & 0xFF)) / 255
    }

    private static func rgb(_ colour: Color) -> RGB {
        let resolved = colour.resolve(in: EnvironmentValues())
        return RGB(Double(resolved.red), Double(resolved.green), Double(resolved.blue))
    }

    private static func luminance(_ c: RGB) -> Double {
        func linear(_ v: Double) -> Double { v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4) }
        return 0.2126 * linear(c.x) + 0.7152 * linear(c.y) + 0.0722 * linear(c.z)
    }

    private static func contrast(_ a: RGB, _ b: RGB) -> Double {
        let (la, lb) = (luminance(a), luminance(b))
        return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)
    }

    /// What the welcome shows at `point`: the aurora, at full strength, over the paper or the night.
    private static func backdrop(at point: CGPoint, t: Double, lean: CGPoint?, dark: Bool) -> RGB {
        let alpha = Aurora.alpha(dark: dark, strength: 1, increasedContrast: false, reduceTransparency: false)
        let radius = Aurora.across(size) / 2
        var colour = RGB.zero, coverage = 0.0
        for (centre, tint) in zip(Aurora.centres(at: t, lean: lean), Aurora.colours) {
            let distance = hypot(point.x - centre.x * size.width, point.y - centre.y * size.height) / radius
            guard distance < 1 else { continue }
            let stops = Aurora.falloff
            let upper = stops.firstIndex { $0.at >= distance } ?? stops.count - 1
            let lower = max(upper - 1, 0)
            let span = stops[upper].at - stops[lower].at
            let fraction = span > 0 ? (distance - stops[lower].at) / span : 0
            let a = alpha * (stops[lower].share + (stops[upper].share - stops[lower].share) * fraction)
            let c = rgb(tint) * a
            if dark {
                // Added together, as the canvas draws them in dark mode.
                colour = simd_min(colour + c, RGB(repeating: 1))
                coverage = min(coverage + a, 1)
            } else {
                colour = c + colour * (1 - a)
                coverage = a + coverage * (1 - a)
            }
        }
        let fade = Aurora.fade(atHeight: point.y / size.height)
        let base = rgb(dark ? 0x0F0F12 : 0xF5F5F7)
        return colour * fade + base * (1 - coverage * fade)
    }

    /// The least contrast the muted ink has anywhere words can be, at any moment of the drift and wherever the
    /// pointer has drawn the first blob.
    private static func worstContrast(dark: Bool) -> (ratio: Double, at: CGPoint) {
        let ink = rgb(Ink.muted(dark ? .dark : .light))
        var worst = (ratio: Double.infinity, at: CGPoint.zero)
        for point in wordPoints {
            let pointer = CGPoint(x: point.x / size.width, y: point.y / size.height)
            for t in stride(from: 0.0, to: 600, by: 0.5) {
                for lean in [nil, pointer] {
                    let ratio = contrast(ink, backdrop(at: point, t: t, lean: lean, dark: dark))
                    if ratio < worst.ratio { worst = (ratio, point) }
                }
            }
        }
        return worst
    }

    /// Where the welcome's muted words are, on any step: Skip; the subheads under the one-line headlines; the lede and
    /// the last step's lines under the two-line ones; and the fine print and descriptions lower down.
    private static let wordPoints: [CGPoint] = {
        let skip = [CGPoint(x: 676, y: 22), CGPoint(x: 704, y: 22)]
        let subheads = stride(from: 140.0, through: 700, by: 20).flatMap { x in [92.0, 108, 124].map { CGPoint(x: x, y: $0) } }
        let ledes = stride(from: 140.0, through: 580, by: 20).flatMap { x in [172.0, 192, 212].map { CGPoint(x: x, y: $0) } }
        let lower = stride(from: 100.0, through: 700, by: 40).flatMap { x in [400.0, 430, 460].map { CGPoint(x: x, y: $0) } }
        return skip + subheads + ledes + lower
    }()

    @Test func mutedWordsKeepFiveToOneOverTheAuroraInLightMode() {
        let worst = Self.worstContrast(dark: false)
        #expect(worst.ratio >= 5, "\(worst.ratio) at \(worst.at)")
    }

    @Test func mutedWordsKeepFiveToOneOverTheAuroraInDarkMode() {
        let worst = Self.worstContrast(dark: true)
        #expect(worst.ratio >= 5, "\(worst.ratio) at \(worst.at)")
    }

    @Test func skipKeepsAMarginWithThePointerOnIt() {
        // Skip sits at the top trailing corner, where the aurora is strongest, and the pointer, on its way to it,
        // draws the first blob there. It is the one way out of the welcome, so it is held to more than 5:1.
        let skip = CGPoint(x: 690, y: 22)
        for dark in [false, true] {
            let ink = Self.rgb(Ink.muted(dark ? .dark : .light))
            let lean = CGPoint(x: skip.x / Self.size.width, y: skip.y / Self.size.height)
            let ratios = stride(from: 0.0, to: 600, by: 0.25).map {
                Self.contrast(ink, Self.backdrop(at: skip, t: $0, lean: lean, dark: dark))
            }
            #expect((ratios.min() ?? 0) >= 5.5, "\(dark ? "dark" : "light"): \(ratios.min() ?? 0)")
        }
    }
}
