//! What keeps the database from being trusted: [`Cipher`] for the credentials it
//! holds, and [`Signer`] for the rows that say who somebody is.
//!
//! Credentials are encrypted at rest: XChaCha20-Poly1305 with a random 24-byte
//! nonce, under the 32-byte `TOKEN_ENC_KEY`. A database dump alone reveals
//! nothing.
//!
//! Each blob is bound to the row it belongs to through the associated data, so
//! one user's sealed credentials copied into another's row fail to open. The
//! stored form is `v2.` followed by base64(`nonce || ciphertext`). A blob without
//! the prefix is not bound to a row, and is never opened.
//!
//! Rotating the key would mean re-encrypting every stored credential and is not
//! supported. It would also end every session.

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use chacha20poly1305::aead::{Aead, Generate, KeyInit, Nonce, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;

const B64: base64::engine::general_purpose::GeneralPurpose =
    base64::engine::general_purpose::STANDARD;
const B64_URL: base64::engine::general_purpose::GeneralPurpose =
    base64::engine::general_purpose::URL_SAFE_NO_PAD;
const V2: &str = "v2.";
const NONCE_LEN: usize = 24;

#[derive(Clone)]
pub struct Cipher {
    inner: XChaCha20Poly1305,
}

/// Whether a stored blob is in the form [`Cipher::seal`] writes.
pub fn is_bound(sealed: &str) -> bool {
    sealed.starts_with(V2)
}

/// What a blob is bound to: the credential row's key. The NUL cannot occur in
/// either part, since Postgres `TEXT` refuses it.
pub fn row_binding(sub: &str, mcp_id: &str) -> Vec<u8> {
    [sub.as_bytes(), b"\0", mcp_id.as_bytes()].concat()
}

impl Cipher {
    pub fn new(key: &[u8]) -> Result<Self> {
        let key = chacha20poly1305::Key::try_from(key)
            .map_err(|_| anyhow!("key must be exactly 32 bytes"))?;
        Ok(Self {
            inner: XChaCha20Poly1305::new(&key),
        })
    }

    pub fn seal(&self, plaintext: &str, binding: &[u8]) -> Result<String> {
        let nonce = Nonce::<XChaCha20Poly1305>::try_generate().context("no system randomness")?;
        let ciphertext = self
            .inner
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: binding,
                },
            )
            .map_err(|e| anyhow!("encrypt failed: {e}"))?;
        let mut blob = nonce.to_vec();
        blob.extend_from_slice(&ciphertext);
        Ok(format!("{V2}{}", B64.encode(blob)))
    }

    pub fn open(&self, sealed: &str, binding: &[u8]) -> Result<String> {
        let sealed = sealed
            .strip_prefix(V2)
            .context("stored credential is not bound to its row")?;
        self.decrypt(sealed, binding)
    }

    fn decrypt(&self, sealed: &str, aad: &[u8]) -> Result<String> {
        let blob = B64
            .decode(sealed)
            .context("stored credential not valid base64")?;
        anyhow::ensure!(blob.len() > NONCE_LEN, "stored credential too short");
        let (nonce_bytes, ciphertext) = blob.split_at(NONCE_LEN);
        let nonce = XNonce::try_from(nonce_bytes).context("stored credential nonce malformed")?;
        let plaintext = self
            .inner
            .decrypt(
                &nonce,
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|e| anyhow!("decrypt failed (wrong key, wrong row or tampered): {e}"))?;
        // Not `.context()`: the error would carry the decrypted bytes with it.
        String::from_utf8(plaintext).map_err(|_| anyhow!("decrypted credential not valid UTF-8"))
    }

    /// A blob sealed without a binding.
    #[cfg(test)]
    pub fn seal_unbound(&self, plaintext: &str) -> String {
        let nonce = Nonce::<XChaCha20Poly1305>::try_generate().unwrap();
        let mut blob = nonce.to_vec();
        blob.extend_from_slice(&self.inner.encrypt(&nonce, plaintext.as_bytes()).unwrap());
        B64.encode(blob)
    }
}

/// Makes and checks the ids a browser holds for a row, so that a row counts only
/// while it says what the gateway wrote.
///
/// An id is `random.tag`, the tag being HMAC-SHA256 over the random part and the
/// row's contents. Whoever can write to the database but does not hold the key
/// cannot make a tag, so no id passes for a row they inserted or changed.
///
/// It also makes secrets that go with an id, so that a row need not hold them.
#[derive(Clone)]
pub struct Signer {
    ids: Hmac<Sha256>,
    secrets: Hmac<Sha256>,
}

impl Signer {
    /// A signer whose keys are derived from `root`, the key credentials are sealed
    /// under, and are of no use for opening them, or for one another's work.
    pub fn new(root: &[u8]) -> Result<Self> {
        anyhow::ensure!(root.len() == 32, "key must be exactly 32 bytes");
        let root = Hkdf::<Sha256>::new(None, root);
        let mac = |label: &str| {
            let mut key = [0u8; 32];
            root.expand(label.as_bytes(), &mut key)
                .map_err(|e| anyhow!("deriving the key for {label} failed: {e}"))?;
            <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(&key)
                .with_context(|| format!("the key for {label} is malformed"))
        };
        Ok(Self {
            ids: mac("mcp-gateway row ids")?,
            secrets: mac("mcp-gateway secrets of an id")?,
        })
    }

    /// The id that names `row`, made from `random`. `row` starts with its table,
    /// so an id for one table names nothing in another.
    pub fn sign(&self, random: &str, row: &[&str]) -> String {
        let tag = mac_over(&self.ids, random, row).finalize().into_bytes();
        format!("{random}.{}", B64_URL.encode(tag))
    }

