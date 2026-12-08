/*
 * stdin.rs
 *
 * Tests that a reply on StdIn is delivered only to the request it answers.
 *
 */

use std::cell::RefCell;
use std::time::Duration;

use amalthea::comm::base_comm::JsonRpcReply;
use amalthea::comm::base_comm::JsonRpcResult;
use amalthea::comm::ui_comm::AskForPasswordParams;
use amalthea::comm::ui_comm::UiFrontendRequest;
use amalthea::session::Session;
use amalthea::socket::stdin::StdInInbound;
use amalthea::socket::stdin::StdInRequest;
use amalthea::socket::stdin::Stdin;
use amalthea::wire::header::JupyterHeader;
use amalthea::wire::input_reply::InputReply;
use amalthea::wire::input_request::InputRequest;
use amalthea::wire::input_request::ShellInputRequest;
use amalthea::wire::input_request::StdInRpcReply;
use amalthea::wire::input_request::UiCommFrontendRequest;
use amalthea::wire::jupyter_message::JupyterMessage;
use amalthea::wire::jupyter_message::Message;
use amalthea::wire::jupyter_message::OutboundMessage;
use amalthea::wire::originator::Originator;
use amalthea::wire::status::ExecutionState;
use assert_matches::assert_matches;
use crossbeam::channel::bounded;
use crossbeam::channel::unbounded;
use crossbeam::channel::Receiver;
use crossbeam::channel::RecvTimeoutError;
use crossbeam::channel::Sender;
use serde_json::json;

use crate::dummy_frontend::DummyAmaltheaFrontend;

#[test]
fn test_stdin_input_reply_to_request() {
    let frontend = DummyAmaltheaFrontend::lock();

    let (execution_count, _) = start_execution(&frontend, "prompt");
    let (request, prompt) = frontend.recv_stdin_input_request_with_header();
    assert_eq!(prompt, "Amalthea Echo> ");

    frontend.send_stdin_input_reply_to(&request, String::from("42"));
    finish_execution(&frontend, "prompt", execution_count, "42");
}

#[test]
fn test_stdin_input_reply_to_other_request_is_dropped() {
    let frontend = DummyAmaltheaFrontend::lock();

    let (execution_count, _) = start_execution(&frontend, "prompt");
    let (request, _) = frontend.recv_stdin_input_request_with_header();

    frontend.send_stdin_input_reply_to(&other_request(&request), String::from("wrong"));
    frontend.send_stdin_input_reply_to(&request, String::from("right"));
    finish_execution(&frontend, "prompt", execution_count, "right");
}

#[test]
fn test_stdin_input_reply_after_interrupt_is_dropped() {
    let frontend = DummyAmaltheaFrontend::lock();

    let (execution_count, execute_id) = start_execution(&frontend, "prompt");
    let (interrupted, _) = frontend.recv_stdin_input_request_with_header();
    interrupt_execution(&frontend, &execute_id, "prompt", execution_count);

    // The frontend answers the prompt it showed, after the interrupt
    frontend.send_stdin_input_reply_to(&interrupted, String::from("stale"));

    let (execution_count, _) = start_execution(&frontend, "prompt");
    let (request, _) = frontend.recv_stdin_input_request_with_header();
    frontend.send_stdin_input_reply_to(&request, String::from("fresh"));
    finish_execution(&frontend, "prompt", execution_count, "fresh");
}

#[test]
fn test_stdin_duplicate_input_reply_is_dropped() {
    let frontend = DummyAmaltheaFrontend::lock();

    let (execution_count, _) = start_execution(&frontend, "prompt");
    let (request, _) = frontend.recv_stdin_input_request_with_header();
    frontend.send_stdin_input_reply_to(&request, String::from("first"));
    frontend.send_stdin_input_reply_to(&request, String::from("duplicate"));
    finish_execution(&frontend, "prompt", execution_count, "first");

    let (execution_count, _) = start_execution(&frontend, "prompt");
    let (request, _) = frontend.recv_stdin_input_request_with_header();
    frontend.send_stdin_input_reply_to(&request, String::from("second"));
    finish_execution(&frontend, "prompt", execution_count, "second");
}

