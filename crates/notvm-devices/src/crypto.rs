//! The system's cryptography (CommonCrypto, part of libSystem): nothing here computes a cipher or a hash itself.
//!
//! Everything but the XTS calls is public API. XTS is not: `kCCModeXTS` and `CCCryptorEncryptDataBlock` are exported
//! by libcommonCrypto and declared only in Apple's `CommonCryptorSPI.h`. A system that changed them would fail the
//! self-test in [`Xts::new`], and no disk would be read or written.

use std::ffi::{c_char, c_int, c_void};
use std::io;

const ENCRYPT: u32 = 0;
const DECRYPT: u32 = 1;
const AES: u32 = 0;
const MODE_XTS: u32 = 8;
const MODE_CTR: u32 = 4;
/// `kCCModeOptionCTR_BE`: the counter is one big-endian number.
const CTR_BIG_ENDIAN: u32 = 2;
const PBKDF2: u32 = 2;
const WRAP_AES: u32 = 1;
const SUCCESS: i32 = 0;
/// `kCCHmacAlgSHA256`.
const HMAC_SHA256: u32 = 2;

/// The hash PBKDF2 is run with.
#[derive(Clone, Copy)]
pub enum Prf {
    #[cfg(test)]
    Sha256 = 3,
    Sha512 = 5,
}

extern "C" {
    fn CCKeyDerivationPBKDF(
        algorithm: u32,
        password: *const c_char,
        password_len: usize,
        salt: *const u8,
        salt_len: usize,
        prf: u32,
        rounds: u32,
        derived: *mut u8,
        derived_len: usize,
    ) -> c_int;
    fn CCCalibratePBKDF(
        algorithm: u32,
        password_len: usize,
        salt_len: usize,
        prf: u32,
        derived_len: usize,
        msec: u32,
    ) -> u32;
    fn CCHmac(algorithm: u32, key: *const u8, key_len: usize, data: *const u8, data_len: usize, mac: *mut u8);
    fn CCRandomGenerateBytes(bytes: *mut u8, count: usize) -> i32;
    static CCrfc3394_iv: *const u8;
    static CCrfc3394_ivLen: usize;
    fn CCSymmetricKeyWrap(
        algorithm: u32,
        iv: *const u8,
        iv_len: usize,
        kek: *const u8,
        kek_len: usize,
        raw: *const u8,
        raw_len: usize,
        wrapped: *mut u8,
        wrapped_len: *mut usize,
    ) -> c_int;
    fn CCSymmetricKeyUnwrap(
        algorithm: u32,
        iv: *const u8,
        iv_len: usize,
        kek: *const u8,
        kek_len: usize,
        wrapped: *const u8,
        wrapped_len: usize,
        raw: *mut u8,
        raw_len: *mut usize,
    ) -> c_int;
    fn CCCryptorCreateWithMode(
        operation: u32,
        mode: u32,
        algorithm: u32,
        padding: u32,
        iv: *const c_void,
        key: *const u8,
        key_len: usize,
        tweak: *const u8,
        tweak_len: usize,
        rounds: c_int,
        options: u32,
        cryptor: *mut *mut c_void,
    ) -> i32;
    fn CCCryptorEncryptDataBlock(c: *mut c_void, tweak: *const u8, input: *const u8, len: usize, out: *mut u8) -> i32;
    fn CCCryptorDecryptDataBlock(c: *mut c_void, tweak: *const u8, input: *const u8, len: usize, out: *mut u8) -> i32;
    fn CCCryptorRelease(c: *mut c_void) -> i32;
    fn CCCryptorUpdate(
        c: *mut c_void,
        input: *const u8,
        input_len: usize,
        out: *mut u8,
        out_len: usize,
        moved: *mut usize,
    ) -> i32;
    fn memset_s(s: *mut c_void, smax: usize, c: c_int, n: usize) -> c_int;
}

/// Overwrite `bytes` with zeros, in a way the compiler may not leave out.
pub fn wipe(bytes: &mut [u8]) {
    // SAFETY: the buffer and its length.
    unsafe { memset_s(bytes.as_mut_ptr().cast(), bytes.len(), 0, bytes.len()) };
}

/// Bytes that are a password or a key: wiped when dropped, and not printed.
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(bytes: Vec<u8>) -> Secret {
        Secret(bytes)
    }
}

