#![recursion_limit = "512"]
//! Agent binary entry point. All implementation lives in subsystem modules.
mod agent;
mod control;
mod network;
mod policy;
mod storage;
mod telemetry;

// Internal aliases preserve established module paths used by the subsystems.
use agent::{Event, Queued};
#[cfg(test)]
use agent::{Controller, User};
use control::{http, managed};
use network::{backend::{bpf, native, rtnl}, diag, tc};
use policy::{config, shaping as adaptive};
use storage::state;
use telemetry::metrics;

fn main() {
    if let Err(e) = agent::run() {
        eprintln!("ERROR {e:#}");
        std::process::exit(1);
    }
}
