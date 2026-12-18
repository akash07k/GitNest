//! Test exposure for the `GitNest` application core; this is not a general-purpose library.
#![cfg_attr(
    test,
    expect(
        clippy::panic_in_result_fn,
        reason = "application tests use assertions inside anyhow::Result to combine assertions and I/O"
    )
)]

pub mod config;
pub mod discovery;
pub mod git;
pub mod history;
pub mod logging;
pub mod repository_list;
pub mod runtime;
pub mod updates;
