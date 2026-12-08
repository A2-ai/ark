//
// ui_event_parent.rs
//
// Copyright (C) 2026 by Posit Software, PBC
//
//

//! Parent headers of the events Ark sends on the UI comm on its own initiative
//! (e.g. `show_url`, `open_editor`).

use amalthea::fixtures::dummy_frontend::ExecuteRequestOptions;
use amalthea::wire::comm_msg::CommWireMsg;
use amalthea::wire::jupyter_message::JupyterMessage;
use ark_test::DummyArkFrontend;

fn parent_id(msg: &JupyterMessage<CommWireMsg>) -> Option<&str> {
    msg.parent_header
        .as_ref()
        .map(|header| header.msg_id.as_str())
}

#[track_caller]
fn assert_show_url(msg: &JupyterMessage<CommWireMsg>, comm_id: &str, url: &str) {
    assert_eq!(msg.content.comm_id, comm_id);
    assert_eq!(msg.content.data["method"], "show_url");
    assert_eq!(msg.content.data["params"]["url"], url);
}

/// An event raised by the request's own code names that request as its parent.
/// Other comm messages of the same execution (`prompt_state`) are unchanged.
#[test]
fn test_ui_event_parent_is_execute_request() {
    let frontend = DummyArkFrontend::lock();
    let comm_id = frontend.open_ui_comm();

    let code = "invisible(.ps.ui.showUrl('https://example.com/own'))";
    let request_id = frontend.send_execute_request(code, ExecuteRequestOptions::default());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();

    let event = frontend.recv_iopub_comm_msg_message();
    assert_show_url(&event, &comm_id, "https://example.com/own");
    assert_eq!(parent_id(&event), Some(request_id.as_str()));

    let prompt_state = frontend.recv_iopub_comm_msg_message();
    assert_eq!(prompt_state.content.comm_id, comm_id);
    assert_eq!(prompt_state.content.data["method"], "prompt_state");
    assert_eq!(parent_id(&prompt_state), None);

    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();
}

/// Each request's events name that request, not an earlier one.
#[test]
fn test_ui_event_parent_follows_each_request() {
    let frontend = DummyArkFrontend::lock();
    let comm_id = frontend.open_ui_comm();

    for url in ["https://example.com/1", "https://example.com/2"] {
        let code = format!("invisible(.ps.ui.showUrl('{url}'))");
        let request_id = frontend.send_execute_request(&code, ExecuteRequestOptions::default());
        frontend.recv_iopub_busy();
        frontend.recv_iopub_execute_input();

        let event = frontend.recv_iopub_comm_msg_message();
        assert_show_url(&event, &comm_id, url);
        assert_eq!(parent_id(&event), Some(request_id.as_str()));

        frontend.recv_ui_prompt_state(&comm_id);
        frontend.recv_iopub_idle();
        frontend.recv_shell_execute_reply();
    }
}

/// An event raised outside any execution (here from a session hook run by a
/// `comm_msg`) has no parent. The `comm_msg` request is not an execution.
#[test]
fn test_ui_event_parent_none_outside_execution() {
    let frontend = DummyArkFrontend::lock();
    let comm_id = frontend.open_ui_comm();

    frontend.send_execute_request(
        "setHook('positron.session_init', function(start_type) .ps.ui.showUrl('https://example.com/hook'))",
        ExecuteRequestOptions::default(),
    );
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();
    frontend.recv_ui_prompt_state(&comm_id);
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();

    let data = serde_json::json!({
        "method": "frontend_ready",
        "params": { "start_type": "new" },
    });
    frontend.send_shell_comm_msg(String::from(&comm_id), data);
    frontend.recv_iopub_busy();

    let event = frontend.recv_iopub_comm_msg_message();
    assert_show_url(&event, &comm_id, "https://example.com/hook");
    assert_eq!(parent_id(&event), None);

    frontend.recv_iopub_idle();
}

