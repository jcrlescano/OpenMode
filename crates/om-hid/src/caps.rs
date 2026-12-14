//! Report lengths from the HID parser (`HidP_GetCaps`), which hidapi does not expose.

use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData, HidD_GetPreparsedData, HidP_GetCaps,
    PHIDP_PREPARSED_DATA,
};
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

/// Returns `(input_len, output_len)` in bytes including the report id, or
/// `None` if the interface cannot be queried.
///
/// The handle is opened with no access rights, which Windows allows even for
/// collections another process holds exclusively (system mice and keyboards).
pub(crate) fn report_lengths(path: &str) -> Option<(u16, u16)> {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();

    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call;
    // the other pointer arguments are allowed to be null.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }

    let mut preparsed: PHIDP_PREPARSED_DATA = 0;
    // SAFETY: `handle` is a valid open HID handle and `preparsed` is a valid out pointer.
    let got = unsafe { HidD_GetPreparsedData(handle, &mut preparsed) };
    let result = if got != 0 {
        // SAFETY: HIDP_CAPS is plain old data, so all-zero is a valid value.
        let mut caps: HIDP_CAPS = unsafe { std::mem::zeroed() };
        // SAFETY: `preparsed` came from HidD_GetPreparsedData and `caps` is a valid out pointer.
        let status = unsafe { HidP_GetCaps(preparsed, &mut caps) };
        // SAFETY: `preparsed` was allocated by HidD_GetPreparsedData and is freed once.
        unsafe { HidD_FreePreparsedData(preparsed) };
        (status == HIDP_STATUS_SUCCESS)
            .then_some((caps.InputReportByteLength, caps.OutputReportByteLength))
    } else {
        None
    };

    // SAFETY: `handle` is valid and closed exactly once.
    unsafe { CloseHandle(handle) };
    result
}
