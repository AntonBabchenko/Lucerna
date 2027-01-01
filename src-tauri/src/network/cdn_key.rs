//! CurseForge's download host and its API key.
//!
//! CurseForge announced that `edge.forgecdn.net` serves files only to requests
//! that carry an API key in `x-api-key`. The key goes to that host and to no
//! other: the match is exact, and a redirect that leaves the host is followed
//! without it.

use crate::error::{Error, ModsAuthKind, Result};
use crate::mods::curseforge::{classify_key_check, keyring, KeyCheckOutcome};
use crate::network::client::{http, http_with_key};
use crate::network::failure::transport;
use reqwest::header::HeaderValue;
use reqwest::{Response, Url};

const KEYED_HOST: &str = "edge.forgecdn.net";

/// Enough of a refusal to tell CurseForge's own from a Cloudflare page.
const REFUSAL_READ: usize = 8 * 1024;

/// Whether `url` is on the host the key is for.
pub(crate) fn wants_key(url: &str) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    // A test server has neither the name nor TLS. Compiled into tests only: in
    // a release build nothing outside this file can name another host.
    #[cfg(test)]
    if crate::test_seam::resolve("LUCERNA_TEST_KEYED_ORIGIN")
        .is_some_and(|o| Url::parse(&o).is_ok_and(|o| o.origin() == url.origin()))
    {
        return true;
    }
    url.scheme() == "https"
        && url.host_str() == Some(KEYED_HOST)
        && url.port_or_known_default() == Some(443)
}

/// GET a file from CurseForge's download host. Returns the answer with the
/// file; a refusal is an error that says what the user can do about it.
pub(crate) async fn get(url: &str, initiator: &str) -> Result<Response> {
    let mut request = http_with_key().get(url);
    let mut key_sent = false;
    match keyring::resolve().as_deref().map(HeaderValue::from_str) {
        Some(Ok(mut value)) => {
            value.set_sensitive(true);
            request = request.header("x-api-key", value);
            key_sent = true;
        }
        Some(Err(_)) => crate::diag!("curseforge: the key cannot be sent as a header"),
        None => {}
    }
    let answer = request
        .send()
        .await
        .map_err(|e| transport(initiator, "download", url, e))?;

    if answer.status().is_redirection() {
        // `http_with_key` stopped because this leads off the host.
        if let Some(next) = redirect_target(&answer) {
            return http()
                .get(next.clone())
                .send()
                .await
                .map_err(|e| transport(initiator, "download", next.as_str(), e));
        }
    }
    match answer.status().as_u16() {
        status @ (401 | 403 | 404) => Err(refusal(url, status, key_sent, answer).await),
        _ => Ok(answer),
    }
}

/// Where a redirect leads; never from https to http.
fn redirect_target(answer: &Response) -> Option<Url> {
    let location = answer.headers().get(reqwest::header::LOCATION)?;
    let next = answer.url().join(location.to_str().ok()?).ok()?;
    (next.scheme() == "https" || answer.url().scheme() == "http").then_some(next)
}

async fn refusal(url: &str, status: u16, key_sent: bool, mut answer: Response) -> Error {
    let mut body = Vec::new();
    while body.len() < REFUSAL_READ {
        match answer.chunk().await {
            Ok(Some(chunk)) => body.extend_from_slice(&chunk),
            // Cut short: judged by what came.
            Ok(None) | Err(_) => break,
        }
    }
    crate::diag!(
        "curseforge: download {url}: HTTP {status}, {}",
        if key_sent { "key sent" } else { "no key" }
    );
    classify(url, status, key_sent, &body)
}