impl std::ops::Deref for Secret {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

fn failed(what: &str, status: i32) -> io::Error {
    io::Error::other(format!("{what} failed ({status})"))
}

pub fn random(out: &mut [u8]) -> io::Result<()> {
    // SAFETY: the buffer and its length.
    match unsafe { CCRandomGenerateBytes(out.as_mut_ptr(), out.len()) } {
        SUCCESS => Ok(()),
        status => Err(failed("the system's random generator", status)),
    }
}

pub fn pbkdf2(prf: Prf, password: &[u8], salt: &[u8], rounds: u32, out: &mut [u8]) -> io::Result<()> {
    // SAFETY: each pointer goes with its length.
    let status = unsafe {
        CCKeyDerivationPBKDF(
            PBKDF2,
            password.as_ptr().cast(),
            password.len(),
            salt.as_ptr(),
            salt.len(),
            prf as u32,
            rounds,
            out.as_mut_ptr(),
            out.len(),
        )
    };
    match status {
        SUCCESS => Ok(()),
        status => Err(failed("deriving the key from the password", status)),
    }
}

/// How many rounds of PBKDF2-HMAC-SHA512 take about `msec` on this Mac.
pub fn calibrate(msec: u32) -> u32 {
    // SAFETY: takes numbers only.
    unsafe { CCCalibratePBKDF(PBKDF2, 16, 32, Prf::Sha512 as u32, 64, msec) }
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = [0; 32];
    // SAFETY: each pointer goes with its length, and the result has the size of a SHA-256 digest.
    unsafe { CCHmac(HMAC_SHA256, key.as_ptr(), key.len(), data.as_ptr(), data.len(), mac.as_mut_ptr()) };
    mac
}

/// Whether the two are the same, taking as long whether they differ at the start or at the end.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |differ, (x, y)| differ | (x ^ y)) == 0
}

/// AES key wrap (RFC 3394) of `key` under `kek`. The result is 8 bytes longer than `key`.
pub fn wrap(kek: &[u8], key: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = vec![0; key.len() + 8];
    let mut length = out.len();
    // SAFETY: each pointer goes with its length; the output is as long as the call is told.
    let status = unsafe {
        CCSymmetricKeyWrap(
            WRAP_AES,
            CCrfc3394_iv,
            CCrfc3394_ivLen,
            kek.as_ptr(),
            kek.len(),
            key.as_ptr(),
            key.len(),
            out.as_mut_ptr(),
            &mut length,
        )
    };
    if status != SUCCESS || length != out.len() {
        return Err(failed("wrapping the key", status));
    }
    Ok(out)
}

/// The key that `wrapped` holds. Fails if `kek` is not the one it was wrapped with.
pub fn unwrap(kek: &[u8], wrapped: &[u8]) -> io::Result<Secret> {
    let mut out = Secret(vec![0; wrapped.len().saturating_sub(8)]);
    let mut length = out.0.len();
    // SAFETY: as in `wrap`.
    let status = unsafe {
        CCSymmetricKeyUnwrap(
            WRAP_AES,
            CCrfc3394_iv,
            CCrfc3394_ivLen,
            kek.as_ptr(),
            kek.len(),
            wrapped.as_ptr(),
            wrapped.len(),
            out.0.as_mut_ptr(),
            &mut length,
        )
    };
    if status != SUCCESS || length != out.0.len() {
        return Err(failed("unwrapping the key", status));
    }
    Ok(out)
}

/// AES in counter mode (NIST SP 800-38A) over `data`, in place; the same call decrypts. `counter` is the first
/// block's, and no block of it may be used twice with one key. Nothing is authenticated: see [`crate::sealed`].
pub fn ctr(key: &[u8], counter: &[u8; 16], data: &mut [u8]) -> io::Result<()> {
    if key.len() != 16 && key.len() != 32 {
        return Err(io::Error::other("an AES key is 16 or 32 bytes"));
    }
    let mut cryptor = std::ptr::null_mut();
    // SAFETY: the key goes with its length, the counter is a block, and `cryptor` takes the result.
    let status = unsafe {
        CCCryptorCreateWithMode(
            ENCRYPT,
            MODE_CTR,
            AES,
            0,
            counter.as_ptr().cast(),
            key.as_ptr(),
            key.len(),
            std::ptr::null(),
            0,
            0,
            CTR_BIG_ENDIAN,
            &mut cryptor,
        )
    };
    if status != SUCCESS || cryptor.is_null() {
        return Err(failed("setting up AES-CTR", status));
    }
    let cryptor = Cryptor(cryptor);
    let mut moved = 0;
    let at = data.as_mut_ptr();
    // SAFETY: counter mode gives as many bytes as it takes, and may do so where they are.
    let status = unsafe { CCCryptorUpdate(cryptor.0, at, data.len(), at, data.len(), &mut moved) };
    if status != SUCCESS || moved != data.len() {
        return Err(failed("AES-CTR", status));
    }
    Ok(())
}