#[test]
fn test_stdin_comm_reply_to_request() {
    let frontend = DummyAmaltheaFrontend::lock();

    let (execution_count, _) = start_execution(&frontend, "password");
    let request = recv_stdin_comm_request(&frontend);

    frontend.send_stdin_reply_to(&request, rpc_result("right"));
    finish_execution(&frontend, "password", execution_count, "\"right\"");
}

#[test]
fn test_stdin_comm_reply_to_other_request_is_dropped() {
    let frontend = DummyAmaltheaFrontend::lock();

    let (execution_count, _) = start_execution(&frontend, "password");
    let request = recv_stdin_comm_request(&frontend);

    frontend.send_stdin_reply_to(&other_request(&request), rpc_result("wrong"));
    frontend.send_stdin_reply_to(&request, rpc_result("right"));
    finish_execution(&frontend, "password", execution_count, "\"right\"");
}

#[test]
fn test_stdin_comm_reply_after_interrupt_is_dropped() {
    let frontend = DummyAmaltheaFrontend::lock();

    let (execution_count, execute_id) = start_execution(&frontend, "password");
    let interrupted = recv_stdin_comm_request(&frontend);
    interrupt_execution(&frontend, &execute_id, "password", execution_count);

    frontend.send_stdin_reply_to(&interrupted, rpc_result("stale"));

    let (execution_count, _) = start_execution(&frontend, "password");
    let request = recv_stdin_comm_request(&frontend);
    frontend.send_stdin_reply_to(&request, rpc_result("fresh"));
    finish_execution(&frontend, "password", execution_count, "\"fresh\"");
}

#[test]
fn test_stdin_input_reply_of_wrong_kind_is_dropped() {
    let frontend = DummyAmaltheaFrontend::lock();

    let (execution_count, _) = start_execution(&frontend, "password");
    let request = recv_stdin_comm_request(&frontend);

    frontend.send_stdin_reply_to(&request, InputReply {
        value: String::from("wrong"),
    });
    frontend.send_stdin_reply_to(&request, rpc_result("right"));
    finish_execution(&frontend, "password", execution_count, "\"right\"");
}

/// The socket thread can forward a message it received before it sent the
/// request after the StdIn thread handed the request over. Such a message
/// comes before `RequestSent` and is dropped, even without a parent header.
/// A parentless reply that comes after `RequestSent` is taken.
#[test]
fn test_stdin_reply_received_before_request_was_sent_is_dropped() {
    let stdin = StdinHarness::start();

    let (request, reply_rx) = stdin.request_input();
    stdin.receive(stdin.input_reply(None, "stale"));
    stdin.request_sent(&request);
    stdin.receive(stdin.input_reply(None, "fresh"));

    assert_eq!(recv_value(&reply_rx), "fresh");
    assert_no_reply(&reply_rx);
}

/// A reply to request A that StdIn forwards after the backend gave up on A
/// (for instance on interrupt) goes to A's reply channel. It can't reach the
/// backend's next request B, and StdIn keeps serving B.
#[test]
fn test_stdin_reply_to_abandoned_request_does_not_reach_next_request() {
    let stdin = StdinHarness::start();

    // Request A. The backend still holds A's channel but no longer reads it.
    let (request_a, reply_a_rx) = stdin.request_input();
    stdin.request_sent(&request_a);
    stdin.receive(stdin.input_reply(Some(&request_a), "for A"));

    // Request B
    let (request_b, reply_b_rx) = stdin.request_input();
    stdin.request_sent(&request_b);
    stdin.receive(stdin.input_reply(Some(&request_b), "for B"));

    assert_eq!(recv_value(&reply_b_rx), "for B");
    assert_no_reply(&reply_b_rx);
    assert_eq!(recv_value(&reply_a_rx), "for A");
}

