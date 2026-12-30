//! Installing, updating and removing Glowpane, and getting OpenRGB.

pub mod engine_setup;
pub mod installer;
pub mod signals;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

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
}

impl From<std::io::Error> for Problem {
    fn from(problem: std::io::Error) -> Problem {
        Problem::Failed(format!("That didn't work: {}", crate::system::explain(&problem)))
    }
}

impl From<windows::core::Error> for Problem {
    fn from(problem: windows::core::Error) -> Problem {
        Problem::Failed(format!("That didn't work: {}", problem.message()))
    }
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

    /// The same work, but its 0 to 1 only covers part of the whole line.
    pub fn part(&self, start: f64, share: f64) -> Work {
        let report = self.report.clone();
        Work { report: Arc::new(move |text, done| report(text, start + done * share)), cancel: self.cancel.clone() }
    }
}
