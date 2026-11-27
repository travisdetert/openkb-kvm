use anyhow::{Context, Result};
use evdev::{Device, InputEventKind, Key};
use input_linux::sys as uinput_sys;
use std::fs::{File, OpenOptions};

use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};
use x11rb::connection::Connection;

use super::capture::InputCapture;
use super::inject::InputInjector;
use super::keymap;
use super::types::{InputEvent, Modifiers, MouseButton};

/// Name of our uinput virtual device. Capture excludes it so injected events are
/// not re-read as physical input (which would cause feedback loops and spurious
/// focus reclaims).
pub const VIRTUAL_DEVICE_NAME: &str = "OpenKB-KVM Virtual Input";

/// Name of the absolute-axis uinput device used to place the cursor on Wayland,
/// where there is no warp (ADR 0007). Excluded from capture for the same reason.
pub const VIRTUAL_POINTER_NAME: &str = "OpenKB-KVM Virtual Pointer";

/// Command sent to reader threads to grab/ungrab on their own fd.
enum GrabCommand {
    Grab,
    Ungrab,
}

/// Linux input capture using evdev.
pub struct LinuxCapture {
    running: Arc<AtomicBool>,
    grabbing: Arc<AtomicBool>,
    grab_txs: Vec<std::sync::mpsc::Sender<GrabCommand>>,
    /// True while a remote peer is controlling us; physical input then fires a reclaim.
    receiving_remote: Arc<AtomicBool>,
    reclaim_tx: mpsc::Sender<()>,
    reclaim_rx: Option<mpsc::Receiver<()>>,
}

impl LinuxCapture {
    pub fn new() -> Self {
        let (reclaim_tx, reclaim_rx) = mpsc::channel(4);
        Self {
            running: Arc::new(AtomicBool::new(false)),
            grabbing: Arc::new(AtomicBool::new(false)),
            grab_txs: Vec::new(),
            receiving_remote: Arc::new(AtomicBool::new(false)),
            reclaim_tx,
            reclaim_rx: Some(reclaim_rx),
        }
    }
}

impl InputCapture for LinuxCapture {
    fn start(&mut self, tx: mpsc::Sender<InputEvent>) -> Result<()> {
        if self.running.load(Ordering::SeqCst) {
            return Ok(());
        }
        self.running.store(true, Ordering::SeqCst);
        info!("Linux input capture starting (evdev)");

        let devices = evdev::enumerate()
            .filter(|(_, dev)| {
                let caps = dev.supported_events();
                let has_input =
                    caps.contains(evdev::EventType::KEY) || caps.contains(evdev::EventType::RELATIVE);
                // Skip our own virtual device so injected events aren't re-captured.
                let is_virtual = matches!(
                    dev.name(),
                    Some(VIRTUAL_DEVICE_NAME) | Some(VIRTUAL_POINTER_NAME)
                );
                has_input && !is_virtual
            })
            .collect::<Vec<_>>();

        if devices.is_empty() {
            warn!(
                "No input devices found. Check that user is in the 'input' group \
                 (run: scripts/setup.sh, then log out and back in)"
            );
        } else {
            info!("Found {} input devices with KEY or REL capabilities", devices.len());
        }

        for (path, dev) in &devices {
            info!(
                "  {} — {}",
                path.display(),
                dev.name().unwrap_or("unknown")
            );
        }

        let device_paths: Vec<std::path::PathBuf> =
            devices.iter().map(|(p, _)| p.clone()).collect();
        drop(devices);

        let running = self.running.clone();

        self.grab_txs.clear();
        for path in &device_paths {
            let path = path.clone();
            let tx = tx.clone();
            let running = running.clone();
            let grabbing = self.grabbing.clone();
            let receiving_remote = self.receiving_remote.clone();
            let reclaim_tx = self.reclaim_tx.clone();
            let (grab_tx, grab_rx) = std::sync::mpsc::channel::<GrabCommand>();
            self.grab_txs.push(grab_tx);

            std::thread::spawn(move || {
                let dev = match Device::open(&path) {
                    Ok(d) => d,
                    Err(e) => {
                        warn!("Failed to open {}: {}", path.display(), e);
                        return;
                    }
                };
                info!("Capture thread started for {}", path.display());
                read_device_events(dev, tx, running, grabbing, receiving_remote, reclaim_tx, grab_rx);
            });
        }

        Ok(())
    }

