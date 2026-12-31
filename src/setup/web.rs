//! Gets files from the internet, and makes sure they're the right ones.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::Value;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{HSTRING, PCWSTR, w};

use super::{Doing, Problem, Work};
use crate::system;

/// Something to download.
pub struct Part<'a> {
    pub name: &'a str,
    pub file_name: &'a str,
    pub size: u64,
    /// The file's fingerprint. A file that doesn't match isn't used.
    pub sha256: &'a str,
    /// Where to download it. If one doesn't work, the next one is tried.
    pub sources: &'a [Source<'a>],
}

/// A website and the rest of the address.
pub type Source<'a> = (&'a str, &'a str);

/// Why a download didn't work, in a few words.
pub type Reason = String;

/// How long nothing at all may arrive before we give up on a website.
const PATIENCE: Duration = Duration::from_secs(25);

/// Downloads something and checks it.
pub fn get(part: &Part, to: &Path, work: &Work) -> Result<(), Problem> {
    fetch(part, to, work, PATIENCE, download)?;
    if !File::open(to).and_then(|mut file| is_genuine(&mut file, part)).or_say("Couldn't check the download")? {
        let _ = fs::remove_file(to);
        return Err(Problem::new(format!("The download of {} was damaged. Try again.", part.name)));
    }
    Ok(())
}

pub fn is_genuine(file: &mut File, part: &Part) -> io::Result<bool> {
    let mut data = Vec::with_capacity(part.size as usize + 1);
    file.read_to_end(&mut data)?;
    Ok(sha256(&data) == part.sha256)
}

fn sha256(data: &[u8]) -> String {
    let mut hash = [0; 32];
    let result = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) };
    if result.is_err() {
        return String::new(); // never matches
    }
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

// Tries every source until one works. Windows can take minutes to notice that a website doesn't answer, so each
// download gets its own thread. That way you can always cancel, and we can move on to the next one.
fn fetch(part: &Part, to: &Path, work: &Work, patience: Duration, download: Download) -> Result<(), Problem> {
    let mut reasons = String::new();
    for (number, source) in part.sources.iter().enumerate() {
        (work.report)(&format!("Connecting to {}…", source.0), 0.0);
        let (news, inbox) = channel();
        let spare = to.with_extension(number.to_string()); // one that got stuck may still be holding its own file
        let (path, size, host, rest) = (spare.clone(), part.size, source.0.to_string(), source.1.to_string());
        std::thread::spawn(move || {
            let result = download((&host, &rest), size, &path, &|got| news.send(Ok(got)).is_ok());
            let _ = news.send(Err(result));
        });

        let mut heard = Instant::now();
        let result = loop {
            work.check()?;
            match inbox.recv_timeout(Duration::from_millis(100)) {
                Ok(Ok(got)) => {
                    heard = Instant::now();
                    let text = format!("Downloading {}… {} of {} MB", part.name, got / 1_000_000, part.size / 1_000_000);
                    (work.report)(&text, got as f64 / part.size as f64);
                }
                Ok(Err(result)) => break result,
                Err(RecvTimeoutError::Timeout) if heard.elapsed() < patience => {}
                Err(_) => break Err("no answer".into()),
            }
        };
        match result {
            Ok(()) => return fs::rename(&spare, to).or_say("Couldn't save the download"),
            Err(reason) => reasons += &format!(" {}: {reason}.", source.0),
        }
    }
    Err(Problem::new(format!(
        "Couldn't download {}.{reasons} Check the internet connection, and that no antivirus or firewall is blocking Glowpane.",
        part.name
    )))
}

/// Gets a file that should have this size. It tells how much it has so far, and stops if nobody listens anymore.
type Download = fn(Source, u64, &Path, &dyn Fn(u64) -> bool) -> Result<(), Reason>;

fn download(source: Source, size: u64, to: &Path, report: &dyn Fn(u64) -> bool) -> Result<(), Reason> {
    let cant_save = |problem: io::Error| format!("couldn't save it ({})", system::explain(&problem));
    let mut file = File::create(to).map_err(cant_save)?;
    let mut got = 0;
    read(source, &mut |piece| {
        file.write_all(piece).map_err(cant_save)?;
        got += piece.len() as u64;
        // If it's bigger than it should be, the check afterwards will turn it down.
        Ok(got <= size && report(got))
    })
}

