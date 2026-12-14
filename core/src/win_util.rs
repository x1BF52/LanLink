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

/// Resolve a tool inside the Windows system directory (`GetSystemDirectoryW`),
/// falling back to `C:\Windows\System32\<name>` when the API fails or the file
/// is absent.
#[cfg(windows)]
pub fn system32_tool(name: &str) -> std::path::PathBuf {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len > 0 && len < buf.len() {
        let sys_dir = String::from_utf16_lossy(&buf[..len]);
        let candidate = std::path::PathBuf::from(sys_dir).join(name);
        if candidate.is_file() {
            return candidate;
        }
    }
    std::path::PathBuf::from(r"C:\Windows\System32").join(name)
}

/// Decode captured Windows console output: UTF-16LE with BOM (`FF FE`) is
/// decoded via `from_utf16_lossy`, anything else is treated as UTF-8 (lossy).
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
    String::from_utf8_lossy(bytes).into_owned()
}
