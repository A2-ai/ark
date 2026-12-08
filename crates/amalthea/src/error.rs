/*
 * error.rs
 *
 * Copyright (C) 2022 Posit Software, PBC. All rights reserved.
 *
 */

use std::fmt;
use std::sync::mpsc::SendError;

use crate::log_content::Content;
use crate::log_content::Redacted;
use crate::wire::exception::Exception;
use crate::wire::jupyter_message::Message;

/// Type representing all errors that can occur inside the Amalthea implementation.
///
/// Errors are logged, so their `Display` and `Debug` show the size of the
/// message content they carry, not the content itself (see
/// [`crate::log_content`]), and never show the signing key.
pub enum Error {
    MissingDelimiter,
    InsufficientParts(usize, usize),
    InvalidHmac(Vec<u8>, hex::FromHexError),
    BadSignature(Vec<u8>, hmac::digest::MacError),
    Utf8Error(String, Vec<u8>, std::str::Utf8Error),
    JsonParseError(String, String, serde_json::Error),
    InvalidPart(String, serde_json::Value, serde_json::Error),
    InvalidMessage(String, serde_json::Value, serde_json::Error),
    CannotSerialize(serde_json::Error),
    UnknownMessageType(String),
    NoInstallDir,
    CreateDirFailed(std::io::Error),
    JsonSerializeSpecFailed(serde_json::Error),
    CreateSpecFailed(std::io::Error),
    WriteSpecFailed(std::io::Error),
    HmacKeyInvalid(String, hmac::digest::InvalidLength),
    CreateSocketFailed(String, zmq::Error),
    SocketBindError(String, String, zmq::Error),
    SocketConnectError(String, String, zmq::Error),
    UnsupportedSocketType(zmq::SocketType),
    UnsupportedMessage(Box<Message>, String),
    SendError(String),
    ReceiveError(String),
    ZmqError(String, zmq::Error),
    CannotLockSocket(String, String),
    SysError(String, String),
    UnknownCommName(String),
    UnknownCommId(String),
    InvalidCommMessage(String, String, String),
    InvalidConsoleInput(String),
    Anyhow(anyhow::Error),
    ShellErrorReply(Exception),
    /// Execute errors also include the execution count
    ShellErrorExecuteReply(Exception, u32),
}

