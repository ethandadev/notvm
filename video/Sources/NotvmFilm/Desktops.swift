import SwiftUI

// The two guest desktops, drawn at the screen's own size (1940×1229) with a UI scale of 1.5:
// a KDE-like Linux desktop and a Windows 11-like desktop. Their static parts are rendered once
// into textures at several sizes; the parts that move are drawn on top as vectors.

enum DesktopSize {
  static let w: CGFloat = 1940
  static let h: CGFloat = 1229
  static let ui: CGFloat = 1.5
}

// MARK: - Linux

enum LinuxLayout {
  static let konsole = CGRect(x: 110, y: 150, width: 930, height: 560)
  static let dolphin = CGRect(x: 980, y: 330, width: 860, height: 600)
  static let promptOrigin = CGPoint(x: konsole.minX + 30, y: konsole.minY + 51 + 34)
  static let lineStep: CGFloat = 40
  static let mono: CGFloat = 25
  /// The empty slot in Dolphin's grid where aurora.png lands, in desktop coordinates.
  static let slot = CGRect(x: dolphin.minX + 239.5 + 4 * 122, y: dolphin.minY + 51 + 58 + 28 + 180, width: 110, height: 150)
  static let cursorEnd: CGPoint = {
    let x = promptOrigin.x + Typo_charWidth * 18
    return CGPoint(x: x, y: promptOrigin.y + 4 * lineStep)
  }()
}
// SF Mono's advance is 0.6 em at every weight.
let Typo_charWidth: CGFloat = LinuxLayout.mono * 0.6

struct LinuxDesktop: View {
  let wallpaper: CGImage
  var body: some View {
    let u = DesktopSize.ui
    ZStack(alignment: .topLeading) {
      Image(decorative: wallpaper, scale: CGFloat(wallpaper.width) / DesktopSize.w).resizable()
        .frame(width: DesktopSize.w, height: DesktopSize.h)
      konsole.at(LinuxLayout.konsole.minX, LinuxLayout.konsole.minY)
      dolphin.at(LinuxLayout.dolphin.minX, LinuxLayout.dolphin.minY)
      panel.at(0, DesktopSize.h - 44 * u)
      Pointer(size: 34).at(1250, 980)
    }
    .frame(width: DesktopSize.w, height: DesktopSize.h, alignment: .topLeading)
    .clipped()
  }

  var konsole: some View {
    let r = LinuxLayout.konsole
    let mono = TStyle(size: LinuxLayout.mono, weight: 500, color: Palette.hex(0xfcfcfc), mono: true)
    let green = Palette.hex(0x2ecc71), blue = Palette.hex(0x3daee9)
    func prompt(_ cmd: String) -> Text {
      Text("ethan@thinkpad").foregroundColor(green) + Text(":").foregroundColor(.white) + Text("~").foregroundColor(blue) + Text("$ ").foregroundColor(.white) + Text(cmd).foregroundColor(Palette.hex(0xfcfcfc))
    }
    let lines: [Text] = [
      prompt("cat /sys/class/dmi/id/sys_vendor"),
      Text("LENOVO").foregroundColor(Palette.hex(0xeff0f1)),
      prompt("cat /sys/class/dmi/id/product_version"),
      Text("ThinkPad X1 Carbon Gen 11").foregroundColor(Palette.hex(0xeff0f1)),
      prompt(""),
    ]
    return VStack(spacing: 0) {
      WindowBar(title: "ethan@thinkpad: ~ — Konsole", dark: true, width: r.width)
      ZStack(alignment: .topLeading) {
        Palette.hex(0x1f2226).opacity(0.97)
        VStack(alignment: .leading, spacing: LinuxLayout.lineStep - LinuxLayout.mono * 1.2) {
          ForEach(0..<lines.count, id: \.self) { i in lines[i].font(mono.font).lineLimit(1).fixedSize() }
        }
        .padding(.leading, 30).padding(.top, 34 - mono.ascent + 0)
      }
      .frame(width: r.width, height: r.height - 51)
    }
    .clipShape(UnevenRoundedRectangle(topLeadingRadius: 9, bottomLeadingRadius: 4, bottomTrailingRadius: 4, topTrailingRadius: 9))
    .overlay(UnevenRoundedRectangle(topLeadingRadius: 9, bottomLeadingRadius: 4, bottomTrailingRadius: 4, topTrailingRadius: 9).strokeBorder(.black.opacity(0.5), lineWidth: 1.5))
    .outerShadow(RoundedRectangle(cornerRadius: 9), .black.opacity(0.55), y: 18, blur: 60, spread: -6)
  }