/// The backend dropped A's reply channel before StdIn forwarded A's reply.
/// The reply is dropped and StdIn keeps serving the next request.
#[test]
fn test_stdin_reply_to_dropped_request_channel_is_dropped() {
    let stdin = StdinHarness::start();

    let (request_a, reply_a_rx) = stdin.request_input();
    stdin.request_sent(&request_a);
    drop(reply_a_rx);
    stdin.receive(stdin.input_reply(Some(&request_a), "for A"));

    let (request_b, reply_b_rx) = stdin.request_input();
    stdin.request_sent(&request_b);
    stdin.receive(stdin.input_reply(Some(&request_b), "for B"));

    assert_eq!(recv_value(&reply_b_rx), "for B");
    assert_no_reply(&reply_b_rx);
}

/// An interrupt that comes before the socket thread has sent the request
/// still ends the wait. The marker for that request, when it comes late,
/// does not open the next request's wait to messages received before it.
#[test]
fn test_stdin_interrupt_before_request_was_sent() {
    let stdin = StdinHarness::start();

    let (request_a, reply_a_rx) = stdin.request_comm();
    stdin.interrupt();
    assert!(matches!(
        reply_a_rx.recv_timeout(TIMEOUT).unwrap(),
        StdInRpcReply::Interrupt
    ));

    let (request_b, reply_b_rx) = stdin.request_input();
    stdin.request_sent(&request_a);
    stdin.receive(stdin.input_reply(None, "stale"));
    stdin.request_sent(&request_b);
    stdin.receive(stdin.input_reply(None, "fresh"));

    assert_eq!(recv_value(&reply_b_rx), "fresh");
    assert_no_reply(&reply_b_rx);
}

/// The requester stopped waiting for an input request before StdIn got to
/// it, for instance because an interrupt ended its execution while the
/// request was on its way. StdIn may have seen that interrupt before it had
/// the request, so the interrupt can't end the request. StdIn doesn't send
/// the request and serves the next one.
#[test]
fn test_stdin_input_request_given_up_before_it_is_sent() {
    let stdin = StdinHarness::start();

    // The interrupt comes while StdIn waits for a request
    stdin.interrupt();

    stdin.send_abandoned_input_request("A> ");

    let (reply_b_rx, _cancel_b_tx) = stdin.send_input_request("B> ");
    let request_b = stdin.recv_input_request("B> ");
    stdin.request_sent(&request_b);
    stdin.receive(stdin.input_reply(Some(&request_b), "for B"));

    assert_eq!(recv_value(&reply_b_rx), "for B");
}

/// The requester stops waiting for an input request that StdIn has sent.
/// StdIn stops waiting for its reply and serves the next request.
#[test]
fn test_stdin_input_request_given_up_after_it_is_sent() {
    let stdin = StdinHarness::start();

    let (reply_a_rx, cancel_a_tx) = stdin.send_input_request("A> ");
    let request_a = stdin.recv_input_request("A> ");
    stdin.request_sent(&request_a);
    drop(cancel_a_tx);
    drop(reply_a_rx);

    let (reply_b_rx, _cancel_b_tx) = stdin.send_input_request("B> ");
    let request_b = stdin.recv_input_request("B> ");
    stdin.request_sent(&request_b);
    stdin.receive(stdin.input_reply(Some(&request_b), "for B"));

    assert_eq!(recv_value(&reply_b_rx), "for B");
}

/// As `test_stdin_input_request_given_up_before_it_is_sent()`, for a UI comm
/// request
#[test]
fn test_stdin_comm_request_given_up_before_it_is_sent() {
    let stdin = StdinHarness::start();

    // The interrupt comes while StdIn waits for a request
    stdin.interrupt();

    stdin.send_abandoned_comm_request("A: ");

    let (reply_b_rx, _cancel_b_tx) = stdin.send_comm_request("B: ");
    let request_b = stdin.recv_comm_request("B: ");
    stdin.request_sent(&request_b);
    stdin.receive(stdin.comm_reply(&request_b, "for B"));

    assert_matches!(
        reply_b_rx.recv_timeout(TIMEOUT).unwrap(),
        StdInRpcReply::Reply(JsonRpcReply::Result(result)) => {
            assert_eq!(result.result, json!("for B"));
        }
    );
}

