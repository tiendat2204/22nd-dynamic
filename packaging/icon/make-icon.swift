// Renders the 22nd Dynamic app icon (1024×1024 PNG) with CoreGraphics.
//   swift packaging/icon/make-icon.swift <out.png>
// Original artwork: a dark squircle on the macOS icon grid with a glossy black
// "island" capsule, a glass rim, and a soft accent glow.
import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

let S: CGFloat = 1024
let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "AppIcon-1024.png"

let cs = CGColorSpace(name: CGColorSpace.displayP3)!
let ctx = CGContext(data: nil, width: Int(S), height: Int(S), bitsPerComponent: 8, bytesPerRow: 0,
                    space: cs, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
// Top-left origin, y down.
ctx.translateBy(x: 0, y: S)
ctx.scaleBy(x: 1, y: -1)

func rgb(_ r: CGFloat, _ g: CGFloat, _ b: CGFloat, _ a: CGFloat = 1) -> CGColor {
    CGColor(colorSpace: cs, components: [r, g, b, a])!
}
func gradient(_ stops: [(CGFloat, CGColor)]) -> CGGradient {
    CGGradient(colorsSpace: cs, colors: stops.map { $0.1 } as CFArray, locations: stops.map { $0.0 })!
}

/// Rounded rect with continuous (superellipse) corners, like the macOS icon squircle.
/// `e` is how far each corner curve reaches along the edge; `n` its exponent.
func squircle(_ r: CGRect, e: CGFloat, n: CGFloat) -> CGPath {
    let p = CGMutablePath()
    let steps = 72
    let corners: [(CGFloat, CGFloat, CGFloat, CGFloat)] = [
        (r.maxX - e, r.minY + e, 1, -1), // top-right
        (r.maxX - e, r.maxY - e, 1, 1),  // bottom-right
        (r.minX + e, r.maxY - e, -1, 1), // bottom-left
        (r.minX + e, r.minY + e, -1, -1) // top-left
    ]
    for (k, (cx, cy, sx, sy)) in corners.enumerated() {
        for i in 0...steps {
            // walk from the edge entering this corner to the edge leaving it
            var t = CGFloat(i) / CGFloat(steps) * .pi / 2
            if k % 2 == 0 { t = .pi / 2 - t } // alternate direction so the outline is continuous
            let x = cx + sx * e * pow(cos(t), 2 / n)
            let y = cy + sy * e * pow(sin(t), 2 / n)
            let pt = CGPoint(x: x, y: y)
            if k == 0 && i == 0 { p.move(to: pt) } else { p.addLine(to: pt) }
        }
    }
    p.closeSubpath()
    return p
}
func capsule(_ r: CGRect) -> CGPath {
    CGPath(roundedRect: r, cornerWidth: r.height / 2, cornerHeight: r.height / 2, transform: nil)
}

// ---- icon grid: 824×824 body centred on 1024 canvas (macOS 11+ template) ----
let body = CGRect(x: 100, y: 100, width: 824, height: 824)
let bodyPath = squircle(body, e: 300, n: 3.8)

// Drop shadow (part of the macOS template).
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -12), blur: 28, color: rgb(0, 0, 0, 0.45))
ctx.addPath(bodyPath); ctx.setFillColor(rgb(0.05, 0.05, 0.06)); ctx.fillPath()
ctx.restoreGState()

// Body fill: deep graphite, lighter at the top.
ctx.saveGState()
ctx.addPath(bodyPath); ctx.clip()
ctx.drawLinearGradient(gradient([
    (0.0, rgb(0.20, 0.21, 0.25)),
    (0.45, rgb(0.085, 0.09, 0.11)),
    (1.0, rgb(0.03, 0.03, 0.04)),
]), start: CGPoint(x: 512, y: body.minY), end: CGPoint(x: 512, y: body.maxY), options: [])

