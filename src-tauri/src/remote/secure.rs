//! The connection between a phone and a computer: pairing once with a code,
//! and encrypted messages after that.
//!
//! Pairing makes a shared key with X25519. That nobody sits in between, and
//! that whoever holds the phone sees the computer's screen, is proven with the
//! code as in Bluetooth's passkey entry: digit by digit, each side commits to
//! the digit before either shows its proof. Somebody without the code has one
//! try in 10,000, and every try has a new code.

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{EphemeralPrivateKey, UnparsedPublicKey, X25519, agree_ephemeral};
use aws_lc_rs::{constant_time, hmac, rand};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub type Res<T> = Result<T, String>;
pub type Key = [u8; 32];
pub type Code = [u8; 4];

pub const WRONG_CODE: &str = "Wrong code. Try again.";
const LOST: &str = "The connection was lost.";
const LONGEST: usize = 32 * 1024;

pub fn random<const N: usize>() -> Res<[u8; N]> {
    let mut out = [0; N];
    rand::fill(&mut out).map_err(|_| "no random numbers")?;
    Ok(out)
}

/// Four digits, each as likely as the other.
#[cfg(not(target_os = "ios"))]
pub fn new_code() -> Res<Code> {
    loop {
        let n = u16::from_be_bytes(random()?);
        if n < 60_000 {
            return Ok([1000, 100, 10, 1].map(|d| (n / d % 10) as u8));
        }
    }
}

#[cfg(any(test, target_os = "macos", target_os = "ios"))]
pub fn parse_code(text: &str) -> Option<Code> {
    let digits: Vec<u8> = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_digit(10).map(|d| d as u8))
        .collect::<Option<_>>()?;
    digits.try_into().ok()
}

pub async fn read<S: AsyncRead + Unpin>(from: &mut S) -> Res<Vec<u8>> {
    let size = from.read_u16().await.map_err(|_| LOST)? as usize;
    if size > LONGEST {
        return Err("message too long".into());
    }
    let mut out = vec![0; size];
    from.read_exact(&mut out).await.map_err(|_| LOST)?;
    Ok(out)
}

pub async fn write<S: AsyncWrite + Unpin>(to: &mut S, message: &[u8]) -> Res<()> {
    if message.len() > LONGEST {
        return Err("message too long".into());
    }
    let mut out = (message.len() as u16).to_be_bytes().to_vec();
    out.extend_from_slice(message);
    to.write_all(&out).await.map_err(|_| LOST)?;
    to.flush().await.map_err(|_| LOST.into())
}

fn mac(key: &[u8], parts: &[&[u8]]) -> Key {
    let mut c = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, key));
    for p in parts {
        c.update(&(p.len() as u32).to_be_bytes());
        c.update(p);
    }
    c.sign().as_ref().try_into().expect("32 bytes")
}

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Phone,
    Computer,
}

impl Side {
    fn name(self) -> &'static [u8] {
        match self {
            Side::Phone => b"phone",
            Side::Computer => b"computer",
        }
    }
    fn other(self) -> Self {
        match self {
            Side::Phone => Side::Computer,
            Side::Computer => Side::Phone,
        }
    }
}

/// One side's half of a new key.
pub struct Half {
    private: EphemeralPrivateKey,
    pub public: Vec<u8>,
}

impl Half {
    pub fn new() -> Res<Self> {
        let private = EphemeralPrivateKey::generate(&X25519, &rand::SystemRandom::new());
        let private = private.map_err(|_| "no key")?;
        let public = private.compute_public_key().map_err(|_| "no key")?;
        Ok(Self {
            private,
            public: public.as_ref().to_vec(),
        })
    }

    /// The shared key, once both sides have proven the code.
    pub async fn pair<S>(self, link: &mut S, side: Side, theirs: &[u8], code: Code) -> Res<Key>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let (phone, computer) = match side {
            Side::Phone => (self.public.as_slice(), theirs),
            Side::Computer => (theirs, self.public.as_slice()),
        };
        for (at, digit) in code.iter().enumerate() {
            let proof = |nonce: &[u8], side: Side| {
                mac(
                    nonce,
                    &[b"code", side.name(), &[at as u8, *digit], phone, computer],
                )
            };
            let mine: [u8; 32] = random()?;
            let check = |promise: &[u8], nonce: &[u8]| {
                let real = nonce.len() == 32
                    && constant_time::verify_slices_are_equal(promise, &proof(nonce, side.other()))
                        .is_ok();
                real.then_some(()).ok_or(WRONG_CODE)
            };
            if side == Side::Phone {
                write(link, &proof(&mine, side)).await?;
                let promise = read(link).await?;
                write(link, &mine).await?;
                // The computer hangs up at the first wrong digit.
                let nonce = read(link).await.map_err(|_| WRONG_CODE)?;
                check(&promise, &nonce)?;
            } else {
                let promise = read(link).await?;
                write(link, &proof(&mine, side)).await?;
                let nonce = read(link).await?;
                check(&promise, &nonce)?;
                write(link, &mine).await?;
            }
        }
        let their_key = UnparsedPublicKey::new(&X25519, theirs);
        agree_ephemeral(self.private, their_key, "bad key", |secret| {
            Ok(mac(secret, &[b"key", phone, computer]))
        })
        .map_err(String::from)
    }
}

