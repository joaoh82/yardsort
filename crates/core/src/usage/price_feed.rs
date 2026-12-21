//! Keeping the price list current: download a maintained public list of model prices, keep it
//! beside the database, and fall back to what is kept — or to the built-in table — when the
//! network is not there.
//!
//! The list is LiteLLM's `model_prices_and_context_window.json`, which its project updates as
//! vendors release models and change prices. It is asked for at most once a day, with the
//! `ETag` of the copy kept, so an unchanged list costs a few hundred bytes; after a failed
//! attempt, not again for an hour. The download runs in the background: Usage never waits for
//! it, and prices with what it has until the new list is in. The request is a plain `GET` of a
//! public file; GitHub, which serves it, sees what any download shows it — the address it came
//! from and that the client is Yardsort — and nothing about the user's usage.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::prices::{parse_litellm, Origin, Price, PriceList};

/// The maintained list prices are downloaded from.
pub const LITELLM_PRICES_URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";

/// How long a downloaded list is used before asking whether it changed.
const FRESH_MS: i64 = 24 * 60 * 60 * 1000;
/// How long to wait after a failed download before trying again.
const RETRY_MS: i64 = 60 * 60 * 1000;
/// The list is a few megabytes; anything far larger is not it.
const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Nobody waits for the download, so a slow link gets the time it needs for those megabytes.
const TIMEOUT: Duration = Duration::from_secs(5 * 60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The file the list is kept in, in the profile's data folder.
pub const CACHE_FILE: &str = "model-prices.json";

/// What is kept between runs: the vendors' models from the last list downloaded, not the whole
/// file.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Kept {
    url: String,
    etag: Option<String>,
    /// When the server last confirmed this copy current.
    checked_at_ms: i64,
    prices: HashMap<String, Price>,
}

#[derive(Default)]
struct State {
    /// The list in use, with the `ETag` it came with; `None` until one is read or downloaded.
    current: Option<(Arc<PriceList>, Option<String>)>,
    read_from_disk: bool,
    last_failure_ms: Option<i64>,
    downloading: bool,
}

struct Inner {
    url: String,
    path: PathBuf,
    state: Mutex<State>,
}

