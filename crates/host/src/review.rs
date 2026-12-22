//! `yardsort-host pair --review`: pairing for an app store's reviewers, who have the phone and the
//! review account's sign-in but no one at this computer to answer them.
//!
//! The operator starts it at a terminal of their own, as `pair`, and says once what to give: one
//! project, to watch (and, with `--typing`, to type into). From then on it lets in every device of
//! this computer's own account that asks with exactly that, without asking anyone: a phone asks by
//! itself as it signs in, and one with an older app, or whose access was taken back, redeems the
//! code kept on offer. The server answers any other account's device as if there were no code, so
//! one shown to the world lets nobody else in. It is meant for an account made for review, on a
//! computer made for it.
//!
//! With `--page`, it also serves the code on a web page, for the reviewers to read it from: the
//! one thing on it, refreshed as each code is used or lapses.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::Instant;

use crate::control::{self, Ask, Project, Reply};
use crate::profile::Profile;

/// What the operator gave once, for every device from then on.
#[derive(Debug, Clone)]
pub struct Review {
    /// The project's name or id.
    pub project: String,
    /// Let devices type into its terminals too, when they ask to.
    pub typing: bool,
    /// Serve the code on a web page here.
    pub page: Option<SocketAddr>,
    /// Do not ask before starting.
    pub yes: bool,
}

/// The code on offer now, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub code: String,
    pub link: String,
    pub lapses: Instant,
}

/// How long to wait before offering again, after the host failed to.
const RETRY: Duration = Duration::from_secs(30);

pub async fn run(profile: &Profile, review: Review) -> Result<(), String> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return Err("Review mode needs a person at a terminal to start it: run \
             `yardsort-host pair --review` in one."
            .into());
    }
    // Otherwise a reviewer's device would be let in by the host itself, to everything.
    match control::ask_once(profile, Ask::Status).await? {
        Reply::Status(status) if status.remote.as_ref().is_some_and(|r| !r.asks_first) => {
            return Err(OPEN.into());
        }
        _ => {}
    }
    println!(
        "Review mode lets in every device signed in to this computer's account, without asking \
         you, to {} the project {} only. Anyone who can sign in to the account can then reach it. \
         Use it only on an account made for review.",
        if review.typing {
            "watch and type into"
        } else {
            "watch"
        },
        review.project
    );
    if let Some(page) = review.page {
        println!("The code is also shown to anyone who opens http://{page}/.");
    }
    if !review.yes {
        print!("Start? [y/N] ");
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let mut typed = BufReader::new(tokio::io::stdin()).lines();
        let answer = typed.next_line().await.ok().flatten().unwrap_or_default();
        if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
            return Err("Not started. Nothing was offered.".into());
        }
    }

    let (show, shown) = watch::channel(None::<Shown>);
    if let Some(address) = review.page {
        let listener = TcpListener::bind(address)
            .await
            .map_err(|e| format!("Could not serve the page at {address}: {e}"))?;
        tokio::spawn(serve_page(listener, shown));
    }

    // Resolved at the first offer, from the projects the host names there.
    let mut project: Option<Project> = None;
    loop {
        let round = offer_once(profile, &review, &mut project, &show).await;
        show.send_replace(None);
        match round {
            Ok(Round::LetIn(device)) => println!("Let in {device}. Offering a new code."),
            Ok(Round::Refused) => println!("The host refused that device. Offering a new code."),
            Ok(Round::Lapsed) => {}
            Ok(Round::Open) => return Err(OPEN.into()),
            // Nothing offered yet: the host is not running, or refused review mode outright.
            Err(why) if project.is_none() => return Err(why),
            Err(why) => {
                println!("{why} Offering again in {} seconds.", RETRY.as_secs());
                tokio::time::sleep(RETRY).await;
            }
        }
    }
}

enum Round {
    LetIn(String),
    Refused,
    Lapsed,
    /// The host now lets devices in by itself.
    Open,
}

const OPEN: &str = "This computer lets in every device signed in to its account, to everything on \
                    it, so review mode would limit nobody. Run `yardsort-host ask-first on`, then \
                    start review mode again.";

