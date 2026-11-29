//! The connector's log file: a link that stops for good says so there, with the reason, so it can
//! be read after the fact. An app started from a launcher has nowhere else to say it. In a test
//! binary of its own, since the file is set once for the whole process.

use std::sync::Arc;
use std::time::{Duration, Instant};

use remote_host::{Access, AccessError, AccessFuture, Connector, Serving, Status};
use remote_proto::HostId;
use yardsort_core::remote::serve::Context;

/// Credentials the server no longer takes.
struct SignedOut;

impl Access for SignedOut {
    fn access(&self) -> AccessFuture<'_> {
        Box::pin(async {
            Err(AccessError::SignedOut(
                "This computer was signed out at the server.".into(),
            ))
        })
    }
}

/// Never reached: no link opens.
struct Nothing;

impl Serving for Nothing {
    fn with(&self, _: &mut dyn FnMut(&Context<'_>)) {}
}

#[tokio::test]
async fn a_link_that_stops_for_good_says_why_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("remote.log");
    remote_host::log::write_to(path.clone());

    let connector = Connector::start(
        HostId::new("host-test").unwrap(),
        Arc::new(SignedOut),
        Arc::new(Nothing),
    );
    let start = Instant::now();
    while !matches!(connector.status(), Status::Stopped { .. }) {
        assert!(start.elapsed() < Duration::from_secs(10), "it did not stop");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    connector.stop().await;

    let text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(
        lines[0].ends_with("Z remote: connecting to the relay as host host-test"),
        "{text}"
    );
    assert!(
        lines[1].ends_with(
            "Z remote: not connecting to the relay again: This computer was signed out at the server."
        ),
        "{text}"
    );
}