impl std::error::Error for Error {}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::MissingDelimiter => {
                write!(
                    f,
                    "ZeroMQ message did not include expected <IDS|MSG> delimiter"
                )
            },
            Error::InsufficientParts(found, expected) => {
                write!(
                    f,
                    "ZeroMQ message did not contain sufficient parts (found {}, expected {})",
                    found, expected
                )
            },
            // The signature, and the hex error that may quote one of its
            // characters, are not shown
            Error::InvalidHmac(data, _err) => {
                write!(
                    f,
                    "ZeroMQ message HMAC signature ({} bytes) is not a valid hexadecimal value",
                    data.len()
                )
            },
            Error::BadSignature(sig, _err) => {
                write!(
                    f,
                    "ZeroMQ message HMAC signature ({} bytes) is incorrect",
                    sig.len()
                )
            },
            Error::Utf8Error(part, data, err) => {
                write!(
                    f,
                    "Message part '{}' was not valid UTF-8: {} (raw: {})",
                    part,
                    err,
                    Content(data)
                )
            },
            // A JSON error may quote the content, so it is redacted too
            Error::JsonParseError(part, str, err) => {
                write!(
                    f,
                    "Message part '{}' is invalid JSON: {} (raw: {})",
                    part,
                    Redacted(err),
                    Content(str)
                )
            },
            Error::InvalidPart(part, json, err) => {
                write!(
                    f,
                    "Message part '{}' does not match schema: {} (raw: {})",
                    part,
                    Redacted(err),
                    Content(json)
                )
            },
            Error::InvalidMessage(kind, json, err) => {
                write!(
                    f,
                    "Invalid '{}' message: {} (raw: {})",
                    kind,
                    Redacted(err),
                    Content(json)
                )
            },
            Error::UnknownMessageType(kind) => {
                write!(f, "Unknown message type '{}'", kind)
            },
            Error::CannotSerialize(err) => {
                write!(f, "Cannot serialize message: {}", err)
            },
            Error::NoInstallDir => {
                write!(f, "No Jupyter installation directory found.")
            },
            Error::CreateDirFailed(err) => {
                write!(f, "Could not create directory: {}", err)
            },
            Error::JsonSerializeSpecFailed(err) => {
                write!(f, "Could not serialize kernel spec to JSON: {}", err)
            },
            Error::CreateSpecFailed(err) => {
                write!(f, "Could not create kernel spec file: {}", err)
            },
            Error::WriteSpecFailed(err) => {
                write!(f, "Could not write kernel spec file: {}", err)
            },
            Error::HmacKeyInvalid(str, err) => {
                write!(
                    f,
                    "The HMAC supplied signing key ({} bytes) cannot be used: {}",
                    str.len(),
                    err
                )
            },
            Error::CreateSocketFailed(str, err) => {
                write!(f, "Could not create ZeroMQ socket '{}': {}", str, err)
            },
            Error::SocketBindError(name, endpoint, err) => {
                write!(
                    f,
                    "Could not bind to ZeroMQ socket '{}' at '{}': {}",
                    name, endpoint, err
                )
            },
            Error::SocketConnectError(name, endpoint, err) => {
                write!(
                    f,
                    "Could not connect to ZeroMQ socket '{}' at '{}': {}",
                    name, endpoint, err
                )
            },
            Error::UnsupportedSocketType(socket_type) => {
                write!(
                    f,
                    "Attempt to create unsupported ZeroMQ socket type: {:?}",
                    socket_type
                )
            },
            Error::UnsupportedMessage(ref msg, ref socket) => {
                write!(
                    f,
                    "Unsupported message received on '{}': {}",
                    socket,
                    msg.describe()
                )
            },
            Error::SendError(err) => {
                write!(f, "{}", err)
            },
            Error::ReceiveError(err) => {
                write!(f, "{}", err)
            },
            Error::ZmqError(name, err) => {
                write!(f, "ZeroMQ protocol error on {} socket: {}", name, err)
            },
            Error::CannotLockSocket(name, op) => {
                write!(f, "Cannot lock ZeroMQ socket '{}' for {}", name, op)
            },
            Error::SysError(context, message) => {
                write!(f, "{} failed: system/libc error '{}'", context, message)
            },
            Error::UnknownCommName(target) => {
                write!(
                    f,
                    "The comm target name '{}' is not recognized or not supported.",
                    target
                )
            },
            Error::UnknownCommId(id) => {
                write!(f, "The comm id '{}' does not exist.", id)
            },
            Error::InvalidCommMessage(id, msg, err) => {
                write!(
                    f,
                    "Message {} sent to comm '{}' is invalid: {}",
                    Content(msg),
                    id,
                    Redacted(err)
                )
            },
            Error::InvalidConsoleInput(message) => {
                write!(f, "{message}")
            },
            Error::Anyhow(err) => {
                write!(f, "{err:?}")
            },
            Error::ShellErrorReply(error) => {
                write!(f, "Got an error reply on Shell: {error:?}")
            },
            Error::ShellErrorExecuteReply(error, count) => {
                write!(
                    f,
                    "Got an execute error reply on Shell for request {count}: {error:?}"
                )
            },
        }
    }
}

/// Shows the same as `Display`, so that logging an error with `{err:?}` does
/// not show the content it carries.
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl<T> From<SendError<T>> for Error {
    fn from(_err: SendError<T>) -> Self {
        // The type of what could not be sent, not its content
        Self::SendError(format!(
            "Could not send {} to channel.",
            std::any::type_name::<T>()
        ))
    }
}

#[macro_export]
macro_rules! anyhow {
    ($($rest: expr),*) => {{
        let message = anyhow::anyhow!($($rest, )*);
        $crate::error::Error::Anyhow(message)
    }}
}

#[cfg(test)]
mod tests {
    use hmac::Hmac;
    use hmac::KeyInit;
    use hmac::Mac;
    use sha2::Sha256;

    use super::Error;

    #[test]
    fn test_invalid_hmac_shows_no_signature() {
        let signature = b"5ec2e7a9zq".to_vec();
        let err = hex::decode(&signature).unwrap_err();
        let err = Error::InvalidHmac(signature, err);
        assert_eq!(
            format!("{err:?}"),
            "ZeroMQ message HMAC signature (10 bytes) is not a valid hexadecimal value"
        );
    }

    #[test]
    fn test_bad_signature_shows_no_signature() {
        let signature = hex::decode("5ec2e7a9").unwrap();
        let mac = Hmac::<Sha256>::new_from_slice(b"key").unwrap();
        let err = mac.verify_slice(&signature).unwrap_err();
        let err = Error::BadSignature(signature, err);
        assert_eq!(
            format!("{err:?}"),
            "ZeroMQ message HMAC signature (4 bytes) is incorrect"
        );
    }
}
