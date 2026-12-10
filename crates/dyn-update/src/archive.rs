//! A minimal, defensive ZIP reader for the Windows update package
//! (`22nd-Dynamic-windows-x64-<ver>.zip`, written by `build-windows.ps1`
//! with .NET's `ZipFile`: one top-level `22nd Dynamic/` folder, stored or
//! deflated entries).
//!
//! It reads only what that package needs and refuses everything else:
//!
//! - The central directory is the truth (sizes, CRCs, offsets); each local
//!   header must agree on the name. No ZIP64, no multi-disk, no encryption,
//!   methods stored (0) and deflate (8) only, nothing after the end record.
//! - Names: UTF-8, `/` separators, every entry under the one expected top
//!   folder; no absolute paths, `..`, `.`, empty parts, backslashes, drive
//!   letters or `:` (alternate streams), Windows-reserved characters or
//!   device names (`CON`, `NUL`, `COM1`…), trailing dots or spaces; no two
//!   entries that differ only by case; no file where a folder is needed.
//! - Links: an entry marked as a Unix symlink (or any type other than a file
//!   or folder) or with the Windows reparse-point attribute is refused.
//! - Caps: entries, depth, each entry's size and the total, enforced on the
//!   bytes actually inflated (a lying header cannot exceed them), and each
//!   file's CRC-32 must match.
//!
//! [`extract`] writes into a folder it creates itself (refused if the name
//! exists), creates every file with `create_new`, and removes that folder
//! again on any error: nothing outside it is ever touched.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Limits on what an archive may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_entries: usize,
    /// Folders below the top folder.
    pub max_depth: usize,
    pub max_entry: u64,
    pub max_total: u64,
}

/// The update package's limits: a handful of files, the exe well under the cap.
pub const LIMITS: Limits = Limits { max_entries: 64, max_depth: 6, max_entry: 128 * 1024 * 1024, max_total: 256 * 1024 * 1024 };

/// Largest central directory read (64 entries need a few KB).
const MAX_CENTRAL: u64 = 1024 * 1024;
/// End-of-central-directory record, without the comment.
const EOCD_LEN: u64 = 22;
const SIG_EOCD: u32 = 0x0605_4b50;
const SIG_CENTRAL: u32 = 0x0201_4b50;
const SIG_LOCAL: u32 = 0x0403_4b50;

/// Why an archive was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArchiveError {
    Io,
    /// Not a ZIP this reader understands (truncated, inconsistent, trailing data).
    Format,
    Zip64,
    Encrypted,
    /// A compression method other than stored / deflate.
    Method,
    /// An unsafe or unexpected entry name (the name, for the log).
    Name(String),
    /// A symlink, reparse point or special file.
    Link(String),
    /// Two entries for one path (case-insensitive), or a file and a folder.
    Duplicate(String),
    TooMany,
    TooLarge,
    Crc(String),
    /// The destination already exists.
    Exists,
}

/// One entry from the central directory.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    name: String,
    method: u16,
    crc: u32,
    csize: u64,
    usize: u64,
    local: u64,
}

/// A validated entry: its path parts under the top folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryPath {
    pub parts: Vec<String>,
    pub dir: bool,
}

impl EntryPath {
    pub fn to_path(&self, root: &Path) -> PathBuf {
        let mut p = root.to_path_buf();
        for part in &self.parts {
            p.push(part);
        }
        p
    }

    fn key(&self) -> String {
        self.parts.join("/").to_lowercase()
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Windows device names, refused as any part (with or without an extension).
fn reserved_device(part: &str) -> bool {
    let base = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    match base.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => {
            let b = base.as_bytes();
            b.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT")) && b[3].is_ascii_digit()
        }
    }
}

/// One path part is a plain file or folder name on every platform.
fn safe_part(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part.len() <= 255
        && !part.ends_with('.')
        && !part.ends_with(' ')
        && !part.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'))
        && !reserved_device(part)
}

/// Validate entry `name`: it must sit under `top` (the package's one
/// folder). `Ok(None)` for the top folder itself.
pub fn entry_path(name: &str, top: &str, limits: &Limits) -> Result<Option<EntryPath>, ArchiveError> {
    let bad = || ArchiveError::Name(name.chars().take(120).collect());
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains('\0') || name.contains(':') {
        return Err(bad());
    }
    let (body, dir) = match name.strip_suffix('/') {
        Some(b) => (b, true),
        None => (name, false),
    };
    let parts: Vec<&str> = body.split('/').collect();
    if parts.iter().any(|p| !safe_part(p)) {
        return Err(bad());
    }
    if parts.first() != Some(&top) {
        return Err(bad());
    }
    let rest: Vec<String> = parts[1..].iter().map(|s| s.to_string()).collect();
    if rest.is_empty() {
        return if dir { Ok(None) } else { Err(bad()) };
    }
    if rest.len() > limits.max_depth + 1 {
        return Err(bad());
    }
    Ok(Some(EntryPath { parts: rest, dir }))
}

/// Whether the entry's attributes mark anything but a plain file / folder.
fn is_link(made_by: u16, external: u32) -> bool {
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    if external & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return true;
    }
    // Unix (3) and macOS (19) hosts keep the mode in the high half.
    if matches!(made_by >> 8, 3 | 19) {
        let kind = (external >> 16) & 0o170000;
        return kind != 0 && kind != 0o100000 && kind != 0o040000;
    }
    false
}

