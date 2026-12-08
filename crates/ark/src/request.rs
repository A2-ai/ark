//
// request.rs
//
// Copyright (C) 2022-2026 Posit Software, PBC. All rights reserved.
//
//

use amalthea::comm::comm_channel::CommMsg;
use amalthea::log_content::Content;
use amalthea::socket::comm::CommOutgoingTx;
use amalthea::wire::execute_reply::ExecuteReply;
use amalthea::wire::execute_request::ExecuteRequest;
use amalthea::wire::originator::Originator;
use crossbeam::channel::Sender;

use crate::comm_handler::CommHandler;

/// Represents requests to the primary R execution thread.
#[derive(Debug, Clone)]
#[expect(clippy::large_enum_variant)]
pub enum RRequest {
    /// Fulfill an execution request from the frontend, producing either a
    /// Reply or an Exception
    ExecuteCode(
        ExecuteRequest,
        Originator,
        Sender<amalthea::Result<ExecuteReply>>,
    ),

    /// Shut down the R execution thread
    Shutdown(bool),

    /// Commands from the debugger frontend
    DebugCommand(DebugRequest),
}

impl RRequest {
    /// Describes this request for a log line, without the code it carries.
    pub fn describe(&self) -> String {
        match self {
            RRequest::ExecuteCode(req, originator, _) => format!(
                "execute code {} for {}",
                Content(&req.code),
                originator.header.msg_id
            ),
            RRequest::Shutdown(restart) => format!("shutdown (restart: {restart})"),
            RRequest::DebugCommand(command) => format!("debug command {command:?}"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum DebugRequest {
    Continue,
    Next,
    StepIn,
    StepOut,
    Quit,
}

pub fn debug_request_command(req: DebugRequest) -> String {
    String::from(match req {
        DebugRequest::Continue => "c",
        DebugRequest::Next => "n",
        DebugRequest::StepIn => "s",
        DebugRequest::StepOut => "f",
        DebugRequest::Quit => "Q",
    })
}

/// Represents requests to the kernel.
#[derive(Debug)]
pub enum KernelRequest {
    /// Register a frontend-initiated comm handler on the R thread.
    /// The handler is constructed on the Shell thread and sent here for registration.
    CommOpen {
        comm_id: String,
        comm_name: String,
        outgoing_tx: CommOutgoingTx,
        handler: Box<dyn CommHandler + Send>,
        done_tx: Sender<()>,
    },

    /// Deliver an incoming comm message to the R thread
    CommMsg {
        comm_id: String,
        msg: CommMsg,
        originator: Box<Originator>,
        done_tx: Sender<()>,
    },

    /// Notify the R thread that a comm has been closed by the frontend
    CommClose {
        comm_id: String,
        done_tx: Sender<()>,
    },
}

impl KernelRequest {
    /// Describes this request for a log line, without the comm payload it
    /// carries.
    pub fn describe(&self) -> String {
        match self {
            KernelRequest::CommOpen {
                comm_id, comm_name, ..
            } => format!("comm open {comm_id} `{comm_name}`"),
            KernelRequest::CommMsg { comm_id, msg, .. } => {
                format!("comm msg {comm_id}: {}", msg.describe())
            },
            KernelRequest::CommClose { comm_id, .. } => format!("comm close {comm_id}"),
        }
    }
}
