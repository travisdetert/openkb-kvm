//! Trigger the shake-to-locate flash once, without shaking a mouse.
//!
//! The gesture itself is unit-tested (`input::shake`), but whether the flash
//! *looks* right is a per-OS judgement that only a human can make — and on
//! Linux it depends on whether a compositor is running. This gives you one
//! command to see it:
//!
//! ```bash
//! cargo run --manifest-path daemon/Cargo.toml --example locate_flash
//! ```
//!
//! Expected: two white pulses across every display, roughly a third of a second
//! in total, with the screen fully readable again afterwards. Clicking through
//! it must keep working — try clicking something while it flashes.

fn main() {
    println!("Flashing in 2s — look at your screen(s).");
    std::thread::sleep(std::time::Duration::from_secs(2));

    #[cfg(target_os = "macos")]
    {
        openkb_kvm_daemon::input::visual::locate_flash();
        openkb_kvm_daemon::input::visual::enlarge_cursor_briefly();
    }
    #[cfg(target_os = "linux")]
    openkb_kvm_daemon::input::visual_linux::locate_flash();
    #[cfg(target_os = "windows")]
    openkb_kvm_daemon::input::visual_windows::locate_flash();

    // The flash runs on its own thread; hold the process open long enough for
    // it to finish (including the macOS cursor-scale animation).
    std::thread::sleep(std::time::Duration::from_millis(1500));
    println!("Done.");
}
