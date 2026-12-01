//! `crypto` module: SHA-256, HMAC-SHA256, PBKDF2 password hashing, secure
//! random tokens and constant-time comparison. Implemented in pure Rust with
//! no third-party dependencies.

use super::{arity, make_module, opt_int, str_arg};
use crate::runtime::interp::{R, rt, rt_hint};
use crate::runtime::value::Value;

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
    0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
    0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
    0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
    0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
    0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
    0xc67178f2,
];
const H0: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];

fn compress(state: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([block[4 * i], block[4 * i + 1], block[4 * i + 2], block[4 * i + 3]]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (s, v) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *s = s.wrapping_add(v);
    }
}

/// SHA-256 of `prefix_state` (already-absorbed 64-byte blocks) followed by `data`.
fn sha256_from(mut state: [u32; 8], absorbed: u64, data: &[u8]) -> [u8; 32] {
    let mut chunks = data.chunks_exact(64);
    for block in &mut chunks {
        compress(&mut state, block);
    }
    let rem = chunks.remainder();
    let bit_len = (absorbed + data.len() as u64) * 8;
    let mut tail = [0u8; 128];
    tail[..rem.len()].copy_from_slice(rem);
    tail[rem.len()] = 0x80;
    let total = if rem.len() < 56 { 64 } else { 128 };
    tail[total - 8..total].copy_from_slice(&bit_len.to_be_bytes());
    for block in tail[..total].chunks_exact(64) {
        compress(&mut state, block);
    }
    let mut out = [0u8; 32];
    for (i, v) in state.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    sha256_from(H0, 0, data)
}

/// HMAC-SHA256 with precomputed inner/outer states (fast for PBKDF2).
struct Hmac {
    inner: [u32; 8],
    outer: [u32; 8],
}

impl Hmac {
    fn new(key: &[u8]) -> Self {
        let mut k = [0u8; 64];
        if key.len() > 64 {
            k[..32].copy_from_slice(&sha256(key));
        } else {
            k[..key.len()].copy_from_slice(key);
        }
        let mut ipad = [0u8; 64];
        let mut opad = [0u8; 64];
        for i in 0..64 {
            ipad[i] = k[i] ^ 0x36;
            opad[i] = k[i] ^ 0x5c;
        }
        let mut inner = H0;
        compress(&mut inner, &ipad);
        let mut outer = H0;
        compress(&mut outer, &opad);
        Hmac { inner, outer }
    }
    fn mac(&self, msg: &[u8]) -> [u8; 32] {
        let ih = sha256_from(self.inner, 64, msg);
        sha256_from(self.outer, 64, &ih)
    }
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    Hmac::new(key).mac(msg)
}

fn pbkdf2(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let h = Hmac::new(password);
    let mut msg = salt.to_vec();
    msg.extend_from_slice(&1u32.to_be_bytes());
    let mut u = h.mac(&msg);
    let mut out = u;
    for _ in 1..iterations {
        u = h.mac(&u);
        for (o, x) in out.iter_mut().zip(u.iter()) {
            *o ^= x;
        }
    }
    out
}

/// SHA-1. Only for protocols that require it (the WebSocket handshake); it is
/// not offered to Korr programs, because it is no longer collision resistant.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for block in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Cryptographically secure random bytes from the operating system.
#[cfg(not(windows))]
pub fn random_bytes(n: usize) -> R<Vec<u8>> {
    use std::io::Read;
    let mut buf = vec![0u8; n];
    let mut f = std::fs::File::open("/dev/urandom")
        .map_err(|_| rt("CryptoError", "Secure random source /dev/urandom is not available on this platform"))?;
    f.read_exact(&mut buf).map_err(|e| rt("CryptoError", format!("Cannot read secure random bytes: {}", e)))?;
    Ok(buf)
}

#[cfg(windows)]
#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(algorithm: *mut core::ffi::c_void, buffer: *mut u8, len: u32, flags: u32) -> i32;
}