/// As `test_stdin_input_request_given_up_after_it_is_sent()`, for a UI comm
/// request: the requester stops waiting without an interrupt reaching StdIn
#[test]
fn test_stdin_comm_request_given_up_after_it_is_sent() {
    let stdin = StdinHarness::start();

    let (reply_a_rx, cancel_a_tx) = stdin.send_comm_request("A: ");
    let request_a = stdin.recv_comm_request("A: ");
    stdin.request_sent(&request_a);
    drop(cancel_a_tx);
    drop(reply_a_rx);

    let (reply_b_rx, _cancel_b_tx) = stdin.send_comm_request("B: ");
    let request_b = stdin.recv_comm_request("B: ");
    stdin.request_sent(&request_b);
    stdin.receive(stdin.comm_reply(&request_b, "for B"));

    assert_matches!(
        reply_b_rx.recv_timeout(TIMEOUT).unwrap(),
        StdInRpcReply::Reply(JsonRpcReply::Result(result)) => {
            assert_eq!(result.result, json!("for B"));
        }
    );
}

/// A disconnected interrupt channel stops StdIn even before the socket
/// thread has sent the request
#[test]
fn test_stdin_stops_before_request_was_sent() {
    let mut stdin = StdinHarness::start();

    let (_, _reply_rx) = stdin.request_comm();
    stdin.drop_interrupt_channel();
    stdin.assert_stopped();
}

/// Drives `Stdin::listen()` with plain channels, playing the socket thread
struct StdinHarness {
    session: Session,
    inbound_tx: Sender<StdInInbound>,
    outbound_rx: Receiver<OutboundMessage>,
    request_tx: Sender<StdInRequest>,
    interrupt_tx: Option<Sender<bool>>,
    stopped_rx: Receiver<()>,

    /// Cancel senders of the requests whose requester waits for good
    waiting: RefCell<Vec<Sender<()>>>,
}

impl StdinHarness {
    fn start() -> Self {
        let session = Session::create("").unwrap();
        let (inbound_tx, inbound_rx) = unbounded();
        let (outbound_tx, outbound_rx) = unbounded();
        let (request_tx, request_rx) = bounded(1);
        let (interrupt_tx, interrupt_rx) = bounded(1);

        let stdin = Stdin::new(inbound_rx, outbound_tx, session.clone());
        let (stopped_tx, stopped_rx) = bounded(1);
        std::thread::spawn(move || {
            stdin.listen(request_rx, interrupt_rx);
            stopped_tx.send(()).unwrap();
        });

        Self {
            session,
            inbound_tx,
            outbound_rx,
            request_tx,
            interrupt_tx: Some(interrupt_tx),
            stopped_rx,
            waiting: RefCell::new(Vec::new()),
        }
    }

    /// Hands an input request to StdIn and returns the header of the
    /// `input_request` it sends and the request's reply channel. The
    /// requester waits for the reply as long as StdIn runs.
    fn request_input(&self) -> (JupyterHeader, Receiver<amalthea::Result<InputReply>>) {
        let (reply_rx, cancel_tx) = self.send_input_request("> ");
        self.waiting.borrow_mut().push(cancel_tx);
        (self.recv_input_request("> "), reply_rx)
    }

    /// Hands an input request to StdIn. Returns the request's reply channel
    /// and the requester's end of its cancel channel: dropping it means the
    /// requester has stopped waiting.
    fn send_input_request(
        &self,
        prompt: &str,
    ) -> (Receiver<amalthea::Result<InputReply>>, Sender<()>) {
        let (reply_tx, reply_rx) = bounded(1);
        let (cancel_tx, cancel_rx) = bounded(0);
        self.request_tx
            .send(StdInRequest::Input(ShellInputRequest {
                originator: self.originator(),
                request: InputRequest {
                    prompt: String::from(prompt),
                    password: false,
                },
                reply_tx,
                cancel_rx,
            }))
            .unwrap();
        (reply_rx, cancel_tx)
    }

    /// Hands StdIn an input request whose requester has already stopped
    /// waiting
    fn send_abandoned_input_request(&self, prompt: &str) {
        let (reply_tx, _) = bounded(1);
        let (_, cancel_rx) = bounded(0);
        self.request_tx
            .send(StdInRequest::Input(ShellInputRequest {
                originator: self.originator(),
                request: InputRequest {
                    prompt: String::from(prompt),
                    password: false,
                },
                reply_tx,
                cancel_rx,
            }))
            .unwrap();
    }