/// One code: offered, then the first device to redeem it answered, or the code lapsed.
async fn offer_once(
    profile: &Profile,
    review: &Review,
    project: &mut Option<Project>,
    show: &watch::Sender<Option<Shown>>,
) -> Result<Round, String> {
    let mut line = control::connect(profile).await?;
    line.send(&Ask::Pair).await?;
    let mut asked_by = None;
    loop {
        let Some(reply) = line.next::<Reply>().await? else {
            return Err("The host closed the connection.".into());
        };
        match reply {
            Reply::Offer {
                code,
                link,
                expires_in_ms,
                projects,
                asks_first,
            } => {
                if !asks_first {
                    return Ok(Round::Open);
                }
                if project.is_none() {
                    *project = Some(choose(&projects, &review.project)?);
                }
                println!("{}", crate::pair::qr(&link));
                println!("  {code}\n");
                println!(
                    "Good once, for {} minutes. Waiting for a device… (Ctrl-C to stop)",
                    expires_in_ms.div_ceil(60_000)
                );
                show.send_replace(Some(Shown {
                    code,
                    link,
                    lapses: Instant::now() + Duration::from_millis(u64::from(expires_in_ms)),
                }));
            }
            Reply::Asked {
                grant,
                device,
                wants_control,
                ..
            } => {
                let project = project
                    .as_ref()
                    .ok_or("The host asked before it offered.")?;
                show.send_replace(None);
                line.send(&answer(grant, wants_control, review.typing, project))
                    .await?;
                asked_by = Some(device);
            }
            Reply::Answered { allowed } => {
                let device = asked_by.unwrap_or_else(|| "A device".into());
                return Ok(if allowed {
                    Round::LetIn(device)
                } else {
                    Round::Refused
                });
            }
            Reply::LetIn { .. } => return Ok(Round::Open),
            Reply::Lapsed => return Ok(Round::Lapsed),
            Reply::Failed { message } => return Err(message),
            _ => return Err("The host answered something else.".into()),
        }
    }
}

/// The project named, by id or by name, ignoring case.
fn choose(projects: &[Project], named: &str) -> Result<Project, String> {
    projects
        .iter()
        .find(|p| p.id == named)
        .or_else(|| projects.iter().find(|p| p.name.eq_ignore_ascii_case(named)))
        .cloned()
        .ok_or_else(|| {
            let names: Vec<&str> = projects.iter().map(|p| p.name.as_str()).collect();
            if names.is_empty() {
                format!("There is no project {named} here: there are no projects yet.")
            } else {
                format!(
                    "There is no project {named} here. There are: {}.",
                    names.join(", ")
                )
            }
        })
}

/// The answer given every device: that one project, watching, and typing only when the operator
/// allowed it and the device asked. Never workflow decisions.
fn answer(grant: String, wants_control: bool, typing: bool, project: &Project) -> Ask {
    Ask::Answer {
        grant,
        allow: true,
        control: typing && wants_control,
        workflows: false,
        projects: Some(vec![project.id.clone()]),
    }
}

/// Serve the page until the process ends. One request per connection, `GET /` alone.
async fn serve_page(listener: TcpListener, shown: watch::Receiver<Option<Shown>>) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let now = shown.borrow().clone();
        tokio::spawn(async move {
            let _ = tokio::time::timeout(Duration::from_secs(5), respond(stream, now)).await;
        });
    }
}

async fn respond(mut stream: TcpStream, shown: Option<Shown>) -> std::io::Result<()> {
    // The request line is all that is read; a request too long for this is not one for the page.
    let mut head = vec![0u8; 8192];
    let mut read = 0;
    while read < head.len() && !head[..read].windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut head[read..]).await?;
        if n == 0 {
            break;
        }
        read += n;
    }
    let head = String::from_utf8_lossy(&head[..read]);
    let request = head.lines().next().unwrap_or_default();
    let (status, body) = match request.split(' ').collect::<Vec<_>>().as_slice() {
        ["GET" | "HEAD", "/", _] => ("200 OK", page(shown.as_ref(), Instant::now())),
        ["GET" | "HEAD", _, _] => ("404 Not Found", "Not found.".to_owned()),
        _ => ("405 Method Not Allowed", "Only GET.".to_owned()),
    };
    let kind = if status.starts_with("200") {
        "text/html; charset=utf-8"
    } else {
        "text/plain; charset=utf-8"
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    if !request.starts_with("HEAD") {
        stream.write_all(body.as_bytes()).await?;
    }
    stream.shutdown().await
}

