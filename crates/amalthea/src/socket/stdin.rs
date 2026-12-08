/*
 * stdin.rs
 *
 * Copyright (C) 2022 Posit Software, PBC. All rights reserved.
 *
 */

use crossbeam::channel::Receiver;
use crossbeam::channel::Sender;
use crossbeam::select;

use crate::comm::base_comm::JsonRpcError;
use crate::comm::base_comm::JsonRpcErrorCode;
use crate::comm::base_comm::JsonRpcErrorData;
use crate::comm::base_comm::JsonRpcReply;
use crate::session::Session;
use crate::wire::input_reply::InputReply;
use crate::wire::input_request::ShellInputRequest;
use crate::wire::input_request::StdInRpcReply;
use crate::wire::input_request::UiCommFrontendRequest;
use crate::wire::jupyter_message::JupyterMessage;
use crate::wire::jupyter_message::Message;
use crate::wire::jupyter_message::OutboundMessage;

pub enum StdInRequest {
    Input(ShellInputRequest),
    Comm(UiCommFrontendRequest),
}

enum StdInReplySender {
    Input(Sender<crate::Result<InputReply>>),
    Comm(Sender<StdInRpcReply>),
}

pub struct Stdin {
    /// Receiver connected to the StdIn's ZeroMQ socket
    inbound_rx: Receiver<crate::Result<Message>>,

    /// Sender connected to the StdIn's ZeroMQ socket
    outbound_tx: Sender<OutboundMessage>,

    // 0MQ session, needed to create `JupyterMessage` objects
    session: Session,
}

impl Stdin {
    /// Create a new Stdin socket
    ///
    /// * `inbound_rx` - Channel relaying replies from frontend
    /// * `outbound_tx` - Channel relaying requests to frontend
    /// * `session` - Juptyer session
    pub fn new(
        inbound_rx: Receiver<crate::Result<Message>>,
        outbound_tx: Sender<OutboundMessage>,
        session: Session,
    ) -> Self {
        Self {
            inbound_rx,
            outbound_tx,
            session,
        }
    }

    /// Listens for messages on the stdin socket. This follows a simple loop:
    ///
    /// 1. Wait for a request from the backend (an `input_request` or a UI comm
    ///    request for the frontend).
    /// 2. Drop the replies queued on the socket, which answer requests that
    ///    are no longer waiting.
    /// 3. Send the request to the frontend and wait for the reply to it, or
    ///    for an interrupt. A reply is accepted only if it has the kind of
    ///    the request and its parent header names the request. Other replies
    ///    are dropped and the wait goes on.
    pub fn listen(
        &self,
        stdin_request_rx: Receiver<StdInRequest>,
        stdin_reply_tx: Sender<crate::Result<InputReply>>,
        interrupt_rx: Receiver<bool>,
    ) {
        loop {
            // Listen for input requests from the backend. We ignore
            // interrupt notifications here and loop infinitely over them.
            //
            // This could be simplified by having a mechanism for
            // subscribing and unsubscribing to a broadcasting channel. We
            // don't need to listen to interrupts at this stage so we'd
            // only subscribe after receiving an input request, and the
            // loop/select below could be removed.
            //
            // If any of the channels disconnects, all senders have been
            // dropped, which signals shutdown. Exit cleanly rather than
            // spinning on the disconnected channel.
            let req: StdInRequest;
            loop {
                select! {
                    recv(stdin_request_rx) -> msg => {
                        match msg {
                            Ok(m) => {
                                req = m;
                                break;
                            },
                            Err(err) => {
                                log::trace!("StdIn shutting down: request channel disconnected: {err:?}");
                                return;
                            }
                        }
                    },
                    recv(interrupt_rx) -> msg => {
                        if let Err(err) = msg {
                            log::trace!("StdIn shutting down: interrupt channel disconnected: {err:?}");
                            return;
                        }
                        continue;
                    }
                };
            }

            // Anything that arrived while no request was waiting answers an
            // earlier request, for instance one that an interrupt ended. It
            // must not be taken as the reply to the request we're about to
            // send.
            self.drop_queued_replies();

            let (request, request_id, reply_tx) = match req {
                StdInRequest::Input(req) => {
                    let req = JupyterMessage::create_with_identity(
                        req.originator,
                        req.request,
                        &self.session,
                    );
                    let request_id = req.header.msg_id.clone();
                    (
                        Message::InputRequest(req),
                        request_id,
                        StdInReplySender::Input(stdin_reply_tx.clone()),
                    )
                },
                StdInRequest::Comm(comm_req) => {
                    // This is a request to the frontend
                    let req = JupyterMessage::create_with_identity(
                        comm_req.originator,
                        comm_req.request,
                        &self.session,
                    );
                    let request_id = req.header.msg_id.clone();
                    (
                        Message::CommRequest(req),
                        request_id,
                        StdInReplySender::Comm(comm_req.reply_tx),
                    )
                },
            };

            // Deliver the message to the frontend
            if let Err(err) = self.outbound_tx.send(OutboundMessage::StdIn(request)) {
                log::error!("Failed to send message to frontend: {}", err);
            }
            log::trace!("Sent input request to frontend, waiting for input reply...");

            if !self.forward_reply(&request_id, reply_tx, &interrupt_rx) {
                return;
            }
        }
    }

