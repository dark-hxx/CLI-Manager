//! Keychain holds one random key, never a transcript, proxy URL or workspace.
use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, OsRng, Payload, rand_core::RngCore},
};
use anyhow::{Result, anyhow, ensure};
use security_framework::os::macos::keychain::SecKeychain;
use zeroize::Zeroizing;

const SERVICE: &str = "CLI-Manager-GPUI";
const ACCOUNT: &str = "local-data-v1";
const FORMAT: &[u8] = b"CMGP-AES256GCM\x01";
const NONCE_LEN: usize = 12;
const NOT_FOUND: i32 = -25300;
const DUPLICATE: i32 = -25299;

fn cipher(create: bool) -> Result<Aes256Gcm> {
    #[cfg(not(test))]
    let chain = SecKeychain::default()?;
    // Test binaries must never create an application key in the login Keychain.
    #[cfg(test)]
    let chain = SecKeychain::open(
        std::env::var_os("CLI_MANAGER_TEST_KEYCHAIN")
            .ok_or_else(|| anyhow!("Missing isolated test Keychain"))?,
    )?;
    let (password, _) = match chain.find_generic_password(SERVICE, ACCOUNT) {
        Err(e) if create && e.code() == NOT_FOUND => {
            let mut key = Zeroizing::new([0_u8; 32]);
            OsRng
                .try_fill_bytes(&mut key[..])
                .map_err(|_| anyhow!("Secure random unavailable"))?;
            // Add only. A concurrent writer may already have created the key.
            if let Err(e) = chain.add_generic_password(SERVICE, ACCOUNT, &key[..])
                && e.code() != DUPLICATE
            {
                return Err(e.into());
            }
            chain.find_generic_password(SERVICE, ACCOUNT)?
        }
        result => result?,
    };
    Aes256Gcm::new_from_slice(password.as_ref()).map_err(|_| anyhow!("Invalid Keychain key"))
}

fn seal(cipher: &Aes256Gcm, text: &str) -> Result<Vec<u8>> {
    let mut nonce = [0; NONCE_LEN];
    OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|_| anyhow!("Secure random unavailable"))?;
    let encrypted = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: text.as_bytes(),
                aad: FORMAT,
            },
        )
        .map_err(|_| anyhow!("Encryption failed"))?;
    Ok([FORMAT, &nonce, &encrypted].concat())
}

fn open(cipher: &Aes256Gcm, body: &[u8]) -> Result<Zeroizing<String>> {
    let (nonce, msg) = body
        .split_at_checked(NONCE_LEN)
        .ok_or_else(|| anyhow!("Invalid protected data"))?;
    let bytes = Zeroizing::new(
        cipher
            .decrypt(Nonce::from_slice(nonce), Payload { msg, aad: FORMAT })
            .map_err(|_| anyhow!("Authentication failed"))?,
    );
    Ok(Zeroizing::new(std::str::from_utf8(&bytes)?.to_owned()))
}

pub(crate) fn protect(text: &str) -> Result<Vec<u8>> {
    seal(&cipher(true)?, text)
}

pub(crate) fn unprotect(data: &[u8]) -> Result<Zeroizing<String>> {
    let body = data
        .strip_prefix(FORMAT)
        .ok_or_else(|| anyhow!("Unsupported protected data"))?;
    ensure!(body.len() >= NONCE_LEN + 16, "Truncated protected data");
    open(&cipher(false)?, body)
}

#[test]
fn authenticated_roundtrip_without_using_real_keychain() -> Result<()> {
    let c = Aes256Gcm::new_from_slice(&[7; 32]).unwrap();
    let text = "proxy\n测试";
    let mut data = seal(&c, text)?;
    assert_ne!(data, seal(&c, text)?);
    assert_eq!(open(&c, &data[FORMAT.len()..])?.as_str(), text);
    *data.last_mut().unwrap() ^= 1;
    assert!(open(&c, &data[FORMAT.len()..]).is_err());
    assert!(unprotect(b"not a mac payload").is_err());
    assert!(unprotect(FORMAT).is_err());
    Ok(())
}
