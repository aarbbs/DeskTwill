//! DeskTwill text API v1. This crate is built and distributed independently.
use std::collections::BTreeSet;

const CAPACITY: usize = 16 * 1024;
static mut TEXT: [u8; CAPACITY] = [0; CAPACITY];

#[unsafe(no_mangle)]
pub extern "C" fn buffer() -> *mut u8 {
    (&raw mut TEXT).cast()
}

#[unsafe(no_mangle)]
pub extern "C" fn transform(len: usize) -> i32 {
    if len > CAPACITY {
        return -1;
    }
    // The host owns a fresh, single-threaded instance for each call.
    let bytes = unsafe { &mut *(&raw mut TEXT) };
    let Ok(text) = std::str::from_utf8(&bytes[..len]) else {
        return -1;
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut seen = BTreeSet::new();
    let mut output = String::with_capacity(len);
    for line in text.lines() {
        if seen.insert(line) {
            if seen.len() > 1 {
                output.push('\n');
            }
            output.push_str(line);
        }
    }
    if text.ends_with('\n') {
        output.push('\n');
    }
    bytes[..output.len()].copy_from_slice(output.as_bytes());
    output.len() as i32
}
