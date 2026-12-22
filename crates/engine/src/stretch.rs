//! Tempo change without pitch change ("key lock"), via Signalsmith Stretch.

use std::ffi::c_void;

extern "C" {
    fn bp_stretch_new(rate: f32) -> *mut c_void;
    fn bp_stretch_free(e: *mut c_void);
    fn bp_stretch_in_latency(e: *mut c_void) -> i32;
    fn bp_stretch_out_latency(e: *mut c_void) -> i32;
    fn bp_stretch_history(e: *mut c_void) -> i32;
    fn bp_stretch_reset(e: *mut c_void);
    fn bp_stretch_seek(e: *mut c_void, input: *mut f32, n: i32, rate: f64);
    fn bp_stretch_process(e: *mut c_void, i: *mut f32, n_in: i32, o: *mut f32, n_out: i32);
}

pub struct Stretch(*mut c_void);

// The C++ object has no thread affinity and is only ever reached through `&mut`.
unsafe impl Send for Stretch {}

impl Stretch {
    pub fn new(rate: u32) -> Self {
        let p = unsafe { bp_stretch_new(rate as f32) };
        assert!(!p.is_null(), "out of memory creating the time-stretcher");
        Self(p)
    }
    pub fn in_latency(&self) -> usize {
        unsafe { bp_stretch_in_latency(self.0) as usize }
    }
    pub fn out_latency(&self) -> usize {
        unsafe { bp_stretch_out_latency(self.0) as usize }
    }
    /// How many frames of earlier input `seek` can use.
    pub fn history(&self) -> usize {
        unsafe { bp_stretch_history(self.0) as usize }
    }
    pub fn seek(&mut self, input: &mut [[f32; 2]], rate: f64) {
        unsafe {
            bp_stretch_reset(self.0);
            bp_stretch_seek(self.0, input.as_mut_ptr().cast(), input.len() as i32, rate);
        }
    }
    pub fn process(&mut self, input: &mut [[f32; 2]], out: &mut [[f32; 2]]) {
        unsafe {
            bp_stretch_process(
                self.0,
                input.as_mut_ptr().cast(),
                input.len() as i32,
                out.as_mut_ptr().cast(),
                out.len() as i32,
            );
        }
    }
}

impl Drop for Stretch {
    fn drop(&mut self) {
        unsafe { bp_stretch_free(self.0) }
    }
}
