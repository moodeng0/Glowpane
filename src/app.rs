//! Starts everything up, passes on what happens, and shuts it all down again.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

use crate::lighting::device::Device;
use crate::lighting::effects::Look;
use crate::lighting::engine::{Engine, News};
use crate::lighting::notes;
use crate::settings::{Settings, Updates};
use crate::setup::signals::{self, Heard, Signal};
use crate::setup::updates::{self, Lookout, Update};
use crate::setup::{Problem, Work, engine_setup, installer};
use crate::system;
use crate::ui::canvas::Tools;
use crate::ui::header_window::HeaderWindow;
use crate::ui::main_window::{self, MainWindow};
use crate::ui::settings_window::{self, SettingsWindow};
use crate::ui::setup_window::{self, SetupWindow};
use crate::ui::tray::{Choice, Host, Tray, WAKE_UP};
use crate::ui::update_card::{self, Step, UpdateCard};
use crate::ui::window::{Event, Plan, Window, icon, take_events};
use crate::ui::{glass, widgets::Ui};

// ---- Letters: how other threads tell the window something ----

pub enum Letter {
    Lights(News),
    /// How far along setup is, from 0 to 1.
    Progress(String, f64),
    Done(std::result::Result<(), Problem>),
    NewVersion(Update),
    /// How far along getting it is, from 0 to 1.
    UpdateProgress(f64),
    UpdateFailed(Problem),
}

#[derive(Clone)]
pub struct Courier {
    letters: Arc<Mutex<Vec<Letter>>>,
    host: isize,
}

impl Courier {
    fn new(host: &Host) -> Courier {
        Courier { letters: Arc::default(), host: host.0.0 as isize }
    }

    pub fn send(&self, letter: Letter) {
        self.letters.lock().unwrap().push(letter);
        unsafe {
            let _ = PostMessageW(Some(HWND(self.host as _)), WAKE_UP, WPARAM(0), LPARAM(0));
        }
    }

    fn take(&self) -> Vec<Letter> {
        std::mem::take(&mut self.letters.lock().unwrap())
    }
}

// ---- What every window can use ----

pub enum Action {
    Minimize,
    Maximize,
    Close,
    Quit,
    OpenSettings,
    SetUpHeaders(Arc<Device>),
    CloseDialog,
    ApplySettings,
    ShowDeviceReport,
    GetOpenRgb,
    ShowUpdateCard,
    CloseUpdateCard,
    ShowWhatsNew(String),
    Update,
}

pub struct Shared {
    pub settings: Settings,
    pub engine: Engine,
    /// Things to do after the frame is drawn.
    pub actions: Vec<Action>,
    pub is_maximized: bool,
}

impl Shared {
    /// Saves the look of some devices, so it can come back next time.
    pub fn remember<'a>(&mut self, looks: impl IntoIterator<Item = (&'a Device, &'a Look)>) {
        for (device, look) in looks {
            self.settings.remember(&device.key, look);
        }
        self.settings.save();
        self.engine.set_saved(self.settings.looks_to_restore());
    }
}

// ---- The app ----

enum Dialog {
    Settings(SettingsWindow),
    Headers(HeaderWindow),
}

struct Main {
    window: Window,
    view: MainWindow,
    dialog: Option<(Window, Dialog)>,
    update_card: Option<(Window, UpdateCard)>,
    shared: Shared,
    tray: Option<Tray>,
    lights_off_by_tray: bool,
    is_locked: bool,
    /// Looks for new versions. Only the installed copy has one.
    lookout: Option<Lookout>,
    update: Option<Update>,
    is_updating: bool,
    /// One try each time a new version is found, so a problem doesn't make it try over and over.
    may_update_by_itself: bool,
}

struct Setup {
    window: Window,
    view: SetupWindow,
}

enum Stage {
    Main(Box<Main>),
    Setup(Box<Setup>),
}

struct App {
    stage: Stage,
    courier: Courier,
    host: Host,
    tools: Option<Rc<Tools>>,
    clock: Clock,
    dialog_clock: Clock,
    card_clock: Clock,
    is_done: bool,
}

/// Decides when a window gets its next frame.
struct Clock {
    last: Instant,
    /// `None` means nothing is moving, so wait until something happens.
    next: Option<Instant>,
}

