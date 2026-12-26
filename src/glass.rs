//! HyperGlass on the window, driven the way rustyfiles and its add-ons drive it: the engine
//! (`rf-glass`) is attached to the window's HWND; while it starts the window keeps its material,
//! and once it reports `Running` the window turns transparent and the glass shows through the
//! palette's washes.

use std::sync::atomic::{AtomicIsize, Ordering};

static ATTACHED: AtomicIsize = AtomicIsize::new(0);

#[derive(Debug, PartialEq, Eq)]
pub enum Poll {
    /// Not attached, or attached under another generation: stop looking.
    Stop,
    /// Still starting: look again soon.
    Starting,
    /// Running; `first` the first time it was seen running (turn the window transparent now).
    Running { first: bool },
    /// The engine gave up; the glass has been detached.
    Failed,
}

#[derive(Default)]
pub struct Glass {
    hwnd: isize,
    generation: u32,
    shown: bool,
    failure: Option<String>,
}

impl Glass {
    pub fn shown(&self) -> bool {
        self.shown
    }

    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// The engine's state as one word, for the ui log.
    pub fn state_name(&self) -> &'static str {
        if self.hwnd == 0 {
            return "off";
        }
        match rf_glass::state(self.hwnd) {
            rf_glass::GlassState::Off => "off",
            rf_glass::GlassState::Starting => "starting",
            rf_glass::GlassState::Running => "running",
            rf_glass::GlassState::Failed(_) => "failed",
        }
    }

    /// rustyfiles' HyperGlass look (frost, tint, refraction, saturation) for every glass of this process.
    pub fn set_look(hg: [u8; 5]) {
        rf_glass::set_look(rf_glass::LookParams {
            frost: f32::from(hg[0]),
            tint: f32::from(hg[1]),
            refraction: f32::from(hg[2]),
            saturation: f32::from(hg[3]),
        });
        rf_glass::set_freeze_when_behind(false);
        rf_glass::set_flat_maximized(true);
    }

    /// Gives the window glass. False when it cannot start (the reason is in `failure()`).
    pub fn start(&mut self, hwnd: isize, dark: bool) -> bool {
        self.stop();
        self.generation = self.generation.wrapping_add(1);
        if hwnd == 0 {
            self.failure = Some("the window has no handle".into());
            return false;
        }
        if !rf_glass::attach(hwnd, dark) {
            self.failure = Some(match rf_glass::state(hwnd) {
                rf_glass::GlassState::Failed(why) => why,
                _ => "the glass engine did not start".into(),
            });
            rf_glass::detach(hwnd);
            return false;
        }
        rf_glass::set_freezable(hwnd, true);
        ATTACHED.store(hwnd, Ordering::Release);
        self.hwnd = hwnd;
        true
    }

    /// One look at the engine (the caller asks every 50 ms while starting, then every 500 ms).
    pub fn poll(&mut self, generation: u32) -> Poll {
        if generation != self.generation || self.hwnd == 0 {
            return Poll::Stop;
        }
        match rf_glass::state(self.hwnd) {
            rf_glass::GlassState::Failed(why) => {
                self.stop();
                self.failure = Some(why);
                Poll::Failed
            }
            rf_glass::GlassState::Off => Poll::Stop,
            rf_glass::GlassState::Starting => Poll::Starting,
            rf_glass::GlassState::Running => {
                let first = !self.shown;
                self.shown = true;
                Poll::Running { first }
            }
        }
    }

    /// Takes the glass off. Safe to call without glass.
    pub fn stop(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if self.hwnd != 0 {
            rf_glass::detach(self.hwnd);
            ATTACHED.store(0, Ordering::Release);
        }
        self.hwnd = 0;
        self.shown = false;
    }
}

/// The HWND of a GPUI window, for the glass calls.
pub fn window_hwnd(window: &gpui_kit::Window) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as isize,
        _ => 0,
    }
}

/// Detaches whatever glass this process attached (the window is going away).
pub fn detach_attached() {
    let h = ATTACHED.swap(0, Ordering::AcqRel);
    if h != 0 {
        rf_glass::detach(h);
    }
}
