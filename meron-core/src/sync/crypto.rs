//! File authentication and encryption. Every context includes the group and
//! exact relative path, even when the same key is used in different epochs.
use anyhow::{Result, anyhow, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    aead, digest, hkdf,
    rand::{SecureRandom, SystemRandom},
    signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::{ZeroizeOnDrop, Zeroizing};

pub(super) type Key = [u8; 32];

pub(super) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("could not generate sync randomness"))?;
    Ok(bytes)
}

pub(super) fn hash(bytes: &[u8]) -> String {
    digest::digest(&digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(super) fn decode(value: &str) -> Result<Vec<u8>> {
    Ok(URL_SAFE_NO_PAD.decode(value)?)
}

#[derive(Serialize, Deserialize, ZeroizeOnDrop)]
pub(super) struct PrivateKeys {
    pub signing: Key,
    pub agreement: Key,
    pub local_state: Key,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct PublicKeys {
    pub signing: Key,
    pub agreement: Key,
}

impl PublicKeys {
    pub fn id(&self) -> String {
        let mut bytes = [0; 64];
        bytes[..32].copy_from_slice(&self.signing);
        bytes[32..].copy_from_slice(&self.agreement);
        hash(&bytes)
    }
}

impl PrivateKeys {
    pub fn generate() -> Result<Self> {
        Ok(Self {
            signing: random()?,
            agreement: random()?,
            local_state: random()?,
        })
    }

    fn signer(&self) -> Result<Ed25519KeyPair> {
        signer(&self.signing)
    }

    pub fn public(&self) -> Result<PublicKeys> {
        Ok(PublicKeys {
            signing: self.signer()?.public_key().as_ref().try_into()?,
            agreement: PublicKey::from(&StaticSecret::from(self.agreement)).to_bytes(),
        })
    }

    pub fn sign(&self, bytes: &[u8]) -> Result<Vec<u8>> {
        Ok(self.signer()?.sign(bytes).as_ref().to_vec())
    }
}

pub(super) fn signer(seed: &Key) -> Result<Ed25519KeyPair> {
    Ed25519KeyPair::from_seed_unchecked(seed).map_err(|_| anyhow!("invalid sync signing key"))
}

pub(super) fn verify(public: &PublicKeys, bytes: &[u8], signature: &[u8]) -> Result<()> {
    verify_signature(&public.signing, bytes, signature)
}

pub(super) fn verify_signature(public: &Key, bytes: &[u8], signature: &[u8]) -> Result<()> {
    UnparsedPublicKey::new(&ED25519, public)
        .verify(bytes, signature)
        .map_err(|_| anyhow!("invalid sync signature"))
}

pub(super) fn derive(secret: &[u8], context: &[u8]) -> Result<Key> {
    struct Length;
    impl hkdf::KeyType for Length {
        fn len(&self) -> usize {
            32
        }
    }
    let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, b"meron-sync/v1");
    let prk = salt.extract(secret);
    let info = [context];
    let mut key = [0; 32];
    prk.expand(&info, Length)
        .and_then(|okm| okm.fill(&mut key))
        .map_err(|_| anyhow!("invalid sync key derivation"))?;
    Ok(key)
}

pub(super) fn encrypt(key: &Key, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let nonce = random::<12>()?;
    let mut ciphertext = plaintext.to_vec();
    aead_key(key)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(aad),
            &mut ciphertext,
        )
        .map_err(|_| anyhow!("could not encrypt sync file"))?;
    let mut out = nonce.to_vec();
    out.extend(ciphertext);
    Ok(out)
}

pub(super) fn decrypt(key: &Key, aad: &[u8], bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let (nonce, ciphertext) = bytes
        .split_at_checked(12)
        .ok_or_else(|| anyhow!("short sync file"))?;
    let mut out = Zeroizing::new(ciphertext.to_vec());
    let len = aead_key(key)?
        .open_in_place(
            aead::Nonce::assume_unique_for_key(nonce.try_into()?),
            aead::Aad::from(aad),
            out.as_mut_slice(),
        )
        .map_err(|_| anyhow!("invalid sync ciphertext"))?
        .len();
    out.truncate(len);
    Ok(out)
}

fn aead_key(key: &Key) -> Result<aead::LessSafeKey> {
    aead::UnboundKey::new(&aead::CHACHA20_POLY1305, key)
        .map(aead::LessSafeKey::new)
        .map_err(|_| anyhow!("invalid sync encryption key"))
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Header {
    pub writer: String,
    pub epoch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ephemeral: Option<Key>,
}

fn context(group: &str, path: &str, header: &[u8]) -> Vec<u8> {
    let mut data = format!("meron-sync/v1/{group}/{path}\0").into_bytes();
    data.extend(header);
    data
}

pub(super) fn seal<T: Serialize>(
    group: &str,
    path: &str,
    identity: &PrivateKeys,
    header: Header,
    key: &Key,
    data: &T,
) -> Result<Vec<u8>> {
    let plaintext = Zeroizing::new(serde_json::to_vec(data)?);
    seal_bytes(group, path, identity, header, key, &plaintext)
}

pub(super) fn seal_bytes(
    group: &str,
    path: &str,
    identity: &PrivateKeys,
    header: Header,
    key: &Key,
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let header = serde_json::to_vec(&header)?;
    let mut signed = context(group, path, &header);
    let ciphertext = encrypt(key, &signed, plaintext)?;
    signed.extend(&ciphertext);
    let signature = identity.sign(&signed)?;
    let mut bytes = u16::try_from(header.len())?.to_be_bytes().to_vec();
    bytes.extend(header);
    bytes.extend(ciphertext);
    bytes.extend(signature);
    Ok(bytes)
}

pub(super) struct File<'a> {
    pub header: Header,
    header_bytes: &'a [u8],
    ciphertext: &'a [u8],
    signature: &'a [u8],
}

impl<'a> File<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let (length, rest) = bytes
            .split_at_checked(2)
            .ok_or_else(|| anyhow!("short sync file"))?;
        let length = u16::from_be_bytes(length.try_into()?) as usize;
        let (header, rest) = rest
            .split_at_checked(length)
            .ok_or_else(|| anyhow!("short sync header"))?;
        ensure!(rest.len() >= 64 + 12 + 16, "short sync envelope");
        let (ciphertext, signature) = rest.split_at(rest.len() - 64);
        Ok(Self {
            header: serde_json::from_slice(header)?,
            header_bytes: header,
            ciphertext,
            signature,
        })
    }

    pub fn verify(&self, group: &str, path: &str, public: &PublicKeys) -> Result<()> {
        let mut signed = context(group, path, self.header_bytes);
        signed.extend(self.ciphertext);
        verify(public, &signed, self.signature)
    }

    pub fn open<T: DeserializeOwned>(&self, group: &str, path: &str, key: &Key) -> Result<T> {
        Ok(serde_json::from_slice(&self.open_bytes(group, path, key)?)?)
    }

    pub fn open_bytes(&self, group: &str, path: &str, key: &Key) -> Result<Zeroizing<Vec<u8>>> {
        decrypt(
            key,
            &context(group, path, self.header_bytes),
            self.ciphertext,
        )
    }
}

