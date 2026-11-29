// Renders the VibeMic Console app icon in the faceplate's own materials: an aluminum
// body, the OLED panel, its status LED and the orange push-to-talk key with the mic.
// The Dock icon follows the microphone, so there is one image per state:
//
//   idle       green LED                          (ready to record)
//   recording  red LED, red halo around the key   (the microphone is live)
//   busy       amber LED                          (transcribing)
//
// Colors and shadows are desktop-gpui/src/faceplate.rs's (and desktop/ui/styles.css's),
// scaled up from the 54 px key to a 400 px one.
//
//   xcrun swiftc -O -target arm64-apple-macosx14.0 script/render_console_icons.swift -o build/render-console-icons
//   build/render-console-icons desktop-gpui/assets
//
// Writes dock-idle.png, dock-recording.png, dock-busy.png (512 px, embedded by the app
// and set as the Dock icon at runtime) and icon.icns (the idle state, every size) for the
// app bundle.

import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

enum State: String, CaseIterable {
    case idle, recording, busy
}

// Faceplate palette.
let ALU_0: UInt32 = 0xf5f4f0
let ALU_1: UInt32 = 0xe6e5e0
let ALU_2: UInt32 = 0xd9d8d2
let ALU_EDGE: UInt32 = 0xb7b6ae
let OLED_0: UInt32 = 0x08090b
let OLED_1: UInt32 = 0x101216
let SIGNAL: UInt32 = 0xff4d00
let SIGNAL_HOT: UInt32 = 0xff6a26
let SIGNAL_DEEP: UInt32 = 0xcf3a00
let GREEN: UInt32 = 0x2fd67b
let RED: UInt32 = 0xff3b30
let AMBER: UInt32 = 0xffb000

let srgb = CGColorSpace(name: CGColorSpace.sRGB)!

func color(_ hex: UInt32, _ alpha: CGFloat = 1) -> CGColor {
    CGColor(
        colorSpace: srgb,
        components: [
            CGFloat((hex >> 16) & 0xff) / 255, CGFloat((hex >> 8) & 0xff) / 255,
            CGFloat(hex & 0xff) / 255, alpha,
        ])!
}

func gradient(_ stops: [(UInt32, CGFloat, CGFloat)]) -> CGGradient {
    CGGradient(
        colorsSpace: srgb, colors: stops.map { color($0.0, $0.2) } as CFArray,
        locations: stops.map { $0.1 })!
}

/// The macOS icon outline: a superellipse (n = 5) in Apple's 824 pt grid square, which
/// meets the continuous-corner shape at its 45° point and keeps the curvature continuous.
func squircle(_ rect: CGRect, exponent n: CGFloat = 5) -> CGPath {
    let path = CGMutablePath()
    let (a, b) = (rect.width / 2, rect.height / 2)
    let steps = 720
    for i in 0...steps {
        let t = CGFloat(i) / CGFloat(steps) * 2 * .pi
        let (c, s) = (cos(t), sin(t))
        let x = rect.midX + a * copysign(pow(abs(c), 2 / n), c)
        let y = rect.midY + b * copysign(pow(abs(s), 2 / n), s)
        i == 0 ? path.move(to: CGPoint(x: x, y: y)) : path.addLine(to: CGPoint(x: x, y: y))
    }
    path.closeSubpath()
    return path
}

/// Draws in a 1024 × 1024 design space with a top-left origin, whatever the pixel size.
final class Canvas {
    let ctx: CGContext
    let k: CGFloat

