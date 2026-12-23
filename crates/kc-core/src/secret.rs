//! How a token is written to disk.
//!
//! On Windows it is encrypted by the system (DPAPI) for the signed-in user:
//! the file has no permissions of its own there, and copied to another
//! computer or account it is worthless. Elsewhere it is written as it is, in
//! a file only its owner can read (see [`crate::account::AccountStore`]).

use std::io;

use crate::token::Token;

/// In front of an encrypted token. No Discord token starts like this.
#[cfg(windows)]
const SEALED: &str = "dpapi:";

/// The token as it goes into the file.
#[cfg(not(windows))]
pub(crate) fn seal(token: &Token) -> io::Result<Token> {
    Ok(token.clone())
}

/// The token from what the file holds.
#[cfg(not(windows))]
pub(crate) fn open(stored: &Token) -> io::Result<Token> {
    Ok(stored.clone())
}

#[cfg(windows)]
pub(crate) fn seal(token: &Token) -> io::Result<Token> {
    use base64::Engine as _;
    let sealed = crypt(token.expose().as_bytes(), true)?;
    Ok(Token::new(format!("{SEALED}{}", base64::engine::general_purpose::STANDARD.encode(sealed))))
}

#[cfg(windows)]
pub(crate) fn open(stored: &Token) -> io::Result<Token> {
    use base64::Engine as _;
    // Written in by hand, or before it was encrypted; the next save does it.
    let Some(sealed) = stored.expose().strip_prefix(SEALED) else {
        return Ok(stored.clone());
    };
    let sealed = base64::engine::general_purpose::STANDARD
        .decode(sealed)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let token = String::from_utf8(crypt(&sealed, false)?)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not a token"))?;
    Ok(Token::new(token))
}

/// Encrypts or decrypts with the user's own Windows key.
#[cfg(windows)]
fn crypt(data: &[u8], seal: bool) -> io::Result<Vec<u8>> {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: `input` describes `data`, which is only read; `output` is
    // filled in on success with memory that is ours to free.
    let done = unsafe {
        if seal {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Windows returned this many bytes there.
    let result = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    // SAFETY: allocated by the call above with LocalAlloc, and not used again.
    unsafe { LocalFree(output.pbData.cast()) };
    Ok(result)
}
