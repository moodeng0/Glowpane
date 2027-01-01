//! Runs in the background for as long as the app is open. About 30 times a second it works out what each
//! light should be and sends it (about 10 times a second for RAM). It also reconnects if the connection drops.
//!
//! Most devices are reached through OpenRGB. The few that Glowpane talks to by itself work without it too.

use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::client::Client;
use super::device::{Describe, Device, Mode};
use super::effects::{Effect, Look, Rgb, dim};
use super::notes::note;
use super::wifi::{self, Finder};
use super::{roccat, sc620, skyfall, usb, via};

const FRAME: Duration = Duration::from_millis(33);
const RETRY: Duration = Duration::from_secs(5);

enum Job {
    SetLightCount(Arc<Device>, i32, i32),
    TryNow,
    /// Something was plugged in or unplugged, says Windows.
    LookAgain,
    /// Stops for good. True means switch the lights off first.
    Stop(bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum News {
    DevicesChanged,
    Disconnected,
}

pub struct Engine {
    jobs: Sender<Job>,
    shared: Arc<Shared>,
    finished: Receiver<()>,
    wifi: Arc<Finder>,
}

struct Shared {
    devices: Mutex<Vec<Arc<Device>>>,
    /// The look to bring back for each device, by its key.
    saved: Mutex<HashMap<String, Look>>,
    lights_off: AtomicBool,
    fade_in: AtomicBool,
    has_open_rgb: AtomicBool,
}

impl Engine {
    /// `tell` runs on the engine's own thread.
    pub fn start(port: u16, saved: HashMap<String, Look>, fade_in: bool, tell: impl Fn(News) + Send + 'static) -> Engine {
        let wifi = Arc::new(Finder::default());
        let lights = wifi.clone();
        let find = move |before: &[Arc<Device>]| find_direct(before).into_iter().chain(lights.lights()).collect();
        Engine { wifi, ..Engine::start_with(Box::new(find), port, saved, fade_in, tell) }
    }

    fn start_with(find: Find, port: u16, saved: HashMap<String, Look>, fade_in: bool, tell: impl Fn(News) + Send + 'static) -> Engine {
        let (jobs, inbox) = channel();
        let (done, finished) = channel();
        let shared = Arc::new(Shared {
            devices: Mutex::default(),
            saved: Mutex::new(saved),
            lights_off: AtomicBool::new(false),
            fade_in: AtomicBool::new(fade_in),
            has_open_rgb: AtomicBool::new(false),
        });
        let worker = Worker { find, port, inbox, shared: shared.clone(), tell: Box::new(tell) };
        std::thread::Builder::new()
            .name("lights".into())
            .stack_size(512 * 1024)
            .spawn(move || {
                worker.run();
                let _ = done.send(());
            })
            .expect("Windows couldn't start another thread");
        Engine { jobs, shared, finished, wifi: Arc::default() }
    }

    pub fn devices(&self) -> Vec<Arc<Device>> {
        self.shared.devices.lock().unwrap().clone()
    }

    /// False if we can only reach the devices that Glowpane talks to by itself.
    pub fn has_open_rgb(&self) -> bool {
        self.shared.has_open_rgb.load(Relaxed)
    }

    pub fn lights_off(&self) -> bool {
        self.shared.lights_off.load(Relaxed)
    }

    pub fn set_lights_off(&self, off: bool) {
        self.shared.lights_off.store(off, Relaxed);
    }

    /// Light devices up from left to right when they're found, instead of all at once.
    pub fn set_fade_in(&self, fade: bool) {
        self.shared.fade_in.store(fade, Relaxed);
    }

    pub fn set_saved(&self, saved: HashMap<String, Look>) {
        *self.shared.saved.lock().unwrap() = saved;
    }

    pub fn set_light_count(&self, device: &Arc<Device>, zone: i32, count: i32) {
        let _ = self.jobs.send(Job::SetLightCount(device.clone(), zone, count));
    }

    /// Looks for lights on your Wi-Fi, or stops doing that and lets go of them.
    pub fn set_wifi(&self, on: bool) {
        let jobs = self.jobs.clone();
        self.wifi.set_on(on, move || _ = jobs.send(Job::LookAgain));
    }

    /// What you have to do before a light on your Wi-Fi can be used.
    pub fn wifi_hint(&self) -> Option<&'static str> {
        self.wifi.hint()
    }

    /// Skips the wait before the next connection attempt.
    pub fn try_now(&self) {
        let _ = self.jobs.send(Job::TryNow);
    }

    /// Call this when Windows says something was plugged in or unplugged.
    pub fn look_again(&self) {
        let _ = self.jobs.send(Job::LookAgain);
    }

    pub fn stop(&self, turn_lights_off: bool) {
        let _ = self.jobs.send(Job::Stop(turn_lights_off));
        let _ = self.finished.recv_timeout(Duration::from_secs(3));
    }
}

struct Worker {
    find: Find,
    port: u16,
    inbox: Receiver<Job>,
    shared: Arc<Shared>,
    tell: Box<dyn Fn(News) + Send>,
}

struct Stopped;

impl Worker {
    fn run(&self) {
        loop {
            match self.session() {
                Ok(Stopped) => return,
                // Our own devices don't need OpenRGB, so carry on with those.
                Err(_) if self.devices().iter().any(|device| device.direct.is_some()) => {
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
                Err(_) => {
                    self.shared.devices.lock().unwrap().clear();
                    (self.tell)(News::Disconnected);
                }
            }
            let again = Instant::now() + RETRY;
            loop {
                match self.inbox.recv_timeout(again.saturating_duration_since(Instant::now())) {
                    Ok(Job::SetLightCount(..)) => {} // there's nothing connected
                    Ok(Job::TryNow | Job::LookAgain) | Err(RecvTimeoutError::Timeout) => break,
                    Ok(Job::Stop(_)) | Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    }

    // Plays until it's time to stop. An error means the connection broke, or there's nothing to play on.
    fn session(&self) -> io::Result<Stopped> {
        let mut client = Client::connect(self.port).ok();
        self.load_devices(&mut client)?;
        let connecting = client.is_none().then(|| self.keep_connecting());

        let mut last = Instant::now();
        let mut next = last + FRAME;
        let mut reload = false;
        let mut look_again: Option<Instant> = None;
        let mut was_gone = false;
        loop {
            // Do any jobs while waiting for the next frame.
            loop {
                match self.inbox.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok(Job::SetLightCount(device, zone, count)) => {
                        if let Some(client) = &mut client {
                            client.set_light_count(&device, zone, count)?;
                            reload = true;
                        }
                    }
                    Ok(Job::TryNow) => {
                        if let Some((now, _)) = &connecting {
                            let _ = now.send(());
                        }
                    }
                    // Windows needs a moment to get it ready, and tells us several times.
                    Ok(Job::LookAgain) => look_again = Some(Instant::now() + Duration::from_secs(1)),
                    Ok(Job::Stop(turn_off)) => {
                        if turn_off {
                            for device in self.devices() {
                                show(&mut client, &device, &Look::off())?;
                                if let Some(direct) = &device.direct {
                                    direct.turn_off();
                                }
                            }
                            // Give the last colors time to arrive. Going through a dongle is slow.
                            let is_slow = self.devices().iter().any(|device| device.direct.is_some());
                            std::thread::sleep(Duration::from_millis(if is_slow { 1200 } else { 150 }));
                        }
                        return Ok(Stopped);
                    }
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => return Ok(Stopped),
                }
            }
            match (&client, &connecting) {
                (Some(client), _) => client.check_open()?,
                (None, Some((_, arrival))) => {
                    client = arrival.try_recv().ok();
                    reload |= client.is_some();
                }
                (None, None) => {}
            }
            if look_again.is_some_and(|at| at <= Instant::now()) {
                look_again = None;
                let devices = self.devices();
                let known = addresses(&devices);
                let found: Vec<String> = self.find_ours(&devices, &devices).into_iter().map(|(address, _)| address).collect();
                let is_gone = known.iter().any(|address| !found.iter().any(|found| found == address));
                if known != found {
                    note(format!("the list changed: {} before, {} now", known.len(), found.len()));
                }
                // A dongle can drop out for a moment, so only believe it if it's still gone a little later.
                if is_gone && !was_gone {
                    look_again = Some(Instant::now() + Duration::from_secs(4));
                } else {
                    reload |= known != found;
                }
                was_gone = is_gone && !was_gone;
            }
            let list_changed = |client: &Option<Client>| client.as_ref().is_some_and(Client::take_list_changed);
            if list_changed(&client) || reload {
                reload = false;
                std::thread::sleep(Duration::from_millis(400)); // several changes often arrive together
                list_changed(&client);
                self.load_devices(&mut client)?;
            }

            let now = Instant::now();
            let passed = (now - last).as_secs_f64().min(0.1);
            last = now;
            next = (next + FRAME).max(now);
            let is_off = self.shared.lights_off.load(Relaxed);
            for device in self.devices() {
                let (newest, settled) = {
                    let mut state = device.lock();
                    let Some(newest) = state.look().cloned() else { continue };
                    state.advance(passed);
                    (newest, state.settled.clone())
                };
                if !device.take_turn() {
                    continue;
                }
                let look = if is_off {
                    Some(Look::off())
                } else if device.has_live_colors() {
                    Some(newest)
                } else {
                    settled
                };
                if let Some(look) = look {
                    show(&mut client, &device, &look)?;
                }
            }
        }
    }

    fn devices(&self) -> Vec<Arc<Device>> {
        self.shared.devices.lock().unwrap().clone()
    }

    // Finds the devices we talk to by ourselves. OpenRGB gets to keep the ones it has.
    fn find_ours(&self, before: &[Arc<Device>], now: &[Arc<Device>]) -> Vec<(String, Describe)> {
        let mut found = (self.find)(before);
        found.retain(|(address, _)| !now.iter().any(|device| device.direct.is_none() && is_same(&device.location, address)));
        found
    }

    // Looks for OpenRGB until it's there. Trying can take seconds, so it doesn't hold up the lights.
    fn keep_connecting(&self) -> (Sender<()>, Receiver<Client>) {
        let (now, wake) = channel();
        let (sender, arrival) = channel();
        let port = self.port;
        let _ = std::thread::Builder::new().name("connect".into()).stack_size(256 * 1024).spawn(move || {
            while !matches!(wake.recv_timeout(RETRY), Err(RecvTimeoutError::Disconnected)) {
                if let Ok(client) = Client::connect(port) {
                    let _ = sender.send(client);
                    return;
                }
            }
        });
        (now, arrival)
    }

    fn load_devices(&self, client: &mut Option<Client>) -> io::Result<()> {
        let before = self.devices();
        let from_open_rgb = client.as_mut().map(Client::devices).transpose()?.unwrap_or_default();
        self.shared.has_open_rgb.store(client.is_some(), Relaxed);
        let mut found: Vec<Arc<Device>> = from_open_rgb.into_iter().map(Arc::new).collect();
        for (address, describe) in self.find_ours(&before, &found) {
            let old = before.iter().find(|old| old.direct.as_ref().is_some_and(|direct| direct.address() == address));
            found.push(old.cloned().unwrap_or_else(|| Arc::new(describe(address))));
        }
        let mut times_seen: HashMap<String, usize> = HashMap::new();
        let mut arrivals = 0;
        for device in &mut found {
            // One that was here already stays exactly as it is.
            let Some(device) = Arc::get_mut(device) else { continue };
            // Two identical RAM sticks have the same name, so number them.
            let copy = times_seen.entry(device.name.clone()).and_modify(|n| *n += 1).or_insert(1);
            if *copy > 1 && device.key == device.name {
                device.key = format!("{} #{copy}", device.name);
            }

            if let Some(old) = before.iter().find(|d| d.key == device.key && d.look().is_some()) {
                device.continue_from(old);
            } else if let Some(saved) = self.shared.saved.lock().unwrap().get(&device.key).cloned() {
                if already_shows(device, &device.simplify(&saved)) {
                    device.assume_look(saved);
                } else if self.shared.fade_in.load(Relaxed) && device.light_count() > 0 {
                    device.arrive(saved, arrivals as f64 * 0.18);
                    arrivals += 1;
                } else {
                    device.set_look(saved, true, false, None);
                }
            } else if device.first_color != Rgb::BLACK {
                device.assume_look(Look::new(Effect::Solid, device.first_color));
            }
        }
        let has_none = client.is_none() && found.is_empty();
        *self.shared.devices.lock().unwrap() = found;
        if has_none {
            return Err(io::ErrorKind::NotConnected.into());
        }
        (self.tell)(News::DevicesChanged);
        Ok(())
    }
}

/// Where the devices are that Glowpane talks to by itself.
fn addresses(devices: &[Arc<Device>]) -> Vec<&str> {
    devices.iter().filter_map(|device| device.direct.as_ref()).map(|direct| direct.address()).collect()
}

/// True if OpenRGB's `location` is the same device as our `address`.
fn is_same(location: &str, address: &str) -> bool {
    let place = usb::numbers(address);
    (place.is_some() && place == usb::numbers(&location.to_lowercase())) || wifi::is_same(location, address)
}

/// Finds devices, given the ones we had already.
type Find = Box<dyn Fn(&[Arc<Device>]) -> Vec<(String, Describe)> + Send>;

/// Looks for devices that OpenRGB doesn't know.
fn find_direct(before: &[Arc<Device>]) -> Vec<(String, Describe)> {
    let known = addresses(before);
    let mouse = sc620::find(&known).map(|address| (address, Box::new(sc620::describe) as Describe));
    let keyboard = skyfall::find(&known).map(|address| (address, Box::new(skyfall::describe) as Describe));
    mouse.into_iter().chain(keyboard).chain(roccat::find(&known)).chain(via::find(&known)).collect()
}

// ---- Lighting one device ----

fn show(client: &mut Option<Client>, device: &Device, look: &Look) -> io::Result<()> {
    match client {
        _ if device.light_count() == 0 => Ok(()),
        client if device.has_live_colors() => play_frame(client.as_mut(), device, look),
        client => save_look(client.as_mut(), device, look),
    }
}

fn play_frame(client: Option<&mut Client>, device: &Device, look: &Look) -> io::Result<()> {
    // Windows, a device waking up or another app can change the lights without telling us. Our own devices are
    // repeated by their helpers.
    const REPEAT: Duration = Duration::from_secs(5);
    let is_off = *look == Look::off();
    let (is_still, take_over) = {
        let state = device.lock();
        let is_still = look.effect == Effect::Solid && (is_off || !state.is_fading());
        if is_still && state.was_still && state.last_sent.as_ref() == Some(look) && (device.direct.is_some() || state.sent_at.is_some_and(|at| at.elapsed() < REPEAT)) {
            return Ok(());
        }
        (is_still, state.must_take_over(device.kind, REPEAT))
    };
    let shown = if is_off { Default::default() } else { device.shown() };
    let colors: Vec<Rgb> = device.positions.iter().map(|(x, y)| shown.at(*x, *y)).collect();
    if let Some(direct) = &device.direct {
        direct.play(colors);
    } else if let Some(client) = client {
        if take_over {
            client.use_custom_colors(device)?;
            device.lock().took_over_at = Some(Instant::now());
        }
        client.set_colors(device, &colors)?;
    }
    let mut state = device.lock();
    state.last_sent = Some(look.clone());
    state.was_still = is_still;
    state.sent_at = Some(Instant::now());
    Ok(())
}

// For devices that save what they're told: send it once and let them do the rest.
fn save_look(client: Option<&mut Client>, device: &Device, wanted: &Look) -> io::Result<()> {
    // Only save again if the device would really look different.
    let look = match device.shown_look() {
        Some(shown) if device.only_has_effects() && *wanted != Look::off() => shown,
        _ => device.simplify(wanted),
    };
    let last = device.lock().last_sent.replace(look.clone());
    if last.is_some_and(|last| device.simplify(&last) == look) {
        return Ok(());
    }

    if let Some(direct) = &device.direct {
        direct.show(device, &look);
        return Ok(());
    }
    let Some(client) = client else { return Ok(()) };
    if let Some(built_in) = device.built_in(look.effect) {
        client.set_mode(device, &prepare(built_in, &look))
    } else if let Some(custom) = device.custom_mode() {
        if custom.has(Mode::HAS_PER_LIGHT_COLOR) {
            client.use_custom_colors(device)?;
            client.set_colors(device, &vec![dim(look.color, look.brightness); device.light_count()])
        } else {
            client.set_mode(device, &prepare(custom, &look))
        }
    } else {
        Ok(())
    }
}

fn prepare(mode: &Mode, look: &Look) -> Mode {
    // Some devices count speed backwards, so the "minimum" can be the bigger number.
    let between = |min: u32, max: u32, amount: f64| (min as f64 + (max as f64 - min as f64) * amount).round() as u32;
    let mut ready = mode.clone();
    if mode.has(Mode::HAS_SPEED) {
        ready.speed = between(mode.speed_min, mode.speed_max, look.speed);
    }
    let has_brightness = mode.has(Mode::HAS_BRIGHTNESS);
    if has_brightness {
        ready.brightness = between(mode.brightness_min, mode.brightness_max, look.brightness);
    }
    if mode.has(Mode::HAS_OWN_COLOR) {
        let color = dim(look.color, if has_brightness { 1.0 } else { look.brightness });
        ready.color_mode = 2; // 2 = use the mode's own colors
        ready.colors = vec![color; mode.colors_min.clamp(1, 1000) as usize];
    }
    ready
}

// Lets us skip a needless save when the device is already showing the right thing.
fn already_shows(device: &Device, look: &Look) -> bool {
    if device.has_live_colors() {
        return false;
    }
    let Some(active) = usize::try_from(device.active_mode).ok().and_then(|n| device.modes.get(n)) else { return false };
    let Some(built_in) = device.built_in(look.effect) else {
        return device.custom_mode() == Some(active) && device.first_color == dim(look.color, look.brightness);
    };
    let wanted = prepare(built_in, look);
    active == built_in && active.speed == wanted.speed && active.brightness == wanted.brightness && active.colors == wanted.colors
}

#[cfg(test)]
mod tests {
    use super::super::device::{Kind, tests::device};
    use super::*;

    #[test]
    fn speed_can_count_backwards() {
        let mode = Mode { flags: Mode::HAS_SPEED | Mode::HAS_OWN_COLOR, speed_min: 9, speed_max: 1, colors_min: 2, ..Default::default() };
        let look = Look { speed: 1.0, brightness: 0.5, ..Look::new(Effect::Breathing, Rgb::hex(0xFF0000)) };
        let ready = prepare(&mode, &look);
        assert_eq!((ready.speed, ready.color_mode), (1, 2));
        assert_eq!(ready.colors, vec![Rgb::hex(0x800000); 2]);
    }

    #[test]
    fn a_color_the_mouse_already_has_is_not_saved_again() {
        let mut mouse = device(Kind::Mouse, &[("Static", Mode::HAS_OWN_COLOR), ("Breathing", Mode::HAS_OWN_COLOR)]);
        mouse.first_color = Rgb::hex(0x00FF7C);
        assert!(already_shows(&mouse, &Look::new(Effect::Solid, Rgb::hex(0x00FF7C))));
        assert!(!already_shows(&mouse, &Look::new(Effect::Solid, Rgb::hex(0x00FF7D))));
        assert!(!already_shows(&mouse, &Look::new(Effect::Breathing, Rgb::hex(0x00FF7C))));
    }

    #[test]
    fn devices_that_openrgb_has_are_not_found_twice() {
        let ours = r"\\?\hid#vid_1e7d&pid_2de1&mi_03#8&1c3d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert!(is_same(r"HID: \\?\HID#VID_1E7D&PID_2DE1&MI_03#8&1C3D&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}", ours));
        assert!(!is_same(r"HID: \\?\HID#VID_1E7D&PID_2D00&MI_03#8&1C3D&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}", ours));
        assert!(!is_same("", ours) && !is_same("I2C: PIIX4, address 0x58", ours) && !is_same("", "pretend"));

        let mut theirs = device(Kind::Mouse, &[("Direct", 0)]);
        theirs.location = r"HID: \\?\HID#VID_1E7D&PID_2DE1&MI_03#1".into();
        let (_, inbox) = channel();
        let shared = Shared { devices: Mutex::default(), saved: Mutex::default(), lights_off: false.into(), fade_in: false.into(), has_open_rgb: true.into() };
        let find = move |_: &[Arc<Device>]| [ours, "wiz 192.168.1.5"].map(|address| (address.to_string(), Box::new(sc620::describe) as Describe)).into();
        let worker = Worker { find: Box::new(find), port: 0, inbox, shared: Arc::new(shared), tell: Box::new(|_| {}) };
        let addresses = |now: &[Arc<Device>]| worker.find_ours(&[], now).into_iter().map(|(address, _)| address).collect::<Vec<_>>();
        assert_eq!(addresses(&[]), [ours, "wiz 192.168.1.5"]);
        assert_eq!(addresses(&[Arc::new(theirs)]), ["wiz 192.168.1.5"]);
    }

    // ---- Devices that Glowpane talks to by itself, with OpenRGB coming and going ----

    static SHOWN: Mutex<Vec<Look>> = Mutex::new(vec![]);

    struct Pretend;

    impl super::super::device::Direct for Pretend {
        fn address(&self) -> &str {
            "pretend"
        }

        fn show(&self, _: &Device, look: &Look) {
            SHOWN.lock().unwrap().push(look.clone());
        }
    }

    fn find_pretend(_: &[Arc<Device>]) -> Vec<(String, Describe)> {
        let describe = |_| {
            let mut keyboard = device(Kind::Keyboard, &[("Static", Mode::HAS_OWN_COLOR | Mode::SAVES_AUTOMATICALLY)]);
            keyboard.direct = Some(Box::new(Pretend));
            keyboard
        };
        vec![("pretend".into(), Box::new(describe))]
    }

    // An OpenRGB without any devices, until its connection is dropped.
    fn pretend_open_rgb(listener: &std::net::TcpListener) -> std::net::TcpStream {
        use std::io::{Read, Write};
        let (connection, _) = listener.accept().unwrap();
        let mut talk = connection.try_clone().unwrap();
        std::thread::spawn(move || {
            let mut header = [0; 16];
            while talk.read_exact(&mut header).is_ok() {
                let kind = u32::from_le_bytes(header[8..12].try_into().unwrap());
                let mut data = vec![0; u32::from_le_bytes(header[12..].try_into().unwrap()) as usize];
                talk.read_exact(&mut data).unwrap();
                let answer: u32 = match kind {
                    0 => 0,  // how many devices
                    40 => 3, // which protocol
                    _ => continue,
                };
                header[12..].copy_from_slice(&4u32.to_le_bytes());
                let _ = talk.write_all(&[&header[..], &answer.to_le_bytes()].concat());
            }
        });
        connection
    }

    #[test]
    fn our_own_devices_work_without_open_rgb() {
        let wait_for = |what: &str, test: &dyn Fn() -> bool| {
            let started = Instant::now();
            while !test() {
                assert!(started.elapsed() < Duration::from_secs(20), "{what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let engine = Engine::start_with(Box::new(find_pretend), free.port(), HashMap::new(), false, |_| {});
        wait_for("the keyboard shows up", &|| engine.devices().len() == 1);
        assert!(!engine.has_open_rgb());
        let keyboard = engine.devices()[0].clone();
        let red = Look::new(Effect::Solid, Rgb::hex(0xFF0000));
        keyboard.set_look(red.clone(), true, true, None);
        wait_for("it turns red", &|| SHOWN.lock().unwrap().last() == Some(&red));

        let listener = std::net::TcpListener::bind(free).unwrap();
        engine.try_now();
        let connection = pretend_open_rgb(&listener);
        wait_for("OpenRGB is found", &|| engine.has_open_rgb());
        drop(listener);
        let _ = connection.shutdown(std::net::Shutdown::Both);
        wait_for("OpenRGB is gone", &|| !engine.has_open_rgb());
        assert!(Arc::ptr_eq(&keyboard, &engine.devices()[0]), "it stays the same keyboard the whole time");
        assert_eq!(SHOWN.lock().unwrap().len(), 1, "and only gets the color once");
        engine.stop(true);
        assert_eq!(SHOWN.lock().unwrap().last(), Some(&Look::off()));
    }
}
