//! Controlled improvement and independent evaluation.
pub const DEFAULT_WORKER_CONCURRENCY: usize = 1;

pub mod broker;
pub mod capacity;
pub mod closed_loop;
pub mod compiler;
pub mod curriculum;
pub mod curriculum_profiles;
pub mod data_directory_lock;
pub mod dependency_integrity;
pub mod development;
pub mod dispatch;
pub mod evaluator;
pub mod evidence;
pub mod executor;
pub mod exploration;
pub mod formal_authority;
pub mod groups;
pub mod hosts;
pub mod import;
pub mod lifecycle;
pub mod meta;
pub mod meta_experiment;
pub mod model;
pub mod monitoring;
pub mod optimization;
pub mod packages;
pub mod practice;
pub mod release_store;
pub mod releases;
pub mod replay;
pub mod replay_experiment;
pub mod review;
mod revocation_gate;
pub mod seeds;
pub mod service;
pub mod startup_gate;
pub mod streaming_evaluator;
pub mod trace_export;
pub mod zip_reader;

#[cfg(test)]
extern crate self as evo_engine;
#[cfg(test)]
#[path = "../tests/support/v101_timing.rs"]
mod v101_timing;
