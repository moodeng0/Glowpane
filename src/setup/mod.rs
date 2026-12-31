//! Installing, updating and removing Glowpane, and getting OpenRGB.

pub mod engine_setup;
pub mod installer;
pub mod other_apps;
pub mod signals;
pub mod updates;
pub mod web;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// Why setup didn't finish.
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// You clicked Cancel.
    Cancelled,
    /// Worded so it can be shown as it is.
    Failed(String),
}

impl Problem {
    pub fn new(text: impl Into<String>) -> Problem {
        Problem::Failed(text.into())
    }

    /// Puts something in front of the message.
    pub fn with(self, before: &str) -> Problem {
        match self {
            Problem::Failed(text) => Problem::Failed(format!("{before} {text}")),
            Problem::Cancelled => Problem::Cancelled,
        }
    }
}

/// Adds what setup was doing, because "Access is denied" alone doesn't help anyone.
pub trait Doing<T> {
    /// `failed` is the start of the message, such as "Couldn't save Glowpane".
    fn or_say(self, failed: &str) -> Result<T, Problem>;
}

impl<T, E: Into<std::io::Error>> Doing<T> for Result<T, E> {
    fn or_say(self, failed: &str) -> Result<T, Problem> {
        self.map_err(|problem| {
            let problem = problem.into();
            Problem::Failed(format!("{failed}: {}{}", crate::system::explain(&problem), if is_blocked(&problem) { MAYBE_ANTIVIRUS } else { "" }))
        })
    }
}

const MAYBE_ANTIVIRUS: &str = " An antivirus app may be blocking it.";

// Not allowed, not there anymore (although we just made it), or Windows itself says it looks like a virus. The
// codes can have 0x8007 in front.
fn is_blocked(problem: &std::io::Error) -> bool {
    const CODES: [i32; 4] = [2, 5, 225, 226];
    problem.raw_os_error().is_some_and(|code| CODES.contains(&(code & 0xFFFF)))
}

/// Tells the window how far along the work is (0 to 1), and hears about it if you click Cancel.
#[derive(Clone)]
pub struct Work {
    pub report: Arc<dyn Fn(&str, f64) + Send + Sync>,
    pub cancel: Arc<AtomicBool>,
}

impl Work {
    pub fn check(&self) -> Result<(), Problem> {
        if self.cancel.load(Relaxed) { Err(Problem::Cancelled) } else { Ok(()) }
    }

    /// Does something that could get stuck, on its own thread, so you can always cancel. `None` if it takes longer
    /// than `patience`.
    pub fn try_for<T: Send + 'static>(&self, patience: Duration, job: impl FnOnce() -> T + Send + 'static) -> Result<Option<T>, Problem> {
        let (done, inbox) = channel();
        std::thread::spawn(move || done.send(job()));
        let started = Instant::now();
        loop {
            self.check()?;
            match inbox.recv_timeout(Duration::from_millis(100)) {
                Ok(result) => return Ok(Some(result)),
                Err(RecvTimeoutError::Timeout) if started.elapsed() < patience => {}
                Err(_) => return Ok(None),
            }
        }
    }

    /// The same work, but its 0 to 1 only covers part of the whole line.
    pub fn part(&self, start: f64, share: f64) -> Work {
        let report = self.report.clone();
        Work { report: Arc::new(move |text, done| report(text, start + done * share)), cancel: self.cancel.clone() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_problem_says_what_setup_was_doing() {
        let denied = Err::<(), _>(std::io::Error::from_raw_os_error(5)).or_say("Couldn't save Glowpane");
        assert_eq!(denied, Err(Problem::new("Couldn't save Glowpane: Access is denied. An antivirus app may be blocking it.")));
        let also_denied = windows::core::Error::from_hresult(windows::Win32::Foundation::E_ACCESSDENIED);
        assert_eq!(Err::<(), _>(also_denied).or_say("Couldn't save Glowpane"), denied);
        let full = Err::<(), _>(std::io::Error::from_raw_os_error(112)).or_say("Couldn't save Glowpane");
        assert_eq!(full, Err(Problem::new("Couldn't save Glowpane: There is not enough space on the disk.")));
    }

    #[test]
    fn something_stuck_doesnt_hold_everything_up() {
        let work = Work { report: Arc::new(|_, _| {}), cancel: Default::default() };
        let stuck = || std::thread::sleep(Duration::from_secs(60));
        assert_eq!(work.try_for(Duration::from_secs(20), || 5), Ok(Some(5)));
        assert_eq!(work.try_for(Duration::from_millis(50), stuck), Ok(None));
        work.cancel.store(true, Relaxed);
        assert_eq!(work.try_for(Duration::from_secs(20), stuck), Err(Problem::Cancelled));
    }
}