fn box_key(
    private: &StaticSecret,
    peer: &PublicKey,
    context: &str,
    ephemeral: &PublicKey,
    recipient: &PublicKey,
) -> Result<Key> {
    let shared = private.diffie_hellman(peer);
    // Reject low-order inputs which produce a publicly known shared secret.
    ensure!(shared.was_contributory(), "invalid X25519 public key");
    let mut info = format!("{context}\0").into_bytes();
    info.extend(ephemeral.as_bytes());
    info.extend(recipient.as_bytes());
    derive(shared.as_bytes(), &info)
}

pub(super) fn seal_box<T: Serialize>(
    group: &str,
    path: &str,
    identity: &PrivateKeys,
    mut header: Header,
    recipient: &PublicKeys,
    value: &T,
) -> Result<Vec<u8>> {
    let secret = StaticSecret::from(random::<32>()?);
    let ephemeral = PublicKey::from(&secret);
    let recipient = PublicKey::from(recipient.agreement);
    let label = format!("sealed/{group}/{path}/{}", header.epoch);
    let key = Zeroizing::new(box_key(
        &secret, &recipient, &label, &ephemeral, &recipient,
    )?);
    header.ephemeral = Some(ephemeral.to_bytes());
    seal(group, path, identity, header, &key, value)
}