impl Clock {
    fn new() -> Clock {
        Clock { last: Instant::now(), next: Some(Instant::now()) }
    }
    fn asleep() -> Clock {
        Clock { last: Instant::now(), next: None }
    }
    fn now(&mut self) {
        self.next = Some(Instant::now());
    }
    fn is_due(&self) -> bool {
        self.next.is_some_and(|next| next <= Instant::now() + Duration::from_millis(1))
    }
    // How long since the last frame, in seconds.
    fn tick(&mut self) -> f64 {
        std::mem::replace(&mut self.last, Instant::now()).elapsed().as_secs_f64().min(0.1)
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Does everything that's waiting. Windows sometimes takes over, such as while you drag a window, so this is also
/// called from there.
pub fn keep_going() {
    APP.with(|app| {
        if let Ok(mut app) = app.try_borrow_mut()
            && let Some(app) = app.as_mut()
        {
            app.keep_going();
        }
    });
}

/// How the app was started.
pub struct Start {
    pub by_windows: bool,
    /// This is a new version that takes the place of the one that's running.
    pub is_updated: bool,
    pub is_hidden: bool,
}

pub fn run_app(start: Start) -> Result<()> {
    if start.is_updated && installer::take_over().is_err() {
        return Ok(()); // the old one notices, and goes back to how it was
    }
    let open = match signals::listen(signals::OPEN) {
        Heard::Listening(signal) => signal,
        Heard::ToldTheOther => return Ok(()),
        Heard::NotAllowed => {
            say("Glowpane is already open, but it was started as administrator. Look for its icon near the clock.");
            return Ok(());
        }
    };
    let Heard::Listening(close) = signals::listen(signals::CLOSE) else { return Ok(()) };
    installer::clear_leftovers();

    let host = Host::new()?;
    let courier = Courier::new(&host);
    let settings = Settings::load();
    let window = Window::new(Plan {
        title: "Glowpane",
        size: main_window::SIZE,
        smallest: Some(main_window::SMALLEST),
        caption: main_window::TITLE_BAR,
        owner: None,
        is_message: false,
    })?;
    glass::apply(window.handle, &settings);

    let port = system::test_mode().map_or(6742, |test| test.port);
    let tell = courier.clone();
    let engine = Engine::start(port, settings.looks_to_restore(), settings.fade_lights, move |news| tell.send(Letter::Lights(news)));
    engine.set_wifi(settings.find_wifi_lights);
    let starts_hidden = start.is_hidden || (start.by_windows && settings.start_hidden);
    let tell = courier.clone();
    let lookout = installer::is_installed_copy().then(|| Lookout::start(settings.updates != Updates::Off, move |update| tell.send(Letter::NewVersion(update))));
    let shared = Shared { settings, engine, actions: vec![], is_maximized: false };
    let tray = system::test_mode().is_none().then(|| Tray::new(&host));
    let view = MainWindow::new(&shared);
    if !starts_hidden {
        window.open();
    }
    let mut main = Main {
        window,
        view,
        dialog: None,
        update_card: None,
        shared,
        tray,
        lights_off_by_tray: false,
        is_locked: false,
        lookout,
        update: None,
        is_updating: false,
        may_update_by_itself: false,
    };
    if start.is_updated {
        main.open_update_card(system::VERSION, Step::Finished);
    }
    run(App::new(Stage::Main(Box::new(main)), courier, host), vec![open, close])
}

pub fn run_setup(is_removing: bool) -> Result<()> {
    let open = match signals::listen(signals::SETUP) {
        Heard::Listening(signal) => signal,
        _ => return Ok(()),
    };
    let host = Host::new()?;
    let courier = Courier::new(&host);
    let view = SetupWindow::new(is_removing, courier.clone());
    let window = Window::new(Plan { title: view.title(), size: setup_window::SIZE, smallest: None, caption: setup_window::TITLE_BAR, owner: None, is_message: false })?;
    glass::apply(window.handle, &Settings::default());
    window.open();
    run(App::new(Stage::Setup(Box::new(Setup { window, view })), courier, host), vec![open])
}

// The loop that everything runs in. It sleeps until Windows has something to say, another copy of Glowpane calls,
// or it's time for the next frame.
fn run(app: App, signals: Vec<Signal>) -> Result<()> {
    let timer = unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)? };
    let waits: Vec<HANDLE> = signals.iter().map(|signal| signal.0).chain([timer]).collect();
    APP.set(Some(app));
    loop {
        keep_going();
        let (is_done, next) = APP.with_borrow(|app| app.as_ref().map_or((true, None), |app| (app.is_done, app.next_frame())));
        if is_done {
            break;
        }
        unsafe {
            match next {
                Some(next) => {
                    // Counted in steps of 100 billionths of a second. Below zero means "from now".
                    let wait = -((next.saturating_duration_since(Instant::now()).as_nanos() / 100) as i64).max(1);
                    let _ = SetWaitableTimer(timer, &wait, 0, None, None, false);
                }
                None => {
                    let _ = CancelWaitableTimer(timer);
                }
            }
            let woke = MsgWaitForMultipleObjectsEx(Some(&waits), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let which = woke.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            if which < signals.len() {
                APP.with_borrow_mut(|app| {
                    if let Some(app) = app {
                        app.hear(which);
                    }
                });
            }
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    let app = APP.take();
    drop(app);
    unsafe {
        let _ = CloseHandle(timer);
    }
    Ok(())
}

impl App {
    fn new(stage: Stage, courier: Courier, host: Host) -> App {
        App { stage, courier, host, tools: None, clock: Clock::new(), dialog_clock: Clock::new(), card_clock: Clock::new(), is_done: false }
    }

    fn next_frame(&self) -> Option<Instant> {
        [self.clock.next, self.dialog_clock.next, self.card_clock.next].into_iter().flatten().min()
    }

    // Another copy of Glowpane called. 0 means "show your window" and 1 means "close".
    fn hear(&mut self, signal: usize) {
        match &mut self.stage {
            Stage::Setup(setup) => setup.window.open(),
            Stage::Main(main) if signal == 0 => main.window.open(),
            Stage::Main(_) => self.quit(),
        }
        self.clock.now();
    }

    fn keep_going(&mut self) {
        for (window, event) in take_events() {
            self.pass_on(HWND(window as _), event);
        }
        for letter in self.courier.take() {
            self.read(letter);
        }
        self.draw();
        self.act();
    }

    // ---- What happened ----

    fn pass_on(&mut self, to: HWND, event: Event) {
        if to == self.host.0 {
            return self.hear_from_windows(event);
        }
        match &mut self.stage {
            Stage::Setup(setup) => {
                match event {
                    Event::Active(on) => setup.window.is_active = on,
                    Event::Close => {
                        if setup.view.may_close() {
                            self.is_done = true;
                        }
                        return;
                    }
                    _ => {}
                }
                setup.window.inbox.push_back(event);
                self.clock.now();
            }
            Stage::Main(main) => {
                main.view.input.notice(&event);
                let is_main = to == main.window.handle;
                if let Some((card, _)) = main.update_card.as_mut().filter(|(card, _)| to == card.handle) {
                    card.inbox.push_back(event);
                    self.card_clock.now();
                    return;
                }
                let window = match &mut main.dialog {
                    _ if is_main => &mut main.window,
                    Some((window, _)) if to == window.handle => window,
                    _ => return, // from a window that's gone
                };
                match event {
                    Event::Active(on) => window.is_active = on,
                    Event::Close => {
                        main.shared.actions.push(if is_main { Action::Close } else { Action::CloseDialog });
                        return;
                    }
                    _ => {}
                }
                let is_urgent = matches!(event, Event::Resized | Event::Zoomed | Event::Down(..) | Event::Up(_));
                window.inbox.push_back(event);
                if !is_main {
                    self.dialog_clock.now();
                } else if is_urgent || self.clock.next.is_none() {
                    self.clock.now();
                }
                if is_main && !main.window.is_active {
                    main.update_by_itself(&self.courier);
                }
            }
        }
    }

    fn hear_from_windows(&mut self, event: Event) {
        let Stage::Main(main) = &mut self.stage else {
            if event == Event::SignOut {
                self.is_done = true;
            }
            return;
        };
        match event {
            Event::Tray(Choice::Open) => {
                main.window.open();
                self.clock.now();
            }
            Event::Tray(Choice::LightsOff) => {
                main.lights_off_by_tray = !main.lights_off_by_tray;
                if let Some(tray) = &main.tray {
                    tray.set_lights_off(main.lights_off_by_tray);
                }
                main.update_lights_off();
            }
            Event::Tray(Choice::Exit) => self.quit(),
            Event::Plugged => main.shared.engine.look_again(),
            Event::TrayGone => {
                if let Some(tray) = &main.tray {
                    tray.show();
                }
            }
            Event::Locked(locked) => {
                main.is_locked = locked;
                main.update_lights_off();
            }
            Event::SignOut => self.is_done = true,
            _ => {}
        }
    }

    fn read(&mut self, letter: Letter) {
        match (&mut self.stage, letter) {
            (Stage::Main(main), Letter::Lights(News::DevicesChanged)) => main.view.show_devices(&mut main.shared),
            (Stage::Main(main), Letter::Lights(News::Disconnected)) => main.view.show_disconnected(),
            (Stage::Main(main), Letter::Progress(text, _)) => main.view.show_setup_progress(text),
            (Stage::Main(main), Letter::Done(result)) => {
                let words = match result {
                    Ok(()) => "OpenRGB is ready. Looking for your devices…".into(),
                    Err(Problem::Failed(text)) => text,
                    Err(Problem::Cancelled) => String::new(),
                };
                main.view.finish_getting_open_rgb(&main.shared, words);
            }
            (Stage::Setup(setup), Letter::Progress(text, done)) => setup.view.show_progress(text, done),
            (Stage::Setup(setup), Letter::Done(result)) => setup.view.finish(result),
            (Stage::Main(main), Letter::NewVersion(update)) => {
                main.hear_about(update, &self.courier);
                self.card_clock.now();
                self.clock.now();
            }
            (Stage::Main(main), Letter::UpdateProgress(done)) => {
                if let Some((_, card)) = &mut main.update_card {
                    card.show(Step::Working(done));
                    self.card_clock.now();
                }
            }
            (Stage::Main(main), Letter::UpdateFailed(Problem::Failed(why))) => {
                main.is_updating = false;
                // If it was updating by itself, it tries again another time without bothering you.
                if let Some((_, card)) = &mut main.update_card {
                    card.show(Step::Failed(why));
                    self.card_clock.now();
                }
            }
            (Stage::Main(main), Letter::UpdateFailed(Problem::Cancelled)) => main.is_updating = false,
            (Stage::Setup(_), _) => {}
        }
    }

    // ---- Frames ----

    fn draw(&mut self) {
        let (window, has_others) = match &mut self.stage {
            Stage::Main(main) => (&mut main.window, main.dialog.is_some() || main.update_card.is_some()),
            Stage::Setup(setup) => (&mut setup.window, false),
        };
        if !window.is_shown() {
            // Nobody can see it, so give the memory back.
            window.forget_surface();
            window.inbox.clear();
            self.clock.next = None;
            if !has_others {
                self.tools = None;
                self.dialog_clock.next = None;
                self.card_clock.next = None;
                return;
            }
        }
        if self.tools.is_none() {
            self.tools = Tools::new().ok();
        }
        let Some(tools) = &self.tools else { return };

        if self.clock.is_due() {
            let seconds = self.clock.tick();
            let start = self.clock.last;
            let more = match &mut self.stage {
                Stage::Main(main) => {
                    main.shared.is_maximized = main.window.is_maximized();
                    let (view, shared) = (&mut main.view, &mut main.shared);
                    main.window.frame(tools, seconds, |ui: &mut Ui| view.frame(ui, shared))
                }
                Stage::Setup(setup) => {
                    let (view, mut actions) = (&mut setup.view, vec![]);
                    let more = setup.window.frame(tools, seconds, |ui| view.frame(ui, &mut actions));
                    for action in actions {
                        match action {
                            Action::Minimize => setup.window.minimize(),
                            Action::Close if setup.view.may_close() => self.is_done = true,
                            _ => {}
                        }
                    }
                    more
                }
            };
            let is_active = match &self.stage {
                Stage::Main(main) => main.window.is_active,
                Stage::Setup(setup) => setup.window.is_active,
            };
            // Extra smooth while you're using the window, and easier on the PC while it's just sitting there.
            let wait = Duration::from_micros(if more { 0 } else if is_active { 16_600 } else { 33_300 });
            self.clock.next = Some(start + wait);
        }

        if self.dialog_clock.is_due()
            && let Stage::Main(main) = &mut self.stage
            && let Some((window, dialog)) = &mut main.dialog
        {
            let seconds = self.dialog_clock.tick();
            let had_events = !window.inbox.is_empty();
            let shared = &mut main.shared;
            let more = window.frame(tools, seconds, |ui| match dialog {
                Dialog::Settings(view) => view.frame(ui, shared),
                Dialog::Headers(view) => view.frame(ui, shared),
            });
            // One more frame after something happened, so the window shows what changed.
            self.dialog_clock.next = if more || had_events { Some(Instant::now()) } else { window.memory.wake };
        }

        if self.card_clock.is_due()
            && let Stage::Main(main) = &mut self.stage
        {
            self.card_clock.next = main.update_card.as_mut().and_then(|(window, card)| {
                let seconds = self.card_clock.tick();
                let had_events = !window.inbox.is_empty();
                let more = window.frame(tools, seconds, |ui| card.frame(ui, &mut main.shared));
                if more || had_events { Some(Instant::now()) } else { window.memory.wake }
            });
        }
    }

    // ---- Doing what the buttons asked for ----

    fn act(&mut self) {
        let Stage::Main(main) = &mut self.stage else { return };
        for action in std::mem::take(&mut main.shared.actions) {
            let Stage::Main(main) = &mut self.stage else { return };
            match action {
                Action::Minimize => main.window.minimize(),
                Action::Maximize => main.window.maximize_or_restore(),
                Action::Close if main.shared.settings.keep_running_when_closed => {
                    main.hide_to_tray();
                    main.update_by_itself(&self.courier);
                }
                Action::Close | Action::Quit => self.quit(),
                Action::OpenSettings => {
                    main.open_dialog("Glowpane settings", settings_window::SIZE, Dialog::Settings(SettingsWindow::new()));
                    self.dialog_clock = Clock::new();
                }
                Action::SetUpHeaders(device) => {
                    let view = HeaderWindow::new(device);
                    main.open_dialog("Set up fans and strips", view.size(), Dialog::Headers(view));
                    self.dialog_clock = Clock::new();
                }
                Action::CloseDialog => {
                    main.close_dialog();
                    self.dialog_clock.next = None;
                }
                Action::ApplySettings => main.apply_settings(),
                Action::ShowDeviceReport => {
                    let file = system::folder(&system::DESKTOP).join("Glowpane device report.txt");
                    match std::fs::write(&file, notes::report(&main.shared.engine.devices())) {
                        Ok(()) if system::test_mode().is_some() => {}
                        Ok(()) => _ = start_program(&file, ""),
                        Err(problem) => say(&format!("Glowpane couldn't save the report: {}", system::explain(&problem))),
                    }
                }
                Action::ShowUpdateCard => {
                    if let Some(version) = main.update.as_ref().map(|update| update.version.clone()) {
                        main.open_update_card(&version, Step::Asking);
                        self.card_clock = Clock::new();
                    }
                }
                Action::CloseUpdateCard => {
                    main.update_card = None;
                    self.card_clock = Clock::asleep();
                }
                Action::ShowWhatsNew(version) => {
                    if system::test_mode().is_none() {
                        start_program(Path::new(&updates::page_about(&version)), "");
                    }
                }
                Action::Update => {
                    main.start_updating(&self.courier);
                    self.card_clock.now();
                }
                Action::GetOpenRgb => {
                    let courier = self.courier.clone();
                    std::thread::spawn(move || {
                        let report = courier.clone();
                        let work = Work {
                            report: Arc::new(move |text, done| report.send(Letter::Progress(text.into(), done))),
                            cancel: Arc::new(AtomicBool::new(false)),
                        };
                        courier.send(Letter::Done(engine_setup::install(&work)));
                    });
                }
            }
        }
    }

    fn quit(&mut self) {
        if self.is_done {
            return;
        }
        self.is_done = true;
        if let Stage::Main(main) = &mut self.stage {
            main.close_dialog();
            main.update_card = None;
            main.window.hide();
            // During an update the lights stay on, because the new version takes over right away.
            main.shared.engine.stop(main.shared.settings.lights_off_on_exit && !main.is_updating);
        }
    }
}

impl Main {
    fn open_dialog(&mut self, title: &str, size: (f32, f32), dialog: Dialog) {
        if self.dialog.is_some() {
            return;
        }
        let plan = Plan { title, size, smallest: None, caption: main_window::TITLE_BAR, owner: Some(self.window.handle), is_message: false };
        if let Ok(window) = Window::new(plan) {
            glass::apply(window.handle, &self.shared.settings);
            self.window.set_enabled(false); // the main window waits until this one is closed
            window.open();
            self.dialog = Some((window, dialog));
        }
    }

    fn close_dialog(&mut self) {
        if let Some((window, _)) = self.dialog.take() {
            self.window.set_enabled(true); // before closing, or Windows brings some other app to the front
            drop(window);
        }
    }

    // ---- New versions ----

    fn hear_about(&mut self, update: Update, courier: &Courier) {
        if self.is_updating {
            return;
        }
        self.view.new_version = Some(update.version.clone());
        let is_new_to_you = self.shared.settings.said_later_to != update.version;
        let version = update.version.clone();
        self.update = Some(update);
        self.may_update_by_itself = true;
        match self.shared.settings.updates {
            Updates::Ask if is_new_to_you && self.update_card.is_none() => self.open_update_card(&version, Step::Asking),
            Updates::Automatic => self.update_by_itself(courier),
            _ => {}
        }
    }

    fn open_update_card(&mut self, version: &str, step: Step) {
        let plan = Plan { title: "Glowpane update", size: update_card::SIZE, smallest: None, caption: 0.0, owner: None, is_message: true };
        if self.update_card.is_none()
            && let Ok(window) = Window::new(plan)
        {
            glass::apply(window.handle, &self.shared.settings);
            window.open();
            self.update_card = Some((window, UpdateCard::new(version.to_string(), step)));
        }
    }

    // Only if you asked for that, and never while you're using the window.
    fn update_by_itself(&mut self, courier: &Courier) {
        let is_in_use = self.window.is_shown() && self.window.is_active || self.dialog.is_some() || self.update_card.is_some();
        if self.shared.settings.updates == Updates::Automatic && !is_in_use && std::mem::take(&mut self.may_update_by_itself) {
            self.start_updating(courier);
        }
    }

    fn start_updating(&mut self, courier: &Courier) {
        let Some(update) = self.update.clone().filter(|_| !self.is_updating) else { return };
        self.is_updating = true;
        if let Some((_, card)) = &mut self.update_card {
            card.show(Step::Working(0.0));
        }
        let (courier, is_hidden) = (courier.clone(), !self.window.is_shown());
        std::thread::spawn(move || {
            let report = courier.clone();
            let work = Work { report: Arc::new(move |_, done| report.send(Letter::UpdateProgress(done))), cancel: Arc::default() };
            courier.send(Letter::UpdateFailed(updates::install(&update, is_hidden, &work)));
        });
    }

    fn hide_to_tray(&mut self) {
        self.close_dialog();
        self.window.hide();
        if !self.shared.settings.has_shown_tray_tip {
            self.shared.settings.has_shown_tray_tip = true;
            self.shared.settings.save();
            if let Some(tray) = &self.tray {
                tray.tip("Glowpane is still running", "It keeps your lighting going. Right-click this icon to exit.");
            }
        }
    }

    fn apply_settings(&mut self) {
        let settings = &self.shared.settings;
        self.view.input.set_on(settings.show_input);
        self.shared.engine.set_fade_in(settings.fade_lights);
        self.shared.engine.set_wifi(settings.find_wifi_lights);
        self.shared.engine.set_saved(settings.looks_to_restore());
        if let Some(lookout) = &self.lookout {
            lookout.set_on(settings.updates != Updates::Off);
        }
        glass::apply(self.window.handle, settings);
        if let Some((window, _)) = &self.dialog {
            glass::apply(window.handle, settings);
        }
        self.update_lights_off();
    }

    fn update_lights_off(&self) {
        self.shared.engine.set_lights_off(self.lights_off_by_tray || (self.is_locked && self.shared.settings.lights_off_when_locked));
    }
}

// ---- Small helpers ----

pub fn say(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Glowpane"), MB_OK | MB_ICONINFORMATION);
    }
}

/// Opens another program the way double-clicking it would.
pub fn start_program(path: &Path, words: &str) -> bool {
    let result = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(path), &HSTRING::from(words), None, SW_SHOWNORMAL) };
    result.0 as usize > 32 // smaller numbers are error codes
}

/// The logo as a square of colored spots, for drawing.
pub fn logo_spots(size: u32) -> Vec<u32> {
    let mut spots = vec![0u32; (size * size) as usize];
    unsafe {
        let mut parts = ICONINFO::default();
        if GetIconInfo(icon(size as i32), &mut parts).is_ok() {
            let mut about = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size as i32,
                    biHeight: -(size as i32), // top row first
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let screen = GetDC(None);
            GetDIBits(screen, parts.hbmColor, 0, size, Some(spots.as_mut_ptr().cast()), &mut about, DIB_RGB_COLORS);
            ReleaseDC(None, screen);
            let _ = DeleteObject(parts.hbmColor.into());
            let _ = DeleteObject(parts.hbmMask.into());
        }
    }
    // Drawing needs see-through spots to be darkened first.
    for spot in &mut spots {
        let [b, g, r, a] = spot.to_le_bytes();
        let darken = |v: u8| (v as u32 * a as u32 / 255) as u8;
        *spot = u32::from_le_bytes([darken(b), darken(g), darken(r), a]);
    }
    spots
}
