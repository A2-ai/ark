/*
 * stdin.rs
 *
 * Tests that a reply on StdIn is delivered only to the request it answers.
 *
 */

use std::time::Duration;

use amalthea::comm::base_comm::JsonRpcReply;
use amalthea::comm::base_comm::JsonRpcResult;
use amalthea::session::Session;
use amalthea::socket::stdin::StdInRequest;
use amalthea::socket::stdin::Stdin;
use amalthea::wire::header::JupyterHeader;
use amalthea::wire::input_reply::InputReply;
use amalthea::wire::input_request::InputRequest;
use amalthea::wire::input_request::ShellInputRequest;
use amalthea::wire::jupyter_message::JupyterMessage;
use amalthea::wire::jupyter_message::Message;
use amalthea::wire::jupyter_message::OutboundMessage;
use amalthea::wire::originator::Originator;
use amalthea::wire::status::ExecutionState;
use assert_matches::assert_matches;
use crossbeam::channel::bounded;
use crossbeam::channel::unbounded;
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

/// A reply without a parent header can't be matched to a request. It is
/// taken by the request now waiting, but one that was queued before the
/// request was sent answers an earlier request and is dropped.
#[test]
fn test_stdin_reply_without_parent_queued_before_request_is_dropped() {
    let session = Session::create("").unwrap();
    let (inbound_tx, inbound_rx) = unbounded();
    let (outbound_tx, outbound_rx) = unbounded();
    let (request_tx, request_rx) = bounded(1);
    let (reply_tx, reply_rx) = unbounded();
    let (_interrupt_tx, interrupt_rx) = bounded(1);

    let stdin = Stdin::new(inbound_rx, outbound_tx, session.clone());
    let listener = std::thread::spawn(move || stdin.listen(request_rx, reply_tx, interrupt_rx));

    let parentless_reply = |value: &str| {
        Ok(Message::InputReply(JupyterMessage::create(
            InputReply {
                value: String::from(value),
            },
            None,
            &session,
        )))
    };

    inbound_tx.send(parentless_reply("stale")).unwrap();

    let originator = Originator {
        zmq_identities: Vec::new(),
        header: JupyterHeader::create(
            String::from("execute_request"),
            session.session_id.clone(),
            session.username.clone(),
        ),
        metadata: json!({}),
    };
    request_tx
        .send(StdInRequest::Input(ShellInputRequest {
            originator,
            request: InputRequest {
                prompt: String::from("> "),
                password: false,
            },
        }))
        .unwrap();

    let timeout = Duration::from_secs(10);
    let OutboundMessage::StdIn(Message::InputRequest(_)) =
        outbound_rx.recv_timeout(timeout).unwrap()
    else {
        panic!("Expected an input request");
    };

    inbound_tx.send(parentless_reply("fresh")).unwrap();
    assert_eq!(
        reply_rx.recv_timeout(timeout).unwrap().unwrap().value,
        "fresh"
    );
    assert!(reply_rx.recv_timeout(Duration::from_millis(100)).is_err());

    // Disconnecting the request channel shuts the listener down
    drop(request_tx);
    listener.join().unwrap();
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
