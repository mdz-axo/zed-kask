//! Minimal audited FFI boundary for interruptible FFmpeg input.
//!
//! `ffmpeg-next` exposes `input_with_interrupt` (interrupt callback, no
//! dictionary) and `input_with_dictionary` (dictionary, no interrupt
//! callback), but the decoder needs both: the network-safety options and a
//! cancel flag that aborts a blocking open/read. This module is the only
//! `unsafe` in the crate; the rest stays under `#![deny(unsafe_code)]`.

use ffmpeg_next as ffmpeg;
use std::ffi::CString;
use std::ops::{Deref, DerefMut};
use std::os::raw::{c_int, c_void};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// An FFmpeg input whose blocking open/read operations abort when the
/// shared cancel flag is set. Dropping it closes the input before releasing
/// the callback state, so the interrupt callback never sees a freed flag.
pub(crate) struct CancelableInput {
    input: Option<ffmpeg::format::context::Input>,
    callback_state: *mut Arc<AtomicBool>,
}

impl CancelableInput {
    pub(crate) fn open(
        path: &Path,
        options: ffmpeg::Dictionary,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, ffmpeg::Error> {
        // SAFETY: the FFmpeg calls below follow the same sequence as
        // `ffmpeg-next`'s own `input_with_interrupt`/`input_with_dictionary`;
        // the only addition is the interrupt callback, whose opaque pointer
        // is an `Arc<AtomicBool>` kept alive by `callback_state` until after
        // the input is closed in `Drop`.
        unsafe {
            let mut context = ffmpeg::sys::avformat_alloc_context();
            if context.is_null() {
                return Err(ffmpeg::Error::Unknown);
            }
            let callback_state = Arc::into_raw(Arc::new(cancel)) as *mut Arc<AtomicBool>;
            (*context).interrupt_callback = ffmpeg::sys::AVIOInterruptCB {
                callback: Some(interrupt_callback),
                opaque: callback_state as *mut c_void,
            };
            let path = CString::new(path.as_os_str().as_encoded_bytes())
                .map_err(|_| ffmpeg::Error::Unknown)?;
            let mut options = options.disown();
            let opened = ffmpeg::sys::avformat_open_input(
                &mut context,
                path.as_ptr(),
                std::ptr::null(),
                &mut options,
            );
            ffmpeg::sys::av_dict_free(&mut options);
            if opened < 0 {
                // `avformat_open_input` frees the context on failure.
                drop(Arc::from_raw(callback_state));
                return Err(ffmpeg::Error::from(opened));
            }
            let info = ffmpeg::sys::avformat_find_stream_info(context, std::ptr::null_mut());
            if info < 0 {
                ffmpeg::sys::avformat_close_input(&mut context);
                drop(Arc::from_raw(callback_state));
                return Err(ffmpeg::Error::from(info));
            }
            Ok(Self {
                input: Some(ffmpeg::format::context::Input::wrap(context)),
                callback_state,
            })
        }
    }
}

impl Deref for CancelableInput {
    type Target = ffmpeg::format::context::Input;

    fn deref(&self) -> &Self::Target {
        self.input.as_ref().expect("input present until drop")
    }
}

impl DerefMut for CancelableInput {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.input.as_mut().expect("input present until drop")
    }
}

impl Drop for CancelableInput {
    fn drop(&mut self) {
        // Close the input first: FFmpeg may invoke the interrupt callback
        // while closing, and the flag must still be alive for it.
        self.input.take();
        // SAFETY: `callback_state` was created by `Arc::into_raw` in `open`
        // and is reclaimed exactly once here.
        unsafe { drop(Arc::from_raw(self.callback_state)) };
    }
}

extern "C" fn interrupt_callback(opaque: *mut c_void) -> c_int {
    if opaque.is_null() {
        return 0;
    }
    // SAFETY: `opaque` is the `Arc<AtomicBool>` raw pointer stored in
    // `CancelableInput::open`; it outlives the FFmpeg context.
    let cancel = unsafe { &*(opaque as *const Arc<AtomicBool>) };
    c_int::from(cancel.load(Ordering::Relaxed))
}