/// The end record: (entries, central directory offset, size).
fn end_record(f: &mut File, len: u64) -> Result<(usize, u64, u64), ArchiveError> {
    if len < EOCD_LEN {
        return Err(ArchiveError::Format);
    }
    let window = len.min(EOCD_LEN + 0xFFFF);
    let start = len - window;
    f.seek(SeekFrom::Start(start)).map_err(|_| ArchiveError::Io)?;
    let mut tail = vec![0u8; window as usize];
    f.read_exact(&mut tail).map_err(|_| ArchiveError::Io)?;
    let at = (0..=tail.len() - EOCD_LEN as usize)
        .rev()
        .find(|&i| u32_at(&tail, i) == Some(SIG_EOCD))
        .ok_or(ArchiveError::Format)?;
    let r = &tail[at..];
    let field16 = |o: usize| u16_at(r, o).ok_or(ArchiveError::Format);
    let field32 = |o: usize| u32_at(r, o).ok_or(ArchiveError::Format);
    let (disk, cd_disk, on_disk, total) = (field16(4)?, field16(6)?, field16(8)?, field16(10)?);
    let (cd_size, cd_off, comment) = (field32(12)?, field32(16)?, field16(20)?);
    if total == 0xFFFF || on_disk == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_off == 0xFFFF_FFFF {
        return Err(ArchiveError::Zip64);
    }
    // One disk, and the record (with its comment) ends the file.
    if disk != 0 || cd_disk != 0 || on_disk != total || at + EOCD_LEN as usize + comment as usize != tail.len() {
        return Err(ArchiveError::Format);
    }
    let eocd_pos = start + at as u64;
    if u64::from(cd_off) + u64::from(cd_size) > eocd_pos || u64::from(cd_size) > MAX_CENTRAL {
        return Err(ArchiveError::Format);
    }
    Ok((usize::from(total), u64::from(cd_off), u64::from(cd_size)))
}