    /// Receives the `input_request` StdIn sends, asserts its prompt, and
    /// returns its header
    #[track_caller]
    fn recv_input_request(&self, prompt: &str) -> JupyterHeader {
        let outbound = self.outbound_rx.recv_timeout(TIMEOUT).unwrap();
        let OutboundMessage::StdIn(Message::InputRequest(request)) = outbound else {
            panic!("Expected an input request");
        };
        assert_eq!(request.content.prompt, prompt);
        request.header
    }

    /// The socket thread sent `request`
    fn request_sent(&self, request: &JupyterHeader) {
        let request_id = request.msg_id.clone();
        self.inbound_tx
            .send(StdInInbound::RequestSent(request_id))
            .unwrap();
    }

    /// Hands a UI comm request to StdIn and returns the header of the
    /// request it sends and the request's reply channel. The requester waits
    /// for the reply as long as StdIn runs.
    fn request_comm(&self) -> (JupyterHeader, Receiver<StdInRpcReply>) {
        let (reply_rx, cancel_tx) = self.send_comm_request("Password: ");
        self.waiting.borrow_mut().push(cancel_tx);
        (self.recv_comm_request("Password: "), reply_rx)
    }

    /// Hands a UI comm request to StdIn. Returns the request's reply channel
    /// and the requester's end of its cancel channel: dropping it means the
    /// requester has stopped waiting.
    fn send_comm_request(&self, prompt: &str) -> (Receiver<StdInRpcReply>, Sender<()>) {
        let (reply_tx, reply_rx) = bounded(1);
        let (cancel_tx, cancel_rx) = bounded(0);
        self.request_tx
            .send(StdInRequest::Comm(UiCommFrontendRequest {
                originator: self.originator(),
                reply_tx,
                cancel_rx,
                request: UiFrontendRequest::AskForPassword(AskForPasswordParams {
                    prompt: String::from(prompt),
                }),
            }))
            .unwrap();
        (reply_rx, cancel_tx)
    }

    /// Hands StdIn a UI comm request whose requester has already stopped
    /// waiting
    fn send_abandoned_comm_request(&self, prompt: &str) {
        let (reply_tx, _) = bounded(1);
        let (_, cancel_rx) = bounded(0);
        self.request_tx
            .send(StdInRequest::Comm(UiCommFrontendRequest {
                originator: self.originator(),
                reply_tx,
                cancel_rx,
                request: UiFrontendRequest::AskForPassword(AskForPasswordParams {
                    prompt: String::from(prompt),
                }),
            }))
            .unwrap();
    }

    /// Receives the comm request StdIn sends, asserts its prompt, and
    /// returns its header
    #[track_caller]
    fn recv_comm_request(&self, prompt: &str) -> JupyterHeader {
        let outbound = self.outbound_rx.recv_timeout(TIMEOUT).unwrap();
        let OutboundMessage::StdIn(Message::CommRequest(request)) = outbound else {
            panic!("Expected a comm request");
        };
        assert_matches!(&request.content, UiFrontendRequest::AskForPassword(params) => {
            assert_eq!(params.prompt, prompt);
        });
        request.header
    }

    fn comm_reply(&self, parent: &JupyterHeader, value: &str) -> Message {
        Message::CommReply(JupyterMessage::create(
            rpc_result(value),
            Some(parent.clone()),
            &self.session,
        ))
    }

    fn interrupt(&self) {
        self.interrupt_tx.as_ref().unwrap().send(true).unwrap();
    }

    /// Disconnects the interrupt channel, which signals shutdown
    fn drop_interrupt_channel(&mut self) {
        self.interrupt_tx = None;
    }

    #[track_caller]
    fn assert_stopped(&self) {
        assert!(self.stopped_rx.recv_timeout(TIMEOUT).is_ok());
    }

    fn originator(&self) -> Originator {
        Originator {
            zmq_identities: Vec::new(),
            header: JupyterHeader::create(
                String::from("execute_request"),
                self.session.session_id.clone(),
                self.session.username.clone(),
            ),
            metadata: json!({}),
        }
    }