    fn stop(&mut self) -> Result<()> {
        self.running.store(false, Ordering::SeqCst);
        info!("Linux input capture stopped");
        Ok(())
    }

    fn grab(&mut self) -> Result<()> {
        self.grabbing.store(true, Ordering::SeqCst);
        for grab_tx in &self.grab_txs {
            let _ = grab_tx.send(GrabCommand::Grab);
        }
        info!("Linux input grab enabled ({} devices)", self.grab_txs.len());
        Ok(())
    }

    fn release(&mut self) -> Result<()> {
        self.grabbing.store(false, Ordering::SeqCst);
        for grab_tx in &self.grab_txs {
            let _ = grab_tx.send(GrabCommand::Ungrab);
        }
        info!("Linux input grab released");
        Ok(())
    }

    fn is_grabbing(&self) -> bool {
        self.grabbing.load(Ordering::SeqCst)
    }

    fn set_receiving_remote(&self, receiving: bool) {
        self.receiving_remote.store(receiving, Ordering::SeqCst);
    }

    fn take_reclaim_rx(&mut self) -> Option<mpsc::Receiver<()>> {
        self.reclaim_rx.take()
    }
}

#[allow(clippy::too_many_arguments)]
fn read_device_events(
    mut dev: Device,
    tx: mpsc::Sender<InputEvent>,
    running: Arc<AtomicBool>,
    grabbing: Arc<AtomicBool>,
    receiving_remote: Arc<AtomicBool>,
    reclaim_tx: mpsc::Sender<()>,
    grab_rx: std::sync::mpsc::Receiver<GrabCommand>,
) {
    let mut modifiers = Modifiers::default();
    // Evdev key → what its press was sent as (keypad keys only), so the release
    // matches the press.
    let mut keypad_sent: std::collections::HashMap<u16, Option<u16>> = Default::default();
    let mut rel_x: i32 = 0;
    let mut rel_y: i32 = 0;

    while running.load(Ordering::Relaxed) {
        // Process any pending grab/ungrab commands on this fd.
        while let Ok(cmd) = grab_rx.try_recv() {
            match cmd {
                GrabCommand::Grab => {
                    if let Err(e) = dev.grab() {
                        warn!("Failed to grab device: {}", e);
                    }
                }
                GrabCommand::Ungrab => {
                    if let Err(e) = dev.ungrab() {
                        warn!("Failed to ungrab device: {}", e);
                    }
                }
            }
        }

        let events = match dev.fetch_events() {
            Ok(evs) => evs,
            Err(e) => {
                if e.raw_os_error() == Some(19) {
                    info!("Device removed, stopping capture thread");
                    return;
                }
                warn!("Error reading events: {}", e);
                std::thread::sleep(std::time::Duration::from_millis(100));
                continue;
            }
        };

        for ev in events {
            // Physical input (anything but a sync marker) reclaims focus when a
            // remote peer is controlling us. Injected events never reach here —
            // our uinput device is excluded from capture. Fires once via swap.
            if !matches!(ev.kind(), InputEventKind::Synchronization(_))
                && receiving_remote.swap(false, Ordering::SeqCst)
            {
                let _ = reclaim_tx.try_send(());
            }

            match ev.kind() {
                InputEventKind::Key(key) => {
                    let evdev_code = key.0;
                    let pressed = ev.value() == 1;
                    let repeat = ev.value() == 2;

                    update_modifiers(&mut modifiers, key, pressed);

                    // Safety hotkey: Ctrl+Alt+Escape force-releases grab.
                    if key == Key::KEY_ESC && pressed
                        && modifiers.control && modifiers.alt
                    {
                        info!("Escape hotkey (Ctrl+Alt+Escape) detected - force releasing grab");
                        grabbing.store(false, Ordering::SeqCst);
                        continue;
                    }

                    // Media keys travel as their own event (input::media). A held
                    // volume key repeats: forward each repeat as another press,
                    // since the target does not auto-repeat an injected media key.
                    if let Some(key) = crate::input::types::MediaKey::from_evdev(evdev_code) {
                        let _ = tx.blocking_send(InputEvent::MediaKey { key, down: pressed || repeat });
                        continue;
                    }

                    if repeat {
                        continue;
                    }

                    // Mouse buttons come through as KEY events in evdev.
                    if let Some(button) = evdev_key_to_mouse_button(key) {
                        let event = if pressed {
                            InputEvent::MouseButtonDown { button }
                        } else {
                            InputEvent::MouseButtonUp { button }
                        };
                        let _ = tx.blocking_send(event);
                        continue;
                    }

                    // Convert evdev keycode → macOS keycode for wire protocol.
                    // A keypad key with NumLock off means the navigation key
                    // printed under it; a Mac has no NumLock to say so.
                    let mapped = keymap::evdev_to_macos(evdev_code).and_then(|mac| {
                        if pressed {
                            let sent = match keymap::keypad_without_numlock(mac) {
                                Some(nav) if !numlock_on() => nav,
                                _ => Some(mac),
                            };
                            if keymap::keypad_without_numlock(mac).is_some() {
                                keypad_sent.insert(evdev_code, sent);
                            }
                            sent
                        } else {
                            keypad_sent.remove(&evdev_code).unwrap_or(Some(mac))
                        }
                    });
                    if let Some(macos_code) = mapped {
                        let event = if pressed {
                            InputEvent::KeyDown { keycode: macos_code, modifiers }
                        } else {
                            InputEvent::KeyUp { keycode: macos_code, modifiers }
                        };
                        let _ = tx.blocking_send(event);
                    } else {
                        debug!(target: "openkb_keys", "Unmapped evdev keycode: {}", evdev_code);
                    }
                }
                InputEventKind::RelAxis(axis) => {
                    match axis {
                        evdev::RelativeAxisType::REL_X => rel_x += ev.value(),
                        evdev::RelativeAxisType::REL_Y => rel_y += ev.value(),
                        evdev::RelativeAxisType::REL_WHEEL => {
                            let _ = tx.blocking_send(InputEvent::ScrollWheel {
                                dx: 0,
                                dy: ev.value(),
                            });
                        }
                        evdev::RelativeAxisType::REL_HWHEEL => {
                            let _ = tx.blocking_send(InputEvent::ScrollWheel {
                                dx: ev.value(),
                                dy: 0,
                            });
                        }
                        _ => {}
                    }
                }
                InputEventKind::Synchronization(evdev::Synchronization::SYN_REPORT) => {
                    if rel_x != 0 || rel_y != 0 {
                        let _ = tx.blocking_send(InputEvent::MouseMove { dx: rel_x, dy: rel_y });
                        rel_x = 0;
                        rel_y = 0;
                    }
                }
                _ => {}
            }
        }
    }
}

