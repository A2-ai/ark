//
// log_content.rs
//
// Copyright (C) 2026 by Posit Software, PBC
//
//

//! The log carries the types and ids of Jupyter messages, never their content
//! (executed code, input values, comm payloads) nor the connection file's
//! signing key. The log is captured from both `log` records and `tracing`
//! spans and events, on every thread.

use amalthea::comm::base_comm::JsonRpcReply;
use amalthea::comm::base_comm::JsonRpcResult;
use amalthea::comm::comm_channel::CommMsg;
use amalthea::comm::event::CommEvent;
use amalthea::comm::help_comm::HelpBackendRequest;
use amalthea::comm::help_comm::ShowHelpTopicParams;
use amalthea::fixtures::dummy_frontend::ExecuteRequestOptions;
use amalthea::socket::comm::CommOutgoingTx;
use amalthea::socket::iopub::IOPubMessage;
use amalthea::wire::jupyter_message::Message;
use amalthea::wire::status::ExecutionState;
use ark::comm_handler::CommHandler;
use ark::comm_handler::CommHandlerContext;
use ark::help::r_help::RHelp;
use ark::r_task::r_task;
use ark_test::dummy_jupyter_header;
use ark_test::DummyArkFrontend;
use ark_test::IOPubReceiverExt;
use assert_matches::assert_matches;
use crossbeam::channel::bounded;

const CONNECTION_KEY: &str = "connection-key-5b2e81";
const REGISTRATION_KEY: &str = "registration-key-9a4c07";
const CODE: &str = "code-marker-71d3";
const PASSWORD: &str = "password-marker-c84f";
const RPC_PROMPT: &str = "rpc-prompt-marker-5a1d";
const RPC_PASSWORD: &str = "rpc-password-marker-2e6b";
const URL: &str = "url-marker-3b70";
const COMM_CODE: &str = "comm-marker-0f95";
const COMM_ERROR: &str = "comm-error-marker-d612";
const HELP_TOPIC: &str = "help_marker_8c3e";
const NUL_REPLY: &str = "nul-marker-47a9";
const DIR: &str = "dir-marker-6f18";

fn install_captures() {
    ark_test::install_log_capture();
    ark_test::install_trace_capture();
}

/// Asserts that no captured line holds any of `secrets`, and lists the lines
/// that do.
#[track_caller]
fn assert_no_leaks(logs: &[String], secrets: &[&str]) {
    let leaks: Vec<(&str, &String)> = secrets
        .iter()
        .flat_map(|&secret| {
            logs.iter()
                .filter(move |line| line.contains(secret))
                .map(move |line| (secret, line))
        })
        .collect();
    assert_eq!(leaks, Vec::<(&str, &String)>::new());
}

/// Asserts that some captured line holds each of `parts`.
#[track_caller]
fn assert_logged(logs: &[String], parts: &[&str]) {
    let found = logs
        .iter()
        .any(|line| parts.iter().all(|part| line.contains(part)));
    assert_eq!((parts, found), (parts, true));
}

/// Reads a connection file and a registration file, each with a signing key,
/// as `ark --connection_file` does at start-up.
fn read_connection_files() {
    let dir = tempfile::tempdir().unwrap();

    let connection_file = dir.path().join("connection.json");
    let connection = serde_json::json!({
        "control_port": 50001,
        "shell_port": 50002,
        "stdin_port": 50003,
        "iopub_port": 50004,
        "hb_port": 50005,
        "transport": "tcp",
        "signature_scheme": "hmac-sha256",
        "ip": "127.0.0.1",
        "key": CONNECTION_KEY,
    });
    std::fs::write(&connection_file, connection.to_string()).unwrap();
    let (connection, _) = amalthea::kernel::read_connection(connection_file.to_str().unwrap());
    assert_eq!(connection.key, CONNECTION_KEY);

    let registration_file = dir.path().join("registration.json");
    let registration = serde_json::json!({
        "transport": "tcp",
        "signature_scheme": "hmac-sha256",
        "ip": "127.0.0.1",
        "key": REGISTRATION_KEY,
        "registration_port": 50006,
    });
    std::fs::write(&registration_file, registration.to_string()).unwrap();
    let (connection, registration) =
        amalthea::kernel::read_connection(registration_file.to_str().unwrap());
    assert_eq!(connection.key, REGISTRATION_KEY);
    assert!(registration.is_some());
}

