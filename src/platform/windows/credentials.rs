use anyhow::{Result, anyhow, ensure};
use std::{
    ptr::{null, null_mut},
    slice,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};
use zeroize::Zeroize;
use zeroize::Zeroizing;

struct Blob(CRYPT_INTEGER_BLOB);

impl Drop for Blob {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            // SAFETY: 成功返回的 DPAPI 输出由 LocalAlloc 分配，此处为唯一所有者。
            unsafe {
                slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                LocalFree(self.0.pbData.cast());
            }
        }
    }
}

impl Blob {
    fn bytes(&self) -> &[u8] {
        // SAFETY: 仅在成功且指针有效时读取，借用不超过 Blob 生命周期。
        unsafe { slice::from_raw_parts(self.0.pbData, self.0.cbData as usize) }
    }
}

fn input(data: &[u8]) -> Result<CRYPT_INTEGER_BLOB> {
    ensure!(
        !data.is_empty() && data.len() <= 8 * 1024 * 1024,
        "Invalid key length"
    );
    Ok(CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr().cast_mut(),
    })
}

pub(crate) fn protect(value: &str) -> Result<Vec<u8>> {
    let source = input(value.as_bytes())?;
    let mut encrypted = Blob(CRYPT_INTEGER_BLOB::default());
    // SAFETY: 输入只读且在同步调用期间存活；不使用 LOCAL_MACHINE 或交互提示。
    let ok = unsafe {
        CryptProtectData(
            &source,
            null(),
            null(),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut encrypted.0,
        )
    };
    ensure!(
        ok != 0 && !encrypted.0.pbData.is_null(),
        "DPAPI protection failed"
    );
    Ok(encrypted.bytes().to_vec())
}

pub(crate) fn unprotect(data: &[u8]) -> Result<Zeroizing<String>> {
    let source = input(data)?;
    let mut decrypted = Blob(CRYPT_INTEGER_BLOB::default());
    // SAFETY: 输入只读且在同步调用期间存活；明文输出由 Blob 负责擦除。
    let ok = unsafe {
        CryptUnprotectData(
            &source,
            null_mut(),
            null(),
            null(),
            null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut decrypted.0,
        )
    };
    ensure!(
        ok != 0 && !decrypted.0.pbData.is_null(),
        "DPAPI unprotection failed"
    );
    let plain = std::str::from_utf8(decrypted.bytes()).map_err(|_| anyhow!("Invalid key data"))?;
    Ok(Zeroizing::new(plain.to_owned()))
}
