//! How much memory a parse has asked for so far.
//!
//! Tree-sitter calls the allocator it is given, and ends the process when
//! that fails. Counting what this thread has asked for, given back or not,
//! lets the parse be stopped long before; and because the count depends on
//! the text alone, the same text is always stopped, or never.

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::Once;

// The C runtime every program here is linked with already.
unsafe extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn calloc(count: usize, size: usize) -> *mut c_void;
    fn realloc(at: *mut c_void, size: usize) -> *mut c_void;
    fn free(at: *mut c_void);
}

thread_local! {
    static ASKED: Cell<usize> = const { Cell::new(0) };
}

fn count(bytes: usize) {
    // A thread being torn down no longer counts, and needs not to.
    let _ = ASKED.try_with(|asked| asked.set(asked.get().saturating_add(bytes)));
}

/// Bytes asked for on this thread by tree-sitter since it started.
pub(crate) fn bytes() -> usize {
    ASKED.with(Cell::get)
}

/// What tree-sitter's own allocator does when memory runs out: its code
/// does not expect a null pointer.
fn given(at: *mut c_void, size: usize) -> *mut c_void {
    if at.is_null() && size > 0 {
        eprintln!("out of memory while reading source code");
        std::process::abort();
    }
    at
}

unsafe extern "C" fn counted_malloc(size: usize) -> *mut c_void {
    count(size);
    // SAFETY: `malloc` takes any size.
    given(unsafe { malloc(size) }, size)
}

unsafe extern "C" fn counted_calloc(items: usize, size: usize) -> *mut c_void {
    let bytes = items.saturating_mul(size);
    count(bytes);
    // SAFETY: `calloc` takes any count and size and checks their product.
    given(unsafe { calloc(items, size) }, bytes)
}

unsafe extern "C" fn counted_realloc(at: *mut c_void, size: usize) -> *mut c_void {
    count(size);
    // SAFETY: tree-sitter passes null or what it got from these functions.
    given(unsafe { realloc(at, size) }, size)
}

unsafe extern "C" fn counted_free(at: *mut c_void) {
    // SAFETY: tree-sitter passes null or what it got from these functions.
    unsafe { free(at) }
}

/// Has tree-sitter use the counting allocator. Called before every parse;
/// only the first call does anything, and nothing here uses tree-sitter
/// without it.
pub(crate) fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: nothing was allocated by tree-sitter yet, and the four
        // functions keep the contract of the C ones they call.
        unsafe {
            tree_sitter::set_allocator(Some(tree_sitter::Allocator {
                malloc: counted_malloc,
                calloc: counted_calloc,
                realloc: counted_realloc,
                free: counted_free,
            }));
        }
    });
}
