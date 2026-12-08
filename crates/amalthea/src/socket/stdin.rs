/*
 * stdin.rs
 *
 * Copyright (C) 2022 Posit Software, PBC. All rights reserved.
 *
 */

use crossbeam::channel::never;
use crossbeam::channel::Receiver;
use crossbeam::channel::Sender;
use crossbeam::channel::TryRecvError;
use crossbeam::select;

use crate::comm::base_comm::JsonRpcError;
use crate::comm::base_comm::JsonRpcErrorCode;
use crate::comm::base_comm::JsonRpcErrorData;
use crate::comm::base_comm::JsonRpcReply;
use crate::session::Session;
use crate::wire::header::JupyterHeader;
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

/// What the thread that owns the StdIn ZeroMQ socket forwards to `Stdin`
//
// The messages are moved as they are, like the `crate::Result<Message>` this
// channel carried before the marker was added.
#[expect(clippy::large_enum_variant)]
pub enum StdInInbound {
    /// A message received from the frontend
    Message(crate::Result<Message>),

    /// The request with this `msg_id` has been sent to the frontend. The
    /// socket thread forwards every message it received before sending the
    /// request ahead of this marker, so a message that comes before it can't
    /// be a reply to that request.
    RequestSent(String),
}

enum StdInReplySender {
    Input {
        reply_tx: Sender<crate::Result<InputReply>>,
        cancel_rx: Receiver<()>,
    },
    Comm(Sender<StdInRpcReply>),
}

