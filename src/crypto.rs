use std::ptr;

use crate::win32::{
    CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData, DATA_BLOB, LocalFree, to_wide,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    ProtectFailed,
    DecryptFailed(String),
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CryptoError::ProtectFailed => write!(f, "Windows credential protection failed."),
            CryptoError::DecryptFailed(msg) => write!(f, "{msg}"),
        }
    }
}

pub fn protect(plain_text: &str) -> Result<String, CryptoError> {
    let mut input = plain_text.as_bytes().to_vec();
    let desc = to_wide("SteamFinancialWidget");
    let in_blob = DATA_BLOB {
        cbData: input.len() as u32,
        pbData: if input.is_empty() { ptr::null_mut() } else { input.as_mut_ptr() },
    };
    let mut out_blob = DATA_BLOB::default();

    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            desc.as_ptr(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err(CryptoError::ProtectFailed);
    }

    let bytes = unsafe {
        let slice = if out_blob.cbData > 0 && !out_blob.pbData.is_null() {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
        } else {
            Vec::new()
        };
        if !out_blob.pbData.is_null() {
            LocalFree(out_blob.pbData as _);
        }
        slice
    };

    Ok(base64_encode(&bytes))
}

pub fn unprotect(protected_b64: &str) -> Result<String, CryptoError> {
    let mut input = base64_decode(protected_b64)
        .ok_or_else(|| CryptoError::DecryptFailed("Saved API key is corrupted. Re-enter it in Settings.".to_string()))?;

    let in_blob = DATA_BLOB {
        cbData: input.len() as u32,
        pbData: if input.is_empty() { ptr::null_mut() } else { input.as_mut_ptr() },
    };
    let mut out_blob = DATA_BLOB::default();

    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 {
        return Err(CryptoError::DecryptFailed(
            "Saved API key cannot be decrypted on this Windows account. Re-enter it in Settings.".to_string(),
        ));
    }

    let bytes = unsafe {
        let slice = if out_blob.cbData > 0 && !out_blob.pbData.is_null() {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
        } else {
            Vec::new()
        };
        if !out_blob.pbData.is_null() {
            LocalFree(out_blob.pbData as _);
        }
        slice
    };

    String::from_utf8(bytes)
        .map_err(|_| CryptoError::DecryptFailed("Saved API key is corrupted. Re-enter it in Settings.".to_string()))
}

pub fn redact_secrets(message: &str, literal_secret: Option<&str>) -> String {
    if message.trim().is_empty() {
        return "Unknown error.".to_string();
    }

    // Redact ?key=... or &key=... (case-insensitive)
    let mut out = String::with_capacity(message.len());
    let bytes = message.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if (bytes[i] == b'?' || bytes[i] == b'&')
            && i + 5 <= bytes.len()
            && bytes[i + 1..i + 4].eq_ignore_ascii_case(b"key")
            && bytes[i + 4] == b'='
        {
            out.push_str(&message[i..i + 5]);
            out.push_str("***");
            i += 5;
            while i < bytes.len()
                && !matches!(bytes[i], b'&' | b' ' | b'\t' | b'\r' | b'\n' | b'"' | b'\'')
            {
                i += 1;
            }
        } else {
            let ch = message[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }

    if let Some(secret) = literal_secret.filter(|s| !s.is_empty()) {
        out = out.replace(secret, "***");
        let escaped = url_encode(secret);
        if escaped != secret {
            out = out.replace(&escaped, "***");
        }
    }

    out.trim().to_string()
}

pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= input.len() {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8) | (input[i + 2] as u32);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
        i += 3;
    }
    match input.len() - i {
        1 => {
            let n = (input[i] as u32) << 16;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push('=');
            out.push('=');
        }
        2 => {
            let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8);
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let cleaned: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !cleaned.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(cleaned.len() / 4 * 3);
    for chunk in cleaned.as_chunks::<4>().0 {
        let a = decode_b64_char(chunk[0])?;
        let b = decode_b64_char(chunk[1])?;
        let c = if chunk[2] == b'=' { None } else { Some(decode_b64_char(chunk[2])?) };
        let d = if chunk[3] == b'=' { None } else { Some(decode_b64_char(chunk[3])?) };

        out.push((a << 2) | (b >> 4));
        if let Some(cv) = c {
            out.push((b << 4) | (cv >> 2));
            if let Some(dv) = d {
                out.push((cv << 6) | dv);
            }
        } else if d.is_some() {
            return None;
        }
    }
    Some(out)
}

fn decode_b64_char(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}
