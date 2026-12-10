//! Authenticity: a minisign (Ed25519, pre-hashed BLAKE2b) signature over the
//! downloaded file, made with the release key whose public half is compiled
//! in ([`crate::PUBLIC_KEY`]). The signature's *trusted* comment (covered by
//! the signature) must name the expected file (`file:<name>`), so a validly
//! signed older build cannot be passed off under a newer name.
//!
//! There is no fallback: no signature, a bad one or another key → refused.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use minisign_verify::{PublicKey, Signature};

/// Largest `.minisig` accepted (a real one is ~300 bytes).
pub const MAX_SIG: u64 = 4096;

/// Why a file was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerifyError {
    /// The compiled-in public key does not decode (a build mistake).
    Key,
    /// The signature file is missing, empty or malformed.
    Malformed,
    /// Signed by another key.
    WrongKey,
    /// Legacy (non-pre-hashed) signatures are not accepted.
    Legacy,
    /// The trusted comment does not name this file.
    WrongFile,
    /// The file does not match the signature.
    Invalid,
    Io,
}

/// Verify `file` against the minisign signature text `sig`, which must be
/// by `public_key` (minisign base64) and name `expected_name`.
pub fn verify_file(file: &Path, sig: &str, expected_name: &str, public_key: &str) -> Result<(), VerifyError> {
    let pk = PublicKey::from_base64(public_key).map_err(|_| VerifyError::Key)?;
    if sig.trim().is_empty() || sig.len() as u64 > MAX_SIG {
        return Err(VerifyError::Malformed);
    }
    let signature = Signature::decode(sig).map_err(|_| VerifyError::Malformed)?;
    if !names_file(signature.trusted_comment(), expected_name) {
        return Err(VerifyError::WrongFile);
    }
    let mut verifier = pk.verify_stream(&signature).map_err(|e| match e {
        minisign_verify::Error::UnexpectedKeyId => VerifyError::WrongKey,
        minisign_verify::Error::UnsupportedLegacyMode => VerifyError::Legacy,
        _ => VerifyError::Malformed,
    })?;
    let mut f = File::open(file).map_err(|_| VerifyError::Io)?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|_| VerifyError::Io)?;
        if n == 0 {
            break;
        }
        verifier.update(&buf[..n]);
    }
    verifier.finalize().map_err(|_| VerifyError::Invalid)
}

/// Whether a trusted comment (`timestamp:…\tfile:<name>\thashed`, as
/// minisign writes it) names `name` exactly.
pub fn names_file(trusted_comment: &str, name: &str) -> bool {
    !name.is_empty() && trusted_comment.split(['\t', ' ']).any(|field| field.strip_prefix("file:") == Some(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct Keys {
        pk_b64: String,
        sk: minisign::SecretKey,
        pk: minisign::PublicKey,
    }

    fn keys() -> Keys {
        let kp = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        Keys { pk_b64: kp.pk.to_base64(), sk: kp.sk, pk: kp.pk }
    }

    fn sign(k: &Keys, data: &[u8], name: &str) -> String {
        let comment = format!("timestamp:1\tfile:{name}\thashed");
        minisign::sign(Some(&k.pk), &k.sk, Cursor::new(data), Some(&comment), None).unwrap().into_string()
    }

    fn temp(name: &str, data: &[u8]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("dyn-update-verify-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, data).unwrap();
        p
    }

    const NAME: &str = "22nd-Dynamic-0.3.0.dmg";

    #[test]
    fn good_signature_passes() {
        let k = keys();
        let data = vec![7u8; 200_000];
        let file = temp("good", &data);
        let sig = sign(&k, &data, NAME);
        assert_eq!(verify_file(&file, &sig, NAME, &k.pk_b64), Ok(()));
    }

    #[test]
    fn tampered_file_fails() {
        let k = keys();
        let data = vec![7u8; 4096];
        let sig = sign(&k, &data, NAME);
        let mut bad = data.clone();
        bad[100] ^= 1;
        let file = temp("tampered", &bad);
        assert_eq!(verify_file(&file, &sig, NAME, &k.pk_b64), Err(VerifyError::Invalid));
    }

    #[test]
    fn another_key_fails() {
        let (k, other) = (keys(), keys());
        let data = b"payload".to_vec();
        let file = temp("otherkey", &data);
        let sig = sign(&other, &data, NAME);
        assert_eq!(verify_file(&file, &sig, NAME, &k.pk_b64), Err(VerifyError::WrongKey));
    }

    #[test]
    fn missing_or_garbage_signature_fails() {
        let k = keys();
        let file = temp("missing", b"payload");
        assert_eq!(verify_file(&file, "", NAME, &k.pk_b64), Err(VerifyError::Malformed));
        assert_eq!(verify_file(&file, "untrusted comment: x\nnot base64\n", NAME, &k.pk_b64), Err(VerifyError::Malformed));
        let huge = "x".repeat(MAX_SIG as usize + 1);
        assert_eq!(verify_file(&file, &huge, NAME, &k.pk_b64), Err(VerifyError::Malformed));
        // A sha256 line is not a signature.
        let sha = "4b06…  22nd-Dynamic-0.3.0.dmg";
        assert_eq!(verify_file(&file, sha, NAME, &k.pk_b64), Err(VerifyError::Malformed));
    }

    #[test]
    fn signature_for_another_file_fails() {
        let k = keys();
        let data = b"old build".to_vec();
        let file = temp("replay", &data);
        let sig = sign(&k, &data, "22nd-Dynamic-0.2.0.dmg");
        assert_eq!(verify_file(&file, &sig, NAME, &k.pk_b64), Err(VerifyError::WrongFile));
    }

    #[test]
    fn edited_trusted_comment_fails() {
        let k = keys();
        let data = b"old build".to_vec();
        let file = temp("edited", &data);
        let sig = sign(&k, &data, "22nd-Dynamic-0.2.0.dmg").replace("0.2.0", "0.3.0");
        assert_eq!(verify_file(&file, &sig, NAME, &k.pk_b64), Err(VerifyError::Invalid));
    }

    #[test]
    fn bad_public_key_is_reported() {
        let file = temp("badkey", b"x");
        assert_eq!(verify_file(&file, "x", NAME, "not a key"), Err(VerifyError::Key));
    }

    #[test]
    fn names_file_matches_exactly() {
        assert!(names_file("timestamp:1\tfile:a.dmg\thashed", "a.dmg"));
        assert!(names_file("file:a.dmg", "a.dmg"));
        assert!(!names_file("timestamp:1\tfile:a.dmg.old\thashed", "a.dmg"));
        assert!(!names_file("timestamp:1\tfile:xa.dmg", "a.dmg"));
        assert!(!names_file("timestamp:1", "a.dmg"));
        assert!(!names_file("file:", ""));
    }

    #[test]
    fn compiled_in_key_decodes() {
        assert!(PublicKey::from_base64(crate::PUBLIC_KEY).is_ok());
    }
}