fn update_modifiers(mods: &mut Modifiers, key: Key, pressed: bool) {
    match key {
        Key::KEY_LEFTSHIFT | Key::KEY_RIGHTSHIFT => mods.shift = pressed,
        Key::KEY_LEFTCTRL | Key::KEY_RIGHTCTRL => mods.control = pressed,
        Key::KEY_LEFTALT | Key::KEY_RIGHTALT => mods.alt = pressed,
        Key::KEY_LEFTMETA | Key::KEY_RIGHTMETA => mods.meta = pressed,
        _ => {}
    }
}

fn evdev_key_to_mouse_button(key: Key) -> Option<MouseButton> {
    match key {
        Key::BTN_LEFT => Some(MouseButton::Left),
        Key::BTN_RIGHT => Some(MouseButton::Right),
        Key::BTN_MIDDLE => Some(MouseButton::Middle),
        Key::BTN_SIDE => Some(MouseButton::Back),
        Key::BTN_EXTRA => Some(MouseButton::Forward),
        _ => None,
    }
}

/// Linux input injection using uinput.
pub struct LinuxInjector {
    uinput_fd: Option<File>,
    /// Absolute pointer, present on Wayland only: cursor placement there goes
    /// through this device because Xwayland's WarpPointer cannot move it.
    abs_fd: Option<File>,
    x11_conn: Option<x11rb::rust_connection::RustConnection>,
    x11_screen: usize,
    wayland: bool,
    /// Scroll remainders, vertical and horizontal (`input::scroll`).
    scroll: std::sync::Mutex<(crate::input::scroll::WheelAxis, crate::input::scroll::WheelAxis)>,
    /// The evdev key each held keypad key was injected as, so its release
    /// matches its press even if NumLock changed in between.
    keypad_held: std::sync::Mutex<std::collections::HashMap<u16, u16>>,
}