/// Read and check the central directory: names, links, caps, duplicates.
fn central(f: &mut File, top: &str, limits: &Limits) -> Result<Vec<(Entry, Option<EntryPath>)>, ArchiveError> {
    let len = f.metadata().map_err(|_| ArchiveError::Io)?.len();
    let (count, off, size) = end_record(f, len)?;
    if count > limits.max_entries {
        return Err(ArchiveError::TooMany);
    }
    f.seek(SeekFrom::Start(off)).map_err(|_| ArchiveError::Io)?;
    let mut cd = vec![0u8; size as usize];
    f.read_exact(&mut cd).map_err(|_| ArchiveError::Io)?;
    let mut out = Vec::with_capacity(count);
    let mut at = 0usize;
    let mut total = 0u64;
    for _ in 0..count {
        let h = cd.get(at..at + 46).ok_or(ArchiveError::Format)?;
        let g16 = |o: usize| u16_at(h, o).ok_or(ArchiveError::Format);
        let g32 = |o: usize| u32_at(h, o).ok_or(ArchiveError::Format);
        if g32(0)? != SIG_CENTRAL {
            return Err(ArchiveError::Format);
        }
        let (made_by, flags, method) = (g16(4)?, g16(8)?, g16(10)?);
        let (crc, csize, usize_, nlen, xlen, clen) = (g32(16)?, g32(20)?, g32(24)?, g16(28)?, g16(30)?, g16(32)?);
        let (disk, external, local) = (g16(34)?, g32(38)?, g32(42)?);
        let name_bytes = cd.get(at + 46..at + 46 + usize::from(nlen)).ok_or(ArchiveError::Format)?;
        at += 46 + usize::from(nlen) + usize::from(xlen) + usize::from(clen);
        if csize == 0xFFFF_FFFF || usize_ == 0xFFFF_FFFF || local == 0xFFFF_FFFF || disk == 0xFFFF {
            return Err(ArchiveError::Zip64);
        }
        if disk != 0 {
            return Err(ArchiveError::Format);
        }
        // Bit 0: encrypted; bit 6: strong encryption; bit 13: masked header.
        if flags & (1 | 1 << 6 | 1 << 13) != 0 {
            return Err(ArchiveError::Encrypted);
        }
        if method != 0 && method != 8 {
            return Err(ArchiveError::Method);
        }
        // UTF-8 when flagged (bit 11); otherwise ASCII only (no CP437 guessing).
        let utf8 = flags & (1 << 11) != 0;
        let name = String::from_utf8(name_bytes.to_vec()).map_err(|_| ArchiveError::Name("<not UTF-8>".into()))?;
        if !utf8 && !name.is_ascii() {
            return Err(ArchiveError::Name(name));
        }
        if is_link(made_by, external) {
            return Err(ArchiveError::Link(name));
        }
        let path = entry_path(&name, top, limits)?;
        let dir = name.ends_with('/');
        if dir && (usize_ != 0 || csize != 0) {
            return Err(ArchiveError::Format);
        }
        if u64::from(usize_) > limits.max_entry {
            return Err(ArchiveError::TooLarge);
        }
        total += u64::from(usize_);
        if total > limits.max_total {
            return Err(ArchiveError::TooLarge);
        }
        if u64::from(local) + 30 + u64::from(csize) > off {
            return Err(ArchiveError::Format);
        }
        out.push((Entry { name, method, crc, csize: u64::from(csize), usize: u64::from(usize_), local: u64::from(local) }, path));
    }
    if at != cd.len() {
        return Err(ArchiveError::Format);
    }
    check_tree(out.iter().filter_map(|(_, p)| p.as_ref()))?;
    Ok(out)
}

/// No two entries for one path (Windows paths ignore case), and no file
/// where a folder is needed (`a` and `a/b`).
fn check_tree<'a>(paths: impl Iterator<Item = &'a EntryPath>) -> Result<(), ArchiveError> {
    let paths: Vec<&EntryPath> = paths.collect();
    let mut seen = HashSet::new();
    let mut files = HashSet::new();
    for p in &paths {
        let key = p.key();
        if !seen.insert(key.clone()) {
            return Err(ArchiveError::Duplicate(p.parts.join("/")));
        }
        if !p.dir {
            files.insert(key);
        }
    }
    for p in &paths {
        // Every folder above an entry must not be a file.
        for n in 1..p.parts.len() {
            let parent = p.parts[..n].join("/").to_lowercase();
            if files.contains(&parent) {
                return Err(ArchiveError::Duplicate(p.parts.join("/")));
            }
        }
    }
    Ok(())
}

/// The data offset of `e` after checking its local header.
fn data_offset(f: &mut File, e: &Entry) -> Result<u64, ArchiveError> {
    f.seek(SeekFrom::Start(e.local)).map_err(|_| ArchiveError::Io)?;
    let mut h = [0u8; 30];
    f.read_exact(&mut h).map_err(|_| ArchiveError::Format)?;
    if u32_at(&h, 0) != Some(SIG_LOCAL) {
        return Err(ArchiveError::Format);
    }
    let nlen = u16_at(&h, 26).ok_or(ArchiveError::Format)?;
    let xlen = u16_at(&h, 28).ok_or(ArchiveError::Format)?;
    let mut name = vec![0u8; usize::from(nlen)];
    f.read_exact(&mut name).map_err(|_| ArchiveError::Format)?;
    if name != e.name.as_bytes() {
        return Err(ArchiveError::Format);
    }
    Ok(e.local + 30 + u64::from(nlen) + u64::from(xlen))
}

/// Copy at most `want + 1` bytes from `r` to `w`, checking the size and CRC.
fn copy_checked(mut r: impl Read, w: &mut File, e: &Entry) -> Result<(), ArchiveError> {
    let mut hasher = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut got = 0u64;
    let mut limited = (&mut r).take(e.usize + 1);
    loop {
        let n = limited.read(&mut buf).map_err(|_| ArchiveError::Format)?;
        if n == 0 {
            break;
        }
        got += n as u64;
        if got > e.usize {
            return Err(ArchiveError::TooLarge);
        }
        hasher.update(&buf[..n]);
        w.write_all(&buf[..n]).map_err(|_| ArchiveError::Io)?;
    }
    if got != e.usize || hasher.finalize() != e.crc {
        return Err(ArchiveError::Crc(e.name.clone()));
    }
    Ok(())
}

