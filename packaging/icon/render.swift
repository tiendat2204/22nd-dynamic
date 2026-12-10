// Rasterises packaging/icon/AppIcon.svg with AppKit (CoreSVG); no third-party tools.
//   swift render.swift png <in.svg> <out.png> <size>   full 1024 canvas scaled to size×size
//   swift render.swift ico <in.svg> <out.ico>          Windows icon (16–256 px)
//
// The macOS canvas keeps a transparent margin around the squircle for the drop
// shadow. Windows icons are drawn edge to edge, so the .ico is rendered from a
// square crop around the body (x/y 100–924) with 3% padding. Entries below
// 256 px are classic 32-bit BMP DIBs (every shell version reads them); the
// 256 px entry is PNG-compressed, as Windows itself does.
import AppKit

let args = CommandLine.arguments
guard args.count >= 4, let svg = NSImage(contentsOf: URL(fileURLWithPath: args[2])) else {
    FileHandle.standardError.write("usage: render.swift png <in.svg> <out.png> <size> | ico <in.svg> <out.ico>\n".data(using: .utf8)!)
    exit(2)
}
let canvas: CGFloat = 1024
let sRGB = CGColorSpace(name: CGColorSpace.sRGB)!

/// Renders the source rectangle `src` (in 1024-canvas units, y down) into an n×n bitmap.
func render(_ n: Int, src: CGRect = CGRect(x: 0, y: 0, width: 1024, height: 1024)) -> CGImage {
    let ctx = CGContext(data: nil, width: n, height: n, bitsPerComponent: 8, bytesPerRow: 0, space: sRGB,
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.interpolationQuality = .high
    let k = CGFloat(n) / src.width
    // AppKit draws y-up: place the whole canvas so that `src` fills the bitmap.
    let dst = NSRect(x: -src.minX * k, y: -(canvas - src.maxY) * k, width: canvas * k, height: canvas * k)
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: false)
    svg.draw(in: dst)
    NSGraphicsContext.restoreGraphicsState()
    return ctx.makeImage()!
}

func png(_ img: CGImage) -> Data {
    NSBitmapImageRep(cgImage: img).representation(using: .png, properties: [:])!
}

/// ICO image entry as a DIB: BITMAPINFOHEADER + bottom-up straight-alpha BGRA + 1-bpp AND mask.
func bmp(_ img: CGImage) -> Data {
    let w = img.width, h = img.height
    var px = [UInt8](repeating: 0, count: w * h * 4)
    let ctx = CGContext(data: &px, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: sRGB,
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.draw(img, in: CGRect(x: 0, y: 0, width: w, height: h))
    var d = Data()
    func u32(_ v: Int) { var x = UInt32(truncatingIfNeeded: v).littleEndian; d.append(Data(bytes: &x, count: 4)) }
    func u16(_ v: Int) { var x = UInt16(truncatingIfNeeded: v).littleEndian; d.append(Data(bytes: &x, count: 2)) }
    u32(40); u32(w); u32(h * 2); u16(1); u16(32); u32(0); u32(w * h * 4); u32(0); u32(0); u32(0); u32(0)
    // CGContext rows run top-down in memory; DIB rows run bottom-up.
    for y in (0..<h).reversed() {
        for x in 0..<w {
            let i = (y * w + x) * 4
            let a = px[i + 3]
            func un(_ c: UInt8) -> UInt8 { a == 0 ? 0 : UInt8(min(255, (Int(c) * 255 + Int(a) / 2) / Int(a))) }
            d.append(contentsOf: [un(px[i + 2]), un(px[i + 1]), un(px[i]), a])
        }
    }
    d.append(Data(count: ((w + 31) / 32) * 4 * h)) // AND mask: alpha carries transparency
    return d
}

switch args[1] {
case "png" where args.count == 5:
    try! png(render(Int(args[4])!)).write(to: URL(fileURLWithPath: args[3]))
case "ico":
    let pad = 824 * 0.03
    let crop = CGRect(x: 100 - pad, y: 100 - pad, width: 824 + 2 * pad, height: 824 + 2 * pad)
    let entries = [16, 20, 24, 32, 40, 48, 64, 256].map { n -> (Int, Data) in
        let img = render(n, src: crop)
        return (n, n >= 256 ? png(img) : bmp(img))
    }
    var out = Data()
    func u16(_ v: Int) { var x = UInt16(v).littleEndian; out.append(Data(bytes: &x, count: 2)) }
    func u32(_ v: Int) { var x = UInt32(v).littleEndian; out.append(Data(bytes: &x, count: 4)) }
    u16(0); u16(1); u16(entries.count)
    var offset = 6 + 16 * entries.count
    for (n, data) in entries {
        let dim = UInt8(n >= 256 ? 0 : n) // 0 means 256 in the directory
        out.append(contentsOf: [dim, dim, 0, 0]); u16(1); u16(32); u32(data.count); u32(offset)
        offset += data.count
    }
    for (_, data) in entries { out.append(data) }
    try! out.write(to: URL(fileURLWithPath: args[3]))
default:
    FileHandle.standardError.write("unknown mode \(args[1])\n".data(using: .utf8)!)
    exit(2)
}
