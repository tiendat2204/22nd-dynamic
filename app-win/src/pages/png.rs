//! A tiny PNG writer: 8-bit RGBA, no filtering, *stored* (uncompressed)
//! deflate blocks.
//!
//! The island's `ImageSurface` takes encoded image bytes (it decodes with WIC),
//! while the shell hands out file icons as raw pixels. Icons are small and few,
//! so an uncompressed PNG is the simplest bridge: no extra COM encoder, no
//! dependency, and it is plain enough to unit-test byte for byte.

/// CRC-32 (the PNG / zlib polynomial), bitwise: only the 12 bytes of chunk
/// headers and the image data pass through it once per icon.
fn crc32(parts: &[&[u8]]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for part in parts {
        for &b in *part {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
    }
    !crc
}

/// Adler-32 of `data` (the zlib trailer).
fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 bytes can be summed before the 32-bit accumulators could overflow.
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += u32::from(x);
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(&[kind, data]).to_be_bytes());
}

/// Encode `width × height` straight-alpha RGBA pixels (`rgba.len() == w·h·4`).
///
/// # Panics
/// If the buffer length does not match the size, or a dimension is zero.
pub fn encode_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    assert!(width > 0 && height > 0, "empty image");
    assert_eq!(rgba.len(), width as usize * height as usize * 4, "pixel buffer size");

    // Raw scanlines, each with a leading filter byte (0 = none).
    let stride = width as usize * 4;
    let mut raw = Vec::with_capacity((stride + 1) * height as usize);
    for row in rgba.chunks_exact(stride) {
        raw.push(0);
        raw.extend_from_slice(row);
    }

    // zlib stream: header, stored blocks of at most 65 535 bytes, Adler-32.
    let mut z = Vec::with_capacity(raw.len() + raw.len() / 65_535 * 5 + 16);
    z.extend_from_slice(&[0x78, 0x01]);
    let mut blocks = raw.chunks(65_535).peekable();
    while let Some(block) = blocks.next() {
        z.push(u8::from(blocks.peek().is_none())); // BFINAL, BTYPE = 00 (stored)
        let len = block.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = Vec::with_capacity(z.len() + 64);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit, RGBA, deflate, no filter, no interlace
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// BGRA (the Windows bitmap order) to RGBA, in place of a copy.
pub fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut out = bgra.to_vec();
    for px in out.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    out
}

/// Premultiplied BGRA to straight RGBA (what PNG stores).
pub fn unpremultiply_bgra(bgra: &[u8]) -> Vec<u8> {
    let mut out = bgra_to_rgba(bgra);
    for px in out.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_and_adler_known_values() {
        // The classic check strings.
        assert_eq!(crc32(&[b"123456789"]), 0xCBF4_3926);
        assert_eq!(crc32(&[b"1234", b"56789"]), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(adler32(&[]), 1);
    }

    #[test]
    fn one_pixel_png_is_byte_exact() {
        let png = encode_rgba(1, 1, &[255, 0, 0, 255]);
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        // IHDR: length 13, then 1 × 1, 8-bit RGBA.
        assert_eq!(&png[8..16], &[0, 0, 0, 13, b'I', b'H', b'D', b'R']);
        assert_eq!(&png[16..29], &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
        // The file ends with an empty IEND chunk and its CRC.
        assert_eq!(&png[png.len() - 12..], &[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
    }

    #[test]
    fn large_image_uses_several_stored_blocks() {
        let (w, h) = (150u32, 150u32); // 150 · (600 + 1) = 90 150 bytes: two blocks
        let png = encode_rgba(w, h, &vec![7u8; (w * h * 4) as usize]);
        assert!(png.len() > 90_150);
        assert!(png.len() < 90_150 + 200);
    }

    #[test]
    #[should_panic(expected = "pixel buffer size")]
    fn wrong_buffer_size_panics() {
        encode_rgba(2, 2, &[0; 4]);
    }

    #[test]
    fn channel_conversions() {
        assert_eq!(bgra_to_rgba(&[1, 2, 3, 4]), [3, 2, 1, 4]);
        // Half-transparent premultiplied white → straight white at alpha 128.
        assert_eq!(unpremultiply_bgra(&[128, 128, 128, 128]), [255, 255, 255, 128]);
        // Opaque and fully transparent pixels are left alone.
        assert_eq!(unpremultiply_bgra(&[10, 20, 30, 255]), [30, 20, 10, 255]);
        assert_eq!(unpremultiply_bgra(&[0, 0, 0, 0]), [0, 0, 0, 0]);
    }

    /// The real proof: WIC (the decoder `ImageSurface` uses) reads it back.
    #[test]
    fn wic_decodes_what_we_encode() {
        use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory, WICDecodeMetadataCacheOnDemand};
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
        let (w, h) = (3u32, 2u32);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| [i as u8 * 40, 100, 200, 255 - i as u8 * 10]).collect();
        let png = encode_rgba(w, h, &rgba);
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let stream = wic.CreateStream().unwrap();
            stream.InitializeFromMemory(&png).unwrap();
            let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).unwrap();
            let frame = decoder.GetFrame(0).unwrap();
            let (mut dw, mut dh) = (0u32, 0u32);
            frame.GetSize(&mut dw, &mut dh).unwrap();
            assert_eq!((dw, dh), (w, h));
            // Pixels survive (the frame is RGBA already: copy as is).
            let mut back = vec![0u8; rgba.len()];
            let fmt = frame.GetPixelFormat().unwrap();
            if fmt == windows::Win32::Graphics::Imaging::GUID_WICPixelFormat32bppRGBA {
                frame.CopyPixels(std::ptr::null(), w * 4, &mut back).unwrap();
                assert_eq!(back, rgba);
            }
        }
    }
}
