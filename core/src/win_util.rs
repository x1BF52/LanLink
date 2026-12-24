//! Shared Windows-only low-level helpers (process creation flags, wide-string
//! conversion, System32 tool resolution, and console output decoding).
//!
//! Every item is gated behind `#[cfg(windows)]` so non-Windows hosts compile an
//! empty module without unused/dead-code warnings, while Windows targets can
//! reuse a single canonical implementation across `autostart` and `win_service`.

/// `CREATE_NO_WINDOW` process creation flag (`0x0800_0000`).
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `DETACHED_PROCESS` process creation flag (`0x0000_0008`).
#[cfg(windows)]
pub const DETACHED_PROCESS: u32 = 0x0000_0008;

/// Encode a Rust string as a NUL-terminated UTF-16 wide string for Win32 APIs.
#[cfg(windows)]
pub fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Resolve a tool inside the Windows system directory (`GetSystemDirectoryW`) using a
/// dynamically sized buffer (handles long Windows paths and exact-size retries), falling
/// back to `C:\Windows\System32\<name>` only when the API fails.
#[cfg(windows)]
pub fn system32_tool(name: &str) -> std::path::PathBuf {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut size: u32 = 260;
    for _ in 0..4 {
        let mut buf = vec![0u16; size as usize];
        let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), size) } as usize;
        if len == 0 {
            break;
        }
        if len < buf.len() {
            if let Ok(sys_dir) = String::from_utf16(&buf[..len]) {
                let bytes = sys_dir.as_bytes();
                if bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && (bytes[2] == b'\\' || bytes[2] == b'/')
                {
                    return std::path::PathBuf::from(sys_dir).join(name);
                }
            }
            break;
        }
        if len >= 32_768 {
            break;
        }
        // If the buffer is too small, GetSystemDirectoryW returns the required size
        // including the NUL terminator; add 1 to be safe under either convention.
        size = (len as u32).saturating_add(1).max(size.saturating_add(1));
    }
    std::path::PathBuf::from(r"C:\Windows\System32").join(name)
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        dw_flags: u32,
        multi_byte_str: *const std::ffi::c_char,
        cb_multi_byte: i32,
        wide_char_str: *mut u16,
        cch_wide_char: i32,
    ) -> i32;
}

/// Decode captured Windows console output: UTF-16LE with BOM (`FF FE`) is decoded via
/// `from_utf16_lossy`, valid UTF-8 is returned as-is, and non-UTF-8 byte streams (such as
/// localized `sc.exe` output in GBK/Big5 under CP_ACP) fall back to `MultiByteToWideChar(CP_ACP)`.
/// Uses a raw kernel32 extern declaration because `Win32_Globalization` is not enabled in Cargo.toml.
#[cfg(windows)]
pub fn decode_windows_output(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let mut units = Vec::with_capacity((bytes.len() - 2) / 2);
        let mut i = 2;
        while i + 1 < bytes.len() {
            units.push(u16::from_le_bytes([bytes[i], bytes[i + 1]]));
            i += 2;
        }
        return String::from_utf16_lossy(&units);
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.strip_prefix('\u{FEFF}').unwrap_or(s).to_string();
    }
    const CP_ACP: u32 = 0;
    let Ok(byte_len) = i32::try_from(bytes.len()) else {
        return String::from_utf8_lossy(bytes).into_owned();
    };
    unsafe {
        let needed = MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr().cast(),
            byte_len,
            std::ptr::null_mut(),
            0,
        );
        if needed <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr().cast(),
            byte_len,
            wide.as_mut_ptr(),
            needed,
        );
        if written <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        String::from_utf16_lossy(&wide[..written as usize])
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::decode_windows_output;

    #[test]
    fn test_decode_windows_output_utf16_utf8_and_acp() {
        assert_eq!(decode_windows_output(&[0xFF, 0xFE, 0x2D, 0x4E]), "中");
        assert_eq!(decode_windows_output("中文 ok".as_bytes()), "中文 ok");
        // GBK bytes for "中文" are not valid UTF-8 -> must fall back to CP_ACP on Chinese Windows.
        let decoded = decode_windows_output(&[0xD6, 0xD0, 0xCE, 0xC4]);
        assert!(!decoded.is_empty());
        assert!(decode_windows_output(&[0xFF]).chars().count() >= 1);
    }
}