  var dolphin: some View {
    let r = LinuxLayout.dolphin
    let ui = TStyle(size: 21, weight: 450, color: Palette.hex(0x232629))
    let side = ["house", "menubar.dock.rectangle", "doc.text", "arrow.down.circle", "music.note", "photo", "trash"]
    let sideNames = ["Home", "Desktop", "Documents", "Downloads", "Music", "Pictures", "Trash"]
    let files: [(String, String, Color)] = [
      ("folder.fill", "Projects", Palette.hex(0x3daee9)), ("folder.fill", "Photos", Palette.hex(0x3daee9)),
      ("doc.text.fill", "notes.txt", Palette.hex(0x7f8c8d)), ("doc.richtext.fill", "report.pdf", Palette.hex(0xe74c3c)),
      ("folder.fill", "Music", Palette.hex(0x3daee9)), ("tablecells.fill", "budget.ods", Palette.hex(0x27ae60)),
      ("doc.zipper", "fonts.tar.gz", Palette.hex(0x9b59b6)), ("play.rectangle.fill", "talk.mp4", Palette.hex(0xf39c12)),
      ("doc.text.fill", "todo.md", Palette.hex(0x7f8c8d)),
    ]
    return VStack(spacing: 0) {
      WindowBar(title: "Downloads — Dolphin", dark: false, width: r.width)
      // toolbar
      HStack(spacing: 18) {
        Image(systemName: "chevron.left").font(.system(size: 22, weight: .medium))
        Image(systemName: "chevron.right").font(.system(size: 22, weight: .medium)).opacity(0.35)
        HStack(spacing: 8) {
          Text("Home").styled(ui)
          Image(systemName: "chevron.right").font(.system(size: 14, weight: .semibold)).opacity(0.5)
          Text("Downloads").styled(TStyle(size: 21, weight: 600, color: Palette.hex(0x232629)))
        }
        .padding(.horizontal, 16).frame(height: 40)
        .background(RoundedRectangle(cornerRadius: 6).fill(.white).overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Palette.hex(0xbdc3c7), lineWidth: 1.5)))
        Spacer()
        Image(systemName: "magnifyingglass").font(.system(size: 22, weight: .medium))
        Image(systemName: "line.3.horizontal").font(.system(size: 22, weight: .medium))
      }
      .foregroundStyle(Palette.hex(0x232629))
      .padding(.horizontal, 22)
      .frame(width: r.width, height: 58)
      .background(Palette.hex(0xe3e5e7))
      HStack(spacing: 0) {
        VStack(alignment: .leading, spacing: 6) {
          Text("Places").styled(TStyle(size: 17, weight: 600, color: Palette.hex(0x7f8c8d))).padding(.leading, 18).padding(.bottom, 4)
          ForEach(0..<side.count, id: \.self) { i in
            HStack(spacing: 12) {
              Image(systemName: side[i]).font(.system(size: 20, weight: .regular)).frame(width: 26)
              Text(sideNames[i]).styled(ui)
            }
            .padding(.horizontal, 14).frame(width: 206, height: 42, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 6).fill(i == 3 ? Palette.hex(0x3daee9).opacity(0.28) : .clear)
              .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(i == 3 ? Palette.hex(0x3daee9) : .clear, lineWidth: 1.5)))
          }
          Spacer()
        }
        .foregroundStyle(Palette.hex(0x232629))
        .padding(.top, 18).padding(.leading, 6)
        .frame(width: 222, height: r.height - 51 - 58 - 40, alignment: .topLeading)
        .background(Palette.hex(0xeff0f1))
        Rectangle().fill(Palette.hex(0xd1d5d9)).frame(width: 1.5)
        // the file grid: five across
        VStack(alignment: .leading, spacing: 30) {
          ForEach(0..<2, id: \.self) { row in
            HStack(spacing: 12) {
              ForEach(0..<5, id: \.self) { col in
                let i = row * 5 + col
                if i < files.count { FileTile(symbol: files[i].0, name: files[i].1, tint: files[i].2) }
                else { Color.clear.frame(width: 110, height: 150) }
              }
            }
          }
          Spacer()
        }
        .padding(.top, 28).padding(.leading, 16)
        .frame(width: r.width - 223.5, height: r.height - 51 - 58 - 40, alignment: .topLeading)
        .background(Color.white)
      }
      HStack {
        Text("9 items, 1 folder selected").styled(TStyle(size: 17, weight: 450, color: Palette.hex(0x7f8c8d)))
        Spacer()
        Text("212.4 GiB free").styled(TStyle(size: 17, weight: 450, color: Palette.hex(0x7f8c8d)))
      }
      .padding(.horizontal, 20).frame(width: r.width, height: 40).background(Palette.hex(0xeff0f1))
      .overlay(Rectangle().fill(Palette.hex(0xd1d5d9)).frame(height: 1.5), alignment: .top)
    }
    .frame(width: r.width, height: r.height)
    .clipShape(UnevenRoundedRectangle(topLeadingRadius: 9, bottomLeadingRadius: 4, bottomTrailingRadius: 4, topTrailingRadius: 9))
    .overlay(UnevenRoundedRectangle(topLeadingRadius: 9, bottomLeadingRadius: 4, bottomTrailingRadius: 4, topTrailingRadius: 9).strokeBorder(.black.opacity(0.35), lineWidth: 1.5))
    .outerShadow(RoundedRectangle(cornerRadius: 9), .black.opacity(0.5), y: 18, blur: 60, spread: -6)
  }

  var panel: some View {
    let u = DesktopSize.ui
    let icons: [(String, Color, Bool)] = [
      ("terminal.fill", Palette.hex(0x31363b), true), ("folder.fill", Palette.hex(0x3daee9), true),
      ("globe", Palette.hex(0xff7139), false), ("gearshape.fill", Palette.hex(0x95a5a6), false), ("bag.fill", Palette.hex(0x2980b9), false),
    ]
    return ZStack {
      Rectangle().fill(Palette.hex(0x1b1e24).opacity(0.88))
      Rectangle().fill(.white.opacity(0.08)).frame(height: 1.5).frame(maxHeight: .infinity, alignment: .top)
      HStack(spacing: 14) {
        KdeLauncher(size: 34).frame(width: 60)
        ForEach(0..<icons.count, id: \.self) { i in
          ZStack(alignment: .bottom) {
            RoundedRectangle(cornerRadius: 8).fill(.white.opacity(icons[i].2 ? 0.1 : 0)).frame(width: 58, height: 56)
            RoundedRectangle(cornerRadius: 9).fill(icons[i].1).frame(width: 40, height: 40)
              .overlay(Image(systemName: icons[i].0).font(.system(size: 21, weight: .semibold)).foregroundStyle(.white))
              .frame(width: 58, height: 56)
            Capsule().fill(Palette.hex(0x3daee9)).frame(width: icons[i].2 ? 28 : 0, height: 4)
          }
        }
        Spacer()
        ForEach(["speaker.wave.2.fill", "wifi", "battery.75percent", "chevron.up"], id: \.self) { s in
          Image(systemName: s).font(.system(size: 22, weight: .medium)).foregroundStyle(Palette.hex(0xeff0f1))
        }
        VStack(spacing: 0) {
          Text("10:24").styled(TStyle(size: 22, weight: 500, color: Palette.hex(0xeff0f1)))
          Text("13/12/2026").styled(TStyle(size: 15, weight: 450, color: Palette.hex(0xbdc3c7)))
        }.padding(.leading, 10).padding(.trailing, 22)
      }
      .padding(.leading, 10)
    }
    .frame(width: DesktopSize.w, height: 44 * u)
  }
}

