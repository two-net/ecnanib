//! The cipher of stored credentials (KEY-002).
//!
//! A credential is stored under AES-256-GCM, an authenticated encryption:
//! what was changed in the database does not open. The key is the master key
//! of the configuration file. Every stored value gets a nonce of its own,
//! 96 random bits, which is stored beside it.
//!
//! A ciphertext also belongs to one user and one service: it opens for no
//! other, so a row that is copied onto another does not give its secret to
//! the other's owner.

use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, Payload},
};
use zeroize::Zeroizing;

use crate::{config::MasterKey, db::entity::credential::Service};

/// The length of a nonce, in bytes.
pub const NONCE_LENGTH: usize = 12;

/// The owner and the service that a stored value belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub user_id: i64,
    pub service: Service,
}

impl Binding {
    /// What is authenticated along with the value. The version lets the
    /// format of a stored value change.
    fn associated_data(self) -> String {
        format!(
            "ecnanib:credential:v1:{}:{}",
            self.user_id,
            self.service.slug()
        )
    }
}

/// A value as it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub ciphertext: Vec<u8>,
    pub nonce: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum CipherError {
    #[error("no random bytes for a nonce: {0}")]
    Random(String),
    #[error("the value cannot be encrypted")]
    Seal,
    /// The key is another one, the value was changed, or it belongs to
    /// another user or service. The cipher does not tell which.
    #[error("the stored value does not open with this key")]
    Open,
}

/// Encrypts `plaintext` for `binding`, with a nonce of its own.
pub fn seal(key: &MasterKey, binding: Binding, plaintext: &[u8]) -> Result<Sealed, CipherError> {
    let mut nonce = [0; NONCE_LENGTH];
    getrandom::fill(&mut nonce).map_err(|error| CipherError::Random(error.to_string()))?;
    let associated_data = binding.associated_data();
    let ciphertext = encrypt(key, &nonce, associated_data.as_bytes(), plaintext)?;
    Ok(Sealed {
        ciphertext,
        nonce: nonce.to_vec(),
    })
}