/// What a phone is called by the computer, from their key.
pub fn phone_id(key: &Key) -> String {
    mac(key, &[b"phone id"])[..12]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Encrypts or decrypts one direction of one connection.
pub struct Seal {
    key: LessSafeKey,
    count: u64,
}

impl Seal {
    /// For messages from `side`. Both nonces are new for each connection.
    pub fn new(key: &Key, side: Side, phone: &[u8], computer: &[u8]) -> Res<Self> {
        let key = mac(key, &[b"messages", side.name(), phone, computer]);
        let key = UnboundKey::new(&AES_256_GCM, &key).map_err(|_| "no key")?;
        Ok(Self {
            key: LessSafeKey::new(key),
            count: 0,
        })
    }

    fn nonce(&mut self) -> Nonce {
        let mut n = [0; 12];
        n[4..].copy_from_slice(&self.count.to_be_bytes());
        self.count += 1;
        Nonce::assume_unique_for_key(n)
    }

    pub async fn send<S: AsyncWrite + Unpin>(
        &mut self,
        to: &mut S,
        message: &impl serde::Serialize,
    ) -> Res<()> {
        let mut text = serde_json::to_vec(message).map_err(|e| e.to_string())?;
        let nonce = self.nonce();
        self.key
            .seal_in_place_append_tag(nonce, Aad::empty(), &mut text)
            .map_err(|_| "couldn't encrypt")?;
        write(to, &text).await
    }

    pub async fn receive<S: AsyncRead + Unpin, T: serde::de::DeserializeOwned>(
        &mut self,
        from: &mut S,
    ) -> Res<T> {
        let mut text = read(from).await?;
        let nonce = self.nonce();
        let text = self
            .key
            .open_in_place(nonce, Aad::empty(), &mut text)
            .map_err(|_| "a message that isn't from the paired device")?;
        serde_json::from_slice(text).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pair(phone: Code, computer: Code) -> (Res<Key>, Res<Key>) {
        let (mut a, mut b) = tokio::io::duplex(4096);
        let (p, c) = (Half::new().unwrap(), Half::new().unwrap());
        let (pk, ck) = (p.public.clone(), c.public.clone());
        tokio::join!(
            async move { p.pair(&mut a, Side::Phone, &ck, phone).await },
            async move { c.pair(&mut b, Side::Computer, &pk, computer).await }
        )
    }

    #[test]
    fn pairing_needs_the_code() {
        tauri::async_runtime::block_on(async {
            let (p, c) = pair([1, 2, 3, 4], [1, 2, 3, 4]).await;
            assert!(p.is_ok() && p == c);
            for wrong in [[0, 2, 3, 4], [1, 2, 3, 5]] {
                let (p, c) = pair(wrong, [1, 2, 3, 4]).await;
                assert_eq!(p, Err(WRONG_CODE.into()));
                assert_eq!(c, Err(WRONG_CODE.into()));
            }
        });
    }

    /// Somebody in between gives each side a key of their own and passes the
    /// rest on.
    #[test]
    fn nobody_in_between() {
        tauri::async_runtime::block_on(async {
            let (mut a, mut b) = tokio::io::duplex(4096);
            let (p, c) = (Half::new().unwrap(), Half::new().unwrap());
            let thief = Half::new().unwrap().public;
            let other = thief.clone();
            let (p, c) = tokio::join!(
                async move { p.pair(&mut a, Side::Phone, &thief, [7; 4]).await },
                async move { c.pair(&mut b, Side::Computer, &other, [7; 4]).await }
            );
            assert!(p.is_err() && c.is_err());
        });
    }

    #[test]
    fn messages() {
        tauri::async_runtime::block_on(async {
            let (mut a, mut b) = tokio::io::duplex(4096);
            let seal = |key: u8, side| Seal::new(&[key; 32], side, b"p", b"c").unwrap();
            let (mut out, mut into) = (seal(1, Side::Phone), seal(1, Side::Phone));
            for n in 0..3 {
                out.send(&mut a, &n).await.unwrap();
                assert_eq!(into.receive::<_, i32>(&mut b).await, Ok(n));
            }
            // Another key, the other direction, and a message sent again.
            for mut wrong in [seal(2, Side::Phone), seal(1, Side::Computer)] {
                seal(1, Side::Phone).send(&mut a, &1).await.unwrap();
                assert!(wrong.receive::<_, i32>(&mut b).await.is_err());
            }
            seal(1, Side::Phone).send(&mut a, &0).await.unwrap();
            assert!(into.receive::<_, i32>(&mut b).await.is_err());
        });
    }

    #[test]
    fn codes() {
        assert_eq!(parse_code(" 12 34"), Some([1, 2, 3, 4]));
        assert_eq!(parse_code("123"), None);
        assert_eq!(parse_code("12a4"), None);
        assert!(new_code().unwrap().iter().all(|d| *d < 10));
    }
}