struct WindowBar: View {
  let title: String
  let dark: Bool
  let width: CGFloat
  var body: some View {
    let fg = dark ? Palette.hex(0xfcfcfc) : Palette.hex(0x232629)
    ZStack {
      LinearGradient(colors: dark ? [Palette.hex(0x31363b), Palette.hex(0x2a2e32)] : [Palette.hex(0xe8eaec), Palette.hex(0xdee0e2)], startPoint: .top, endPoint: .bottom)
      Text(title).styled(TStyle(size: 21, weight: 550, color: fg))
      HStack(spacing: 16) {
        Image(systemName: "chevron.down").font(.system(size: 17, weight: .bold))
        Image(systemName: "chevron.up").font(.system(size: 17, weight: .bold))
        Image(systemName: "xmark").font(.system(size: 16, weight: .bold)).frame(width: 30, height: 30)
          .background(Circle().fill(dark ? Palette.hex(0xda4453).opacity(0.0) : .clear))
      }
      .foregroundStyle(fg.opacity(0.85))
      .frame(maxWidth: .infinity, alignment: .trailing).padding(.trailing, 18)
      Image(systemName: dark ? "terminal" : "folder").font(.system(size: 19, weight: .medium)).foregroundStyle(fg.opacity(0.85))
        .frame(maxWidth: .infinity, alignment: .leading).padding(.leading, 18)
    }
    .frame(width: width, height: 51)
  }
}

