//
// pause_points.rs
//
// Copyright (C) 2026 Posit Software, PBC. All rights reserved.
//
//

//! Test-only points where the R thread can be held until a test lets it go.
//! They let a test line up an event, such as an interrupt, with a step of
//! the R thread that is otherwise too short to aim at.

use std::sync::Mutex;
use std::time::Duration;

use crossbeam::channel::bounded;
use crossbeam::channel::Receiver;
use crossbeam::channel::Sender;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PausePoint {
    /// In `Console::request_input()`, once the input request is prepared and
    /// before it is handed to StdIn
    InputRequest,

    /// In `UiComm::call_frontend_method_interruptible()`, before the request
    /// is handed to StdIn
    FrontendRequest,
}

struct Armed {
    point: PausePoint,
    reached_tx: Sender<()>,
    release_rx: Receiver<()>,
}

static ARMED: Mutex<Option<Armed>> = Mutex::new(None);

/// A paused point, armed by `arm()`. Dropping it lets the R thread go on.
pub struct Pause {
    reached_rx: Receiver<()>,
    _release_tx: Sender<()>,
}

/// Arms `point`: the next time the R thread reaches it, the R thread waits
/// there until the returned `Pause` is dropped.
pub fn arm(point: PausePoint) -> Pause {
    let (reached_tx, reached_rx) = bounded(1);
    let (release_tx, release_rx) = bounded(0);
    *ARMED.lock().unwrap() = Some(Armed {
        point,
        reached_tx,
        release_rx,
    });
    Pause {
        reached_rx,
        _release_tx: release_tx,
    }
}

impl Pause {
    /// Waits until the R thread has reached the point and is held there
    #[track_caller]
    pub fn wait_reached(&self) {
        self.reached_rx
            .recv_timeout(Duration::from_secs(30))
            .expect("The R thread should reach the pause point");
    }
}

/// Holds the R thread at `point` if a test has armed it
pub(crate) fn pause(point: PausePoint) {
    let armed = {
        let mut armed = ARMED.lock().unwrap();
        match armed.as_ref() {
            Some(armed_point) if armed_point.point == point => armed.take(),
            _ => None,
        }
    };
    let Some(armed) = armed else {
        return;
    };

    let _ = armed.reached_tx.send(());

    // Returns when the test drops its `Pause`
    let _ = armed.release_rx.recv();
}