// Accent aurora: one wide, soft violet→cyan bloom rising from the bottom edge.
ctx.setBlendMode(.screen)
func ellipticalBloom(center: CGPoint, rx: CGFloat, ry: CGFloat, _ stops: [(CGFloat, CGColor)]) {
    ctx.saveGState()
    ctx.translateBy(x: center.x, y: center.y)
    ctx.scaleBy(x: 1, y: ry / rx)
    ctx.drawRadialGradient(gradient(stops), startCenter: .zero, startRadius: 0,
                           endCenter: .zero, endRadius: rx, options: [])
    ctx.restoreGState()
}
ellipticalBloom(center: CGPoint(x: 470, y: 990), rx: 720, ry: 600, [
    (0.0, rgb(0.46, 0.34, 1.0, 0.62)),
    (0.35, rgb(0.32, 0.25, 0.88, 0.30)),
    (0.7, rgb(0.15, 0.15, 0.45, 0.07)),
    (1.0, rgb(0.0, 0.0, 0.0, 0.0)),
])
ellipticalBloom(center: CGPoint(x: 700, y: 990), rx: 440, ry: 320, [
    (0.0, rgb(0.20, 0.85, 1.0, 0.45)),
    (0.5, rgb(0.10, 0.50, 0.9, 0.10)),
    (1.0, rgb(0.0, 0.0, 0.0, 0.0)),
])
ctx.setBlendMode(.normal)
// Faint top sheen so the squircle reads as a lit glass slab.
ellipticalBloom(center: CGPoint(x: 512, y: body.minY), rx: 520, ry: 210, [
    (0.0, rgb(1, 1, 1, 0.07)),
    (1.0, rgb(1, 1, 1, 0.0)),
])
ctx.restoreGState()

// ---- the island ----
let island = CGRect(x: 512 - 250, y: 262, width: 500, height: 150)
let islandPath = capsule(island)

// Accent glow halo around the island (Live-Activity glow).
ctx.saveGState()
ctx.setShadow(offset: .zero, blur: 70, color: rgb(0.45, 0.42, 1.0, 0.75))
ctx.addPath(islandPath); ctx.setFillColor(rgb(0, 0, 0)); ctx.fillPath()
ctx.restoreGState()
ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: -14), blur: 30, color: rgb(0, 0, 0, 0.8))
ctx.addPath(islandPath); ctx.setFillColor(rgb(0, 0, 0)); ctx.fillPath()
ctx.restoreGState()

// Glossy black body.
ctx.saveGState()
ctx.addPath(islandPath); ctx.clip()
ctx.drawLinearGradient(gradient([
    (0.0, rgb(0.10, 0.10, 0.12)),
    (0.5, rgb(0.0, 0.0, 0.0)),
    (1.0, rgb(0.03, 0.03, 0.04)),
]), start: CGPoint(x: 512, y: island.minY), end: CGPoint(x: 512, y: island.maxY), options: [])
// Specular: soft gloss over the upper half, plus an elliptical hotspot.
ctx.drawLinearGradient(gradient([
    (0.0, rgb(1, 1, 1, 0.16)),
    (0.45, rgb(1, 1, 1, 0.02)),
    (0.55, rgb(1, 1, 1, 0.0)),
]), start: CGPoint(x: 512, y: island.minY), end: CGPoint(x: 512, y: island.maxY), options: [])
ellipticalBloom(center: CGPoint(x: island.midX - 40, y: island.minY + 6), rx: 210, ry: 40, [
    (0.0, rgb(1, 1, 1, 0.16)),
    (1.0, rgb(1, 1, 1, 0.0)),
])
ctx.restoreGState()

// Content inside the island: artwork tile on the left, equaliser bars on the right.
let art = CGRect(x: island.minX + 34, y: island.midY - 41, width: 82, height: 82)
ctx.saveGState()
ctx.addPath(CGPath(roundedRect: art, cornerWidth: 22, cornerHeight: 22, transform: nil)); ctx.clip()
ctx.drawLinearGradient(gradient([
    (0.0, rgb(1.0, 0.45, 0.62)),
    (0.5, rgb(0.55, 0.36, 1.0)),
    (1.0, rgb(0.18, 0.72, 1.0)),
]), start: CGPoint(x: art.minX, y: art.minY), end: CGPoint(x: art.maxX, y: art.maxY), options: [])
ctx.drawLinearGradient(gradient([(0, rgb(1, 1, 1, 0.35)), (0.5, rgb(1, 1, 1, 0))]),
    start: CGPoint(x: art.midX, y: art.minY), end: CGPoint(x: art.midX, y: art.maxY), options: [])