struct FileTile: View {
  let symbol: String, name: String, tint: Color
  var body: some View {
    VStack(spacing: 10) {
      Image(systemName: symbol).font(.system(size: 62, weight: .regular)).foregroundStyle(tint).frame(width: 96, height: 82)
      Text(name).styled(TStyle(size: 18, weight: 450, color: Palette.hex(0x232629))).lineLimit(1).fixedSize()
    }
    .frame(width: 110, height: 150, alignment: .top)
  }
}

struct KdeLauncher: View {
  var size: CGFloat
  var body: some View {
    ZStack {
      ForEach(0..<3, id: \.self) { i in
        Circle().fill(Palette.hex(0xeff0f1)).frame(width: size * 0.2, height: size * 0.2)
          .offset(x: [-0.28, 0.22, -0.02][i] * size, y: [-0.22, -0.02, 0.28][i] * size)
      }
      Path { p in
        p.move(to: CGPoint(x: size * 0.22, y: size * 0.28)); p.addLine(to: CGPoint(x: size * 0.72, y: size * 0.48))
        p.move(to: CGPoint(x: size * 0.48, y: size * 0.78)); p.addLine(to: CGPoint(x: size * 0.72, y: size * 0.48))
      }.stroke(Palette.hex(0xeff0f1), style: StrokeStyle(lineWidth: size * 0.09, lineCap: .round)).frame(width: size, height: size)
    }
    .frame(width: size, height: size)
  }
}

struct Pointer: View {
  var size: CGFloat
  var body: some View {
    let s = size / 24
    let path = Path { p in
      p.move(to: CGPoint(x: 2 * s, y: 1 * s)); p.addLine(to: CGPoint(x: 2 * s, y: 19 * s)); p.addLine(to: CGPoint(x: 6.6 * s, y: 15 * s))
      p.addLine(to: CGPoint(x: 9.6 * s, y: 22 * s)); p.addLine(to: CGPoint(x: 12.6 * s, y: 20.8 * s)); p.addLine(to: CGPoint(x: 9.7 * s, y: 14 * s))
      p.addLine(to: CGPoint(x: 15.6 * s, y: 14 * s)); p.closeSubpath()
    }
    ZStack {
      path.fill(.black.opacity(0.35)).offset(x: 1 * s, y: 1.5 * s).blur(radius: 1.5 * s)
      path.fill(Color.black)
      path.stroke(Color.white, style: StrokeStyle(lineWidth: 1.4 * s, lineJoin: .round))
    }.frame(width: size, height: size)
  }
}

// MARK: - Windows

enum WindowsLayout {
  static let explorer = CGRect(x: 330, y: 220, width: 1180, height: 700)
}

