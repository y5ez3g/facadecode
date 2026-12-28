//! Runs blocking work on the current thread.

/// Runs blocking work, such as a store write, on this thread; on a worker of the multi-thread
/// runtime, the worker's other tasks move to another thread first.
pub fn blocking_in_place<T>(work: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(work)
        }
        _ => work(),
    }
}