    /// Whether [`Self::sign`] made `id` for exactly this `row`.
    pub fn verify(&self, id: &str, row: &[&str]) -> bool {
        id.split_once('.').is_some_and(|(random, tag)| {
            B64_URL
                .decode(tag)
                .is_ok_and(|tag| mac_over(&self.ids, random, row).verify_slice(&tag).is_ok())
        })
    }

    /// The secret of `id` for `purpose`, which nobody without the key can work
    /// out, even from the id. It says nothing of the id, or of another purpose's.
    pub fn secret(&self, id: &str, purpose: &str) -> String {
        B64_URL.encode(
            mac_over(&self.secrets, id, &[purpose])
                .finalize()
                .into_bytes(),
        )
    }
}

fn mac_over(mac: &Hmac<Sha256>, id: &str, parts: &[&str]) -> Hmac<Sha256> {
    let mut mac = mac.clone();
    for part in std::iter::once(&id).chain(parts) {
        // The length first, so text cannot move from one part to the next.
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part.as_bytes());
    }
    mac
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher() -> Cipher {
        Cipher::new(&[7u8; 32]).unwrap()
    }

    #[test]
    fn an_id_names_only_the_row_it_was_signed_for() {
        let signer = Signer::new(&[7u8; 32]).unwrap();
        let id = signer.sign("random", &["sessions", "ab", "c"]);
        assert!(signer.verify(&id, &["sessions", "ab", "c"]));
        for row in [
            &["sessions", "a", "bc"][..],
            &["sessions", "ab", "d"],
            &["sessions", "ab"],
            &["oauth_flows", "ab", "c"],
        ] {
            assert!(!signer.verify(&id, row), "{row:?}");
        }

        let (_, tag) = id.split_once('.').unwrap();
        for forged in ["random", "random.", "", &format!("other.{tag}")] {
            assert!(!signer.verify(forged, &["sessions", "ab", "c"]), "{forged}");
        }
        let other = Signer::new(&[8u8; 32]).unwrap();
        assert!(!other.verify(&id, &["sessions", "ab", "c"]));
    }

    #[test]
    fn ids_are_not_signed_with_the_key_that_seals_credentials() {
        let root = [7u8; 32];
        let direct = <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(&root).unwrap();
        let direct = Signer {
            ids: direct.clone(),
            secrets: direct,
        };
        let signer = Signer::new(&root).unwrap();
        let id = signer.sign("random", &["sessions"]);
        assert!(!direct.verify(&id, &["sessions"]));
        assert_ne!(direct.secret(&id, "state"), signer.secret(&id, "state"));
    }

    #[test]
    fn a_secret_belongs_to_one_id_one_purpose_and_one_key() {
        let signer = Signer::new(&[7u8; 32]).unwrap();
        let secret = signer.secret("id", "state");
        assert_eq!(secret, signer.secret("id", "state"));
        assert_ne!(secret, signer.secret("id", "verifier"));
        assert_ne!(secret, signer.secret("other", "state"));
        let other = Signer::new(&[8u8; 32]).unwrap();
        assert_ne!(secret, other.secret("id", "state"));
        // The state is public, so it must not pass for a tag.
        assert!(!signer.verify(&format!("id.{secret}"), &["state"]));
    }

    #[test]
    fn roundtrip() {
        let c = cipher();
        let row = row_binding("github:1", "fastmail");
        let sealed = c.seal("fmu1-secret-token", &row).unwrap();
        assert!(!sealed.contains("fmu1"));
        assert!(sealed.starts_with(V2));
        assert_eq!(c.open(&sealed, &row).unwrap(), "fmu1-secret-token");
    }

    #[test]
    fn nonce_is_random_per_seal() {
        let c = cipher();
        assert_ne!(c.seal("x", b"r").unwrap(), c.seal("x", b"r").unwrap());
    }

    #[test]
    fn wrong_key_fails() {
        let a = Cipher::new(&[1u8; 32]).unwrap();
        let b = Cipher::new(&[2u8; 32]).unwrap();
        let sealed = a.seal("secret", b"r").unwrap();
        assert!(b.open(&sealed, b"r").is_err());
    }

    #[test]
    fn tamper_fails() {
        let c = cipher();
        let mut sealed = c.seal("secret", b"r").unwrap();
        sealed.push('A');
        assert!(c.open(&sealed, b"r").is_err());
    }

    #[test]
    fn a_blob_copied_to_another_row_does_not_open() {
        let c = cipher();
        let sealed = c
            .seal("secret", &row_binding("victim", "fastmail"))
            .unwrap();
        assert!(
            c.open(&sealed, &row_binding("attacker", "fastmail"))
                .is_err()
        );
        assert!(c.open(&sealed, &row_binding("victim", "caldav")).is_err());
    }

    #[test]
    fn the_binding_separates_its_parts() {
        assert_ne!(row_binding("ab", "c"), row_binding("a", "bc"));
        let c = cipher();
        let sealed = c.seal("secret", &row_binding("ab", "c")).unwrap();
        assert!(c.open(&sealed, &row_binding("a", "bc")).is_err());
    }

    #[test]
    fn an_unbound_blob_does_not_open() {
        let c = cipher();
        let sealed = c.seal_unbound("old");
        assert!(!is_bound(&sealed));
        assert!(c.open(&sealed, b"anything").is_err());
        // Nor with the prefix added: it was sealed to no row.
        assert!(c.open(&format!("{V2}{sealed}"), b"anything").is_err());
    }
}