struct WindowsDesktop: View {
  let wallpaper: CGImage
  var body: some View {
    ZStack(alignment: .topLeading) {
      Image(decorative: wallpaper, scale: CGFloat(wallpaper.width) / DesktopSize.w).resizable()
        .frame(width: DesktopSize.w, height: DesktopSize.h)
      desktopIcon("trash", "Recycle Bin", Palette.hex(0xdfe6ee)).at(26, 190)
      desktopIcon("safari.fill", "Microsoft Edge", Palette.hex(0x3fb6ff)).at(26, 340)
      explorer.at(WindowsLayout.explorer.minX, WindowsLayout.explorer.minY)
      taskbar.at(0, DesktopSize.h - 72)
      Pointer(size: 34).at(1600, 640)
    }
    .frame(width: DesktopSize.w, height: DesktopSize.h, alignment: .topLeading)
    .clipped()
  }

  func desktopIcon(_ symbol: String, _ name: String, _ tint: Color) -> some View {
    VStack(spacing: 8) {
      Image(systemName: symbol).font(.system(size: 54, weight: .regular)).foregroundStyle(tint)
        .shadow(color: .black.opacity(0.35), radius: 3, y: 2).frame(width: 84, height: 70)
      Text(name).styled(TStyle(size: 19, weight: 500, color: .white)).multilineTextAlignment(.center).frame(width: 120)
        .shadow(color: .black.opacity(0.8), radius: 2, y: 1)
    }
    .frame(width: 120)
  }

