//! A small HTTP client over WinHTTP, which is part of Windows: it brings its own TLS, the system's trusted
//! certificates and the user's proxy settings, so nothing of the kind is added to Rostod. Only what updating needs:
//! a GET whose redirects are not followed (the caller looks at each), read as a stream.

use std::ffi::c_void;
use std::io::Read;
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_DISABLE_FEATURE,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
    WINHTTP_QUERY_STATUS_CODE,
};

/// How long connecting, sending and waiting for the next part of a reply may each take (milliseconds).
const STEP_MS: i32 = 30_000;

/// Why a request could not be made. [`Display`](std::fmt::Display) is a phrase fit to follow "because".
#[derive(Debug)]
pub enum Error {
    /// The address is not one that can be asked.
    Address,
    /// Only secure addresses are asked, and this is not one.
    NotSecure,
    /// A step Windows was asked to take failed.
    Windows {
        doing: &'static str,
        source: std::io::Error,
    },
    /// The reply came with no status.
    NoStatus,
}

impl Error {
    /// A step that failed, whose reason Windows keeps as the last error.
    fn last(doing: &'static str) -> Error {
        Error::Windows {
            doing,
            source: std::io::Error::last_os_error(),
        }
    }

    /// A step that failed with `source`.
    fn failed(doing: &'static str, source: windows::core::Error) -> Error {
        Error::Windows {
            doing,
            source: source.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Address => write!(f, "the address is not one that can be asked"),
            Error::NotSecure => write!(f, "only secure addresses are asked"),
            Error::Windows { doing, source } => write!(f, "{doing}: {source}"),
            Error::NoStatus => write!(f, "the reply had no status"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Windows { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// An address taken apart.
#[derive(Debug, PartialEq, Eq)]
struct Url {
    secure: bool,
    host: String,
    port: u16,
    /// The path and query, starting with `/`.
    path: String,
}

/// `http://` or `https://`, a host and maybe a port, then a path. Anything with a user name in it is refused.
fn parse(url: &str) -> Option<Url> {
    let (secure, rest) = match url.strip_prefix("https://") {
        Some(rest) => (true, rest),
        None => (false, url.strip_prefix("http://")?),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.is_empty() || authority.contains(['@', '\\', ' ']) {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (authority, if secure { 443 } else { 80 }),
    };
    if host.is_empty() {
        return None;
    }
    let path = tail.split('#').next().unwrap_or_default();
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    Some(Url {
        secure,
        host: host.to_string(),
        port,
        path,
    })
}

/// A reply whose head has arrived. Reading it gives the body. The connection closes when it is dropped.
pub struct Reply {
    pub status: u16,
    /// Where a redirect leads.
    pub location: Option<String>,
    /// The body's length, if the server said.
    pub length: Option<u64>,
    /// The session, the connection and the request, closed in the opposite order.
    handles: [*mut c_void; 3],
    deadline: Instant,
}

impl Drop for Reply {
    fn drop(&mut self) {
        for handle in self.handles.iter().rev().filter(|h| !h.is_null()) {
            // SAFETY: each handle was made by WinHTTP for this reply, is closed only here, and is closed after
            // everything made from it.
            let _ = unsafe { WinHttpCloseHandle(*handle) };
        }
    }
}

impl Read for Reply {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if Instant::now() > self.deadline {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        let mut got = 0u32;
        let room = buffer.len().min(1 << 20) as u32;
        // SAFETY: the request handle is open until `self` is dropped, and `buffer` holds at least `room` bytes.
        unsafe { WinHttpReadData(self.handles[2], buffer.as_mut_ptr().cast(), room, &mut got) }
            .map_err(std::io::Error::from)?;
        Ok(got as usize)
    }
}

/// A closed `Reply` with no handles, which `get` fills in step by step so that a failure part way closes what was
/// opened.
fn empty(deadline: Instant) -> Reply {
    Reply {
        status: 0,
        location: None,
        length: None,
        handles: [std::ptr::null_mut(); 3],
        deadline,
    }
}

/// The text of header `which` of a request, if it has one.
fn header_text(request: *mut c_void, which: u32) -> Option<String> {
    let mut bytes = 0u32;
    // SAFETY: with no buffer, WinHTTP only reports in `bytes` how large one must be.
    let _ = unsafe {
        WinHttpQueryHeaders(
            request,
            which,
            PCWSTR::null(),
            None,
            &mut bytes,
            std::ptr::null_mut(),
        )
    };
    if bytes == 0 {
        return None;
    }
    let mut text = vec![0u16; bytes as usize / 2 + 1];
    // SAFETY: `text` has at least `bytes` bytes of room, which is what is promised in `bytes`.
    unsafe {
        WinHttpQueryHeaders(
            request,
            which,
            PCWSTR::null(),
            Some(text.as_mut_ptr().cast()),
            &mut bytes,
            std::ptr::null_mut(),
        )
    }
    .ok()?;
    text.truncate(bytes as usize / 2);
    Some(String::from_utf16_lossy(&text))
}

/// A number from header `which`, if there is one.
fn header_number(request: *mut c_void, which: u32) -> Option<u32> {
    let mut number = 0u32;
    let mut bytes = std::mem::size_of::<u32>() as u32;
    // SAFETY: `number` is the four bytes `bytes` says it is; the flag asks for the value as a number.
    unsafe {
        WinHttpQueryHeaders(
            request,
            which | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut number as *mut u32).cast()),
            &mut bytes,
            std::ptr::null_mut(),
        )
    }
    .ok()?;
    Some(number)
}

/// Ask `url` for its page, without following a redirect. `secure_only` refuses a plain `http://` address. `patience`
/// bounds the whole of it, the reading of the body included.
///
/// # Errors
///
/// Why the request could not be made.
pub fn get(
    url: &str,
    accept: Option<&str>,
    secure_only: bool,
    patience: Duration,
) -> Result<Reply, Error> {
    let address = parse(url).ok_or(Error::Address)?;
    if secure_only && !address.secure {
        return Err(Error::NotSecure);
    }
    let mut reply = empty(Instant::now() + patience);

    // SAFETY: the agent name is a static NUL-terminated string, and the proxy arguments may be null for automatic.
    let session = unsafe {
        WinHttpOpen(
            windows::core::w!("Rostod"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session.is_null() {
        return Err(Error::last("WinHTTP could not start"));
    }
    reply.handles[0] = session;
    // SAFETY: `session` is open.
    unsafe { WinHttpSetTimeouts(session, STEP_MS, STEP_MS, STEP_MS, STEP_MS) }
        .map_err(|e| Error::failed("the timeouts could not be set", e))?;

    let host = HSTRING::from(address.host.as_str());
    // SAFETY: `session` is open and `host` is NUL-terminated and outlives the call.
    let connection = unsafe { WinHttpConnect(session, &host, address.port, 0) };
    if connection.is_null() {
        return Err(Error::last("the server could not be reached"));
    }
    reply.handles[1] = connection;

    let path = HSTRING::from(address.path.as_str());
    let flags = if address.secure {
        WINHTTP_FLAG_SECURE
    } else {
        WINHTTP_OPEN_REQUEST_FLAGS(0)
    };
    // SAFETY: `connection` is open; the strings are NUL-terminated and outlive the call; no accepted types or
    // referrer are given.
    let request = unsafe {
        WinHttpOpenRequest(
            connection,
            windows::core::w!("GET"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        )
    };
    if request.is_null() {
        return Err(Error::last("the request could not be made"));
    }
    reply.handles[2] = request;

    // The caller looks at each redirect itself.
    // SAFETY: `request` is open, and the option's value is a four-byte flag word.
    unsafe {
        WinHttpSetOption(
            Some(request.cast_const()),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()),
        )
    }
    .map_err(|e| Error::failed("redirects could not be turned off", e))?;

    let headers: Option<Vec<u16>> =
        accept.map(|a| format!("Accept: {a}\r\n").encode_utf16().collect());
    // SAFETY: `request` is open, and the headers (if any) are a slice that outlives the call.
    unsafe { WinHttpSendRequest(request, headers.as_deref(), None, 0, 0, 0) }
        .map_err(|e| Error::failed("the request could not be sent", e))?;
    // SAFETY: `request` is open and its request has been sent.
    unsafe { WinHttpReceiveResponse(request, std::ptr::null_mut()) }
        .map_err(|e| Error::failed("no reply came", e))?;

    reply.status = header_number(request, WINHTTP_QUERY_STATUS_CODE)
        .and_then(|s| u16::try_from(s).ok())
        .ok_or(Error::NoStatus)?;
    reply.location = header_text(request, WINHTTP_QUERY_LOCATION);
    reply.length = header_number(request, WINHTTP_QUERY_CONTENT_LENGTH).map(u64::from);
    Ok(reply)
}

/// Read what `from` gives, up to `limit` bytes, as text. Longer is an error.
///
/// # Errors
///
/// If reading fails, the text is longer than `limit`, or it is not UTF-8.
pub fn read_text(from: impl Read, limit: u64) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    from.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(std::io::Error::other("the reply is too long"));
    }
    String::from_utf8(bytes).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_taken_apart() {
        assert_eq!(
            parse("https://github.com/a/b?x=1#top"),
            Some(Url {
                secure: true,
                host: "github.com".into(),
                port: 443,
                path: "/a/b?x=1".into()
            })
        );
        let local = parse("http://127.0.0.1:8080").unwrap();
        assert_eq!((local.port, local.path.as_str()), (8080, "/"));
        for bad in [
            "",
            "ftp://x/",
            "https://",
            "https://user@host/",
            "https://host:port/",
            "/relative",
            "https://a b/",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_plain_address_is_refused_when_only_secure_ones_are_wanted() {
        let why = get("http://127.0.0.1:1/", None, true, Duration::from_secs(1)).err();
        assert!(why.is_some_and(|w| w.to_string().contains("secure")));
    }

    #[test]
    fn a_reply_that_is_too_long_is_an_error() {
        assert_eq!(read_text(&b"abc"[..], 3).unwrap(), "abc");
        assert!(read_text(&b"abcd"[..], 3).is_err());
        assert!(read_text(&[0xFF, 0xFE][..], 10).is_err());
    }
}
