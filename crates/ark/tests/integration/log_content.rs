//
// log_content.rs
//
// Copyright (C) 2026 by Posit Software, PBC
//
//

//! The log carries the types and ids of Jupyter messages, never their content
//! (executed code, input values, comm payloads) nor the connection file's
//! signing key.

use amalthea::comm::base_comm::JsonRpcReply;
use amalthea::comm::base_comm::JsonRpcResult;
use amalthea::fixtures::dummy_frontend::ExecuteRequestOptions;
use amalthea::wire::jupyter_message::Message;
use ark_test::DummyArkFrontend;
use assert_matches::assert_matches;

const CONNECTION_KEY: &str = "connection-key-5b2e81";
const REGISTRATION_KEY: &str = "registration-key-9a4c07";
const CODE: &str = "code-marker-71d3";
const PASSWORD: &str = "password-marker-c84f";
const RPC_PROMPT: &str = "rpc-prompt-marker-5a1d";
const RPC_PASSWORD: &str = "rpc-password-marker-2e6b";
const COMM_CODE: &str = "comm-marker-0f95";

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

#[test]
fn test_log_holds_ids_not_content_or_key() {
    ark_test::install_log_capture();

    read_connection_files();

    let frontend = DummyArkFrontend::lock();
    let options = || ExecuteRequestOptions {
        allow_stdin: true,
        ..Default::default()
    };

    // An execute request whose `input_reply` carries a password
    let code = format!("# {CODE}\nreadline('Password: ')");
    let execute_id = frontend.send_execute_request(&code, options());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();
    let (request, _prompt) = frontend.recv_stdin_input_request_with_header();
    let input_reply_id = frontend.send_stdin_input_reply_to(&request, String::from(PASSWORD));
    assert_eq!(
        frontend.recv_iopub_execute_result(),
        format!("[1] \"{PASSWORD}\"")
    );
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();

    // A password asked through the UI comm, answered on StdIn
    let comm_id = frontend.open_ui_comm();
    let code = format!("invisible(.ps.ui.askForPassword('{RPC_PROMPT}'))");
    let ask_id = frontend.send_execute_request(&code, options());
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

    let logs = ark_test::captured_logs();
    let log = logs.join("\n");

    let secrets = [
        CONNECTION_KEY,
        REGISTRATION_KEY,
        CODE,
        PASSWORD,
        RPC_PROMPT,
        RPC_PASSWORD,
        COMM_CODE,
    ];
    let leaks: Vec<(&str, &String)> = secrets
        .iter()
        .flat_map(|&secret| {
            logs.iter()
                .filter(move |line| line.contains(secret))
                .map(move |line| (secret, line))
        })
        .collect();
    assert_eq!(leaks, Vec::<(&str, &String)>::new());

    // The kernel's own lines name each message it received. (The log also
    // holds this frontend's lines, as it runs in the same process.)
    for line in [
        format!("Received shell request: `execute_request` {execute_id} "),
        format!("Received `input_reply` {input_reply_id} on StdIn"),
        format!("Received shell request: `execute_request` {ask_id} "),
        format!("Received `rpc_reply` {rpc_reply_id} on StdIn"),
        format!("Received shell request: `comm_msg` {comm_msg_id} "),
    ] {
        assert_eq!((line.as_str(), log.contains(&line)), (line.as_str(), true));
    }
}