/// What [`extract`] wrote (paths relative to the destination).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extracted {
    pub files: Vec<PathBuf>,
}

/// Extract `zip` into `dest` (created here; refused if it exists), keeping
/// only what is under `top`. On any error `dest` is removed again.
pub fn extract(zip: &Path, dest: &Path, top: &str, limits: &Limits) -> Result<Extracted, ArchiveError> {
    // The parent must exist; `dest` itself must not (it is ours alone).
    match std::fs::create_dir(dest) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(ArchiveError::Exists),
        Err(_) => return Err(ArchiveError::Io),
    }
    let result = extract_into(zip, dest, top, limits);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(dest);
    }
    result
}

fn extract_into(zip: &Path, dest: &Path, top: &str, limits: &Limits) -> Result<Extracted, ArchiveError> {
    let mut f = File::open(zip).map_err(|_| ArchiveError::Io)?;
    let entries = central(&mut f, top, limits)?;
    let mut out = Extracted::default();
    for (e, path) in &entries {
        let Some(path) = path else { continue };
        let target = path.to_path(dest);
        if path.dir {
            std::fs::create_dir_all(&target).map_err(|_| ArchiveError::Io)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|_| ArchiveError::Io)?;
        }
        let start = data_offset(&mut f, e)?;
        f.seek(SeekFrom::Start(start)).map_err(|_| ArchiveError::Io)?;
        let mut w = OpenOptions::new().write(true).create_new(true).open(&target).map_err(|_| ArchiveError::Io)?;
        let raw = (&mut f).take(e.csize);
        if e.method == 0 {
            if e.csize != e.usize {
                return Err(ArchiveError::Format);
            }
            copy_checked(raw, &mut w, e)?;
        } else {
            copy_checked(flate2::read::DeflateDecoder::new(raw), &mut w, e)?;
        }
        w.sync_all().map_err(|_| ArchiveError::Io)?;
        out.files.push(path.to_path(Path::new("")));
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A test entry: name, data, deflated or stored, (made-by, external attrs).
    pub(crate) struct E<'a> {
        pub name: &'a str,
        pub data: &'a [u8],
        pub deflate: bool,
        pub attrs: (u16, u32),
    }

    pub(crate) fn file<'a>(name: &'a str, data: &'a [u8]) -> E<'a> {
        E { name, data, deflate: true, attrs: (20, 0x20) }
    }

    /// Write a ZIP the way .NET does (local header, data, central directory,
    /// end record). `crc_bump` corrupts every CRC; `size_lie` adds to every
    /// uncompressed size.
    pub(crate) fn zip_bytes(entries: &[E], crc_bump: u32, size_lie: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for e in entries {
            let data = if e.deflate && !e.name.ends_with('/') {
                let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                enc.write_all(e.data).unwrap();
                enc.finish().unwrap()
            } else {
                e.data.to_vec()
            };
            let method: u16 = if e.deflate && !e.name.ends_with('/') { 8 } else { 0 };
            let crc = crc32fast::hash(e.data).wrapping_add(crc_bump);
            let usize_ = e.data.len() as u32 + size_lie;
            let flags: u16 = if e.name.is_ascii() { 0 } else { 1 << 11 };
            let local = out.len() as u32;
            out.extend_from_slice(&SIG_LOCAL.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&usize_.to_le_bytes());
            out.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(e.name.as_bytes());
            out.extend_from_slice(&data);
            central.extend_from_slice(&SIG_CENTRAL.to_le_bytes());
            central.extend_from_slice(&e.attrs.0.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&flags.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&[0; 4]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&usize_.to_le_bytes());
            central.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0; 4]); // extra, comment
            central.extend_from_slice(&[0; 4]); // disk, internal
            central.extend_from_slice(&e.attrs.1.to_le_bytes());
            central.extend_from_slice(&local.to_le_bytes());
            central.extend_from_slice(e.name.as_bytes());
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&SIG_EOCD.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dyn-update-archive-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run(name: &str, bytes: &[u8]) -> (PathBuf, Result<Extracted, ArchiveError>) {
        let dir = scratch(name);
        let zip = dir.join("p.zip");
        std::fs::write(&zip, bytes).unwrap();
        let dest = dir.join("out");
        let r = extract(&zip, &dest, "22nd Dynamic", &LIMITS);
        (dest, r)
    }

    const TOP: &str = "22nd Dynamic";

    #[test]
    fn extracts_the_package() {
        let exe = vec![0x4Du8; 300_000];
        let bytes = zip_bytes(
            &[
                file("22nd Dynamic/22nd Dynamic.exe", &exe),
                E { name: "22nd Dynamic/LICENSE", data: b"MIT", deflate: false, attrs: (20, 0x20) },
                file("22nd Dynamic/docs/readme ü.md", b"hi"),
            ],
            0,
            0,
        );
        let (dest, r) = run("ok", &bytes);
        let got = r.unwrap();
        assert_eq!(got.files.len(), 3);
        assert_eq!(std::fs::read(dest.join("22nd Dynamic.exe")).unwrap(), exe);
        assert_eq!(std::fs::read(dest.join("LICENSE")).unwrap(), b"MIT");
        assert_eq!(std::fs::read(dest.join("docs").join("readme ü.md")).unwrap(), b"hi");
    }

    #[test]
    fn refuses_unsafe_names() {
        let l = &LIMITS;
        for name in [
            "/22nd Dynamic/a",
            "22nd Dynamic/../a",
            "22nd Dynamic/./a",
            "22nd Dynamic//a",
            "22nd Dynamic\\a",
            "22nd Dynamic/C:/a",
            "C:/22nd Dynamic/a",
            "22nd Dynamic/a:stream",
            "22nd Dynamic/NUL",
            "22nd Dynamic/con.txt",
            "22nd Dynamic/COM1",
            "22nd Dynamic/lpt9.log",
            "22nd Dynamic/a.",
            "22nd Dynamic/a ",
            "22nd Dynamic/a?b",
            "22nd Dynamic/a\u{1}",
            "Other/a",
            "a",
            "22nd Dynamic",
            "",
        ] {
            assert!(entry_path(name, TOP, l).is_err(), "{name:?}");
        }
        assert_eq!(entry_path("22nd Dynamic/", TOP, l), Ok(None));
        assert_eq!(entry_path("22nd Dynamic/a/b.txt", TOP, l).unwrap().unwrap().parts, ["a", "b.txt"]);
        assert!(entry_path("22nd Dynamic/a/", TOP, l).unwrap().unwrap().dir);
        assert!(entry_path("22nd Dynamic/console.txt", TOP, l).is_ok());
        assert!(entry_path("22nd Dynamic/COM", TOP, l).is_ok());
        let deep = format!("22nd Dynamic/{}x", "d/".repeat(LIMITS.max_depth + 1));
        assert!(entry_path(&deep, TOP, l).is_err());
    }

    #[test]
    fn traversal_entry_is_refused_and_nothing_is_written() {
        let bytes = zip_bytes(&[file("22nd Dynamic/ok.txt", b"x"), file("22nd Dynamic/../escape.txt", b"y")], 0, 0);
        let (dest, r) = run("traversal", &bytes);
        assert!(matches!(r, Err(ArchiveError::Name(_))));
        assert!(!dest.exists());
        assert!(!dest.parent().unwrap().join("escape.txt").exists());
    }

    #[test]
    fn refuses_links_and_reparse_points() {
        let unix_link = E { name: "22nd Dynamic/link", data: b"/etc/passwd", deflate: false, attrs: (3 << 8, 0o120777 << 16) };
        let (_, r) = run("symlink", &zip_bytes(&[unix_link], 0, 0));
        assert!(matches!(r, Err(ArchiveError::Link(_))));
        let reparse = E { name: "22nd Dynamic/j", data: b"", deflate: false, attrs: (20, 0x400 | 0x10) };
        let (_, r) = run("reparse", &zip_bytes(&[reparse], 0, 0));
        assert!(matches!(r, Err(ArchiveError::Link(_))));
        let fifo = E { name: "22nd Dynamic/f", data: b"", deflate: false, attrs: (3 << 8, 0o010644 << 16) };
        let (_, r) = run("fifo", &zip_bytes(&[fifo], 0, 0));
        assert!(matches!(r, Err(ArchiveError::Link(_))));
        let unix_file = E { name: "22nd Dynamic/plain", data: b"ok", deflate: true, attrs: (3 << 8, 0o100644 << 16) };
        assert!(run("unixfile", &zip_bytes(&[unix_file], 0, 0)).1.is_ok());
    }

    #[test]
    fn refuses_duplicates_and_file_folder_clashes() {
        let (_, r) = run("dup", &zip_bytes(&[file("22nd Dynamic/a.txt", b"1"), file("22nd Dynamic/A.TXT", b"2")], 0, 0));
        assert!(matches!(r, Err(ArchiveError::Duplicate(_))));
        let (_, r) = run("clash", &zip_bytes(&[file("22nd Dynamic/a", b"1"), file("22nd Dynamic/a/b", b"2")], 0, 0));
        assert!(matches!(r, Err(ArchiveError::Duplicate(_))));
    }

    #[test]
    fn bad_crc_or_lying_size_fails_and_cleans_up() {
        let (dest, r) = run("crc", &zip_bytes(&[file("22nd Dynamic/a", b"hello")], 1, 0));
        assert!(matches!(r, Err(ArchiveError::Crc(_))));
        assert!(!dest.exists());
        // Inflates to more than the header claims.
        let big = vec![0u8; 100_000];
        let mut bytes = zip_bytes(&[file("22nd Dynamic/a", &big)], 0, 0);
        // Rewrite the central uncompressed size to 10 (the bomb case).
        let cd = bytes.windows(4).rposition(|w| w == SIG_CENTRAL.to_le_bytes()).unwrap();
        bytes[cd + 24..cd + 28].copy_from_slice(&10u32.to_le_bytes());
        let (dest, r) = run("bomb", &bytes);
        assert_eq!(r, Err(ArchiveError::TooLarge));
        assert!(!dest.exists());
    }

    #[test]
    fn caps_entries_and_total() {
        let names: Vec<String> = (0..LIMITS.max_entries + 1).map(|i| format!("22nd Dynamic/f{i}")).collect();
        let entries: Vec<E> = names.iter().map(|n| file(n, b"x")).collect();
        assert_eq!(run("many", &zip_bytes(&entries, 0, 0)).1, Err(ArchiveError::TooMany));
        let small = Limits { max_total: 10, ..LIMITS };
        let dir = scratch("total");
        let zip = dir.join("p.zip");
        std::fs::write(&zip, zip_bytes(&[file("22nd Dynamic/a", b"123456"), file("22nd Dynamic/b", b"123456")], 0, 0)).unwrap();
        assert_eq!(extract(&zip, &dir.join("out"), TOP, &small), Err(ArchiveError::TooLarge));
    }

    #[test]
    fn refuses_garbage_trailing_data_and_existing_destination() {
        assert_eq!(run("garbage", b"not a zip at all, just text").1, Err(ArchiveError::Format));
        let mut bytes = zip_bytes(&[file("22nd Dynamic/a", b"1")], 0, 0);
        bytes.extend_from_slice(b"trailing");
        assert_eq!(run("trailing", &bytes).1, Err(ArchiveError::Format));
        let dir = scratch("exists");
        let zip = dir.join("p.zip");
        std::fs::write(&zip, zip_bytes(&[file("22nd Dynamic/a", b"1")], 0, 0)).unwrap();
        std::fs::create_dir(dir.join("out")).unwrap();
        std::fs::write(dir.join("out").join("keep"), b"mine").unwrap();
        assert_eq!(extract(&zip, &dir.join("out"), TOP, &LIMITS), Err(ArchiveError::Exists));
        assert_eq!(std::fs::read(dir.join("out").join("keep")).unwrap(), b"mine");
    }

    #[test]
    fn refuses_encryption_and_unknown_methods() {
        let mut bytes = zip_bytes(&[file("22nd Dynamic/a", b"1")], 0, 0);
        let cd = bytes.windows(4).rposition(|w| w == SIG_CENTRAL.to_le_bytes()).unwrap();
        bytes[cd + 8] |= 1;
        assert_eq!(run("enc", &bytes).1, Err(ArchiveError::Encrypted));
        let mut bytes = zip_bytes(&[file("22nd Dynamic/a", b"1")], 0, 0);
        let cd = bytes.windows(4).rposition(|w| w == SIG_CENTRAL.to_le_bytes()).unwrap();
        bytes[cd + 10] = 14; // LZMA
        assert_eq!(run("lzma", &bytes).1, Err(ArchiveError::Method));
    }

    #[test]
    fn local_header_must_agree_with_the_central_name() {
        let mut bytes = zip_bytes(&[file("22nd Dynamic/a", b"1")], 0, 0);
        // The local name's last byte: "a" → "b".
        let at = 30 + "22nd Dynamic/a".len() - 1;
        bytes[at] = b'b';
        assert_eq!(run("local", &bytes).1, Err(ArchiveError::Format));
    }
}