ctx.restoreGState()

let bars: [CGFloat] = [0.42, 0.78, 1.0, 0.62, 0.86]
let barW: CGFloat = 14, gap: CGFloat = 11, maxH: CGFloat = 70
let barsX0 = island.maxX - 40 - CGFloat(bars.count) * barW - CGFloat(bars.count - 1) * gap
for (i, h) in bars.enumerated() {
    let bh = maxH * h
    let r = CGRect(x: barsX0 + CGFloat(i) * (barW + gap), y: island.midY - bh / 2, width: barW, height: bh)
    ctx.saveGState()
    ctx.setShadow(offset: .zero, blur: 14, color: rgb(0.5, 0.55, 1.0, 0.8))
    let bp = CGPath(roundedRect: r, cornerWidth: barW / 2, cornerHeight: barW / 2, transform: nil)
    ctx.addPath(bp); ctx.setFillColor(rgb(1, 1, 1)); ctx.fillPath()
    ctx.restoreGState()
    ctx.saveGState()
    ctx.addPath(CGPath(roundedRect: r, cornerWidth: barW / 2, cornerHeight: barW / 2, transform: nil)); ctx.clip()
    ctx.drawLinearGradient(gradient([(0, rgb(0.62, 0.90, 1.0)), (1, rgb(0.60, 0.48, 1.0))]),
        start: CGPoint(x: 0, y: island.midY - maxH / 2), end: CGPoint(x: 0, y: island.midY + maxH / 2), options: [])
    ctx.restoreGState()
}

// Island rim light: thin stroke, bright on top, fading down; plus a glint.
ctx.saveGState()
ctx.addPath(islandPath); ctx.setLineWidth(3); ctx.replacePathWithStrokedPath(); ctx.clip()
ctx.drawLinearGradient(gradient([
    (0.0, rgb(1, 1, 1, 0.55)),
    (0.35, rgb(1, 1, 1, 0.10)),
    (0.7, rgb(0.6, 0.6, 1, 0.05)),
    (1.0, rgb(0.6, 0.7, 1, 0.22)),
]), start: CGPoint(x: 512, y: island.minY), end: CGPoint(x: 512, y: island.maxY), options: [])
ctx.drawRadialGradient(gradient([(0, rgb(1, 1, 1, 0.95)), (1, rgb(1, 1, 1, 0))]),
    startCenter: CGPoint(x: island.minX + 150, y: island.minY), startRadius: 0,
    endCenter: CGPoint(x: island.minX + 150, y: island.minY), endRadius: 90, options: [])
ctx.restoreGState()

// ---- body glass rim ----
ctx.saveGState()
ctx.addPath(bodyPath); ctx.setLineWidth(5); ctx.replacePathWithStrokedPath(); ctx.clip()
ctx.drawLinearGradient(gradient([
    (0.0, rgb(1, 1, 1, 0.38)),
    (0.18, rgb(1, 1, 1, 0.08)),
    (0.8, rgb(1, 1, 1, 0.03)),
    (1.0, rgb(0.55, 0.6, 1, 0.22)),
]), start: CGPoint(x: 512, y: body.minY), end: CGPoint(x: 512, y: body.maxY), options: [])
ctx.drawRadialGradient(gradient([(0, rgb(1, 1, 1, 0.7)), (1, rgb(1, 1, 1, 0))]),
    startCenter: CGPoint(x: 300, y: body.minY), startRadius: 0,
    endCenter: CGPoint(x: 300, y: body.minY), endRadius: 220, options: [])
ctx.restoreGState()

let img = ctx.makeImage()!
let url = URL(fileURLWithPath: out)
let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil)!
CGImageDestinationAddImage(dest, img, nil)
precondition(CGImageDestinationFinalize(dest), "failed to write \(out)")
print("wrote \(out)")