  var explorer: some View {
    let r = WindowsLayout.explorer
    let ink = Palette.hex(0x1b1b1b)
    let ui = TStyle(size: 21, weight: 450, color: ink)
    let nav: [(String, String, Color)] = [
      ("house.fill", "Home", Palette.hex(0x2b6cd4)), ("photo.on.rectangle", "Gallery", Palette.hex(0x2b9bd4)), ("", "", .clear),
      ("menubar.dock.rectangle", "Desktop", Palette.hex(0x3a8ee6)), ("arrow.down.circle.fill", "Downloads", Palette.hex(0x1c9a5c)),
      ("doc.fill", "Documents", Palette.hex(0x5a6b85)), ("photo.fill", "Pictures", Palette.hex(0x2b9bd4)),
      ("music.note", "Music", Palette.hex(0xe0533c)), ("film.fill", "Videos", Palette.hex(0x8a5bd6)), ("", "", .clear),
      ("desktopcomputer", "This PC", Palette.hex(0x3a8ee6)), ("network", "Network", Palette.hex(0x3a8ee6)),
    ]
    let folders: [(String, String, Color)] = [
      ("Desktop", "Stored locally", Palette.hex(0x3a8ee6)), ("Downloads", "Stored locally", Palette.hex(0x1c9a5c)),
      ("Documents", "Stored locally", Palette.hex(0x5a6b85)), ("Pictures", "Stored locally", Palette.hex(0x2b9bd4)),
      ("Music", "Stored locally", Palette.hex(0xe0533c)), ("Videos", "Stored locally", Palette.hex(0x8a5bd6)),
    ]
    let recent = [("Quarterly plan.docx", "Documents", Palette.hex(0x2b6cd4)), ("Trip photos", "Pictures", Palette.hex(0xf2b33d)), ("Budget 2027.xlsx", "Documents", Palette.hex(0x1c9a5c))]
    let mica = Palette.hex(0xe9eef6)
    return VStack(spacing: 0) {
      // tab strip
      HStack(spacing: 10) {
        HStack(spacing: 12) {
          Image(systemName: "house.fill").font(.system(size: 18)).foregroundStyle(Palette.hex(0x2b6cd4))
          Text("Home").styled(ui)
          Spacer()
          Image(systemName: "xmark").font(.system(size: 14, weight: .semibold)).foregroundStyle(ink.opacity(0.7))
        }
        .padding(.horizontal, 16).frame(width: 300, height: 46)
        .background(UnevenRoundedRectangle(topLeadingRadius: 10, bottomLeadingRadius: 0, bottomTrailingRadius: 0, topTrailingRadius: 10).fill(Palette.hex(0xf7f9fc)))
        Image(systemName: "plus").font(.system(size: 18, weight: .medium)).foregroundStyle(ink.opacity(0.8))
        Spacer()
        HStack(spacing: 46) {
          Rectangle().fill(ink).frame(width: 16, height: 1.5)
          RoundedRectangle(cornerRadius: 2).strokeBorder(ink, lineWidth: 1.5).frame(width: 15, height: 15)
          Image(systemName: "xmark").font(.system(size: 17, weight: .light)).foregroundStyle(ink)
        }.padding(.trailing, 26)
      }
      .padding(.leading, 12).padding(.top, 10)
      .frame(width: r.width, height: 56, alignment: .bottom)
      .background(mica)
      // address row
      HStack(spacing: 20) {
        ForEach(["arrow.left", "arrow.right", "arrow.up", "arrow.clockwise"], id: \.self) { s in
          Image(systemName: s).font(.system(size: 19, weight: .regular)).foregroundStyle(ink.opacity(s == "arrow.right" ? 0.35 : 0.85))
        }
        HStack(spacing: 10) {
          Image(systemName: "house").font(.system(size: 17))
          Image(systemName: "chevron.right").font(.system(size: 12, weight: .semibold)).opacity(0.6)
          Text("Home").styled(ui)
          Spacer()
        }
        .foregroundStyle(ink).padding(.horizontal, 14).frame(height: 42)
        .background(RoundedRectangle(cornerRadius: 6).fill(.white.opacity(0.85)))
        HStack(spacing: 10) {
          Text("Search Home").styled(TStyle(size: 20, weight: 400, color: ink.opacity(0.55)))
          Spacer()
          Image(systemName: "magnifyingglass").font(.system(size: 17)).foregroundStyle(ink.opacity(0.7))
        }
        .padding(.horizontal, 14).frame(width: 300, height: 42)
        .background(RoundedRectangle(cornerRadius: 6).fill(.white.opacity(0.85)))
      }
      .padding(.horizontal, 20).frame(width: r.width, height: 62)
      .background(Palette.hex(0xf7f9fc))
      // command bar
      HStack(spacing: 26) {
        HStack(spacing: 8) {
          Image(systemName: "plus.circle.fill").font(.system(size: 20)).foregroundStyle(Palette.hex(0x2b6cd4))
          Text("New").styled(ui)
          Image(systemName: "chevron.down").font(.system(size: 12, weight: .semibold))
        }
        Rectangle().fill(ink.opacity(0.15)).frame(width: 1.5, height: 30)
        ForEach(["scissors", "doc.on.doc", "doc.on.clipboard", "character.cursor.ibeam", "square.and.arrow.up", "trash"], id: \.self) { s in
          Image(systemName: s).font(.system(size: 19)).foregroundStyle(ink.opacity(0.4))
        }
        Rectangle().fill(ink.opacity(0.15)).frame(width: 1.5, height: 30)
        HStack(spacing: 8) { Image(systemName: "arrow.up.arrow.down").font(.system(size: 18)); Text("Sort").styled(ui); Image(systemName: "chevron.down").font(.system(size: 12, weight: .semibold)) }
        HStack(spacing: 8) { Image(systemName: "line.3.horizontal").font(.system(size: 18)); Text("View").styled(ui); Image(systemName: "chevron.down").font(.system(size: 12, weight: .semibold)) }
        Spacer()
      }
      .foregroundStyle(ink)
      .padding(.horizontal, 24).frame(width: r.width, height: 58)
      .background(Palette.hex(0xf7f9fc))
      .overlay(Rectangle().fill(ink.opacity(0.08)).frame(height: 1.5), alignment: .bottom)
      HStack(spacing: 0) {
        VStack(alignment: .leading, spacing: 4) {
          ForEach(0..<nav.count, id: \.self) { i in
            if nav[i].1.isEmpty {
              Rectangle().fill(ink.opacity(0.1)).frame(width: 200, height: 1.5).padding(.vertical, 8).padding(.leading, 14)
            } else {
              HStack(spacing: 12) {
                Image(systemName: nav[i].0).font(.system(size: 18)).foregroundStyle(nav[i].2).frame(width: 26)
                Text(nav[i].1).styled(ui)
              }
              .padding(.horizontal, 12).frame(width: 236, height: 40, alignment: .leading)
              .background(RoundedRectangle(cornerRadius: 6).fill(i == 0 ? ink.opacity(0.07) : .clear))
              .overlay(alignment: .leading) { if i == 0 { Capsule().fill(Palette.hex(0x2b6cd4)).frame(width: 4, height: 20) } }
            }
          }
          Spacer()
        }
        .padding(.top, 14).padding(.leading, 8)
        .frame(width: 256, height: r.height - 56 - 62 - 58, alignment: .topLeading)
        .background(Palette.hex(0xf7f9fc))
        VStack(alignment: .leading, spacing: 18) {
          HStack(spacing: 8) { Image(systemName: "chevron.down").font(.system(size: 13, weight: .bold)); Text("Quick access").styled(TStyle(size: 22, weight: 600, color: ink)) }
          LazyVGrid(columns: Array(repeating: GridItem(.fixed(280), spacing: 14), count: 3), alignment: .leading, spacing: 14) {
            ForEach(0..<folders.count, id: \.self) { i in
              HStack(spacing: 14) {
                WinFolder(tint: folders[i].2).frame(width: 54, height: 44)
                VStack(alignment: .leading, spacing: 2) {
                  Text(folders[i].0).styled(TStyle(size: 20, weight: 500, color: ink))
                  Text(folders[i].1).styled(TStyle(size: 16, weight: 400, color: ink.opacity(0.6)))
                }
                Spacer()
              }
              .padding(.horizontal, 12).frame(width: 280, height: 72)
            }
          }
          HStack(spacing: 8) { Image(systemName: "chevron.down").font(.system(size: 13, weight: .bold)); Text("Recent").styled(TStyle(size: 22, weight: 600, color: ink)) }
            .padding(.top, 8)
          VStack(spacing: 0) {
            ForEach(0..<recent.count, id: \.self) { i in
              HStack(spacing: 14) {
                RoundedRectangle(cornerRadius: 4).fill(recent[i].2).frame(width: 26, height: 30)
                Text(recent[i].0).styled(TStyle(size: 19, weight: 450, color: ink)).frame(width: 380, alignment: .leading)
                Text("Yesterday").styled(TStyle(size: 18, weight: 400, color: ink.opacity(0.6))).frame(width: 160, alignment: .leading)
                Text(recent[i].1).styled(TStyle(size: 18, weight: 400, color: ink.opacity(0.6)))
                Spacer()
              }
              .padding(.horizontal, 12).frame(height: 46)
              .background(RoundedRectangle(cornerRadius: 4).fill(i == 0 ? ink.opacity(0.04) : .clear))
            }
          }
          Spacer()
        }
        .foregroundStyle(ink)
        .padding(.top, 20).padding(.leading, 26).padding(.trailing, 20)
        .frame(width: r.width - 256, height: r.height - 56 - 62 - 58, alignment: .topLeading)
        .background(Color.white)
      }
    }
    .frame(width: r.width, height: r.height)
    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(.black.opacity(0.18), lineWidth: 1.5))
    .outerShadow(RoundedRectangle(cornerRadius: 12), .black.opacity(0.45), y: 24, blur: 70, spread: -8)
  }

  var taskbar: some View {
    let ink = Palette.hex(0x1b1b1b)
    return ZStack {
      Rectangle().fill(Palette.hex(0xeef1f6).opacity(0.86))
      Rectangle().fill(.white.opacity(0.7)).frame(height: 1.5).frame(maxHeight: .infinity, alignment: .top)
      HStack(spacing: 16) {
        StartGlyph(size: 34).frame(width: 56, height: 56)
        HStack(spacing: 12) {
          Image(systemName: "magnifyingglass").font(.system(size: 20, weight: .medium)).foregroundStyle(ink)
          Text("Search").styled(TStyle(size: 20, weight: 400, color: ink.opacity(0.65)))
          Spacer()
        }
        .padding(.horizontal, 18).frame(width: 330, height: 50)
        .background(Capsule().fill(.white.opacity(0.9)).overlay(Capsule().strokeBorder(ink.opacity(0.08), lineWidth: 1.5)))
        ZStack {
          RoundedRectangle(cornerRadius: 4).strokeBorder(ink, lineWidth: 2).frame(width: 22, height: 20).offset(x: -4, y: 3)
          RoundedRectangle(cornerRadius: 4).fill(Palette.hex(0xeef1f6)).frame(width: 22, height: 20).offset(x: 4, y: -3)
          RoundedRectangle(cornerRadius: 4).strokeBorder(ink, lineWidth: 2).frame(width: 22, height: 20).offset(x: 4, y: -3)
        }.frame(width: 56, height: 56)
        Circle().fill(AngularGradient(colors: [Palette.hex(0x1fbf8f), Palette.hex(0x1a8fe3), Palette.hex(0x0c59a4), Palette.hex(0x37c6d0), Palette.hex(0x1fbf8f)], center: .center))
          .frame(width: 36, height: 36).frame(width: 56, height: 56)
        ZStack(alignment: .bottom) {
          WinFolder(tint: Palette.hex(0xf2b33d)).frame(width: 38, height: 32).frame(width: 56, height: 56)
          Capsule().fill(Palette.hex(0x2b6cd4)).frame(width: 18, height: 4).offset(y: -2)
        }
        RoundedRectangle(cornerRadius: 7).fill(LinearGradient(colors: [Palette.hex(0x3b8cf0), Palette.hex(0x1d5fc9)], startPoint: .top, endPoint: .bottom))
          .frame(width: 34, height: 34).overlay(Image(systemName: "bag.fill").font(.system(size: 17)).foregroundStyle(.white)).frame(width: 56, height: 56)
      }
      HStack(spacing: 18) {
        Spacer()
        Image(systemName: "chevron.up").font(.system(size: 17, weight: .medium))
        Image(systemName: "wifi").font(.system(size: 20, weight: .medium))
        Image(systemName: "speaker.wave.2.fill").font(.system(size: 20, weight: .medium))
        Image(systemName: "battery.75percent").font(.system(size: 22, weight: .medium))
        VStack(alignment: .trailing, spacing: 0) {
          Text("10:24 AM").styled(TStyle(size: 18, weight: 450, color: ink))
          Text("12/13/2026").styled(TStyle(size: 18, weight: 450, color: ink))
        }
        .padding(.trailing, 24)
      }
      .foregroundStyle(ink)
    }
    .frame(width: DesktopSize.w, height: 72)
  }
}