/// One direction of one key pair.
struct Cryptor(*mut c_void);

impl Cryptor {
    fn new(operation: u32, key: &[u8], tweak_key: &[u8]) -> io::Result<Cryptor> {
        let mut cryptor = std::ptr::null_mut();
        // SAFETY: the keys go with their lengths, and `cryptor` takes the result.
        let status = unsafe {
            CCCryptorCreateWithMode(
                operation,
                MODE_XTS,
                AES,
                0,
                std::ptr::null(),
                key.as_ptr(),
                key.len(),
                tweak_key.as_ptr(),
                tweak_key.len(),
                0,
                0,
                &mut cryptor,
            )
        };
        if status != SUCCESS || cryptor.is_null() {
            return Err(failed("setting up AES-XTS", status));
        }
        Ok(Cryptor(cryptor))
    }
}

impl Drop for Cryptor {
    fn drop(&mut self) {
        // SAFETY: made by `CCCryptorCreateWithMode`, and released once. It wipes its key schedule.
        unsafe { CCCryptorRelease(self.0) };
    }
}

/// AES-XTS (IEEE 1619) over whole data units: a sector, numbered.
pub struct Xts {
    encrypt: Cryptor,
    decrypt: Cryptor,
}

// SAFETY: the cryptors are this value's alone and are not tied to the thread that made them.
unsafe impl Send for Xts {}

fn tweak(unit: u64) -> [u8; 16] {
    let mut t = [0; 16];
    t[..8].copy_from_slice(&unit.to_le_bytes());
    t
}

impl Xts {
    /// `key` is the data key followed by the tweak key: 64 bytes for AES-256, 32 for AES-128.
    pub fn new(key: &[u8]) -> io::Result<Xts> {
        self_test()?;
        Xts::unchecked(key)
    }

    fn unchecked(key: &[u8]) -> io::Result<Xts> {
        if key.len() != 32 && key.len() != 64 {
            return Err(io::Error::other("an XTS key is 32 or 64 bytes"));
        }
        let (data, tweaking) = key.split_at(key.len() / 2);
        Ok(Xts { encrypt: Cryptor::new(ENCRYPT, data, tweaking)?, decrypt: Cryptor::new(DECRYPT, data, tweaking)? })
    }

    fn run(&self, encrypt: bool, unit: u64, input: &[u8], out: &mut [u8]) -> io::Result<()> {
        assert!(input.len() == out.len() && input.len() >= 16 && input.len().is_multiple_of(16));
        let t = tweak(unit);
        let (i, o, n) = (input.as_ptr(), out.as_mut_ptr(), input.len());
        // SAFETY: the tweak is 16 bytes, and input and output are `n` bytes each and do not overlap.
        let status = unsafe {
            match encrypt {
                true => CCCryptorEncryptDataBlock(self.encrypt.0, t.as_ptr(), i, n, o),
                false => CCCryptorDecryptDataBlock(self.decrypt.0, t.as_ptr(), i, n, o),
            }
        };
        match status {
            SUCCESS => Ok(()),
            status => Err(failed("AES-XTS", status)),
        }
    }

    pub fn encrypt(&self, unit: u64, plain: &[u8], out: &mut [u8]) -> io::Result<()> {
        self.run(true, unit, plain, out)
    }

    pub fn decrypt(&self, unit: u64, sealed: &[u8], out: &mut [u8]) -> io::Result<()> {
        self.run(false, unit, sealed, out)
    }
}

/// The start of IEEE 1619-2007's vector 10, which is AES-256.
fn self_test() -> io::Result<()> {
    static PASSED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let passed = *PASSED.get_or_init(|| {
        let mut key = [0; 64];
        key[..32].copy_from_slice(&unhex::<32>("2718281828459045235360287471352662497757247093699959574966967627"));
        key[32..].copy_from_slice(&unhex::<32>("3141592653589793238462643383279502884197169399375105820974944592"));
        let plain: Vec<u8> = (0..512).map(|i| i as u8).collect();
        let mut out = vec![0; 512];
        let made = Xts::unchecked(&key).and_then(|xts| xts.encrypt(0xff, &plain, &mut out));
        made.is_ok() && out[..16] == unhex::<16>("1c3b3a102f770386e4836c99e370cf9b")
    });
    match passed {
        true => Ok(()),
        false => Err(io::Error::other("this system's AES-XTS does not give the published result")),
    }
}