fn stdin_options() -> ExecuteRequestOptions {
    ExecuteRequestOptions {
        allow_stdin: true,
        ..Default::default()
    }
}

#[test]
fn test_log_holds_ids_not_content_or_key() {
    install_captures();

    read_connection_files();

    let frontend = DummyArkFrontend::lock();

    // An execute request whose `input_reply` carries a password, which the
    // code then uses as the prompt of a second `readline()`
    let code = format!("# {CODE}\nx <- readline('Password: ')\nreadline(x)");
    let execute_id = frontend.send_execute_request(&code, stdin_options());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();
    let (request, _prompt) = frontend.recv_stdin_input_request_with_header();
    let input_reply_id = frontend.send_stdin_input_reply_to(&request, String::from(PASSWORD));
    let (request, prompt) = frontend.recv_stdin_input_request_with_header();
    assert_eq!(prompt, PASSWORD);
    frontend.send_stdin_input_reply_to(&request, String::from("second"));
    assert_eq!(frontend.recv_iopub_execute_result(), "[1] \"second\"");
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();

    // A password asked through the UI comm, answered on StdIn
    let comm_id = frontend.open_ui_comm();
    let code = format!("invisible(.ps.ui.askForPassword('{RPC_PROMPT}'))");
    let ask_id = frontend.send_execute_request(&code, stdin_options());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();
    let request = assert_matches!(frontend.recv_stdin(), Message::CommRequest(msg) => msg.header);
    let rpc_reply_id = frontend.send_stdin_reply_to(
        &request,
        JsonRpcReply::Result(JsonRpcResult {
            result: serde_json::Value::from(RPC_PASSWORD),
        }),
    );
    frontend.recv_ui_prompt_state(&comm_id);
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();

    // A URL opened by R, sent to the frontend as a `show_url` event
    let code = format!("invisible(browseURL('https://example.com/?token={URL}'))");
    frontend.send_execute_request(&code, stdin_options());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();
    let event = frontend.recv_iopub_comm_msg_message();
    assert_eq!(event.content.data["method"], "show_url");
    frontend.recv_ui_prompt_state(&comm_id);
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();

    // A comm message whose payload carries code
    let data = serde_json::json!({
        "method": "evaluate_code",
        "params": { "code": format!("'{COMM_CODE}'") },
        "id": "eval-rpc",
    });
    let comm_msg_id = frontend.send_shell_comm_msg(comm_id.clone(), data);
    frontend.recv_iopub_busy();
    let reply = frontend.recv_iopub_comm_msg();
    assert_eq!(reply.comm_id, comm_id);
    assert!(reply.data.to_string().contains(COMM_CODE));
    frontend.recv_iopub_idle();

    // A comm request whose handler fails with an R error quoting its code.
    // The error reaches the frontend in full.
    let data = serde_json::json!({
        "method": "evaluate_code",
        "params": { "code": format!("stop('{COMM_ERROR}')") },
        "id": "eval-error-rpc",
    });
    frontend.send_shell_comm_msg(comm_id.clone(), data);
    frontend.recv_iopub_busy();
    let reply = frontend.recv_iopub_comm_msg();
    assert!(reply.data.to_string().contains(COMM_ERROR));
    frontend.recv_iopub_idle();

    let logs = ark_test::captured_logs();

    assert_no_leaks(&logs, &[
        CONNECTION_KEY,
        REGISTRATION_KEY,
        CODE,
        PASSWORD,
        RPC_PROMPT,
        RPC_PASSWORD,
        URL,
        COMM_CODE,
        COMM_ERROR,
    ]);

    // Positive controls: spans created on the kernel's threads are captured
    // with their fields
    assert_logged(&logs, &["span comm handler;", "name=\"positron.ui\""]);
    assert_logged(&logs, &["span browseURL;", "url="]);
    assert_logged(&logs, &["Failed to process positron.ui request"]);

    // The kernel's own lines name each message it received. (The log also
    // holds this frontend's lines, as it runs in the same process.)
    for line in [
        format!("Received shell request: `execute_request` {execute_id} "),
        format!("Received `input_reply` {input_reply_id} on StdIn"),
        format!("Received shell request: `execute_request` {ask_id} "),
        format!("Received `rpc_reply` {rpc_reply_id} on StdIn"),
        format!("Received shell request: `comm_msg` {comm_msg_id} "),
    ] {
        assert_logged(&logs, &[line.as_str()]);
    }
}

