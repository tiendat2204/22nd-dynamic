//! The release signing tool (minisign format), for `packaging/sign-update.sh`
//! when the `minisign` CLI is not installed.
//!
//! ```text
//! cargo run -q -p dyn-update --example update-sign -- keygen <secret-key-path> <public-key-path>
//! cargo run -q -p dyn-update --example update-sign -- sign <secret-key-path> <file>...
//! cargo run -q -p dyn-update --example update-sign -- verify <file>...
//! ```
//!
//! - `keygen` writes an unencrypted minisign secret key (mode 0600, its folder
//!   0700; refuses to overwrite) and the public key file. It prints only the
//!   public key. The secret key never leaves that file.
//! - `sign` writes `<file>.minisig` next to each file, with the trusted
//!   comment `timestamp:<t>\tfile:<name>\thashed` (what `minisign -S`
//!   writes; the app checks the `file:` field).
//! - `verify` checks `<file>.minisig` with the app's compiled-in public key.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("keygen") if args.len() == 3 => keygen(Path::new(&args[1]), Path::new(&args[2])),
        Some("sign") if args.len() >= 3 => args[2..].iter().try_for_each(|f| sign(Path::new(&args[1]), Path::new(f))),
        Some("verify") if args.len() >= 2 => args[1..].iter().try_for_each(|f| verify(Path::new(f))),
        _ => Err("usage: update-sign keygen <secret> <public> | sign <secret> <file>... | verify <file>...".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("update-sign: {e}");
            ExitCode::FAILURE
        }
    }
}

fn keygen(secret: &Path, public: &Path) -> Result<(), String> {
    if secret.exists() || public.exists() {
        return Err(format!("{} or {} exists; not overwriting", secret.display(), public.display()));
    }
    let kp = minisign::KeyPair::generate_unencrypted_keypair().map_err(|e| e.to_string())?;
    let sk_box = kp.sk.to_box(Some("22nd Dynamic update signing key")).map_err(|e| e.to_string())?;
    let pk_box = kp.pk.to_box().map_err(|e| e.to_string())?;
    if let Some(dir) = secret.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        set_mode(dir, 0o700)?;
    }
    write_private(secret, sk_box.to_string().as_bytes())?;
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(public).map_err(|e| e.to_string())?;
    f.write_all(pk_box.to_string().as_bytes()).map_err(|e| e.to_string())?;
    println!("public key: {}", kp.pk.to_base64());
    Ok(())
}

#[cfg(unix)]
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path).map_err(|e| e.to_string())?;
    f.write_all(bytes).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| e.to_string())?;
    f.write_all(bytes).map_err(|e| e.to_string())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> Result<(), String> {
    Ok(())
}

fn sign(secret: &Path, file: &Path) -> Result<(), String> {
    let text = fs::read_to_string(secret).map_err(|e| format!("secret key: {e}"))?;
    let sk_box = minisign::SecretKeyBox::from_string(&text).map_err(|e| e.to_string())?;
    let sk = sk_box.into_unencrypted_secret_key().map_err(|e| format!("secret key (password-protected keys are not supported here): {e}"))?;
    let pk = minisign::PublicKey::from_secret_key(&sk).map_err(|e| e.to_string())?;
    let name = file.file_name().and_then(|n| n.to_str()).ok_or("bad file name")?;
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let trusted = format!("timestamp:{ts}\tfile:{name}\thashed");
    let data = fs::File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let sig = minisign::sign(Some(&pk), &sk, data, Some(&trusted), Some("signature from 22nd Dynamic release key")).map_err(|e| e.to_string())?;
    let out = format!("{}.minisig", file.display());
    fs::write(&out, sig.into_string()).map_err(|e| e.to_string())?;
    println!("signed: {out}");
    Ok(())
}

fn verify(file: &Path) -> Result<(), String> {
    let name = file.file_name().and_then(|n| n.to_str()).ok_or("bad file name")?;
    let sig = fs::read_to_string(format!("{}.minisig", file.display())).map_err(|e| format!("{name}.minisig: {e}"))?;
    dyn_update::verify::verify_file(file, &sig, name, dyn_update::PUBLIC_KEY).map_err(|e| format!("{name}: {e:?}"))?;
    println!("verified: {name}");
    Ok(())
}
