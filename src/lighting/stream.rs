//! Carries live colors to a device that Glowpane talks to by itself. Each one gets its own helper, so a slow one
//! doesn't hold up the others.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use super::device::{Device, Direct, Kind, Mode, Zone};
use super::effects::Rgb;

/// How to talk to one kind of device.
pub trait Lights {
    /// The shortest time between two messages.
    const GAP: Duration;
    /// How often to say it again when nothing changes. Messages can get lost, and some devices fall asleep.
    const REPEAT: Duration = Duration::from_secs(5);
    /// How many times to say it again.
    const REPEATS: u32 = u32::MAX;

    /// Sends one color per light. False if that didn't work.
    fn paint(&mut self, colors: &[Rgb]) -> bool;

    /// Switches it off for good. The last colors sent were black, which is enough for most devices.
    fn turn_off(&mut self) {}
}

enum Order {
    Paint(Vec<Rgb>),
    TurnOff,
}

pub struct Stream {
    address: String,
    orders: Sender<Order>,
}

impl Stream {
    /// `connect` runs on the helper. Nothing is sent before there are colors to send.
    pub fn start<L: Lights>(address: String, connect: impl FnOnce() -> L + Send + 'static) -> Stream {
        let (orders, inbox) = channel();
        let _ = std::thread::Builder::new().name("stream".into()).stack_size(256 * 1024).spawn(move || help(connect(), &inbox));
        Stream { address, orders }
    }
}

impl Direct for Stream {
    fn address(&self) -> &str {
        &self.address
    }

    fn play(&self, colors: Vec<Rgb>) {
        let _ = self.orders.send(Order::Paint(colors));
    }

    fn turn_off(&self) {
        let _ = self.orders.send(Order::TurnOff);
    }
}

// Runs until the device is unplugged or Glowpane closes.
fn help<L: Lights>(mut lights: L, inbox: &Receiver<Order>) {
    const AFTER_A_PROBLEM: Duration = Duration::from_secs(1);
    let mut colors: Vec<Rgb> = vec![];
    let mut repeats = 0; // how many are left
    let mut worked = true;
    loop {
        let order = if repeats == 0 && worked {
            inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            inbox.recv_timeout(if worked { L::REPEAT } else { AFTER_A_PROBLEM })
        };
        let (mut newest, mut is_done) = (None, false);
        match order {
            Ok(Order::Paint(colors)) => newest = Some(colors),
            Ok(Order::TurnOff) => is_done = true,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Only the newest colors matter. If this one is slow, it skips a few.
        for order in inbox.try_iter() {
            match order {
                Order::Paint(colors) => (newest, is_done) = (Some(colors), false),
                Order::TurnOff => is_done = true,
            }
        }

        let started = Instant::now();
        match newest {
            Some(newest) if newest != colors || !worked => {
                colors = newest;
                repeats = L::REPEATS;
                worked = lights.paint(&colors);
            }
            Some(_) => {}
            None if !is_done => {
                repeats = repeats.saturating_sub(1);
                worked = lights.paint(&colors);
            }
            None => {}
        }
        if is_done {
            lights.turn_off();
            (repeats, worked) = (0, true);
            colors.clear();
        }
        let gap = if worked { L::GAP } else { AFTER_A_PROBLEM };
        std::thread::sleep(gap.saturating_sub(started.elapsed()));
    }
}

/// Describes a device with live colors the way OpenRGB describes its devices.
pub fn describe(name: String, kind: Kind, positions: Vec<(f64, f64)>, stream: Stream) -> Device {
    let count = positions.len() as i32;
    Device {
        index: u32::MAX, // OpenRGB doesn't have it
        key: name.clone(),
        name,
        location: String::new(),
        kind,
        modes: vec![Mode { name: "Direct".into(), flags: Mode::HAS_PER_LIGHT_COLOR, ..Default::default() }],
        zones: vec![Zone { index: 0, name: "Lights".into(), light_count: count, min: count, max: count }],
        positions,
        active_mode: -1,
        first_color: Rgb::BLACK, // we don't know what it shows now
        state: Default::default(),
        direct: Some(Box::new(stream)),
    }
}

/// Places for lights in a straight line.
pub fn in_a_line(count: usize) -> Vec<(f64, f64)> {
    (0..count).map(|i| ((i as f64 + 0.5) / count as f64, 0.5)).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Clone, Default)]
    struct Pretend {
        log: Arc<Mutex<Vec<String>>>,
        fails: Arc<Mutex<u32>>,
    }

    impl Lights for Pretend {
        const GAP: Duration = Duration::from_millis(40);
        const REPEAT: Duration = Duration::from_millis(100);
        const REPEATS: u32 = 2;

        fn paint(&mut self, colors: &[Rgb]) -> bool {
            let mut fails = self.fails.lock().unwrap();
            let works = *fails == 0;
            *fails = fails.saturating_sub(1);
            self.log.lock().unwrap().push(format!("{}{}", colors[0].r, if works { "" } else { " failed" }));
            works
        }

        fn turn_off(&mut self) {
            self.log.lock().unwrap().push("off".into());
        }
    }

    fn red(amount: u8) -> Vec<Rgb> {
        vec![Rgb { r: amount, g: 0, b: 0 }]
    }

    #[test]
    fn it_repeats_a_color_a_few_times_and_then_stays_quiet() {
        let device = Pretend::default();
        let log = device.log.clone();
        let stream = Stream::start("here".into(), move || device);
        stream.play(red(5));
        std::thread::sleep(Duration::from_millis(900));
        assert_eq!(*log.lock().unwrap(), ["5", "5", "5"]);
        stream.play(red(5)); // it has this one already
        stream.turn_off();
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(log.lock().unwrap()[3..], ["off"]);
        stream.play(red(5)); // but not after it was switched off
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(log.lock().unwrap()[4], "5");
    }

    #[test]
    fn a_slow_device_skips_to_the_newest_color() {
        let device = Pretend::default();
        let log = device.log.clone();
        let stream = Stream::start("here".into(), move || device);
        for amount in 1..=30 {
            stream.play(red(amount));
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(80));
        let log = log.lock().unwrap();
        assert!(log.len() < 15, "{log:?}");
        assert!(log.contains(&"30".to_string()), "{log:?}");
    }

    #[test]
    fn it_tries_again_after_a_problem() {
        let device = Pretend::default();
        let log = device.log.clone();
        *device.fails.lock().unwrap() = 1;
        let stream = Stream::start("here".into(), move || device);
        stream.play(red(7));
        std::thread::sleep(Duration::from_millis(2300));
        assert_eq!(log.lock().unwrap()[..2], ["7 failed", "7"]);
    }
}