    /// Waits for the frontend's reply to the request `request_id` and sends
    /// it on `reply_tx`. Replies to any other request are dropped. Returns
    /// `false` if a channel disconnected, which signals shutdown.
    fn forward_reply(
        &self,
        request_id: &str,
        reply_tx: StdInReplySender,
        interrupt_rx: &Receiver<bool>,
    ) -> bool {
        loop {
            // Wait for the frontend's reply message from the ZeroMQ socket.
            let message = select! {
                recv(self.inbound_rx) -> msg => match msg {
                    Ok(m) => m,
                    Err(err) => {
                        log::trace!("StdIn shutting down: inbound socket disconnected: {err:?}");
                        return false;
                    }
                },
                // Cancel current iteration if an interrupt is
                // signaled. We're no longer waiting for an `input_reply`
                // but for an `input_request`. A reply to the interrupted
                // request that arrives later is dropped before the next
                // request is sent, or by its parent header.
                recv(interrupt_rx) -> msg => {
                    if let Err(err) = msg {
                        log::trace!("StdIn shutting down: interrupt channel disconnected: {err:?}");
                        return false;
                    }
                    log::trace!("Received interrupt signal in StdIn");

                    match reply_tx {
                        StdInReplySender::Input(_tx) => {
                            // Nothing to do since `read_console()` will detect
                            // the interrupt independently. Fall through.
                        },
                        StdInReplySender::Comm(tx) => {
                            tx.send(StdInRpcReply::Interrupt).unwrap();
                        },
                    }

                    return true;
                }
            };

            log::trace!("Received reply from front-end: {message:?}");

            // Only input and comm RPC replies to the waiting request are
            // expected on this socket
            let message = match message {
                Ok(message) => message,
                Err(err) => {
                    // Might be an unserialisation error. Propagate the error to R.
                    match reply_tx {
                        StdInReplySender::Input(tx) => {
                            tx.send(Err(err)).unwrap();
                        },
                        StdInReplySender::Comm(tx) => {
                            let resp = StdInRpcReply::Reply(JsonRpcReply::Error(JsonRpcError {
                                error: JsonRpcErrorData {
                                    message: format!(
                                        "Error while receiving frontend response: {err}"
                                    ),
                                    code: JsonRpcErrorCode::InternalError,
                                },
                            }));
                            tx.send(resp).unwrap();
                        },
                    }
                    return true;
                },
            };

            match (message, &reply_tx) {
                (Message::InputReply(reply), StdInReplySender::Input(tx))
                    if is_reply_to(&reply, request_id) =>
                {
                    tx.send(Ok(reply.content)).unwrap();
                    return true;
                },
                (Message::CommReply(reply), StdInReplySender::Comm(tx))
                    if is_reply_to(&reply, request_id) =>
                {
                    tx.send(StdInRpcReply::Reply(reply.content)).unwrap();
                    return true;
                },
                (message, _) => log_dropped(&message, Some(request_id)),
            }
        }
    }

    /// Drops the messages queued on the socket while no request is waiting.
    fn drop_queued_replies(&self) {
        while let Ok(message) = self.inbound_rx.try_recv() {
            match message {
                Ok(message) => log_dropped(&message, None),
                Err(_) => log::warn!("Dropping a StdIn message that could not be read"),
            }
        }
    }
}

/// Whether `reply` answers the request `request_id`, according to its parent
/// header. A reply without a parent header can't be matched to a request; it
/// is taken as the reply to the request now waiting, so frontends that don't
/// set the parent header keep working.
fn is_reply_to<T>(reply: &JupyterMessage<T>, request_id: &str) -> bool {
    reply
        .parent_header
        .as_ref()
        .is_none_or(|parent| parent.msg_id == request_id)
}

/// Logs a dropped StdIn message with its ids and type, never its content.
fn log_dropped(message: &Message, waiting_for: Option<&str>) {
    let (header, parent) = match message {
        Message::InputReply(reply) => (&reply.header, &reply.parent_header),
        Message::CommReply(reply) => (&reply.header, &reply.parent_header),
        _ => {
            log::warn!("Dropping an unexpected message type on StdIn");
            return;
        },
    };
    let msg_type = &header.msg_type;
    let msg_id = &header.msg_id;
    let parent_id = parent.as_ref().map(|parent| parent.msg_id.as_str());
    log::warn!(
        "Dropping `{msg_type}` {msg_id} on StdIn: parent {parent_id:?}, waiting for {waiting_for:?}"
    );
}