/// Reads a small page, such as a list. Anything over a megabyte is turned down.
pub fn page(source: Source) -> Result<Vec<u8>, Reason> {
    const MOST: usize = 1_000_000;
    let mut page = vec![];
    read(source, &mut |piece| {
        page.extend_from_slice(piece);
        if page.len() > MOST { Err("it was too long".into()) } else { Ok(true) }
    })?;
    Ok(page)
}

// ---- Talking to websites. Except for `Nearby`, this always uses a secure connection, and Windows checks that it's the real website. ----

// Windows has no words for these, only numbers.
fn reason(problem: windows::core::Error) -> Reason {
    match problem.code().0 as u32 & 0xFFFF {
        12002 => "no answer".into(),
        12007 => "couldn't find it".into(),
        12029 => "couldn't connect".into(),
        12030 => "the connection was cut off".into(),
        12175 => "couldn't make a secure connection".into(),
        code => format!("problem {code}"),
    }
}

// Closes a web connection by itself when we're done with it.
struct Web(*mut core::ffi::c_void);

impl Web {
    fn new(handle: *mut core::ffi::c_void) -> Result<Web, Reason> {
        if handle.is_null() { Err(reason(windows::core::Error::from_thread())) } else { Ok(Web(handle)) }
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

// Hands over what arrives, piece by piece, until `take` says it's enough.
fn read((host, path): Source, take: &mut dyn FnMut(&[u8]) -> Result<bool, Reason>) -> Result<(), Reason> {
    unsafe {
        let session = Web::new(WinHttpOpen(w!("Glowpane"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, 30_000, 30_000, 30_000, 30_000).map_err(reason)?;
        // Some networks say they have IPv6 but it leads nowhere. This tries the old way at the same time.
        let _ = WinHttpSetOption(Some(session.0), WINHTTP_OPTION_IPV6_FAST_FALLBACK, Some(&1u32.to_ne_bytes()));
        let connection = Web::new(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = Web::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(reason)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(reason)?;

        read_answer(&request, take)
    }
}

fn read_answer(request: &Web, take: &mut dyn FnMut(&[u8]) -> Result<bool, Reason>) -> Result<(), Reason> {
    unsafe {
        let (mut status, mut length) = (0u32, 4u32);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        WinHttpQueryHeaders(request.0, what, PCWSTR::null(), Some((&raw mut status).cast()), &mut length, std::ptr::null_mut()).map_err(reason)?;
        if !matches!(status, 200..=299) {
            return Err(format!("it said {status}"));
        }

        let mut piece = vec![0u8; 64 * 1024];
        loop {
            let mut count = 0;
            WinHttpReadData(request.0, piece.as_mut_ptr().cast(), piece.len() as u32, &mut count).map_err(reason)?;
            if count == 0 || !take(&piece[..count as usize])? {
                return Ok(());
            }
        }
    }
}

/// A line to a light on your own network. Those make their own certificates, so Windows can't check who it is the
/// way it does for websites.
pub struct Nearby {
    connection: Web, // before the session, because it has to be closed first
    _session: Web,
    is_secure: bool,
}

impl Nearby {
    pub fn new(ip: Ipv4Addr, port: u16, is_secure: bool) -> Result<Nearby, Reason> {
        const PATIENCE: i32 = 3000;
        unsafe {
            let session = Web::new(WinHttpOpen(w!("Glowpane"), WINHTTP_ACCESS_TYPE_NO_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
            WinHttpSetTimeouts(session.0, PATIENCE, PATIENCE, PATIENCE, PATIENCE).map_err(reason)?;
            let _ = WinHttpSetOption(Some(session.0), WINHTTP_OPTION_CONNECT_RETRIES, Some(&1u32.to_ne_bytes()));
            // Never let it send us, and what we have to say, somewhere else.
            WinHttpSetOption(Some(session.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes())).map_err(reason)?;
            let connection = Web::new(WinHttpConnect(session.0, &HSTRING::from(ip.to_string()), port, 0))?;
            Ok(Nearby { connection, _session: session, is_secure })
        }
    }

    /// Asks or tells it something, and reads what it says back. `Null` if that's nothing.
    pub fn json(&self, what: &str, path: &str, words: Option<Value>) -> Result<Value, Reason> {
        const MOST: usize = 1_000_000;
        let words = words.map(|words| words.to_string()).unwrap_or_default();
        let mut page = vec![];
        unsafe {
            let how = if self.is_secure { WINHTTP_FLAG_SECURE } else { Default::default() };
            let request = Web::new(WinHttpOpenRequest(
                self.connection.0,
                &HSTRING::from(what),
                &HSTRING::from(path),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                how,
            ))?;
            if self.is_secure {
                let allow = SECURITY_FLAG_IGNORE_UNKNOWN_CA
                    | SECURITY_FLAG_IGNORE_CERT_CN_INVALID
                    | SECURITY_FLAG_IGNORE_CERT_DATE_INVALID
                    | SECURITY_FLAG_IGNORE_CERT_WRONG_USAGE;
                WinHttpSetOption(Some(request.0), WINHTTP_OPTION_SECURITY_FLAGS, Some(&allow.to_ne_bytes())).map_err(reason)?;
            }
            let kind: Vec<u16> = "Content-Type: application/json".encode_utf16().collect();
            let length = words.len() as u32;
            let data = (length > 0).then_some(words.as_ptr().cast());
            WinHttpSendRequest(request.0, Some(&kind), data, length, length, 0).map_err(reason)?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(reason)?;
            read_answer(&request, &mut |piece| {
                page.extend_from_slice(piece);
                if page.len() > MOST { Err("it was too long".into()) } else { Ok(true) }
            })?;
        }
        Ok(serde_json::from_slice(&page).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_match_the_known_answer() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    const PRETEND: Part = Part { name: "a pretend file", file_name: "", size: 4, sha256: "", sources: &[("stuck", ""), ("broken", ""), ("good", "")] };

    fn pretend_download(source: Source, _: u64, to: &Path, report: &dyn Fn(u64) -> bool) -> Result<(), Reason> {
        match source.0 {
            "stuck" => std::thread::sleep(Duration::from_secs(60)),
            "broken" => return Err("couldn't connect".into()),
            _ => fs::write(to, "good").unwrap(),
        }
        report(4);
        Ok(())
    }

    #[test]
    fn a_website_that_never_answers_is_skipped() {
        let to = std::env::temp_dir().join(format!("glowpane-fetch-{}.bin", std::process::id()));
        let said = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let hear = said.clone();
        let work = Work { report: std::sync::Arc::new(move |text, _| hear.lock().unwrap().push(text.to_string())), cancel: Default::default() };
        fetch(&PRETEND, &to, &work, Duration::from_millis(200), pretend_download).unwrap();
        assert_eq!(fs::read_to_string(&to).unwrap(), "good");
        fs::remove_file(to).unwrap();
        assert_eq!(said.lock().unwrap()[..3], ["Connecting to stuck…", "Connecting to broken…", "Connecting to good…"]);
    }

    #[test]
    fn it_says_why_every_website_failed_and_cancel_always_works() {
        const NONE_WORK: Part = Part { sources: &[("stuck", ""), ("broken", "")], ..PRETEND };
        let work = Work { report: std::sync::Arc::new(|_, _| {}), cancel: Default::default() };
        let to = std::env::temp_dir().join("glowpane-never");
        let Err(Problem::Failed(text)) = fetch(&NONE_WORK, &to, &work, Duration::from_millis(200), pretend_download) else { panic!() };
        assert!(text.contains("stuck: no answer. broken: couldn't connect."), "{text}");

        let cancel = work.cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let started = Instant::now();
        assert_eq!(fetch(&NONE_WORK, &to, &work, PATIENCE, pretend_download), Err(Problem::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    // Uses the internet, so it only runs when asked: cargo test -- --ignored
    #[test]
    #[ignore]
    fn a_website_that_doesnt_exist() {
        assert_eq!(page(("glowpane.invalid", "/")), Err("couldn't find it".into()));
    }
}
