/*
 * mod.rs
 *
 * Copyright (C) 2022 Posit Software, PBC. All rights reserved.
 *
 */

use amalthea::language::control_handler::ControlHandler;
use amalthea::wire::debug_reply::DebugReply;
use amalthea::wire::debug_request::DebugRequest;
use amalthea::wire::exception::Exception;
use amalthea::wire::interrupt_reply::InterruptReply;
use amalthea::wire::jupyter_message::Status;
use amalthea::wire::shutdown_reply::ShutdownReply;
use amalthea::wire::shutdown_request::ShutdownRequest;
use crossbeam::channel::Sender;

pub struct Control {
    /// Tells the shell's prompts that an interrupt was requested
    pub interrupt_tx: Sender<()>,
}

impl ControlHandler for Control {
    fn handle_shutdown_request(&self, msg: &ShutdownRequest) -> Result<ShutdownReply, Exception> {
        // NYI
        Ok(ShutdownReply {
            status: Status::Ok,
            restart: msg.restart,
        })
    }

    fn handle_interrupt_request(&self) -> Result<InterruptReply, Exception> {
        self.interrupt_tx.send(()).unwrap();
        Ok(InterruptReply { status: Status::Ok })
    }

    fn handle_debug_request(&self, _msg: &DebugRequest) -> Result<DebugReply, Exception> {
        // NYI
        Ok(DebugReply {
            content: serde_json::json!({}),
        })
    }
}
