//! One GPU test at a time, across the whole crate (tests only).
//!
//! The job-runner, headless and shader-pack tests each make a device and build the path
//! tracer or a shader pack. Taking turns keeps the load on macOS CI's paravirtual GPU down,
//! where the Metal compiler once failed the path tracer pipeline ("Compilation failed") and
//! lost the device. The cause was the pipeline's compile time (see
//! `aktis_pt`'s `heavy_functions_are_inlined_few_times`), but one device at a time keeps
//! failures apart. Tests without a GPU still run in parallel.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Waits for this test's turn on the GPU; the turn ends when the guard drops. A test that
/// failed while holding it doesn't block the others.
pub(crate) fn take() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}