/// The page: the code and its QR code, or that a new one is coming. It reloads itself.
pub fn page(shown: Option<&Shown>, now: Instant) -> String {
    let main = match shown {
        Some(shown) if shown.lapses > now => {
            let minutes = (shown.lapses - now).as_secs().div_ceil(60).max(1);
            let svg = qrcode::QrCode::new(shown.link.as_bytes())
                .map(|code| {
                    code.render::<qrcode::render::svg::Color>()
                        .min_dimensions(240, 240)
                        .dark_color(qrcode::render::svg::Color("#000000"))
                        .light_color(qrcode::render::svg::Color("#ffffff"))
                        .build()
                })
                .unwrap_or_default();
            format!(
                "<p class=\"code\">{}</p>\n<div class=\"qr\">{svg}</div>\n\
                 <p>Good once, for {minutes} more minute{}. Once it is used, this page shows a \
                 new one.</p>",
                escape(&shown.code),
                if minutes == 1 { "" } else { "s" }
            )
        }
        _ => "<p class=\"code\">…</p>\n<p>A new code is on its way. This page shows it in a \
              few seconds.</p>"
            .to_owned(),
    };
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta http-equiv=\"refresh\" content=\"10\">\n<title>Yardsort pairing code</title>\n\
         <style>body{{font-family:system-ui,sans-serif;max-width:32rem;margin:2rem auto;\
         padding:0 1rem;color:#111;background:#fff;text-align:center}}\
         .code{{font:600 2.5rem ui-monospace,monospace;letter-spacing:.15em;margin:1rem 0}}\
         .qr svg{{width:240px;height:240px}}ol{{text-align:left}}</style>\n</head>\n<body>\n\
         <h1>Pair the Yardsort app with this computer</h1>\n\
         <ol><li>Sign in to the Yardsort app with the review account.</li>\
         <li>This computer lets the app in within a few seconds. If it does not, tap <b>Pair with a \
         code</b> (<b>Pair a computer</b> in an older app), then scan this QR code or type the \
         code.</li></ol>\n\
         {main}\n</body>\n</html>\n"
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projects() -> Vec<Project> {
        vec![
            Project {
                id: "p-1".into(),
                name: "Private".into(),
            },
            Project {
                id: "p-2".into(),
                name: "Demo".into(),
            },
        ]
    }

    #[test]
    fn the_project_is_found_by_id_or_by_name_and_nothing_else() {
        assert_eq!(choose(&projects(), "p-2").unwrap().id, "p-2");
        assert_eq!(choose(&projects(), "demo").unwrap().id, "p-2");
        let missing = choose(&projects(), "Dem").unwrap_err();
        assert!(missing.contains("Private, Demo"), "{missing}");
        assert!(choose(&[], "Demo").unwrap_err().contains("no projects yet"));
    }

    #[test]
    fn every_device_gets_the_one_project_and_types_only_when_both_said_so() {
        let demo = &projects()[1];
        for (wants, typing, control) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (true, true, true),
        ] {
            match answer("g".into(), wants, typing, demo) {
                Ask::Answer {
                    grant,
                    allow,
                    control: given,
                    workflows,
                    projects,
                } => {
                    assert_eq!(grant, "g");
                    assert!(allow);
                    assert_eq!(given, control, "wants {wants}, typing {typing}");
                    assert!(!workflows);
                    assert_eq!(projects, Some(vec!["p-2".to_owned()]));
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn the_page_shows_the_code_until_it_lapses() {
        let now = Instant::now();
        let shown = Shown {
            code: "AB<12>".into(),
            link: "yardsort://pair?server=https%3A%2F%2Fx.test&secret=s".into(),
            lapses: now + Duration::from_secs(150),
        };
        let page = page(Some(&shown), now);
        assert!(page.contains("AB&lt;12&gt;"), "{page}");
        assert!(!page.contains("AB<12>"));
        assert!(page.contains("<svg"));
        assert!(page.contains("3 more minutes"));
        let lapsed = super::page(Some(&shown), now + Duration::from_secs(151));
        assert!(!lapsed.contains("AB&lt;12&gt;"));
        assert!(lapsed.contains("A new code is on its way"));
        assert!(super::page(None, now).contains("A new code is on its way"));
    }

    async fn get(address: SocketAddr, request: &str) -> String {
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        response
    }

    #[tokio::test]
    async fn the_page_is_served_with_the_code_on_offer_now_and_nothing_else() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (show, shown) = watch::channel(None);
        tokio::spawn(serve_page(listener, shown));

        let before = get(address, "GET / HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(before.starts_with("HTTP/1.1 200 OK"), "{before}");
        assert!(before.contains("A new code is on its way"));

        show.send_replace(Some(Shown {
            code: "K7QF-29XD".into(),
            link: "yardsort://pair?server=https%3A%2F%2Fx.test&secret=s".into(),
            lapses: Instant::now() + Duration::from_secs(300),
        }));
        let during = get(address, "GET / HTTP/1.1\r\nHost: x\r\n\r\n").await;
        assert!(during.contains("K7QF-29XD"), "{during}");
        assert!(during.contains("Cache-Control: no-store"));

        let elsewhere = get(address, "GET /devices HTTP/1.1\r\n\r\n").await;
        assert!(elsewhere.starts_with("HTTP/1.1 404"), "{elsewhere}");
        assert!(!elsewhere.contains("K7QF-29XD"));
        let posted = get(address, "POST / HTTP/1.1\r\n\r\n").await;
        assert!(posted.starts_with("HTTP/1.1 405"), "{posted}");
        assert!(!posted.contains("K7QF-29XD"));
    }
}