/// Whether NumLock is on, read from the keyboard LEDs the compositor sets
/// (`/sys/class/leds/*::numlock`). No LED to read counts as off, so a keypad
/// digit still types a digit (ADR 0057).
pub fn numlock_on() -> bool {
    let Ok(dir) = std::fs::read_dir("/sys/class/leds") else { return false };
    dir.flatten().any(|e| {
        e.file_name().to_string_lossy().ends_with("::numlock")
            && std::fs::read_to_string(e.path().join("brightness"))
                .map(|b| b.trim() != "0")
                .unwrap_or(false)
    })
}

/// High-resolution wheel axes (linux/input-event-codes.h), 120 per notch;
/// uinput-sys predates them.
const REL_WHEEL_HI_RES: u16 = 0x0b;
const REL_HWHEEL_HI_RES: u16 = 0x0c;

impl LinuxInjector {
    /// `desktop`: the logical desktop size, when known — the absolute pointer
    /// then takes coordinates in logical points.
    pub fn new(wayland: bool, desktop: Option<(u32, u32)>) -> Self {
        let uinput_fd = match Self::create_uinput_device() {
            Ok(fd) => Some(fd),
            Err(e) => {
                warn!("Failed to create uinput device: {}. Input injection will not work. \
                       Fix: sudo chmod 0666 /dev/uinput (or add a udev rule)", e);
                None
            }
        };
        let (x11_conn, x11_screen) = Self::connect_x11();

        let mut injector = Self {
            uinput_fd,
            abs_fd: None,
            x11_conn,
            x11_screen,
            wayland,
            scroll: Default::default(),
            keypad_held: Default::default(),
        };
        if wayland {
            let (w, h) = desktop.or_else(|| injector.screen_size().ok()).unwrap_or((1920, 1080));
            injector.abs_fd = match Self::create_abs_pointer(w, h) {
                Ok(fd) => Some(fd),
                Err(e) => {
                    warn!("Failed to create absolute pointer: {}. The cursor will not be \
                           placed at the entry point when a peer hands it over.", e);
                    None
                }
            };
        }
        injector
    }

    /// A uinput device with absolute X/Y axes spanning the desktop. libinput
    /// treats ABS_X/ABS_Y plus a left button as an absolute pointer (the same
    /// shape as a VM's USB tablet) and maps it across the whole desktop, so an
    /// axis value is a desktop coordinate.
    fn create_abs_pointer(width: u32, height: u32) -> Result<File> {
        let file = OpenOptions::new()
            .write(true)
            .open("/dev/uinput")
            .context("Failed to open /dev/uinput")?;
        let fd = file.as_raw_fd();
        unsafe {
            uinput_sys::ui_set_evbit(fd, uinput_sys::EV_KEY as u64)
                .map_err(|e| anyhow::anyhow!("ui_set_evbit(EV_KEY) failed: {}", e))?;
            uinput_sys::ui_set_evbit(fd, uinput_sys::EV_ABS as u64)
                .map_err(|e| anyhow::anyhow!("ui_set_evbit(EV_ABS) failed: {}", e))?;
            uinput_sys::ui_set_evbit(fd, uinput_sys::EV_SYN as u64)
                .map_err(|e| anyhow::anyhow!("ui_set_evbit(EV_SYN) failed: {}", e))?;
            uinput_sys::ui_set_keybit(fd, uinput_sys::BTN_LEFT as u64)
                .map_err(|e| anyhow::anyhow!("ui_set_keybit(BTN_LEFT) failed: {}", e))?;
            for (axis, max) in [
                (uinput_sys::ABS_X, width.saturating_sub(1)),
                (uinput_sys::ABS_Y, height.saturating_sub(1)),
            ] {
                uinput_sys::ui_set_absbit(fd, axis as u64)
                    .map_err(|e| anyhow::anyhow!("ui_set_absbit({}) failed: {}", axis, e))?;
                let mut abs: uinput_sys::uinput_abs_setup = std::mem::zeroed();
                abs.code = axis as u16;
                abs.absinfo.maximum = max as i32;
                uinput_sys::ui_abs_setup(fd, &abs)
                    .map_err(|e| anyhow::anyhow!("ui_abs_setup({}) failed: {}", axis, e))?;
            }
            let mut setup: uinput_sys::uinput_setup = std::mem::zeroed();
            setup.id.bustype = uinput_sys::BUS_USB as u16;
            setup.id.vendor = 0x1234;
            setup.id.product = 0x5679;
            for (slot, &b) in setup.name.iter_mut().zip(VIRTUAL_POINTER_NAME.as_bytes()) {
                *slot = b as i8;
            }
            uinput_sys::ui_dev_setup(fd, &setup)
                .map_err(|e| anyhow::anyhow!("ui_dev_setup failed: {}", e))?;
            uinput_sys::ui_dev_create(fd)
                .map_err(|e| anyhow::anyhow!("ui_dev_create failed: {}", e))?;
        }
        info!("uinput absolute pointer created: {} ({}x{})", VIRTUAL_POINTER_NAME, width, height);
        std::thread::sleep(std::time::Duration::from_millis(100));
        Ok(file)
    }