fn unhex<const N: usize>(text: &str) -> [u8; N] {
    let mut out = [0; N];
    for (at, byte) in out.iter_mut().enumerate() {
        *byte = text.get(at * 2..at * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn pbkdf2_gives_the_published_results() {
        // RFC 7914, section 11.
        let mut out = [0; 64];
        pbkdf2(Prf::Sha256, b"passwd", b"salt", 1, &mut out).unwrap();
        assert_eq!(
            hex(&out),
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc\
             49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"
        );
        // The widely published PBKDF2-HMAC-SHA512 results for "password" and "salt".
        for (rounds, expected) in [
            (
                1,
                "867f70cf1ade02cff3752599a3a53dc4af34c7a669815ae5d513554e1c8cf252\
                 c02d470a285a0501bad999bfe943c08f050235d7d68b1da55e63f73b60a57fce",
            ),
            (
                2,
                "e1d9c16aa681708a45f5c7c4e215ceb66e011a2e9f0040713f18aefdb866d53c\
                 f76cab2868a39b9f7840edce4fef5a82be67335c77a6068e04112754f27ccf4e",
            ),
        ] {
            pbkdf2(Prf::Sha512, b"password", b"salt", rounds, &mut out).unwrap();
            assert_eq!(hex(&out), expected);
        }
    }

    #[test]
    fn hmac_and_key_wrap_give_the_published_results() {
        // RFC 4231, test case 2.
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // RFC 3394, section 4.6: 256 bits of key data under a 256-bit KEK.
        let kek = unhex::<32>("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        let key = unhex::<32>("00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
        let wrapped = wrap(&kek, &key).unwrap();
        assert_eq!(hex(&wrapped), "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21");
        assert_eq!(&*unwrap(&kek, &wrapped).unwrap(), key);
        assert!(unwrap(&[1; 32], &wrapped).is_err());
    }

    #[test]
    fn ctr_gives_the_published_results() {
        // NIST SP 800-38A, F.5.5: CTR-AES256, the first two blocks.
        let key = unhex::<32>("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4");
        let counter = unhex::<16>("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff");
        let plain = unhex::<32>("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
        let mut data = plain;
        ctr(&key, &counter, &mut data).unwrap();
        assert_eq!(hex(&data), "601ec313775789a5b7a7f504bbf3d228f443e3ca4d62b59aca84e990cacaf5c5");
        ctr(&key, &counter, &mut data).unwrap();
        assert_eq!(data, plain);
    }

    /// IEEE 1619-2007, appendix B.
    #[test]
    fn xts_gives_the_published_results() {
        // Vector 2: AES-128.
        let mut key = [0x11; 32];
        key[16..].fill(0x22);
        let xts = Xts::new(&key).unwrap();
        let plain = [0x44; 32];
        let (mut sealed, mut back) = ([0; 32], [0; 32]);
        xts.encrypt(0x33_3333_3333, &plain, &mut sealed).unwrap();
        assert_eq!(hex(&sealed), "c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0");
        xts.decrypt(0x33_3333_3333, &sealed, &mut back).unwrap();
        assert_eq!(back, plain);

        // Vector 10: AES-256 over a 512-byte sector.
        let mut key = [0; 64];
        key[..32].copy_from_slice(&unhex::<32>("2718281828459045235360287471352662497757247093699959574966967627"));
        key[32..].copy_from_slice(&unhex::<32>("3141592653589793238462643383279502884197169399375105820974944592"));
        let xts = Xts::new(&key).unwrap();
        let plain: Vec<u8> = (0..512).map(|i| i as u8).collect();
        let mut sealed = vec![0; 512];
        xts.encrypt(0xff, &plain, &mut sealed).unwrap();
        assert_eq!(
            hex(&sealed[..64]),
            "1c3b3a102f770386e4836c99e370cf9bea00803f5e482357a4ae12d414a3e63b\
             5d31e276f8fe4a8d66b317f9ac683f44680a86ac35adfc3345befecb4bb188fd"
        );
        let mut back = vec![0; 512];
        xts.decrypt(0xff, &sealed, &mut back).unwrap();
        assert_eq!(back, plain);
    }
}