/// Cryptographically secure random bytes from the operating system.
#[cfg(windows)]
pub fn random_bytes(n: usize) -> R<Vec<u8>> {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    let mut buf = vec![0u8; n];
    // SAFETY: `buf` is a valid, writable buffer of exactly `n` bytes, and a null
    // algorithm handle is permitted together with BCRYPT_USE_SYSTEM_PREFERRED_RNG.
    let status =
        unsafe { BCryptGenRandom(std::ptr::null_mut(), buf.as_mut_ptr(), n as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if status != 0 {
        return Err(rt("CryptoError", format!("BCryptGenRandom failed with status {:#x}", status)));
    }
    Ok(buf)
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

const DEFAULT_ITERATIONS: i64 = 600_000;

pub fn module() -> Value {
    make_module(vec![
        (
            "sha256",
            Value::native("crypto.sha256", |_, args| {
                arity("crypto.sha256", &args, 1, 1)?;
                Ok(Value::string(hex(&sha256(str_arg("crypto.sha256", &args, 0)?.as_bytes()))))
            }),
        ),
        (
            "hmac_sha256",
            Value::native("crypto.hmac_sha256", |_, args| {
                arity("crypto.hmac_sha256", &args, 2, 2)?;
                let key = str_arg("crypto.hmac_sha256", &args, 0)?;
                let msg = str_arg("crypto.hmac_sha256", &args, 1)?;
                Ok(Value::string(hex(&hmac_sha256(key.as_bytes(), msg.as_bytes()))))
            }),
        ),
        (
            "token",
            Value::native("crypto.token", |_, args| {
                let n = opt_int("crypto.token", &args, 0, 32)?;
                if !(1..=1024).contains(&n) {
                    return Err(rt("ValueError", "crypto.token(n) needs 1 <= n <= 1024 bytes"));
                }
                Ok(Value::string(hex(&random_bytes(n as usize)?)))
            }),
        ),
        (
            "uuid",
            Value::native("crypto.uuid", |_, _| {
                let mut b = random_bytes(16)?;
                b[6] = (b[6] & 0x0f) | 0x40;
                b[8] = (b[8] & 0x3f) | 0x80;
                let h = hex(&b);
                Ok(Value::string(format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])))
            }),
        ),
        (
            "equal",
            Value::native("crypto.equal", |_, args| {
                arity("crypto.equal", &args, 2, 2)?;
                let a = str_arg("crypto.equal", &args, 0)?;
                let b = str_arg("crypto.equal", &args, 1)?;
                Ok(Value::Bool(constant_time_eq(a.as_bytes(), b.as_bytes())))
            }),
        ),
        (
            "hash_password",
            Value::native("crypto.hash_password", |_, args| {
                arity("crypto.hash_password", &args, 1, 2)?;
                let pw = str_arg("crypto.hash_password", &args, 0)?;
                let iters = opt_int("crypto.hash_password", &args, 1, DEFAULT_ITERATIONS)?;
                if !(1_000..=10_000_000).contains(&iters) {
                    return Err(rt("ValueError", "iterations must be between 1000 and 10000000"));
                }
                let salt = random_bytes(16)?;
                let dk = pbkdf2(pw.as_bytes(), &salt, iters as u32);
                Ok(Value::string(format!("pbkdf2_sha256${}${}${}", iters, hex(&salt), hex(&dk))))
            }),
        ),
        (
            "verify_password",
            Value::native("crypto.verify_password", |_, args| {
                arity("crypto.verify_password", &args, 2, 2)?;
                let pw = str_arg("crypto.verify_password", &args, 0)?;
                let stored = str_arg("crypto.verify_password", &args, 1)?;
                let parts: Vec<&str> = stored.split('$').collect();
                let bad = || {
                    rt_hint(
                        "ValueError",
                        "Invalid password hash format",
                        "pass a value produced by crypto.hash_password()",
                    )
                };
                if parts.len() != 4 || parts[0] != "pbkdf2_sha256" {
                    return Err(bad());
                }
                let iters: u32 = parts[1].parse().map_err(|_| bad())?;
                if !(1_000..=10_000_000).contains(&iters) {
                    return Err(bad());
                }
                let salt = unhex(parts[2]).ok_or_else(bad)?;
                let expected = unhex(parts[3]).ok_or_else(bad)?;
                let dk = pbkdf2(pw.as_bytes(), &salt, iters);
                Ok(Value::Bool(constant_time_eq(&dk, &expected)))
            }),
        ),
    ])
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_vectors() {
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(hex(&sha1(long)), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
        assert_eq!(hex(&sha1(&[b'a'; 1000])), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
    }

    #[test]
    fn sha256_vectors() {
        assert_eq!(hex(&sha256(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let long = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
        assert_eq!(hex(&sha256(long)), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
    }

    #[test]
    fn hmac_vector() {
        // RFC 4231 test case 2
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn pbkdf2_vector() {
        // RFC 7914 section 11 (PBKDF2-HMAC-SHA256, c=1, first 32 bytes)
        assert_eq!(
            hex(&pbkdf2(b"passwd", b"salt", 1)),
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc"
        );
    }
}
