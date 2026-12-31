//! The few functions of libmpv this app needs.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;

#[repr(C)]
struct RawEvent {
    id: c_int,
    error: c_int,
    userdata: u64,
    data: *const c_void,
}

#[repr(C)]
struct RawProperty {
    name: *const c_char,
    format: c_int,
    data: *const c_void,
}

#[repr(C)]
struct RawEndFile {
    reason: c_int,
    error: c_int,
}

unsafe extern "C" {
    fn setlocale(category: c_int, locale: *const c_char) -> *const c_char;
    fn mpv_create() -> *mut c_void;
    fn mpv_initialize(ctx: *mut c_void) -> c_int;
    fn mpv_terminate_destroy(ctx: *mut c_void);
    fn mpv_error_string(error: c_int) -> *const c_char;
    fn mpv_set_option_string(ctx: *mut c_void, name: *const c_char, value: *const c_char) -> c_int;
    fn mpv_set_property_string(ctx: *mut c_void, name: *const c_char, value: *const c_char) -> c_int;
    fn mpv_command(ctx: *mut c_void, args: *const *const c_char) -> c_int;
    fn mpv_get_property(ctx: *mut c_void, name: *const c_char, format: c_int, data: *mut c_void) -> c_int;
    fn mpv_observe_property(ctx: *mut c_void, userdata: u64, name: *const c_char, format: c_int) -> c_int;
    fn mpv_wait_event(ctx: *mut c_void, timeout: f64) -> *const RawEvent;
    fn mpv_set_wakeup_callback(ctx: *mut c_void, callback: extern "C" fn(*mut c_void), data: *mut c_void);
}

const LC_NUMERIC: c_int = 1;
const FORMAT_FLAG: c_int = 3;
const FORMAT_DOUBLE: c_int = 5;
const EVENT_NONE: c_int = 0;
const EVENT_END_FILE: c_int = 7;
const EVENT_RESTART: c_int = 21;
const EVENT_PROPERTY: c_int = 22;
const REASON_ERROR: c_int = 4;

#[derive(Debug, PartialEq)]
pub enum Event {
    /// A property passed to `observe` changed. None if it has no value now.
    Changed(u64, Option<f64>),
    /// Sound starts, after loading or seeking.
    Restarted,
    /// A file could not be played.
    Failed(String),
}

pub struct Mpv {
    ctx: *mut c_void,
    wake: Option<*mut Box<dyn Fn() + Send + Sync>>,
}

fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}

fn check(code: c_int) -> Result<(), String> {
    if code >= 0 {
        return Ok(());
    }
    Err(unsafe { CStr::from_ptr(mpv_error_string(code)) }.to_string_lossy().into())
}

impl Mpv {
    pub fn new(options: &[(&str, &str)]) -> Result<Self, String> {
        // GTK switches to the user's language, but mpv only starts if numbers are written 1.5 and not 1,5.
        unsafe { setlocale(LC_NUMERIC, c"C".as_ptr()) };
        let ctx = unsafe { mpv_create() };
        if ctx.is_null() {
            return Err("the audio engine doesn't start".into());
        }
        let mpv = Mpv { ctx, wake: None };
        for (name, value) in options {
            check(unsafe { mpv_set_option_string(ctx, c(name).as_ptr(), c(value).as_ptr()) })
                .map_err(|e| format!("{name}: {e}"))?;
        }
        check(unsafe { mpv_initialize(ctx) })?;
        Ok(mpv)
    }

    /// `wake` is called on another thread whenever `event` has something new.
    pub fn on_event(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        extern "C" fn call(data: *mut c_void) {
            unsafe { (*(data as *const Box<dyn Fn() + Send + Sync>))() }
        }
        assert!(self.wake.is_none());
        let wake: *mut Box<dyn Fn() + Send + Sync> = Box::into_raw(Box::new(Box::new(wake)));
        self.wake = Some(wake);
        unsafe { mpv_set_wakeup_callback(self.ctx, call, wake as *mut c_void) };
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let args: Vec<CString> = args.iter().map(|a| c(a)).collect();
        let mut raw: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
        raw.push(ptr::null());
        check(unsafe { mpv_command(self.ctx, raw.as_ptr()) })
    }

    pub fn set(&self, name: &str, value: &str) {
        // Only fails for names and values mpv doesn't know, which are all written in this app.
        let result = check(unsafe { mpv_set_property_string(self.ctx, c(name).as_ptr(), c(value).as_ptr()) });
        debug_assert!(result.is_ok(), "{name}={value}: {result:?}");
    }

    /// Whether it ran out of things to play.
    pub fn idle(&self) -> bool {
        let mut flag: c_int = 0;
        let code = unsafe { mpv_get_property(self.ctx, c("idle-active").as_ptr(), FORMAT_FLAG, (&raw mut flag).cast()) };
        code >= 0 && flag == 1
    }

    pub fn observe(&self, id: u64, name: &str) {
        unsafe { mpv_observe_property(self.ctx, id, c(name).as_ptr(), FORMAT_DOUBLE) };
    }

    pub fn event(&self) -> Option<Event> {
        loop {
            // The event stays valid until the next call.
            let e = unsafe { &*mpv_wait_event(self.ctx, 0.0) };
            match e.id {
                EVENT_NONE => return None,
                EVENT_RESTART => return Some(Event::Restarted),
                EVENT_PROPERTY => {
                    let p = unsafe { &*(e.data as *const RawProperty) };
                    let value = (p.format == FORMAT_DOUBLE).then(|| unsafe { *(p.data as *const f64) });
                    return Some(Event::Changed(e.userdata, value));
                }
                EVENT_END_FILE => {
                    let end = unsafe { &*(e.data as *const RawEndFile) };
                    if end.reason == REASON_ERROR {
                        return Some(Event::Failed(check(end.error).unwrap_err()));
                    }
                }
                _ => {}
            }
        }
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe {
            mpv_terminate_destroy(self.ctx); // no callbacks after this
            if let Some(wake) = self.wake {
                drop(Box::from_raw(wake));
            }
        }
    }
}