pub struct Stdin {
    /// Receiver connected to the StdIn's ZeroMQ socket
    inbound_rx: Receiver<StdInInbound>,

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
        inbound_rx: Receiver<StdInInbound>,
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
    ///    request for the frontend). Each request carries its own reply
    ///    channel.
    /// 2. Send the request to the frontend. An input request whose requester
    ///    has stopped waiting (see `ShellInputRequest::cancel_rx`) is not
    ///    sent.
    /// 3. Wait for the reply to the request. The wait ends when the requester
    ///    of an input request stops waiting, or on an interrupt for a comm
    ///    request. Messages received before the request was sent (those that
    ///    come before its `StdInInbound::RequestSent`) answer earlier
    ///    requests, for instance one that an interrupt ended, and are
    ///    dropped. After it, a reply is accepted only if it has the kind of
    ///    the request and its parent header names the request. Other replies
    ///    are dropped and the wait goes on.
    pub fn listen(&self, stdin_request_rx: Receiver<StdInRequest>, interrupt_rx: Receiver<bool>) {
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

            let (request, request_id, reply_tx) = match req {
                StdInRequest::Input(req) => {
                    // The requester may have stopped waiting, for instance
                    // because an interrupt ended its execution while the
                    // request was on its way. Its interrupt can come before
                    // StdIn has the request, so StdIn can't tell from it.
                    if let Err(TryRecvError::Disconnected) = req.cancel_rx.try_recv() {
                        log::trace!("Not sending an input request: its requester stopped waiting");
                        continue;
                    }

                    let request = JupyterMessage::create_with_identity(
                        req.originator,
                        req.request,
                        &self.session,
                    );
                    let request_id = request.header.msg_id.clone();
                    (
                        Message::InputRequest(request),
                        request_id,
                        StdInReplySender::Input {
                            reply_tx: req.reply_tx,
                            cancel_rx: req.cancel_rx,
                        },
                    )
                },
                StdInRequest::Comm(comm_req) => {
                    // This is a request to the frontend
                    let request = JupyterMessage::create_with_identity(
                        comm_req.originator,
                        comm_req.request,
                        &self.session,
                    );
                    let request_id = request.header.msg_id.clone();
                    (
                        Message::CommRequest(request),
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
    /// it on `reply_tx`. Messages received before the request was sent, and
    /// replies to any other request, are dropped. Returns `false` if a
    /// channel disconnected, which signals shutdown.
    fn forward_reply(
        &self,
        request_id: &str,
        reply_tx: StdInReplySender,
        interrupt_rx: &Receiver<bool>,
    ) -> bool {
        // Whether the socket thread has sent the request. Until then,
        // messages come from before the request and answer earlier ones.
        let mut request_sent = false;

        // Disconnects when the requester of an input request stops waiting
        let cancel_rx = match &reply_tx {
            StdInReplySender::Input { cancel_rx, .. } => cancel_rx.clone(),
            StdInReplySender::Comm(_) => never(),
        };

        loop {
            // Wait for the frontend's reply message from the ZeroMQ socket.
            let inbound = select! {
                recv(self.inbound_rx) -> msg => match msg {
                    Ok(m) => m,
                    Err(err) => {
                        log::trace!("StdIn shutting down: inbound socket disconnected: {err:?}");
                        return false;
                    }
                },
                // The requester of an input request stopped waiting, for
                // instance on an interrupt. Its execution is over: stop
                // waiting too. A reply to the request that arrives later is
                // dropped by its parent header, or because it comes before
                // the next request's `RequestSent`.
                recv(cancel_rx) -> _ => {
                    log::trace!("The requester stopped waiting for the input reply");
                    return true;
                },
                // An interrupt ends the wait for a comm request, whose
                // requester waits on StdIn alone. The requester of an input
                // request detects the interrupt independently and stops
                // waiting (see above).
                recv(interrupt_rx) -> msg => {
                    if let Err(err) = msg {
                        log::trace!("StdIn shutting down: interrupt channel disconnected: {err:?}");
                        return false;
                    }
                    log::trace!("Received interrupt signal in StdIn");

                    match &reply_tx {
                        StdInReplySender::Input { .. } => continue,
                        StdInReplySender::Comm(tx) => {
                            send_reply(tx, StdInRpcReply::Interrupt);
                            return true;
                        },
                    }
                }
            };

            let message = match inbound {
                StdInInbound::Message(message) => message,
                StdInInbound::RequestSent(sent_id) => {
                    // A marker for an earlier request comes late when that
                    // request was interrupted before it was sent
                    request_sent = request_sent || sent_id == request_id;
                    continue;
                },
            };

            if !request_sent {
                match message {
                    Ok(message) => log_dropped(&message, Some(request_id)),
                    Err(_) => log::warn!("Dropping a StdIn message that could not be read"),
                }
                continue;
            }

            // Only input and comm RPC replies to the waiting request are
            // expected on this socket
            let message = match message {
                Ok(message) => message,
                Err(err) => {
                    // Might be an unserialisation error. Propagate the error to R.
                    match reply_tx {
                        StdInReplySender::Input { reply_tx, .. } => {
                            send_reply(&reply_tx, Err(err));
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
                            send_reply(&tx, resp);
                        },
                    }
                    return true;
                },
            };

            match (message, &reply_tx) {
                (Message::InputReply(reply), StdInReplySender::Input { reply_tx, .. })
                    if is_reply_to(&reply, request_id) =>
                {
                    log_received(&reply.header, &reply.parent_header);
                    send_reply(reply_tx, Ok(reply.content));
                    return true;
                },
                (Message::CommReply(reply), StdInReplySender::Comm(tx))
                    if is_reply_to(&reply, request_id) =>
                {
                    log_received(&reply.header, &reply.parent_header);
                    send_reply(tx, StdInRpcReply::Reply(reply.content));
                    return true;
                },
                (message, _) => log_dropped(&message, Some(request_id)),
            }
        }
    }
}

/// Whether `reply` answers the request `request_id`, according to its parent
/// header. A reply without a parent header can't be matched to a request; it
/// is taken as the reply to the request now waiting, so frontends that don't
/// set the parent header keep working. Since replies received before the
/// request was sent have been dropped, such a reply was at least received
/// after the request was sent.
fn is_reply_to<T>(reply: &JupyterMessage<T>, request_id: &str) -> bool {
    reply
        .parent_header
        .as_ref()
        .is_none_or(|parent| parent.msg_id == request_id)
}

/// Sends a reply to the backend. The backend may have stopped waiting for it
/// (e.g. after an interrupt) and dropped the receiver; the reply is then
/// dropped too.
fn send_reply<T>(tx: &Sender<T>, reply: T) {
    if tx.send(reply).is_err() {
        log::trace!("Dropping a StdIn reply: the request is no longer waiting");
    }
}

/// Logs an accepted reply with its ids and type, never its content.
fn log_received(header: &JupyterHeader, parent: &Option<JupyterHeader>) {
    let msg_type = &header.msg_type;
    let msg_id = &header.msg_id;
    let parent_id = parent.as_ref().map(|parent| parent.msg_id.as_str());
    log::trace!("Received `{msg_type}` {msg_id} on StdIn: parent {parent_id:?}");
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