/// An RPC reply on the UI comm still names the `comm_msg` request it answers.
#[test]
fn test_ui_comm_rpc_reply_parent_unchanged() {
    let frontend = DummyArkFrontend::lock();
    let comm_id = frontend.open_ui_comm();

    let data = serde_json::json!({
        "jsonrpc": "2.0",
        "id": "rpc-1",
        "method": "call_method",
        "params": { "method": "setConsoleWidth", "params": [100] },
    });
    let request_id = frontend.send_shell_comm_msg(String::from(&comm_id), data);
    frontend.recv_iopub_busy();

    let reply = frontend.recv_iopub_comm_msg_message();
    assert_eq!(reply.content.comm_id, comm_id);
    assert!(reply.content.data.get("result").is_some());
    assert_eq!(parent_id(&reply), Some(request_id.as_str()));

    frontend.recv_iopub_idle();
}

/// A task callback runs after each top-level expression of the request. Ark
/// can't tell it apart from the request's own code, so its events name the
/// request. This pins that limit.
#[test]
fn test_ui_event_parent_task_callback_names_request() {
    let frontend = DummyArkFrontend::lock();
    let comm_id = frontend.open_ui_comm();

    let code = "invisible(addTaskCallback(function(...) { .ps.ui.showUrl('https://example.com/task'); FALSE }))";
    let request_id = frontend.send_execute_request(code, ExecuteRequestOptions::default());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();

    let event = frontend.recv_iopub_comm_msg_message();
    assert_show_url(&event, &comm_id, "https://example.com/task");
    assert_eq!(parent_id(&event), Some(request_id.as_str()));

    frontend.recv_ui_prompt_state(&comm_id);
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();
}

/// `later` runs its callbacks only once R is back at top level, so one that
/// is due while the request is still running (here during `Sys.sleep()`)
/// fires after the request completes, between executions, and has no parent.
#[test]
fn test_ui_event_parent_none_for_later_callback() {
    let frontend = DummyArkFrontend::lock();
    if !frontend.is_installed("later") {
        return;
    }
    let comm_id = frontend.open_ui_comm();

    let code = "later::later(function() .ps.ui.showUrl('https://example.com/later'), 0)
Sys.sleep(0.5)";
    frontend.send_execute_request(code, ExecuteRequestOptions::default());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();
    frontend.recv_ui_prompt_state(&comm_id);
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();

    let event = frontend.recv_iopub_comm_msg_message();
    assert_show_url(&event, &comm_id, "https://example.com/later");
    assert_eq!(parent_id(&event), None);
}

/// `later::run_now()` called by the request's code runs due callbacks as part
/// of that code, so their events name the request.
#[test]
fn test_ui_event_parent_later_run_now_names_request() {
    let frontend = DummyArkFrontend::lock();
    if !frontend.is_installed("later") {
        return;
    }
    let comm_id = frontend.open_ui_comm();

    let code = "later::later(function() .ps.ui.showUrl('https://example.com/run-now'), 0)
invisible(later::run_now())";
    let request_id = frontend.send_execute_request(code, ExecuteRequestOptions::default());
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();

    let event = frontend.recv_iopub_comm_msg_message();
    assert_show_url(&event, &comm_id, "https://example.com/run-now");
    assert_eq!(parent_id(&event), Some(request_id.as_str()));

    frontend.recv_ui_prompt_state(&comm_id);
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();
}

/// An event raised after `readline()` returns is still the request's own code
/// and names the request.
#[test]
fn test_ui_event_parent_after_input_request() {
    let frontend = DummyArkFrontend::lock();
    let comm_id = frontend.open_ui_comm();

    let options = ExecuteRequestOptions {
        allow_stdin: true,
        ..Default::default()
    };
    let code = "invisible(.ps.ui.showUrl(readline('URL? ')))";
    let request_id = frontend.send_execute_request(code, options);
    frontend.recv_iopub_busy();
    frontend.recv_iopub_execute_input();

    assert_eq!(frontend.recv_stdin_input_request(), "URL? ");
    frontend.send_stdin_input_reply(String::from("https://example.com/typed"));

    let event = frontend.recv_iopub_comm_msg_message();
    assert_show_url(&event, &comm_id, "https://example.com/typed");
    assert_eq!(parent_id(&event), Some(request_id.as_str()));

    frontend.recv_ui_prompt_state(&comm_id);
    frontend.recv_iopub_idle();
    frontend.recv_shell_execute_reply();
}
