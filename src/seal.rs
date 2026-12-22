//! How `WeCom` and `DingTalk` close what they send to us: AES-256 in blocks around the text, its
//! length and who it is for, and SHA-1 over that and a word only the two of us know.

use aws_lc_rs::cipher::{AES_256, EncryptingKey, EncryptionContext, UnboundCipherKey};
use aws_lc_rs::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};
use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::general_purpose::PAD;
use base64::engine::{DecodePaddingMode, GeneralPurpose};

use crate::error::Error;
use crate::wire::{decrypt, from_64, hex, same, to_64, unfill};

/// They fill to 32 bytes, not to 16.
const BLOCK: usize = 32;

/// Opens and closes letters.
#[derive(Clone)]
pub(crate) struct Seal {
    key: [u8; 32],
    word: String,
    /// Who the letters are for: we.
    us: String,
}

impl Seal {
    /// `key` is what the office calls `EncodingAESKey`: 43 letters.
    pub(crate) fn new(key: &str, word: &str, us: &str) -> Result<Self, Error> {
        // Any 43 letters are given out, also where the last one has bits that say nothing.
        let loose = GeneralPurpose::new(
            &STANDARD,
            PAD.with_decode_allow_trailing_bits(true)
                .with_decode_padding_mode(DecodePaddingMode::RequireNone),
        );
        let key = loose.decode(key).ok().and_then(|k| k.try_into().ok());
        let plain = |b: u8| b.is_ascii_alphanumeric();
        if !(1..=32).contains(&word.len()) || !word.bytes().all(plain) {
            return Err(Error::BadKey("push_token"));
        }
        Ok(Self {
            key: key.ok_or(Error::BadKey("push_key"))?,
            word: word.to_owned(),
            us: us.to_owned(),
        })
    }

    fn sign(&self, time: &str, nonce: &str, secret: &str) -> String {
        let mut parts = [self.word.as_str(), time, nonce, secret];
        parts.sort_unstable();
        hex(digest(&SHA1_FOR_LEGACY_USE_ONLY, parts.concat().as_bytes()).as_ref())
    }

    /// The text in a letter, once it is known who wrote it, and that it is for us.
    pub(crate) fn open(
        &self,
        signature: &str,
        time: &str,
        nonce: &str,
        secret: &str,
    ) -> Result<String, Error> {
        if !same(&self.sign(time, nonce, secret), signature) {
            return Err(Error::BadSignature);
        }
        let (text, whom) = self.unlock(secret).ok_or(Error::Damaged)?;
        if whom != self.us.as_bytes() {
            return Err(Error::NotOurs);
        }
        String::from_utf8(text).map_err(|_| Error::Damaged)
    }

    fn unlock(&self, secret: &str) -> Option<(Vec<u8>, Vec<u8>)> {
        let start = self.key.get(..16)?;
        let mut plain = unfill(decrypt(&self.key, start, from_64(secret)?)?, BLOCK)?;
        let length: [u8; 4] = plain.get(16..20)?.try_into().ok()?;
        let end = usize::try_from(u32::from_be_bytes(length))
            .ok()?
            .checked_add(20)?;
        if end > plain.len() {
            return None;
        }
        let whom = plain.split_off(end);
        plain.drain(..20);
        Some((plain, whom))
    }

    /// A letter to the office, and its signature.
    pub(crate) fn close(
        &self,
        text: &str,
        time: &str,
        random: &str,
    ) -> Result<(String, String), Error> {
        let bad = |_| Error::BadField("random");
        let mut plain = Vec::with_capacity(128);
        plain.extend_from_slice(
            random
                .as_bytes()
                .get(..16)
                .ok_or(Error::BadField("random"))?,
        );
        plain.extend_from_slice(&u32::try_from(text.len()).unwrap_or(0).to_be_bytes());
        plain.extend_from_slice(text.as_bytes());
        plain.extend_from_slice(self.us.as_bytes());
        let fill = BLOCK - plain.len() % BLOCK;
        plain.resize(plain.len() + fill, u8::try_from(fill).unwrap_or(0));
        let mut start = [0; 16];
        start.copy_from_slice(self.key.get(..16).unwrap_or(&[0; 16]));
        let key = UnboundCipherKey::new(&AES_256, &self.key).map_err(bad)?;
        EncryptingKey::cbc(key)
            .and_then(|k| k.less_safe_encrypt(&mut plain, EncryptionContext::Iv128(start.into())))
            .map_err(bad)?;
        let secret = to_64(&plain);
        let signature = self.sign(time, random, &secret);
        Ok((secret, signature))
    }
}
