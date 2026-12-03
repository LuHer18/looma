// Draws looma's icons. Run from the repo root: `swift assets/make_icons.swift`
// (`--iconset DIR` instead writes the macOS .iconset sizes, for .icns)
//   assets/icon.png  app / Dock icon (256 px): white "L" crop corner and a lime
//                    accent corner on graphite
//   assets/tray.png  menu bar template (36 px = 18 pt @2x): the same mark in
//                    black on transparent (macOS tints it; Linux recolours it)
import AppKit

func lPath(_ r: CGRect, width w: CGFloat) -> NSBezierPath {
    let p = NSBezierPath(); p.lineWidth = w; p.lineCapStyle = .round; p.lineJoinStyle = .round
    let rad = w * 0.9
    p.move(to: CGPoint(x: r.minX, y: r.maxY))
    p.line(to: CGPoint(x: r.minX, y: r.minY + rad))
    p.curve(to: CGPoint(x: r.minX + rad, y: r.minY), controlPoint1: CGPoint(x: r.minX, y: r.minY), controlPoint2: CGPoint(x: r.minX, y: r.minY))
    p.line(to: CGPoint(x: r.maxX, y: r.minY))
    return p
}

func corner(_ c: CGPoint, arm: CGFloat, width w: CGFloat) -> NSBezierPath {
    let p = NSBezierPath(); p.lineWidth = w; p.lineCapStyle = .round; p.lineJoinStyle = .round
    let rad = w * 0.7
    p.move(to: CGPoint(x: c.x - arm, y: c.y))
    p.line(to: CGPoint(x: c.x - rad, y: c.y))
    p.curve(to: CGPoint(x: c.x, y: c.y - rad), controlPoint1: c, controlPoint2: c)
    p.line(to: CGPoint(x: c.x, y: c.y - arm))
    return p
}

func rgb(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat) -> NSColor {
    NSColor(srgbRed: r / 255, green: g / 255, blue: b / 255, alpha: 1)
}

func render(_ px: Int, _ draw: (CGFloat) -> Void) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8,
                               samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                               colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    draw(CGFloat(px))
    NSGraphicsContext.restoreGraphicsState()
    return rep.representation(using: .png, properties: [:])!
}

func drawApp(_ s: CGFloat) {
    let r = CGRect(x: s * 0.1, y: s * 0.1, width: s * 0.8, height: s * 0.8)
    let shape = NSBezierPath(roundedRect: r, xRadius: r.width * 0.225, yRadius: r.width * 0.225)
    NSGradient(colors: [rgb(55, 55, 62), rgb(20, 20, 24)])!.draw(in: shape, angle: -60)
    let l = CGRect(x: r.minX + s * 0.25, y: r.minY + s * 0.22, width: s * 0.30, height: s * 0.40)
    NSGraphicsContext.saveGraphicsState()
    let sh = NSShadow()
    sh.shadowColor = NSColor(white: 0, alpha: 0.3); sh.shadowOffset = NSSize(width: 0, height: -s * 0.012); sh.shadowBlurRadius = s * 0.03
    sh.set()
    NSColor.white.setStroke(); lPath(l, width: s * 0.11).stroke()
    NSGraphicsContext.restoreGraphicsState()
    rgb(190, 242, 100).setStroke()
    corner(CGPoint(x: r.maxX - s * 0.2, y: r.maxY - s * 0.2), arm: s * 0.13, width: s * 0.055).stroke()
}

let args = CommandLine.arguments
if let i = args.firstIndex(of: "--iconset"), i + 1 < args.count {
    let dir = URL(fileURLWithPath: args[i + 1])
    try! FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    for pt in [16, 32, 128, 256, 512] {
        try! render(pt, drawApp).write(to: dir.appendingPathComponent("icon_\(pt)x\(pt).png"))
        try! render(pt * 2, drawApp).write(to: dir.appendingPathComponent("icon_\(pt)x\(pt)@2x.png"))
    }
    print("wrote \(dir.path)")
    exit(0)
}

let app = render(256, drawApp)

/// How much of the 18 pt menu bar slot the mark fills (1 = edge to edge).
let trayScale: CGFloat = 0.72

let tray = render(36) { s in
    // Draw the mark in a box shrunk around the centre so it sits at the same
    // optical size as the system's menu bar icons.
    let t = NSAffineTransform()
    t.translateX(by: s * (1 - trayScale) / 2, yBy: s * (1 - trayScale) / 2)
    t.scale(by: trayScale)
    t.concat()
    NSColor.black.setStroke()
    lPath(CGRect(x: s * 0.2, y: s * 0.16, width: s * 0.42, height: s * 0.56), width: s * 0.17).stroke()
    corner(CGPoint(x: s - s * 0.14, y: s - s * 0.12), arm: s * 0.26, width: s * 0.11).stroke()
}

try! app.write(to: URL(fileURLWithPath: "assets/icon.png"))
try! tray.write(to: URL(fileURLWithPath: "assets/tray.png"))
print("wrote assets/icon.png and assets/tray.png")