    fn create_uinput_device() -> Result<File> {
        let file = OpenOptions::new()
            .write(true)
            .open("/dev/uinput")
            .context("Failed to open /dev/uinput. Check permissions (add user to 'input' group or run as root)")?;

        let fd = file.as_raw_fd();

        unsafe {
            // Enable event types using the ioctl wrapper functions from input-linux-sys.
            uinput_sys::ui_set_evbit(fd, uinput_sys::EV_KEY as u64)
                .map_err(|e| anyhow::anyhow!("ui_set_evbit(EV_KEY) failed: {}", e))?;
            uinput_sys::ui_set_evbit(fd, uinput_sys::EV_REL as u64)
                .map_err(|e| anyhow::anyhow!("ui_set_evbit(EV_REL) failed: {}", e))?;
            uinput_sys::ui_set_evbit(fd, uinput_sys::EV_SYN as u64)
                .map_err(|e| anyhow::anyhow!("ui_set_evbit(EV_SYN) failed: {}", e))?;

            // Enable all key codes we might need (0..255).
            for code in 0..256u64 {
                uinput_sys::ui_set_keybit(fd, code)
                    .map_err(|e| anyhow::anyhow!("ui_set_keybit({}) failed: {}", code, e))?;
            }
            // Enable mouse buttons.
            for btn in [
                uinput_sys::BTN_LEFT as u64,
                uinput_sys::BTN_RIGHT as u64,
                uinput_sys::BTN_MIDDLE as u64,
                uinput_sys::BTN_SIDE as u64,
                uinput_sys::BTN_EXTRA as u64,
            ] {
                uinput_sys::ui_set_keybit(fd, btn)
                    .map_err(|e| anyhow::anyhow!("ui_set_keybit(btn {}) failed: {}", btn, e))?;
            }

            // Enable relative axes.
            for axis in [
                uinput_sys::REL_X as u64,
                uinput_sys::REL_Y as u64,
                uinput_sys::REL_WHEEL as u64,
                uinput_sys::REL_HWHEEL as u64,
                // A trackpad's smooth scrolling arrives as fractions of a notch.
                REL_WHEEL_HI_RES as u64,
                REL_HWHEEL_HI_RES as u64,
            ] {
                uinput_sys::ui_set_relbit(fd, axis)
                    .map_err(|e| anyhow::anyhow!("ui_set_relbit({}) failed: {}", axis, e))?;
            }

            // Set up the device.
            let mut setup: uinput_sys::uinput_setup = std::mem::zeroed();
            setup.id.bustype = uinput_sys::BUS_USB as u16;
            setup.id.vendor = 0x1234;
            setup.id.product = 0x5678;
            let name = VIRTUAL_DEVICE_NAME.as_bytes();
            for (slot, &b) in setup.name.iter_mut().zip(name.iter()) {
                *slot = b as i8;
            }

            uinput_sys::ui_dev_setup(fd, &setup)
                .map_err(|e| anyhow::anyhow!("ui_dev_setup failed: {}", e))?;
            uinput_sys::ui_dev_create(fd)
                .map_err(|e| anyhow::anyhow!("ui_dev_create failed: {}", e))?;
        }

        info!("uinput virtual device created: OpenKB-KVM Virtual Input");

        // Small delay for udev to set up the device.
        std::thread::sleep(std::time::Duration::from_millis(100));

        Ok(file)
    }

