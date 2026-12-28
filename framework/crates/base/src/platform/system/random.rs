//! Random bytes from the operating system.

/// Eight random bytes read from `/dev/urandom`, which macOS and Linux (glibc and musl) all have,
/// for keys and names nobody may guess. Panics if the system cannot give them, which a supported
/// system never fails to, as the standard library does for its own keys.
#[cfg(unix)]
pub fn random_u64() -> u64 {
    use std::io::Read;
    let mut bytes = [0u8; 8];
    if let Err(error) =
        std::fs::File::open("/dev/urandom").and_then(|mut file| file.read_exact(&mut bytes))
    {
        panic!("no random bytes from /dev/urandom: {error}");
    }
    u64::from_ne_bytes(bytes)
}

/// Eight random bytes from the operating system, for keys and names nobody may guess. Panics if
/// the system cannot give them, which a supported system never fails to, as the standard library
/// does for its own keys.
#[cfg(windows)]
pub fn random_u64() -> u64 {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    let mut bytes = [0u8; 8];
    // SAFETY: the buffer holds the 8 bytes asked for; no algorithm handle is needed with the
    // system's preferred generator.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    match status {
        0 => u64::from_ne_bytes(bytes),
        _ => panic!("no random bytes: NTSTATUS {status:#x}"),
    }
}

/// Returns a random version 4 UUID as a lowercase string.
pub fn random_uuid() -> String {
    let first = random_u64();
    let second = random_u64();
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        first >> 32,
        (first >> 16) & 0xffff,
        (first & 0x0fff) | 0x4000,
        ((second >> 48) & 0x3fff) | 0x8000,
        second & 0xffff_ffff_ffff,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_random_numbers_differ() {
        assert_ne!(random_u64(), random_u64());
    }
}