    init(pixels: Int) {
        ctx = CGContext(
            data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
            space: srgb, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        k = CGFloat(pixels) / 1024
        ctx.translateBy(x: 0, y: CGFloat(pixels))
        ctx.scaleBy(x: k, y: -k)
        ctx.setShouldAntialias(true)
        ctx.interpolationQuality = .high
    }

    /// Shadow offsets and blur live in device space: scale them, and flip y so a
    /// positive `dy` falls downward as in CSS.
    func shadow(dx: CGFloat = 0, dy: CGFloat, blur: CGFloat, _ c: CGColor) {
        ctx.setShadow(offset: CGSize(width: dx * k, height: -dy * k), blur: blur * k, color: c)
    }

    func fill(_ path: CGPath, _ c: CGColor) {
        ctx.addPath(path)
        ctx.setFillColor(c)
        ctx.fillPath()
    }

    /// CSS `box-shadow: inset …`: a shadow cast inward from the outline, clipped to it.
    func insetShadow(_ path: CGPath, dx: CGFloat = 0, dy: CGFloat, blur: CGFloat, _ c: CGColor) {
        ctx.saveGState()
        ctx.addPath(path)
        ctx.clip()
        let frame = CGMutablePath()
        frame.addRect(path.boundingBox.insetBy(dx: -blur * 4 - 400, dy: -blur * 4 - 400))
        frame.addPath(path)
        shadow(dx: dx, dy: dy, blur: blur, c)
        ctx.addPath(frame)
        ctx.setFillColor(color(0x000000))
        ctx.fillPath(using: .evenOdd)
        ctx.restoreGState()
    }

    /// CSS linear-gradient(angle, …) over `rect`, clipped to `path`.
    func linear(_ path: CGPath, rect: CGRect, angle: CGFloat, _ g: CGGradient) {
        let r = angle * .pi / 180
        let (dx, dy) = (sin(r), -cos(r))
        let half = (abs(rect.width * sin(r)) + abs(rect.height * cos(r))) / 2
        // CSS y grows downward; the design space does too.
        let dir = CGPoint(x: dx, y: -dy)
        let c = CGPoint(x: rect.midX, y: rect.midY)
        ctx.saveGState()
        ctx.addPath(path)
        ctx.clip()
        ctx.drawLinearGradient(
            g, start: CGPoint(x: c.x - dir.x * half, y: c.y - dir.y * half),
            end: CGPoint(x: c.x + dir.x * half, y: c.y + dir.y * half),
            options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
        ctx.restoreGState()
    }

    /// CSS radial-gradient(rx ry at cx cy, …) in `rect`'s fractions, clipped to `path`.
    func radial(_ path: CGPath, rect: CGRect, center: CGPoint, radius: CGSize, _ g: CGGradient) {
        ctx.saveGState()
        ctx.addPath(path)
        ctx.clip()
        ctx.translateBy(
            x: rect.minX + center.x * rect.width, y: rect.minY + center.y * rect.height)
        ctx.scaleBy(x: radius.width * rect.width, y: radius.height * rect.height)
        ctx.drawRadialGradient(
            g, startCenter: .zero, startRadius: 0, endCenter: .zero, endRadius: 1,
            options: [.drawsAfterEndLocation])
        ctx.restoreGState()
    }

    func image() -> CGImage { ctx.makeImage()! }
}

func circle(_ center: CGPoint, _ r: CGFloat) -> CGPath {
    CGPath(ellipseIn: CGRect(x: center.x - r, y: center.y - r, width: 2 * r, height: 2 * r), transform: nil)
}

func roundedRect(_ rect: CGRect, _ r: CGFloat) -> CGPath {
    CGPath(roundedRect: rect, cornerWidth: r, cornerHeight: r, transform: nil)
}

/// The faceplate's mic glyph (lucide "mic", 24-unit grid, stroke 1.9) at `origin`, `unit` px per unit.
func micGlyph(origin: CGPoint, unit u: CGFloat) -> CGPath {
    let p = CGMutablePath()
    func pt(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: origin.x + x * u, y: origin.y + y * u) }
    p.addRoundedRect(in: CGRect(origin: pt(9, 3), size: CGSize(width: 6 * u, height: 12 * u)), cornerWidth: 3 * u, cornerHeight: 3 * u)
    p.move(to: pt(5, 10))
    p.addLine(to: pt(5, 12))
    // a7 7 0 0 0 14 0: the lower half circle around (12, 12).
    p.addArc(center: pt(12, 12), radius: 7 * u, startAngle: .pi, endAngle: 0, clockwise: true)
    p.addLine(to: pt(19, 10))
    p.move(to: pt(12, 19))
    p.addLine(to: pt(12, 22))
    p.move(to: pt(9, 22))
    p.addLine(to: pt(15, 22))
    return p
}

func render(_ state: State, pixels: Int) -> CGImage {
    let cv = Canvas(pixels: pixels)
    let ctx = cv.ctx

    // ---- Aluminum body ----
    let bodyRect = CGRect(x: 100, y: 100, width: 824, height: 824)
    let body = squircle(bodyRect)
    ctx.saveGState()
    cv.shadow(dy: 14, blur: 30, color(0x0f0d0a, 0.32))
    cv.fill(body, color(ALU_1))
    ctx.restoreGState()
    ctx.saveGState()
    cv.shadow(dy: 2, blur: 3, color(0x0f0d0a, 0.22))
    cv.fill(body, color(ALU_1))
    ctx.restoreGState()
    // body { background: radial-gradient(120% 90% at 50% -10%, #f1f0ec, alu-1 46%, alu-2) }
    cv.radial(
        body, rect: bodyRect, center: CGPoint(x: 0.5, y: -0.1), radius: CGSize(width: 1.2, height: 0.9),
        gradient([(0xf1f0ec, 0, 1), (ALU_1, 0.46, 1), (ALU_2, 1, 1)]))
    cv.insetShadow(body, dy: 4, blur: 3, color(0xffffff, 0.9))
    cv.insetShadow(body, dy: -6, blur: 10, color(0x000000, 0.14))
    ctx.saveGState()
    ctx.addPath(body)
    ctx.setStrokeColor(color(ALU_EDGE, 0.55))
    ctx.setLineWidth(2)
    ctx.strokePath()
    ctx.restoreGState()

    // ---- OLED panel ----
    let panelRect = bodyRect.insetBy(dx: 66, dy: 66)
    let panel = roundedRect(panelRect, 132)
    // .oled { box-shadow: 0 2px 3px rgba(255,255,255,.5), 0 10px 24px …, 0 2px 6px … }
    ctx.saveGState()
    cv.shadow(dy: 5, blur: 6, color(0xffffff, 0.7))
    cv.fill(panel, color(OLED_0))
    ctx.restoreGState()
    ctx.saveGState()
    cv.shadow(dy: 14, blur: 30, color(0x0f0d0a, 0.30))
    cv.fill(panel, color(OLED_0))
    ctx.restoreGState()
    cv.linear(panel, rect: panelRect, angle: 160, gradient([(OLED_1, 0, 1), (OLED_0, 0.6, 1), (0x050607, 1, 1)]))

    ctx.saveGState()
    ctx.addPath(panel)
    ctx.clip()

    // ---- Push-to-talk key ----
    let keyCenter = CGPoint(x: 512, y: 556)
    let keyR: CGFloat = 196
    let key = circle(keyCenter, keyR)
    let keyRect = key.boundingBox
    if state == .recording {
        // .ptt-round.recording: 0 0 0 3px rgba(255,59,48,.32), 0 0 16px rgba(255,59,48,.55).
        // On the dark panel a 32 % ring reads as maroon, so the halo is lit up here: a
        // wide bloom, a tighter glow, then the ring itself.
        let ring = circle(keyCenter, keyR + 24)
        for (blur, alpha) in [(CGFloat(220), CGFloat(0.9)), (90, 1.0)] {
            ctx.saveGState()
            cv.shadow(dy: 0, blur: blur, color(RED, alpha))
            cv.fill(ring, color(RED, 0.9))
            ctx.restoreGState()
        }
        cv.fill(ring, color(0xff5a4f))
    } else {
        // 0 3px 7px rgba(0,0,0,.4)
        ctx.saveGState()
        cv.shadow(dy: 22, blur: 48, color(0x000000, 0.55))
        cv.fill(key, color(SIGNAL_DEEP))
        ctx.restoreGState()
    }
    cv.fill(key, color(SIGNAL_DEEP))
    // ptt_face: radial-gradient(120% at 32% 26%, hot, signal 46%, deep)
    let keyFace = circle(keyCenter, keyR - 6)
    cv.radial(
        keyFace, rect: keyRect, center: CGPoint(x: 0.32, y: 0.26), radius: CGSize(width: 1.2, height: 1.2),
        gradient([(SIGNAL_HOT, 0, 1), (SIGNAL, 0.46, 1), (SIGNAL_DEEP, 1, 1)]))
    cv.insetShadow(keyFace, dy: 7, blur: 4, color(0xffffff, 0.45))
    cv.insetShadow(keyFace, dy: -22, blur: 40, color(0x000000, 0.30))

    // Mic glyph with `drop-shadow(0 1px 1px rgba(0,0,0,.35))`.
    let unit: CGFloat = 7.4
    let glyph = micGlyph(
        origin: CGPoint(x: keyCenter.x - 12 * unit, y: keyCenter.y - 12 * unit), unit: unit)
    ctx.saveGState()
    cv.shadow(dy: 7, blur: 8, color(0x000000, 0.4))
    ctx.addPath(glyph)
    ctx.setStrokeColor(color(0xffffff))
    ctx.setLineWidth(1.9 * unit)
    ctx.setLineCap(.round)
    ctx.setLineJoin(.round)
    ctx.strokePath()
    ctx.restoreGState()

    // ---- Status LED ----
    let (ledColor, glowAlpha, glowBlur): (UInt32, CGFloat, CGFloat) =
        switch state {
        case .idle: (GREEN, 0.8, 46)
        case .recording: (RED, 0.95, 70)
        case .busy: (AMBER, 0.85, 52)
        }
    let ledCenter = CGPoint(x: panelRect.minX + 100, y: panelRect.minY + 100)
    let ledR: CGFloat = 34
    // .led: 0 0 0 2px rgba(0,0,0,.35) bezel, 0 0 9px glow
    cv.fill(circle(ledCenter, ledR + 8), color(0x000000, 0.35))
    ctx.saveGState()
    cv.shadow(dy: 0, blur: glowBlur, color(ledColor, glowAlpha))
    cv.fill(circle(ledCenter, ledR), color(ledColor))
    ctx.restoreGState()
    // A glass highlight, so the LED reads as a lamp rather than a dot.
    cv.radial(
        circle(ledCenter, ledR), rect: circle(ledCenter, ledR).boundingBox,
        center: CGPoint(x: 0.36, y: 0.3), radius: CGSize(width: 0.55, height: 0.55),
        gradient([(0xffffff, 0, 0.7), (0xffffff, 1, 0)]))

    // .oled::before sheen: linear-gradient(115deg, rgba(255,255,255,.07), .02 22%, transparent 40%)
    cv.linear(
        panel, rect: panelRect, angle: 115,
        gradient([(0xffffff, 0, 0.07), (0xffffff, 0.22, 0.02), (0xffffff, 0.40, 0)]))
    ctx.restoreGState()

    // .oled { border: 1px solid #0c0d0f; box-shadow: 0 -1px 2px rgba(0,0,0,.25) inset }
    cv.insetShadow(panel, dy: -3, blur: 6, color(0x000000, 0.5))
    ctx.saveGState()
    ctx.addPath(panel)
    ctx.setStrokeColor(color(0x0c0d0f))
    ctx.setLineWidth(4)
    ctx.strokePath()
    ctx.restoreGState()

    return cv.image()
}

func writePNG(_ image: CGImage, _ url: URL) {
    let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)!
    CGImageDestinationAddImage(dest, image, nil)
    precondition(CGImageDestinationFinalize(dest), "could not write \(url.path)")
}

let out = URL(fileURLWithPath: CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : ".")
try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
for state in State.allCases {
    writePNG(render(state, pixels: 512), out.appendingPathComponent("dock-\(state.rawValue).png"))
}

let iconset = FileManager.default.temporaryDirectory.appendingPathComponent("vibemic-console.iconset")
try? FileManager.default.removeItem(at: iconset)
try FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)
for size in [16, 32, 128, 256, 512] {
    writePNG(render(.idle, pixels: size), iconset.appendingPathComponent("icon_\(size)x\(size).png"))
    writePNG(render(.idle, pixels: size * 2), iconset.appendingPathComponent("icon_\(size)x\(size)@2x.png"))
}
let iconutil = Process()
iconutil.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
iconutil.arguments = ["-c", "icns", iconset.path, "-o", out.appendingPathComponent("icon.icns").path]
try iconutil.run()
iconutil.waitUntilExit()
precondition(iconutil.terminationStatus == 0, "iconutil failed")
try? FileManager.default.removeItem(at: iconset)
print("wrote dock-{idle,recording,busy}.png and icon.icns to \(out.path)")