    fn connect_x11() -> (Option<x11rb::rust_connection::RustConnection>, usize) {
        match x11rb::connect(None) {
            Ok((conn, screen)) => {
                info!("X11 connection established (screen {})", screen);
                (Some(conn), screen)
            }
            Err(e) => {
                warn!("Failed to connect to X11: {}. Cursor warp/position/screen size will not work.", e);
                (None, 0)
            }
        }
    }

    fn write_event(&self, type_: u16, code: u16, value: i32) -> Result<()> {
        let fd = self.uinput_fd.as_ref()
            .ok_or_else(|| anyhow::anyhow!("uinput device not available"))?;
        write_input_event(fd, type_, code, value)
    }

    fn syn(&self) -> Result<()> {
        self.write_event(uinput_sys::EV_SYN as u16, uinput_sys::SYN_REPORT as u16, 0)
    }

    fn root_window(&self) -> Option<u32> {
        let conn = self.x11_conn.as_ref()?;
        let setup = conn.setup();
        Some(setup.roots[self.x11_screen].root)
    }

    /// Whether `warp_cursor` really moves the pointer: through the absolute
    /// device on Wayland, or X11 WarpPointer on an X11 session. (On Wayland
    /// without the absolute device, X11 warps reach only Xwayland and do nothing.)
    pub fn places_absolutely(&self) -> bool {
        self.abs_fd.is_some() || (self.x11_conn.is_some() && !self.wayland)
    }
}

fn write_input_event(fd: &File, type_: u16, code: u16, value: i32) -> Result<()> {
    let ev = input_linux::sys::input_event {
        time: libc::timeval { tv_sec: 0, tv_usec: 0 },
        type_,
        code,
        value,
    };
    let bytes = unsafe {
        std::slice::from_raw_parts(
            &ev as *const _ as *const u8,
            std::mem::size_of::<input_linux::sys::input_event>(),
        )
    };
    // Write via raw fd — File::write_all needs &mut but inject takes &self.
    // POSIX write() on a fd is safe to call concurrently.
    let written = unsafe {
        libc::write(fd.as_raw_fd(), bytes.as_ptr() as *const _, bytes.len())
    };
    if written < 0 {
        return Err(anyhow::anyhow!("write to uinput failed: {}", std::io::Error::last_os_error()));
    }
    Ok(())
}

impl InputInjector for LinuxInjector {
    fn inject(&self, event: &InputEvent) -> Result<()> {
        match event {
            InputEvent::MediaKey { key, down } => {
                // The virtual keyboard registers codes 0..256, media keys included.
                self.write_event(uinput_sys::EV_KEY as u16, key.evdev(), if *down { 1 } else { 0 })?;
                self.syn()?;
            }
            InputEvent::KeyDown { keycode, .. } => {
                // A Mac keypad digit is a digit; with NumLock off Linux would read
                // the keypad key as navigation, so type the top-row key instead.
                let code = match keymap::keypad_digit_as_top_row(*keycode) {
                    Some(top) if !numlock_on() => Some(top),
                    _ => keymap::macos_to_evdev(*keycode),
                };
                if keymap::keypad_digit_as_top_row(*keycode).is_some() {
                    if let Some(c) = code {
                        self.keypad_held.lock().unwrap().insert(*keycode, c);
                    }
                }
                if let Some(evdev_code) = code {
                    self.write_event(uinput_sys::EV_KEY as u16, evdev_code, 1)?;
                    self.syn()?;
                } else {
                    debug!(target: "openkb_keys", "Unmapped macOS keycode for injection: {}", keycode);
                }
            }
            InputEvent::KeyUp { keycode, .. } => {
                let held = self.keypad_held.lock().unwrap().remove(keycode);
                if let Some(evdev_code) = held.or_else(|| keymap::macos_to_evdev(*keycode)) {
                    self.write_event(uinput_sys::EV_KEY as u16, evdev_code, 0)?;
                    self.syn()?;
                } else {
                    debug!(target: "openkb_keys", "Unmapped macOS keycode for injection: {}", keycode);
                }
            }
            InputEvent::MouseMove { dx, dy } => {
                if *dx != 0 {
                    self.write_event(uinput_sys::EV_REL as u16, uinput_sys::REL_X as u16, *dx)?;
                }
                if *dy != 0 {
                    self.write_event(uinput_sys::EV_REL as u16, uinput_sys::REL_Y as u16, *dy)?;
                }
                self.syn()?;
            }
            InputEvent::MouseMoveAbsolute { x, y } => {
                self.warp_cursor(*x, *y)?;
            }
            InputEvent::MouseButtonDown { button } => {
                let code = mouse_button_to_evdev(*button);
                self.write_event(uinput_sys::EV_KEY as u16, code, 1)?;
                self.syn()?;
            }
            InputEvent::MouseButtonUp { button } => {
                let code = mouse_button_to_evdev(*button);
                self.write_event(uinput_sys::EV_KEY as u16, code, 0)?;
                self.syn()?;
            }
            InputEvent::ScrollWheel { dx, dy } | InputEvent::ScrollSmooth { dx, dy } => {
                // The device advertises high-resolution wheels, so libinput reads
                // those; the legacy notch axes go out alongside whenever a whole
                // notch has built up, as the kernel's own drivers do (ADR 0026).
                let smooth = matches!(event, InputEvent::ScrollSmooth { .. });
                let ((vy, ny), (vx, nx)) = {
                    let mut axes = self.scroll.lock().map_err(|_| anyhow::anyhow!("scroll state poisoned"))?;
                    let (v, h) = &mut *axes;
                    if smooth { (v.smooth(*dy), h.smooth(*dx)) } else { (v.wheel(*dy), h.wheel(*dx)) }
                };
                let rel = uinput_sys::EV_REL as u16;
                for (code, value) in [
                    (REL_WHEEL_HI_RES, vy),
                    (uinput_sys::REL_WHEEL as u16, ny),
                    (REL_HWHEEL_HI_RES, vx),
                    (uinput_sys::REL_HWHEEL as u16, nx),
                ] {
                    if value != 0 {
                        self.write_event(rel, code, value)?;
                    }
                }
                self.syn()?;
            }
            InputEvent::ModifierChange { modifiers: _ } => {
                // Linux handles modifiers implicitly with key events, no separate action needed
                // This ensures we don't error on ModifierChange events from macOS peers
            }
        }
        Ok(())
    }