struct StartGlyph: View {
  var size: CGFloat
  var body: some View {
    let g = size * 0.06, q = (size - g) / 2
    let fill = LinearGradient(colors: [Palette.hex(0x3fb1ff), Palette.hex(0x0a63d6)], startPoint: .topLeading, endPoint: .bottomTrailing)
    VStack(spacing: g) {
      HStack(spacing: g) { RoundedRectangle(cornerRadius: q * 0.12).fill(fill).frame(width: q, height: q); RoundedRectangle(cornerRadius: q * 0.12).fill(fill).frame(width: q, height: q) }
      HStack(spacing: g) { RoundedRectangle(cornerRadius: q * 0.12).fill(fill).frame(width: q, height: q); RoundedRectangle(cornerRadius: q * 0.12).fill(fill).frame(width: q, height: q) }
    }
    .frame(width: size, height: size)
  }
}

struct WinFolder: View {
  var tint: Color
  var body: some View {
    GeometryReader { g in
      let w = g.size.width, h = g.size.height
      ZStack(alignment: .topLeading) {
        UnevenRoundedRectangle(topLeadingRadius: h * 0.1, bottomLeadingRadius: h * 0.1, bottomTrailingRadius: h * 0.1, topTrailingRadius: h * 0.1)
          .fill(Palette.hex(0xe0a526)).frame(width: w * 0.5, height: h * 0.4)
        RoundedRectangle(cornerRadius: h * 0.1).fill(Palette.hex(0xf2b33d)).frame(width: w, height: h * 0.82).offset(y: h * 0.18)
        RoundedRectangle(cornerRadius: h * 0.05).fill(tint).frame(width: w * 0.34, height: h * 0.3).offset(x: w * 0.33, y: h * 0.48)
      }
    }
  }
}
