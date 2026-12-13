import SwiftUI

// "Quick on its feet": four of the site's six speed cards next to Apple's virtualization,
// including the one notvm loses on purpose.

struct StatRow {
  let title: String
  let ours: Double
  let theirs: Double
  let unit: String
  let places: Int
  let oursW: Double
  let theirsW: Double
}

enum ChartData {
  static let rows: [StatRow] = [
    StatRow(title: "Start to login prompt", ours: 6.9, theirs: 7.0, unit: "s", places: 1, oursW: 1.0, theirsW: 6.9 / 7.0),
    StatRow(title: "Disk read, 1 GiB", ours: 8.2, theirs: 6.0, unit: "GB/s", places: 1, oursW: 1.0, theirsW: 6.0 / 8.2),
    StatRow(title: "Small disk reads", ours: 118000, theirs: 23000, unit: "/s", places: 0, oursW: 1.0, theirsW: 23000 / 118000),
    StatRow(title: "Small flushed writes", ours: 1700, theirs: 6700, unit: "/s", places: 0, oursW: 1700 / 6700, theirsW: 1.0),
  ]
  static let arrive = [53.125, 53.4375, 53.75, 54.0625]
  static let xs: [CGFloat] = [720, 1290, 720, 1290]
  static let ys: [CGFloat] = [310, 310, 540, 540]
  static let w: CGFloat = 550, h: CGFloat = 210
}

func formatNumber(_ v: Double, places: Int) -> String {
  let f = NumberFormatter()
  f.numberStyle = .decimal
  f.locale = Locale(identifier: "en_US")
  f.minimumFractionDigits = places
  f.maximumFractionDigits = places
  return f.string(from: NSNumber(value: v)) ?? "\(v)"
}

struct StatCard: View {
  let row: StatRow
  let at: Double
  let t: Double

  var body: some View {
    let shape = RoundedRectangle(cornerRadius: 28, style: .continuous)
    let barStart = at + 0.25
    let count = cubicOut(prog(t, barStart, 1.1))
    let ourBar = ease(t, barStart, 1.2)
    let theirBar = ease(t, barStart + 0.1, 1.2)
    let innerW = ChartData.w - 48
    let figures = TStyle(size: 40, weight: 700, tracking: -0.02)
    let theirsStyle = TStyle(size: 24, weight: 550, tracking: -0.01, color: Palette.muted)
    let label = TStyle(size: 21, weight: 450, color: Palette.ink)
    return ZStack(alignment: .topLeading) {
      shape.fill(Color.white)
      Line(text: row.title, style: TStyle(size: 22, weight: 550, color: Palette.muted), x: 24, baseline: 46)
      // notvm
      Line(text: "notvm", style: label, x: 24, baseline: 104)
      Text(formatNumber(row.ours * count, places: row.places) + " " + row.unit)
        .font(Typo.font(40, 700)).monospacedDigit().tracking(figures.tracking * 40).foregroundStyle(Palette.ink)
        .lineLimit(1).fixedSize()
        .frame(width: 0, height: 0, alignment: .topTrailing)
        .offset(x: ChartData.w - 24, y: 104 - figures.ascent)
      track(width: innerW, fill: row.oursW * ourBar, color: Palette.blue).at(24, 118)
      // Apple
      Line(text: "Apple", style: label, x: 24, baseline: 168)
      Text(formatNumber(row.theirs * count, places: row.places) + " " + row.unit)
        .font(Typo.font(24, 550)).monospacedDigit().foregroundStyle(Palette.muted)
        .lineLimit(1).fixedSize()
        .frame(width: 0, height: 0, alignment: .topTrailing)
        .offset(x: ChartData.w - 24, y: 168 - theirsStyle.ascent)
      track(width: innerW, fill: row.theirsW * theirBar, color: Palette.hex(0xbbbbc4)).at(24, 180)
    }
    .frame(width: ChartData.w, height: ChartData.h)
    .background(OuterShadow(shape: shape, color: .black.opacity(0.04), y: 1, blur: 2))
    .background(OuterShadow(shape: shape, color: .black.opacity(0.35), y: 18, blur: 40, spread: -32))
  }

  func track(width: CGFloat, fill: Double, color: Color) -> some View {
    ZStack(alignment: .leading) {
      Capsule().fill(Palette.rule)
      Capsule().fill(color).frame(width: max(0.001, width * CGFloat(fill)))
        .opacity(fill > 0.0005 ? 1 : 0)
    }
    .frame(width: width, height: 10)
    .clipShape(Capsule())
  }
}

struct ChartLayer: View {
  let t: Double
  var body: some View {
    Layer {
      ForEach(0..<4, id: \.self) { i in
        let at = ChartData.arrive[i]
        if t >= at {
          let look = In.arrive(t, at).then(Out.fade(t, 56.875 + 0.078 * Double(i)))
          if look.visible {
            StatCard(row: ChartData.rows[i], at: at, t: t).look(look).at(ChartData.xs[i], ChartData.ys[i])
          }
        }
      }
    }
  }
}