    fn warp_cursor(&self, x: i32, y: i32) -> Result<()> {
        if let Some(fd) = self.abs_fd.as_ref() {
            write_input_event(fd, uinput_sys::EV_ABS as u16, uinput_sys::ABS_X as u16, x.max(0))?;
            write_input_event(fd, uinput_sys::EV_ABS as u16, uinput_sys::ABS_Y as u16, y.max(0))?;
            return write_input_event(fd, uinput_sys::EV_SYN as u16, uinput_sys::SYN_REPORT as u16, 0);
        }
        use x11rb::protocol::xproto::ConnectionExt;
        let conn = self.x11_conn.as_ref()
            .ok_or_else(|| anyhow::anyhow!("No X11 connection"))?;
        let root = self.root_window()
            .ok_or_else(|| anyhow::anyhow!("No root window"))?;
        conn.warp_pointer(0u32, root, 0, 0, 0, 0, x as i16, y as i16)?
            .check()?;
        Ok(())
    }

    fn cursor_position(&self) -> Result<(i32, i32)> {
        use x11rb::protocol::xproto::ConnectionExt;
        let conn = self.x11_conn.as_ref()
            .ok_or_else(|| anyhow::anyhow!("No X11 connection"))?;
        let root = self.root_window()
            .ok_or_else(|| anyhow::anyhow!("No root window"))?;
        let reply = conn.query_pointer(root)?.reply()?;
        Ok((reply.root_x as i32, reply.root_y as i32))
    }

    fn screen_size(&self) -> Result<(u32, u32)> {
        let conn = self.x11_conn.as_ref()
            .ok_or_else(|| anyhow::anyhow!("No X11 connection"))?;
        let setup = conn.setup();
        let screen = &setup.roots[self.x11_screen];
        Ok((screen.width_in_pixels as u32, screen.height_in_pixels as u32))
    }
}

fn mouse_button_to_evdev(button: MouseButton) -> u16 {
    match button {
        MouseButton::Left => uinput_sys::BTN_LEFT as u16,
        MouseButton::Right => uinput_sys::BTN_RIGHT as u16,
        MouseButton::Middle => uinput_sys::BTN_MIDDLE as u16,
        MouseButton::Back => uinput_sys::BTN_SIDE as u16,
        MouseButton::Forward => uinput_sys::BTN_EXTRA as u16,
    }
}
