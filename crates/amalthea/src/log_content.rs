/*
 * log_content.rs
 *
 * Copyright (C) 2026 Posit Software, PBC. All rights reserved.
 *
 */

//! What the log says about the messages the kernel handles.
//!
//! Log lines about Jupyter messages carry the message type, its `msg_id`, its
//! parent's `msg_id` and the size of its content, never the content itself:
//! not the code of an `execute_request`, not the value of an `input_reply`
//! (which may be a password typed at a prompt), not comm payloads. The signing
//! key of the connection file is never logged.
//!
//! For debugging, setting the environment variable `ARK_UNSAFE_LOG_CONTENT=1`
//! adds message content to these log lines. This is unsafe: the log then holds
//! everything sent to and from the kernel, including secrets typed at a
//! prompt. It is off by default. The signing key stays out of the log either
//! way.

use std::fmt;
use std::sync::OnceLock;

use serde::Serialize;

use crate::wire::header::JupyterHeader;

/// The environment variable that adds message content to the log. Unsafe, see
/// the module documentation.
pub const UNSAFE_LOG_CONTENT_VAR: &str = "ARK_UNSAFE_LOG_CONTENT";

/// Whether message content is added to the log (`ARK_UNSAFE_LOG_CONTENT` set
/// to `1` or `true`). Read once per process.
pub fn unsafe_log_content() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var(UNSAFE_LOG_CONTENT_VAR)
            .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
    })
}

/// The size of `value` serialized as JSON, in bytes.
pub fn json_size<T: Serialize + ?Sized>(value: &T) -> usize {
    struct Count(usize);

    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len();
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut count = Count(0);
    match serde_json::to_writer(&mut count, value) {
        Ok(()) => count.0,
        Err(_) => 0,
    }
}

/// The JSON-RPC `method` of a comm payload, if it names one. A method name is
/// not content and may be logged.
pub fn json_rpc_method(data: &serde_json::Value) -> Option<&str> {
    data.get("method").and_then(serde_json::Value::as_str)
}

/// Message content in a log line: its JSON size, e.g. `<42 bytes>`, or the
/// content itself when `ARK_UNSAFE_LOG_CONTENT` is set.
pub struct Content<'a, T: ?Sized>(pub &'a T);

impl<T: Serialize + fmt::Debug + ?Sized> Content<'_, T> {
    fn write(&self, f: &mut fmt::Formatter<'_>, show: bool) -> fmt::Result {
        if show {
            write!(f, "{:?}", self.0)
        } else {
            write!(f, "<{} bytes>", json_size(self.0))
        }
    }
}

impl<T: Serialize + fmt::Debug + ?Sized> fmt::Display for Content<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write(f, unsafe_log_content())
    }
}

impl<T: Serialize + fmt::Debug + ?Sized> fmt::Debug for Content<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// A value in a log line that is only shown when `ARK_UNSAFE_LOG_CONTENT` is
/// set, and is `<redacted>` otherwise. For values that can't report a size.
pub struct Redacted<'a, T: ?Sized>(pub &'a T);

impl<T: fmt::Debug + ?Sized> fmt::Display for Redacted<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if unsafe_log_content() {
            write!(f, "{:?}", self.0)
        } else {
            f.write_str("<redacted>")
        }
    }
}

impl<T: fmt::Debug + ?Sized> fmt::Debug for Redacted<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// A Jupyter message in a log line: its type, `msg_id`, parent `msg_id` and
/// content size, e.g. `` `execute_request` 1234 (parent none), content <42 bytes> ``.
pub struct MessageSummary<'a, T: ?Sized> {
    pub header: &'a JupyterHeader,
    pub parent_header: Option<&'a JupyterHeader>,
    pub content: &'a T,
}

impl<T: Serialize + fmt::Debug + ?Sized> MessageSummary<'_, T> {
    fn write(&self, f: &mut fmt::Formatter<'_>, show: bool) -> fmt::Result {
        let msg_type = &self.header.msg_type;
        let msg_id = &self.header.msg_id;
        write!(f, "`{msg_type}` {msg_id} (parent ")?;
        match self.parent_header {
            Some(parent) => f.write_str(&parent.msg_id)?,
            None => f.write_str("none")?,
        }
        f.write_str("), content ")?;
        Content(self.content).write(f, show)
    }
}

impl<T: Serialize + fmt::Debug + ?Sized> fmt::Display for MessageSummary<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.write(f, unsafe_log_content())
    }
}

#[cfg(test)]
mod tests {
    use std::fmt;

    use serde_json::json;

    use super::*;

    struct Show<F>(F);

    impl<F: Fn(&mut fmt::Formatter<'_>) -> fmt::Result> fmt::Display for Show<F> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            (self.0)(f)
        }
    }

    fn header(msg_type: &str, msg_id: &str) -> JupyterHeader {
        JupyterHeader {
            msg_id: String::from(msg_id),
            session: String::from("session"),
            username: String::from("user"),
            date: String::from("2026-01-01T00:00:00Z"),
            msg_type: String::from(msg_type),
            version: String::from("5.3"),
        }
    }

    #[test]
    fn test_summary_without_content() {
        let header = header("input_reply", "reply-1");
        let parent = self::header("input_request", "request-1");
        let content = json!({ "value": "hunter2" });
        let summary = MessageSummary {
            header: &header,
            parent_header: Some(&parent),
            content: &content,
        };

        let line = Show(|f: &mut fmt::Formatter<'_>| summary.write(f, false)).to_string();
        assert_eq!(
            line,
            "`input_reply` reply-1 (parent request-1), content <19 bytes>"
        );
    }

    #[test]
    fn test_summary_with_content() {
        let header = header("execute_request", "request-1");
        let content = json!({ "code": "1 + 1" });
        let summary = MessageSummary {
            header: &header,
            parent_header: None,
            content: &content,
        };

        let line = Show(|f: &mut fmt::Formatter<'_>| summary.write(f, true)).to_string();
        assert_eq!(
            line,
            "`execute_request` request-1 (parent none), content Object {\"code\": String(\"1 + 1\")}"
        );
    }

    #[test]
    fn test_content_is_off_by_default() {
        // nextest runs each test in its own process, without the variable
        assert!(!unsafe_log_content());
        assert_eq!(Content("hunter2").to_string(), "<9 bytes>");
        assert_eq!(Redacted(&"hunter2").to_string(), "<redacted>");
    }
}