/// A help topic is an R expression when it holds `$` or `@`. Neither the
/// topic nor the error of evaluating it is logged.
#[test]
fn test_log_holds_no_help_topic() {
    install_captures();

    let topic = format!("{HELP_TOPIC}$x");
    let data = serde_json::to_value(HelpBackendRequest::ShowHelpTopic(ShowHelpTopicParams {
        topic,
        package_name: None,
    }))
    .unwrap();
    let msg = CommMsg::Rpc {
        id: String::from("help-rpc"),
        parent_header: dummy_jupyter_header(),
        data,
    };

    let (iopub_tx, iopub_rx) = bounded::<IOPubMessage>(10);
    r_task(move || {
        let outgoing_tx = CommOutgoingTx::new(String::from("help-comm"), iopub_tx);
        let (comm_event_tx, _) = bounded::<CommEvent>(10);
        let ctx = CommHandlerContext::new(outgoing_tx, comm_event_tx);
        RHelp::default().handle_msg(msg, &ctx);
    });
    let reply = iopub_rx.recv_comm_msg();
    assert_matches!(reply, CommMsg::Rpc { .. });

    let logs = ark_test::captured_logs();
    assert_no_leaks(&logs, &[HELP_TOPIC]);
    assert_logged(&logs, &["span show_help_topic;"]);
    assert_logged(&logs, &["Could not parse/eval help topic expression"]);
}

/// An `input_reply` holding a NUL can't be passed on to R. It is an R error
/// that does not quote the reply, and the session goes on.
#[test]
fn test_input_reply_with_nul_is_an_error_without_content() {
    install_captures();
    let frontend = DummyArkFrontend::lock();

    let execute_id = frontend.send_execute_request("readline('> ')", stdin_options());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();
    let (request, _prompt) = frontend.recv_stdin_input_request_with_header();
    frontend.send_stdin_input_reply_to(&request, format!("{NUL_REPLY}\u{0}"));
    let evalue = frontend.recv_iopub_execute_error();
    assert!(evalue.contains("NUL"));
    assert!(!evalue.contains(NUL_REPLY));
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply_exception();

    frontend.send_execute_request("1 + 1", stdin_options());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();
    assert_eq!(frontend.recv_iopub_execute_result(), "[1] 2");
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();

    let logs = ark_test::captured_logs();
    assert_no_leaks(&logs, &[NUL_REPLY]);
    assert_logged(&logs, &[&format!(
        "Received shell request: `execute_request` {execute_id} "
    )]);
}

/// `file.choose()` from an idle callback has no request to send its
/// `select_file` request with. The error, which names the working directory
/// (the dialog's default directory), is returned but not logged.
#[cfg(unix)]
#[test]
fn test_log_holds_no_file_dialog_request() {
    install_captures();
    let frontend = DummyArkFrontend::lock();
    if !frontend.is_installed("later") {
        return;
    }
    let comm_id = frontend.open_ui_comm();

    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join(DIR);
    std::fs::create_dir(&dir).unwrap();
    let dir = dir.to_str().unwrap().replace('\\', "/");

    let code =
        format!("setwd('{dir}')\nlater::later(function() try(file.choose(), silent = TRUE), 0)");
    frontend.send_execute_request(&code, ExecuteRequestOptions::default());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();
    // UI comm events (`working_directory`, `prompt_state`) until Idle
    loop {
        match frontend.recv_iopub() {
            Message::CommMsg(msg) => assert_eq!(msg.content.comm_id, comm_id),
            Message::Status(msg) => {
                assert_eq!(msg.content.execution_state, ExecutionState::Idle);
                break;
            },
            other => panic!("Unexpected message {other:?}"),
        }
    }
    frontend.recv_shell_execute_reply();

    ark_test::wait_for_captured_log("Can't show file dialog", std::time::Duration::from_secs(10));

    let logs = ark_test::captured_logs();
    assert_no_leaks(&logs, &[DIR]);
}

#[test]
fn test_rejected_global_options_do_not_log_values() {
    install_captures();
    for json in [
        r#"["option-marker"]"#,
        r#"{"example":{"value":"option-marker"}}"#,
    ] {
        assert!(ark::global_options::parse_global_options(json).is_empty());
    }
    let logs = ark_test::captured_logs();
    assert_logged(&logs, &["Ignoring", "--global-options"]);
    assert_no_leaks(&logs, &["option-marker"]);
}