/// What an answer of the download host means. Measured on 2027-01-01: without
/// a key, and with one it does not know, it answers 404 with an empty body for
/// a file that exists; CurseForge's announcement names 401.
///
/// The user's own key is kept whatever the answer: a file host refusing a file
/// proves less about the key than the API does, which clears it
/// (`mods::curseforge::on_auth_failure`).
fn classify(url: &str, status: u16, key_sent: bool, body: &[u8]) -> Error {
    let auth = |kind| Error::ModsPlatformAuth { kind };
    match (status, key_sent) {
        (404, true) => Error::http_status(url, status),
        (404, false) => auth(ModsAuthKind::Missing),
        _ if classify_key_check(status, body) == KeyCheckOutcome::Unreachable => {
            Error::ModsPlatformUnreachable {
                url: url.to_string(),
            }
        }
        (_, true) => auth(ModsAuthKind::Invalid),
        (_, false) => auth(ModsAuthKind::Missing),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const ALLOW_LOCAL: (&str, &str) = ("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost");

    #[test]
    fn the_key_is_for_one_host_over_https() {
        let _g = crate::test_env_lock();
        assert!(wants_key("https://edge.forgecdn.net/files/3820/40/a.jar"));
        assert!(wants_key("https://EDGE.forgecdn.net:443/files/1/2/a.jar"));
        for other in [
            "http://edge.forgecdn.net/files/1/2/a.jar",
            "https://edge.forgecdn.net:8443/a.jar",
            "https://mediafilez.forgecdn.net/files/1/2/a.jar",
            "https://a.edge.forgecdn.net/a.jar",
            "https://edge.forgecdn.net.example.com/a.jar",
            "https://edge.forgecdn.net@example.com/a.jar",
            "https://example.com/?u=https://edge.forgecdn.net/",
            "not a url",
        ] {
            assert!(!wants_key(other), "{other}");
        }
    }

    #[test]
    fn each_answer_says_what_to_do() {
        let missing = |e| {
            matches!(
                e,
                Error::ModsPlatformAuth {
                    kind: ModsAuthKind::Missing
                }
            )
        };
        let invalid = |e| {
            matches!(
                e,
                Error::ModsPlatformAuth {
                    kind: ModsAuthKind::Invalid
                }
            )
        };
        let json = br#"{"error":"Forbidden"}"#;
        for status in [401, 403] {
            assert!(missing(classify("u", status, false, json)));
            assert!(invalid(classify("u", status, true, json)));
        }
        assert!(missing(classify("u", 404, false, b"")));
        assert!(matches!(
            classify("u", 404, true, b""),
            Error::Network {
                failure: crate::error::NetworkFailure::HttpStatus { status: 404 },
                ..
            }
        ));
        assert!(matches!(
            classify("u", 403, true, b"<html>Attention Required! | Cloudflare"),
            Error::ModsPlatformUnreachable { .. }
        ));
    }

    /// The keyed host, and another one it may redirect to.
    async fn hosts() -> (MockServer, MockServer) {
        let edge = MockServer::start().await;
        let other = MockServer::start().await;
        for server in [&edge, &other] {
            Mock::given(method("GET"))
                .and(path("/file.jar"))
                .respond_with(ResponseTemplate::new(200).set_body_string("jar"))
                .mount(server)
                .await;
        }
        for (at, to) in [
            ("/moved-away", format!("{}/file.jar", other.uri())),
            ("/moved-here", "/file.jar".to_string()),
        ] {
            Mock::given(method("GET"))
                .and(path(at))
                .respond_with(ResponseTemplate::new(302).insert_header("location", to.as_str()))
                .mount(&edge)
                .await;
        }
        (edge, other)
    }

    async fn keys_seen(server: &MockServer) -> Vec<(String, bool)> {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r.url.path().to_string(),
                    r.headers.contains_key("x-api-key"),
                )
            })
            .collect()
    }

    async fn download(url: &str) -> Result<()> {
        let t = tempfile::tempdir().unwrap();
        crate::network::download::download_no_emit(url, &t.path().join("f"), "", "mods").await
    }

    #[tokio::test]
    async fn a_redirect_to_another_host_is_followed_without_the_key() {
        let (edge, other) = hosts().await;
        let origin = edge.uri();
        let _seam = crate::test_seam::scope(&[ALLOW_LOCAL, ("LUCERNA_TEST_KEYED_ORIGIN", &origin)]);
        keyring::set("k").unwrap();
        let away = download(&format!("{origin}/moved-away")).await;
        let here = download(&format!("{origin}/moved-here")).await;
        keyring::clear().unwrap();
        away.unwrap();
        here.unwrap();
        assert_eq!(keys_seen(&other).await, [("/file.jar".into(), false)]);
        assert_eq!(
            keys_seen(&edge).await,
            [
                ("/moved-away".into(), true),
                ("/moved-here".into(), true),
                ("/file.jar".into(), true)
            ]
        );
    }

    #[tokio::test]
    async fn a_download_from_any_other_host_carries_no_key() {
        let (edge, other) = hosts().await;
        let origin = edge.uri();
        let _seam = crate::test_seam::scope(&[ALLOW_LOCAL, ("LUCERNA_TEST_KEYED_ORIGIN", &origin)]);
        keyring::set("k").unwrap();
        let done = download(&format!("{}/file.jar", other.uri())).await;
        keyring::clear().unwrap();
        done.unwrap();
        assert_eq!(keys_seen(&other).await, [("/file.jar".into(), false)]);
    }

    #[tokio::test]
    async fn a_refused_download_keeps_the_users_key() {
        let (edge, _other) = hosts().await;
        let origin = edge.uri();
        Mock::given(method("GET"))
            .and(path("/refused"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&edge)
            .await;
        let _seam = crate::test_seam::scope(&[ALLOW_LOCAL, ("LUCERNA_TEST_KEYED_ORIGIN", &origin)]);
        keyring::set("k").unwrap();
        let refused = download(&format!("{origin}/refused")).await;
        let kept = keyring::get();
        keyring::clear().unwrap();
        assert!(matches!(refused, Err(Error::ModsPlatformAuth { .. })));
        assert_eq!(kept.unwrap().as_deref(), Some("k"));
    }

    #[tokio::test]
    async fn an_api_call_with_a_key_does_not_follow_a_redirect_to_another_host() {
        let (edge, other) = hosts().await;
        let _seam = crate::test_seam::scope(&[ALLOW_LOCAL]);
        let url = format!("{}/moved-away", edge.uri());
        let r = crate::network::request::get(&url, &[("X-Api-Key", "k")], "mods")
            .await
            .unwrap();
        assert_eq!(r.status, 302);
        assert!(other.received_requests().await.unwrap().is_empty());
    }
}