/// Decrypts what [`seal`] made for `binding`. The plaintext is wiped from
/// memory when it is dropped (KEY-005).
pub fn open(
    key: &MasterKey,
    binding: Binding,
    ciphertext: &[u8],
    nonce: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CipherError> {
    let nonce = <[u8; NONCE_LENGTH]>::try_from(nonce).map_err(|_| CipherError::Open)?;
    let associated_data = binding.associated_data();
    let payload = Payload {
        msg: ciphertext,
        aad: associated_data.as_bytes(),
    };
    Aes256Gcm::new(key.expose().into())
        .decrypt(&nonce.into(), payload)
        .map(Zeroizing::new)
        .map_err(|_| CipherError::Open)
}

/// The ciphertext, followed by its 16 bytes of authentication tag.
fn encrypt(
    key: &MasterKey,
    nonce: &[u8; NONCE_LENGTH],
    associated_data: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, CipherError> {
    let payload = Payload {
        msg: plaintext,
        aad: associated_data,
    };
    Aes256Gcm::new(key.expose().into())
        .encrypt(&(*nonce).into(), payload)
        .map_err(|_| CipherError::Seal)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    const SECRET: &[u8] = b"binance-secret-0123456789abcdef";

    fn key(byte: u8) -> MasterKey {
        MasterKey::from_bytes([byte; MasterKey::LENGTH])
    }

    fn binding() -> Binding {
        Binding {
            user_id: 7,
            service: Service::Binance,
        }
    }

    fn hex(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
        let pairs = digits.chunks(2);
        pairs
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    /// KEY-002: what is stored opens to what was given, and is not it.
    #[test]
    fn a_sealed_value_opens_to_what_was_sealed() {
        let sealed = seal(&key(7), binding(), SECRET).unwrap();
        assert_eq!(sealed.nonce.len(), NONCE_LENGTH);
        // The value, and the tag that authenticates it.
        assert_eq!(sealed.ciphertext.len(), SECRET.len() + 16);
        let found = |part: &[u8]| sealed.ciphertext.windows(part.len()).any(|at| at == part);
        assert!(!found(SECRET));
        assert!(!found(&SECRET[..8]));

        let opened = open(&key(7), binding(), &sealed.ciphertext, &sealed.nonce).unwrap();
        assert_eq!(opened.as_slice(), SECRET);

        // Nothing is a value too.
        let empty = seal(&key(7), binding(), b"").unwrap();
        let opened = open(&key(7), binding(), &empty.ciphertext, &empty.nonce).unwrap();
        assert_eq!(opened.as_slice(), b"");
    }

    /// KEY-002: a unique nonce for each stored value. The same value is
    /// stored differently each time.
    #[test]
    fn every_sealed_value_has_a_nonce_of_its_own() {
        let mut nonces = HashSet::new();
        let mut ciphertexts = HashSet::new();
        for _ in 0..200 {
            let sealed = seal(&key(7), binding(), SECRET).unwrap();
            assert!(nonces.insert(sealed.nonce), "a nonce was used twice");
            assert!(ciphertexts.insert(sealed.ciphertext));
        }
    }

    /// KEY-002: authenticated. What does not open tells nothing of why.
    #[test]
    fn a_value_opens_only_as_it_was_sealed() {
        let sealed = seal(&key(7), binding(), SECRET).unwrap();
        let opens = |key: &MasterKey, binding: Binding, ciphertext: &[u8], nonce: &[u8]| {
            open(key, binding, ciphertext, nonce).map(|plain| plain.to_vec())
        };
        let refused = Err(CipherError::Open);
        assert_eq!(
            opens(&key(7), binding(), &sealed.ciphertext, &sealed.nonce),
            Ok(SECRET.to_vec())
        );

        // Another key.
        assert_eq!(
            opens(&key(8), binding(), &sealed.ciphertext, &sealed.nonce),
            refused
        );
        // Another owner, and another service.
        let other_user = Binding {
            user_id: 8,
            ..binding()
        };
        let other_service = Binding {
            service: Service::Claude,
            ..binding()
        };
        for other in [other_user, other_service] {
            assert_eq!(
                opens(&key(7), other, &sealed.ciphertext, &sealed.nonce),
                refused,
                "{other:?}"
            );
        }
        // One bit changed, anywhere: in the value, in its tag, in the nonce.
        for index in 0..sealed.ciphertext.len() {
            let mut changed = sealed.ciphertext.clone();
            changed[index] ^= 1;
            assert_eq!(
                opens(&key(7), binding(), &changed, &sealed.nonce),
                refused,
                "byte {index}"
            );
        }
        for index in 0..sealed.nonce.len() {
            let mut changed = sealed.nonce.clone();
            changed[index] ^= 1;
            assert_eq!(
                opens(&key(7), binding(), &sealed.ciphertext, &changed),
                refused,
                "nonce byte {index}"
            );
        }
        // Cut short, and a nonce of another length.
        let short = &sealed.ciphertext[..sealed.ciphertext.len() - 1];
        assert_eq!(opens(&key(7), binding(), short, &sealed.nonce), refused);
        assert_eq!(opens(&key(7), binding(), &[], &sealed.nonce), refused);
        for nonce in [&sealed.nonce[..11], &[7; 13][..], &[][..]] {
            assert_eq!(
                opens(&key(7), binding(), &sealed.ciphertext, nonce),
                refused
            );
        }
    }

    /// The cipher is AES-256-GCM as its specification defines it: test cases
    /// 13, 14 and 16 of "The Galois/Counter Mode of Operation" (McGrew and
    /// Viega), each as ciphertext followed by tag.
    #[test]
    fn the_cipher_is_aes_256_gcm() {
        let zero_key = key(0);
        let nonce = [0; NONCE_LENGTH];
        assert_eq!(
            encrypt(&zero_key, &nonce, b"", b"").unwrap(),
            hex("530f8afbc74536b9a963b4f1c4cb738b")
        );
        assert_eq!(
            encrypt(&zero_key, &nonce, b"", &[0; 16]).unwrap(),
            hex("cea7403d4d606b6e074ec5d3baf39d18 d0d1c8a799996bf0265b98b5d48ab919")
        );

        let key_bytes = hex("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308");
        let key = MasterKey::from_bytes(key_bytes.try_into().unwrap());
        let nonce: [u8; NONCE_LENGTH] = hex("cafebabefacedbaddecaf888").try_into().unwrap();
        let associated_data = hex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
        let plaintext = hex(
            "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a72\
             1c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39",
        );
        assert_eq!(
            encrypt(&key, &nonce, &associated_data, &plaintext).unwrap(),
            hex(
                "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa\
                 8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662\
                 76fc6ece0f4e1768cddf8853bb2d551b"
            )
        );
    }

    /// The owner and the service are part of what is authenticated.
    #[test]
    fn a_binding_names_its_user_and_service() {
        assert_eq!(
            binding().associated_data(),
            "ecnanib:credential:v1:7:binance"
        );
        let grok = Binding {
            user_id: 12,
            service: Service::Grok,
        };
        assert_eq!(grok.associated_data(), "ecnanib:credential:v1:12:grok");
    }
}
