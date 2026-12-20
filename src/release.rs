use crate::registry::to_wide_null;
use semver::Version;
use std::ffi::c_void;
use std::mem::size_of_val;
use std::ptr::{null, null_mut};
use windows_sys::core::w;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_AUTHENTICATION, WINHTTP_DISABLE_COOKIES,
    WINHTTP_DISABLE_REDIRECTS, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
};

const RELEASES: &str = "/w0otdev/Dopamine/releases";

pub(crate) fn latest_url() -> String {
    format!("https://github.com{RELEASES}/latest")
}

pub(crate) fn newer_tag() -> Option<String> {
    let location = latest_location()?;
    let path = location
        .strip_prefix("https://github.com")
        .unwrap_or(&location);
    let tag = path.strip_prefix(RELEASES)?.strip_prefix("/tag/")?;
    let current = Version::parse(env!("CARGO_PKG_VERSION")).ok()?;
    let latest = stable_version(tag)?;
    latest
        .cmp_precedence(&current)
        .is_gt()
        .then(|| tag.to_owned())
}

fn stable_version(tag: &str) -> Option<Version> {
    // The first public release was tagged v1.0, equivalent to Cargo's 1.0.0.
    let number = tag.strip_prefix(['v', 'V']).unwrap_or(tag);
    let version = match number.matches('.').count() {
        0 => Version::parse(&format!("{number}.0.0")),
        1 => Version::parse(&format!("{number}.0")),
        _ => Version::parse(number),
    }
    .ok()?;
    version.pre.is_empty().then_some(version)
}

struct HttpHandle(*mut c_void);

impl HttpHandle {
    fn new(raw: *mut c_void) -> Option<Self> {
        (!raw.is_null()).then(|| Self(raw))
    }

    fn header(&self, field: u32) -> Option<String> {
        let mut value = [0u16; 512];
        let mut bytes = size_of_val(&value) as u32;
        // WinHTTP reports UTF-16 bytes excluding the trailing NUL on success.
        let ok = unsafe {
            WinHttpQueryHeaders(
                self.0,
                field,
                null(),
                value.as_mut_ptr().cast(),
                &mut bytes,
                null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        String::from_utf16(value.get(..bytes as usize / 2)?).ok()
    }
}

impl Drop for HttpHandle {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

// GitHub redirects /latest to the published tag. Read just that redirect
// on the worker thread, without fetching the release page or any assets.
fn latest_location() -> Option<String> {
    let path = to_wide_null(&format!("{RELEASES}/latest"));
    // Synchronous WinHTTP calls finish using each buffer before returning.
    // The request, connection and session are dropped in reverse order.
    unsafe {
        let session = HttpHandle::new(WinHttpOpen(
            w!("Dopamine"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        if WinHttpSetTimeouts(session.0, 3000, 3000, 4000, 4000) == 0 {
            return None;
        }
        let connection = HttpHandle::new(WinHttpConnect(session.0, w!("github.com"), 443, 0))?;
        let request = HttpHandle::new(WinHttpOpenRequest(
            connection.0,
            w!("HEAD"),
            path.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let disabled =
            WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        if WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_DISABLE_FEATURE,
            (&disabled as *const u32).cast(),
            size_of_val(&disabled) as u32,
        ) == 0
            || WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return None;
        }
        match request.header(WINHTTP_QUERY_STATUS_CODE)?.as_str() {
            "301" | "302" | "303" | "307" | "308" => request.header(WINHTTP_QUERY_LOCATION),
            _ => None,
        }
    }
}
