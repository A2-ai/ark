/*
 * comm_channel.rs
 *
 * Copyright (C) 2022-2026 Posit Software, PBC. All rights reserved.
 *
 */

use serde_json::Value;
use strum_macros::EnumString;

use super::ui_comm::UiFrontendRequest;
use crate::log_content::json_rpc_method;
use crate::log_content::Content;
use crate::wire::header::JupyterHeader;
use crate::wire::jupyter_message::MessageType;

#[derive(EnumString, PartialEq)]
#[strum(serialize_all = "camelCase")]
pub enum Comm {
    /// A variables pane.
    Variables,

    /// A wrapper for a Language Server Protocol server.
    Lsp,

    /// A wrapper for a Debug Adapter Protocol server.
    Dap,

    /// A dynamic (resizable) plot.
    Plot,

    /// A data viewer.
    DataViewer,

    /// The Positron help pane.
    Help,

    /// The Positron frontend.
    Ui,

    /// Some other comm with a custom name.
    Other(String),
}

/// Messages exchanged on a comm channel.
///
/// The `Open` and `Close` variants are lifecycle signals rather than wire
/// content. They exist because the legacy comm path routes everything through
/// a single `incoming_tx`/`outgoing_tx` channel pair. Once all comms are
/// migrated to the blocking `CommHandler` path, these variants can be removed
/// and `CommMsg` can be reduced to just `Rpc` and `Data`. `Open` is a
/// special case: backend-initiated comms currently send it through
/// `outgoing_tx` to trigger the `comm_open` IOPub message. Removing it
/// would require a dedicated channel or method for that notification.
#[derive(Clone, Debug)]
pub enum CommMsg {
    /// A message indicating that the comm channel is being opened.
    /// Used for backend-initiated comms to notify the frontend.
    Open {
        /// The target name (comm type identifier)
        target_name: String,
        /// Initial data to send with the open message
        data: Value,
    },

    /// A message that is part of a Remote Procedure Call (RPC).
    Rpc {
        /// Unique ID of the RPC invocation (the Jupyter message ID)
        id: String,
        /// Parent header from the original request, echoed back in replies
        /// for proper message parenting
        parent_header: JupyterHeader,
        /// The data associated with the RPC (request or response)
        data: Value,
    },

    /// A message representing any other data sent on the comm channel; usually
    /// used for events.
    Data(Value),

    /// Like `Data`, but emitted by the backend on behalf of a known request.
    /// The `comm_msg` sent on IOPub names `parent_header` as its parent, as
    /// output produced while handling a request does. Outgoing only.
    DataWithParent {
        parent_header: JupyterHeader,
        data: Value,
    },

    /// A message indicating that the comm channel should be closed.
    Close,
}

impl CommMsg {
    /// Describes this message for a log line: its kind, RPC id, JSON-RPC
    /// `method` and payload size, never its payload (see
    /// [`crate::log_content`]).
    pub fn describe(&self) -> String {
        match self {
            CommMsg::Open { target_name, data } => {
                format!("open `{target_name}`, data {}", Content(data))
            },
            CommMsg::Rpc { id, data, .. } => {
                format!("rpc {id}{}, data {}", method_of(data), Content(data))
            },
            CommMsg::Data(data) => format!("data{}, data {}", method_of(data), Content(data)),
            CommMsg::DataWithParent {
                parent_header,
                data,
            } => format!(
                "data{} (parent {}), data {}",
                method_of(data),
                parent_header.msg_id,
                Content(data)
            ),
            CommMsg::Close => String::from("close"),
        }
    }
}

/// The JSON-RPC `method` of a comm payload, for a log line, e.g. `` `show_url` ``.
fn method_of(data: &Value) -> String {
    match json_rpc_method(data) {
        Some(method) => format!(" `{method}`"),
        None => String::new(),
    }
}

impl MessageType for UiFrontendRequest {
    fn message_type() -> String {
        String::from("rpc_request")
    }
}

/// Create an RPC message nested in a comm message
/// Creates a `CommMsg::Data` with `method` and `params` fields.
///
/// Example usage:
///
/// ```
/// comm_rpc_message!("my_method")
/// comm_rpc_message!("my_method", foo = 1, bar = my_value)
/// ```
#[macro_export]
macro_rules! comm_rpc_message {
    ($method:expr) => {
        CommMsg::Data(serde_json::json!({
            "method": $method,
            "params": {}
        }))
    };
    ($method:expr, $($param_key:ident = $param_value:expr),+ $(,)?) => {
        CommMsg::Data(serde_json::json!({
            "method": $method,
            "params": {
                $(
                    stringify!($param_key): $param_value
                ),*
            }
        }))
    };
}

pub fn comm_rpc_message(method: &str, params: Value) -> CommMsg {
    CommMsg::Data(serde_json::json!({
        "method": method,
        "params": params
    }))
}
