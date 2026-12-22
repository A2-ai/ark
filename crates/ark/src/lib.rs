//
// lib.rs
//
// Copyright (C) 2023-2026 Posit Software, PBC. All rights reserved.
//
//

extern crate self as ark;

pub use ark_macros::register;

pub mod analysis;
pub mod ark_comm;
pub mod browser;
pub mod comm_handler;
pub mod connections;
pub mod console;
pub mod control;
pub mod coordinates;
pub mod dap;
pub mod data_explorer;
pub mod debug;

pub mod fixtures;
pub mod global_options;
pub mod help;
pub mod help_proxy;
pub mod json;
pub mod logger;
pub mod logger_hprof;
pub mod lsp;
pub mod methods;
pub mod modules;
pub mod modules_utils;
pub mod object_explorer;
pub mod panic;
#[cfg(feature = "testing")]
pub mod pause_points;
pub mod plots;
pub mod r_task;
pub mod repos;
pub mod request;
pub mod reticulate;
pub mod shell;
pub mod signals;
pub mod srcref;
pub mod start;
pub mod startup;
pub mod strings;
pub mod sys;
pub mod thread;
pub mod timeout;
pub mod traps;
pub mod treesitter;
pub mod ui;
pub mod url;
pub mod variables;
pub mod version;
pub mod view;
pub mod viewer;

pub(crate) use r_task::r_task;

pub const BUILD_VERSION: &str = env!("BUILD_VERSION");
pub const BUILD_GIT_HASH: &str = env!("BUILD_GIT_HASH");

/// Behaviours of this build that a frontend may want to rely on, one name per
/// behaviour. Listed in `supported_features` of `kernel_info_reply` and printed,
/// one per line, by `ark --supported-features`. See `doc/configuration.md`.
///
/// - `stdin_reply_matching`: StdIn takes an `input_reply` (or a reply to a UI
///   frontend request) only when its parent header names the request now
///   waiting. Stale and duplicate replies are dropped.
/// - `ui_event_parents`: events Ark sends on the UI comm while it runs an
///   `execute_request` carry that request's header as their parent header.
///   Events sent outside any execution have no parent.
/// - `content_free_logs`: log lines about Jupyter messages carry types, ids and
///   sizes, never message content or the signing key (unless
///   `ARK_UNSAFE_LOG_CONTENT` is set).
/// - `early_interrupt_cancel`: an interrupt cancels the execution's input
///   request even when it arrives before that request is sent. No input request
///   is sent, or waited on, for an execution that has ended.
pub const SUPPORTED_FEATURES: &[&str] = &[
    "stdin_reply_matching",
    "ui_event_parents",
    "content_free_logs",
    "early_interrupt_cancel",
];