/// The price list Usage prices with, kept current. One per app.
pub struct PriceFeed {
    inner: Arc<Inner>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl PriceFeed {
    /// A feed that downloads from `url` and keeps the list in `data_dir`.
    pub fn new(url: impl Into<String>, data_dir: &Path) -> Self {
        Self {
            inner: Arc::new(Inner {
                url: url.into(),
                path: data_dir.join(CACHE_FILE),
                state: Mutex::new(State::default()),
            }),
            worker: Mutex::new(None),
        }
    }

    /// The rates to price with now: the list kept, else the built-in table. Never waits for the
    /// network. When `may_download` and the list kept is more than a day old (or there is none),
    /// starts asking for a newer one in the background; a later call gets it.
    pub fn prices(&self, now_ms: i64, may_download: bool) -> Arc<PriceList> {
        let inner = &self.inner;
        let mut state = inner.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.read_from_disk {
            state.read_from_disk = true;
            state.current = inner.read_kept();
        }
        let checked_at = state
            .current
            .as_ref()
            .and_then(|(list, _)| match list.origin() {
                Origin::Downloaded { checked_at_ms } => Some(*checked_at_ms),
                Origin::BuiltIn => None,
            });
        let stale = checked_at.is_none_or(|at| now_ms - at >= FRESH_MS || at > now_ms);
        let waited = state
            .last_failure_ms
            .is_none_or(|at| now_ms - at >= RETRY_MS || at > now_ms);
        if may_download && stale && waited && !state.downloading {
            state.downloading = true;
            let etag = state.current.as_ref().and_then(|(_, etag)| etag.clone());
            let inner = Arc::clone(inner);
            let handle = std::thread::Builder::new()
                .name("model-prices".to_owned())
                .spawn(move || inner.refresh(etag, now_ms));
            match handle {
                Ok(handle) => {
                    *self.worker.lock().unwrap_or_else(PoisonError::into_inner) = Some(handle);
                }
                Err(error) => {
                    tracing::warn!("could not start the model price download: {error}");
                    state.downloading = false;
                    state.last_failure_ms = Some(now_ms);
                }
            }
        }
        state
            .current
            .as_ref()
            .map(|(list, _)| Arc::clone(list))
            .unwrap_or_else(|| Arc::new(PriceList::built_in()))
    }

    /// Wait for a download in progress, if there is one, to finish.
    pub fn wait_for_download(&self) {
        let handle = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

impl Inner {
    /// Ask for the list and put what comes back in place, as of `now_ms`.
    fn refresh(&self, etag: Option<String>, now_ms: i64) {
        let downloaded = self.download(etag.as_deref());
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.downloading = false;
        match downloaded {
            Ok(Downloaded::Changed { prices, etag }) => {
                state.last_failure_ms = None;
                let list = Arc::new(PriceList::downloaded(prices, now_ms));
                self.keep(&list, etag.as_deref());
                state.current = Some((list, etag));
            }
            Ok(Downloaded::Unchanged) => match state.current.take() {
                Some((list, etag)) => {
                    state.last_failure_ms = None;
                    let list = Arc::new(PriceList::downloaded(list.entries().clone(), now_ms));
                    self.keep(&list, etag.as_deref());
                    state.current = Some((list, etag));
                }
                // "Not modified" with nothing to keep is no list: wait as after a failure.
                None => state.last_failure_ms = Some(now_ms),
            },
            Err(error) => {
                tracing::info!("model prices not updated from {}: {error}", self.url);
                state.last_failure_ms = Some(now_ms);
            }
        }
    }

    fn read_kept(&self) -> Option<(Arc<PriceList>, Option<String>)> {
        let bytes = std::fs::read(&self.path).ok()?;
        let kept: Kept = serde_json::from_slice(&bytes).ok()?;
        if kept.prices.is_empty() {
            return None;
        }
        // A copy from another address is still a list of prices, but its ETag means nothing
        // to this one.
        let etag = kept.etag.filter(|_| kept.url == self.url);
        Some((
            Arc::new(PriceList::downloaded(kept.prices, kept.checked_at_ms)),
            etag,
        ))
    }

    fn keep(&self, list: &PriceList, etag: Option<&str>) {
        let Origin::Downloaded { checked_at_ms } = *list.origin() else {
            return;
        };
        let kept = Kept {
            url: self.url.clone(),
            etag: etag.map(str::to_owned),
            checked_at_ms,
            prices: list.entries().clone(),
        };
        let written = serde_json::to_vec(&kept)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                let partial = self.path.with_extension("json.partial");
                std::fs::write(&partial, bytes)
                    .and_then(|()| std::fs::rename(&partial, &self.path))
                    .map_err(|error| error.to_string())
            });
        if let Err(error) = written {
            tracing::warn!(
                "could not keep model prices in {}: {error}",
                self.path.display()
            );
        }
    }

    fn download(&self, etag: Option<&str>) -> Result<Downloaded, String> {
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            let _ = rustls::crypto::ring::default_provider().install_default();
        }
        let client = reqwest::blocking::Client::builder()
            .timeout(TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .user_agent(concat!("Yardsort/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|error| format!("cannot make an HTTP client: {error}"))?;
        let mut request = client.get(&self.url);
        if let Some(etag) = etag {
            request = request.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        let response = request.send().map_err(|error| error.to_string())?;
        if response.status() == reqwest::StatusCode::NOT_MODIFIED {
            return Ok(Downloaded::Unchanged);
        }
        if !response.status().is_success() {
            return Err(format!("the server answered {}", response.status()));
        }
        let etag = response
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let mut body = Vec::new();
        response
            .take(MAX_BYTES + 1)
            .read_to_end(&mut body)
            .map_err(|error| error.to_string())?;
        if body.len() as u64 > MAX_BYTES {
            return Err("the list is far larger than expected".to_owned());
        }
        let prices = parse_litellm(&body)?;
        Ok(Downloaded::Changed { prices, etag })
    }
}

enum Downloaded {
    Changed {
        prices: HashMap<String, Price>,
        etag: Option<String>,
    },
    Unchanged,
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use super::*;

    const DAY: i64 = FRESH_MS;
    const NOW: i64 = 1_797_000_000_000;

    const LIST: &str = r#"{
        "gpt-7-nova": {"litellm_provider": "openai", "mode": "chat",
            "input_cost_per_token": 3e-06, "output_cost_per_token": 1.5e-05,
            "cache_read_input_token_cost": 3e-07}
    }"#;

    /// A real HTTP server on 127.0.0.1 that answers each request with the next of `replies`
    /// (status, `ETag`, body) and records the `If-None-Match` each request sent.
    struct Server {
        url: String,
        hits: Arc<AtomicUsize>,
        sent_etags: Arc<Mutex<Vec<Option<String>>>>,
    }

    fn serve(replies: Vec<(u16, Option<&'static str>, &'static str)>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/prices.json", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let sent_etags = Arc::new(Mutex::new(Vec::new()));
        let (h, s) = (Arc::clone(&hits), Arc::clone(&sent_etags));
        thread::spawn(move || {
            for (stream, (status, etag, body)) in listener.incoming().zip(replies) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut if_none_match = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("if-none-match") {
                            if_none_match = Some(value.trim().to_owned());
                        }
                    }
                }
                s.lock().unwrap().push(if_none_match);
                h.fetch_add(1, Ordering::SeqCst);
                let etag = etag.map(|e| format!("ETag: {e}\r\n")).unwrap_or_default();
                let reply = format!(
                    "HTTP/1.1 {status} X\r\n{etag}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        Server {
            url,
            hits,
            sent_etags,
        }
    }

    fn checked_at(list: &PriceList) -> Option<i64> {
        match list.origin() {
            Origin::Downloaded { checked_at_ms } => Some(*checked_at_ms),
            Origin::BuiltIn => None,
        }
    }

    /// Ask at `now`, let the background download finish, and take what it left.
    fn after_download(feed: &PriceFeed, now: i64) -> Arc<PriceList> {
        feed.prices(now, true);
        feed.wait_for_download();
        feed.prices(now, false)
    }

    #[test]
    fn a_new_model_is_priced_once_the_list_is_in_and_the_list_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let server = serve(vec![(200, Some("\"v1\""), LIST)]);
        let feed = PriceFeed::new(&server.url, dir.path());
        assert_eq!(PriceList::built_in().price("gpt-7-nova"), None);

        // The first ask does not wait for the network: it prices with the built-in table.
        let first = feed.prices(NOW, true);
        assert_eq!(first.origin(), &Origin::BuiltIn);
        assert_eq!(first.price("gpt-6.3-astra").unwrap().input, 8.0);
        feed.wait_for_download();

        let list = feed.prices(NOW, true);
        assert_eq!(list.price("gpt-7-nova").unwrap().output, 15.0);
        assert_eq!(checked_at(&list), Some(NOW));
        // Models the list lacks keep their built-in rate.
        assert_eq!(list.price("claude-opus-5-5").unwrap().input, 4.0);

        // A second app run, offline, prices from the kept copy without asking.
        let offline = PriceFeed::new("http://127.0.0.1:9/never", dir.path());
        let kept = offline.prices(NOW + 1000, true);
        offline.wait_for_download();
        assert_eq!(kept.price("gpt-7-nova").unwrap().output, 15.0);
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_fresh_list_is_not_asked_for_again_and_a_stale_one_is_checked_by_its_etag() {
        let dir = tempfile::tempdir().unwrap();
        let server = serve(vec![(200, Some("\"v1\""), LIST), (304, None, "")]);
        let feed = PriceFeed::new(&server.url, dir.path());

        after_download(&feed, NOW);
        after_download(&feed, NOW + DAY - 1);
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);

        let list = after_download(&feed, NOW + DAY);
        assert_eq!(server.hits.load(Ordering::SeqCst), 2);
        assert_eq!(
            *server.sent_etags.lock().unwrap(),
            [None, Some("\"v1\"".to_owned())]
        );
        assert_eq!(list.price("gpt-7-nova").unwrap().input, 3.0);
        assert_eq!(
            checked_at(&list),
            Some(NOW + DAY),
            "unchanged, but confirmed"
        );
    }

    #[test]
    fn offline_with_nothing_kept_prices_from_the_built_in_table_and_waits_before_retrying() {
        let dir = tempfile::tempdir().unwrap();
        let server = serve(vec![
            (503, None, "busy"),
            (200, None, "<html>not a list</html>"),
            (304, None, ""),
            (200, None, LIST),
        ]);
        let feed = PriceFeed::new(&server.url, dir.path());

        let list = after_download(&feed, NOW);
        assert_eq!(list.origin(), &Origin::BuiltIn);
        assert_eq!(list.price("gpt-6.3-astra").unwrap().input, 8.0);
        after_download(&feed, NOW + RETRY_MS - 1);
        assert_eq!(
            server.hits.load(Ordering::SeqCst),
            1,
            "no retry within the hour"
        );

        // A reply that is not a price list is a failure too, and replaces nothing.
        assert_eq!(
            after_download(&feed, NOW + RETRY_MS).origin(),
            &Origin::BuiltIn
        );
        // So is "not modified" with nothing kept: it waits the hour like any failure.
        let t = NOW + 2 * RETRY_MS;
        assert_eq!(after_download(&feed, t).origin(), &Origin::BuiltIn);
        after_download(&feed, t + 1);
        assert_eq!(server.hits.load(Ordering::SeqCst), 3);

        let list = after_download(&feed, t + RETRY_MS);
        assert_eq!(server.hits.load(Ordering::SeqCst), 4);
        assert!(list.price("gpt-7-nova").is_some());
    }

    #[test]
    fn only_one_download_runs_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let server = serve(vec![(200, None, LIST), (200, None, LIST)]);
        let feed = PriceFeed::new(&server.url, dir.path());
        feed.prices(NOW, true);
        feed.prices(NOW, true);
        feed.prices(NOW, true);
        feed.wait_for_download();
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn with_downloads_off_nothing_is_asked_and_a_kept_list_is_still_used() {
        let dir = tempfile::tempdir().unwrap();
        let server = serve(vec![(200, Some("\"v1\""), LIST)]);
        let off = PriceFeed::new(&server.url, dir.path());
        assert_eq!(off.prices(NOW, false).origin(), &Origin::BuiltIn);
        off.wait_for_download();
        assert_eq!(server.hits.load(Ordering::SeqCst), 0);

        after_download(&PriceFeed::new(&server.url, dir.path()), NOW);
        let later = PriceFeed::new(&server.url, dir.path()).prices(NOW + 9 * DAY, false);
        assert!(later.price("gpt-7-nova").is_some());
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    }
}