    /// The socket thread received `message`
    fn receive(&self, message: Message) {
        self.inbound_tx
            .send(StdInInbound::Message(Ok(message)))
            .unwrap();
    }

    fn input_reply(&self, parent: Option<&JupyterHeader>, value: &str) -> Message {
        Message::InputReply(JupyterMessage::create(
            InputReply {
                value: String::from(value),
            },
            parent.cloned(),
            &self.session,
        ))
    }
}

const TIMEOUT: Duration = Duration::from_secs(10);

#[track_caller]
fn recv_value(reply_rx: &Receiver<amalthea::Result<InputReply>>) -> String {
    reply_rx.recv_timeout(TIMEOUT).unwrap().unwrap().value
}

/// StdIn is done with the request and has dropped its sender: no other
/// reply can come on this channel
#[track_caller]
fn assert_no_reply(reply_rx: &Receiver<amalthea::Result<InputReply>>) {
    assert!(matches!(
        reply_rx.recv_timeout(TIMEOUT),
        Err(RecvTimeoutError::Disconnected)
    ));
}

/// Starts executing `code` and returns its execution count and the id of
/// the `execute_request`
fn start_execution(frontend: &DummyAmaltheaFrontend, code: &str) -> (u32, String) {
    let execute_id = frontend.send_execute_request(code, Default::default());
    frontend.recv_iopub_busy();

    let input = frontend.recv_iopub_execute_input();
    assert_eq!(input.code, code);

    (input.execution_count, execute_id)
}

/// Receives the echo of the reply and the end of the execution of `code`
#[track_caller]
fn finish_execution(
    frontend: &DummyAmaltheaFrontend,
    code: &str,
    execution_count: u32,
    echo: &str,
) {
    assert_matches!(frontend.recv_iopub(), Message::Stream(data) => {
        assert_eq!(data.content.text, echo);
    });
    assert_eq!(frontend.recv_iopub_execute_result(), code);
    assert_eq!(frontend.recv_shell_execute_reply(), execution_count);
    frontend.recv_iopub_idle();
}

/// Interrupts the execution `execute_id` of `code`, which waits on a
/// request on StdIn, and receives its end. IOPub messages of the interrupt
/// and of the execution interleave, so they're told apart by their parent.
#[track_caller]
fn interrupt_execution(
    frontend: &DummyAmaltheaFrontend,
    execute_id: &str,
    code: &str,
    execution_count: u32,
) {
    let interrupt_id = frontend.send_interrupt_request();
    frontend.recv_control_interrupt_reply();

    let mut interrupt_idle = false;
    let mut execution_idle = false;
    let mut echo = None;
    let mut result = None;

    while !(interrupt_idle && execution_idle) {
        match frontend.recv_iopub() {
            Message::Status(status) => {
                let parent_id = status.parent_header.unwrap().msg_id;
                let idle = status.content.execution_state == ExecutionState::Idle;
                if parent_id == interrupt_id {
                    interrupt_idle = idle;
                } else {
                    assert_eq!(parent_id, execute_id);
                    assert!(idle);
                    execution_idle = true;
                }
            },
            Message::Stream(data) => echo = Some(data.content.text),
            Message::ExecuteResult(data) => result = Some(data.content.data["text/plain"].clone()),
            message => panic!("Unexpected IOPub message: {message:?}"),
        }
    }

    assert_eq!(echo.as_deref(), Some("<interrupted>"));
    assert_eq!(result, Some(json!(code)));
    assert_eq!(frontend.recv_shell_execute_reply(), execution_count);
}

#[track_caller]
fn recv_stdin_comm_request(frontend: &DummyAmaltheaFrontend) -> JupyterHeader {
    assert_matches!(frontend.recv_stdin(), Message::CommRequest(request) => request.header)
}

/// A header naming a request other than `request`
fn other_request(request: &JupyterHeader) -> JupyterHeader {
    JupyterHeader {
        msg_id: String::from("another-request"),
        ..request.clone()
    }
}

fn rpc_result(value: &str) -> JsonRpcReply {
    JsonRpcReply::Result(JsonRpcResult {
        result: json!(value),
    })
}