pub(super) fn open_box<T: DeserializeOwned>(
    group: &str,
    path: &str,
    identity: &PrivateKeys,
    epoch: &str,
    writer: &PublicKeys,
    bytes: &[u8],
) -> Result<T> {
    let file = File::parse(bytes)?;
    ensure!(
        file.header.writer == writer.id() && file.header.epoch == epoch,
        "wrong key package epoch or writer"
    );
    file.verify(group, path, writer)?;
    open_sealed(group, path, identity, &file)
}

/// For joining claims the signer is conveyed inside, and the caller verifies
/// its signature and the inviter's grant before using any of the contents.
pub(super) fn open_sealed<T: DeserializeOwned>(
    group: &str,
    path: &str,
    identity: &PrivateKeys,
    file: &File<'_>,
) -> Result<T> {
    let ephemeral = file
        .header
        .ephemeral
        .ok_or_else(|| anyhow!("missing sealed file public key"))?;
    let label = format!("sealed/{group}/{path}/{}", file.header.epoch);
    let secret = StaticSecret::from(identity.agreement);
    let recipient = PublicKey::from(&secret);
    let ephemeral = PublicKey::from(ephemeral);
    let key = Zeroizing::new(box_key(
        &secret, &ephemeral, &label, &ephemeral, &recipient,
    )?);
    file.open(group, path, &key)
}

pub(super) fn valid_agreement(public: &PublicKeys) -> bool {
    StaticSecret::from([1; 32])
        .diffie_hellman(&PublicKey::from(public.agreement))
        .was_contributory()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_box_key_binds_both_public_key_encodings() -> Result<()> {
        let sender = StaticSecret::from([1; 32]);
        let receiver = StaticSecret::from([2; 32]);
        let ephemeral = PublicKey::from(&sender);
        let recipient = PublicKey::from(&receiver);
        let key = box_key(&sender, &recipient, "test", &ephemeral, &recipient)?;
        assert_eq!(
            key,
            box_key(&receiver, &ephemeral, "test", &ephemeral, &recipient)?
        );

        // X25519 ignores the high bit of a Montgomery public key encoding.
        // HKDF must distinguish the encodings even when ECDH gives the same secret.
        let alternate = |key: PublicKey| {
            let mut bytes = key.to_bytes();
            bytes[31] ^= 0x80;
            PublicKey::from(bytes)
        };
        let alt_recipient = alternate(recipient);
        let alt_ephemeral = alternate(ephemeral);
        assert_eq!(
            sender.diffie_hellman(&recipient).as_bytes(),
            sender.diffie_hellman(&alt_recipient).as_bytes()
        );
        assert_ne!(
            key,
            box_key(&sender, &alt_recipient, "test", &ephemeral, &alt_recipient)?
        );
        assert_eq!(
            receiver.diffie_hellman(&ephemeral).as_bytes(),
            receiver.diffie_hellman(&alt_ephemeral).as_bytes()
        );
        assert_ne!(
            key,
            box_key(
                &receiver,
                &alt_ephemeral,
                "test",
                &alt_ephemeral,
                &recipient
            )?
        );
        Ok(())
    }
}
