//! One GPU test at a time, across the whole crate (tests only).
//!
//! The job-runner, headless and shader-pack tests each make a device and build the path
//! tracer or a shader pack. On macOS CI's paravirtual GPU, several of them at once made the
//! Metal compiler fail the path tracer pipeline ("Compilation failed") and lost devices, so
//! each such test holds a turn while it runs. Tests without a GPU still run in parallel.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Waits for this test's turn on the GPU; the turn ends when the guard drops. A test that
/// failed while holding it doesn't block the others.
pub(crate) fn take() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}
