//! Which build of a connecting mod fits an instance (spec §6). Asked apart from
//! the catalogue's own version list: that one does not keep whether a build is a
//! release, and the window has to call a beta a beta.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::error::Error;
use crate::instances::schema::LoaderKind;
use crate::mods::modpack::search::urlencode;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub struct ConnectBuild {
    pub version_id: String,
    pub version_number: String,
    /// The author calls it a beta or an alpha, and has no release that fits.
    pub beta: bool,
}

/// A build as Modrinth lists it.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Listed {
    id: String,
    version_number: String,
    version_type: String,
    date_published: String,
}

/// The newest release; without one the newest beta, then the newest alpha.
pub(crate) fn newest(listed: Vec<Listed>) -> Option<ConnectBuild> {
    let rank = |kind: &str| match kind {
        "release" => 0,
        "beta" => 1,
        "alpha" => 2,
        _ => 3,
    };
    listed
        .into_iter()
        // RFC 3339 in UTC, as Modrinth writes it, sorts as text.
        .min_by(|a, b| {
            rank(&a.version_type)
                .cmp(&rank(&b.version_type))
                .then_with(|| b.date_published.cmp(&a.date_published))
        })
        .map(|v| ConnectBuild {
            beta: v.version_type != "release",
            version_id: v.id,
            version_number: v.version_number,
        })
}

/// `None`: the site answered and has no build for this Minecraft and loader.
/// A site that could not be asked is an error, never `None`.
pub async fn build_for(
    base: &str,
    project_id: &str,
    mc_version: &str,
    loader: LoaderKind,
) -> Result<Option<ConnectBuild>, Error> {
    let decode = |e: serde_json::Error| Error::ModsDecode {
        platform: "modrinth".into(),
        details: e.to_string(),
    };
    let loaders = serde_json::to_string(&[loader]).map_err(decode)?;
    let games = serde_json::to_string(&[mc_version]).map_err(decode)?;
    let url = format!(
        "{base}/v2/project/{project_id}/version?loaders={}&game_versions={}",
        urlencode(&loaders),
        urlencode(&games)
    );
    let headers = [("user-agent", "AntonBabchenko/Lucerna")];
    let resp = crate::network::request::get(&url, &headers, "mods")
        .await
        .map_err(|e| Error::mods_network(url.clone(), e))?;
    if !(200..300).contains(&resp.status) {
        return Err(Error::mods_http_status(url, resp.status));
    }
    Ok(newest(serde_json::from_slice(&resp.body).map_err(decode)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn listed(id: &str, kind: &str, day: u32) -> serde_json::Value {
        serde_json::json!({
            "id": id, "version_number": format!("n-{id}"), "version_type": kind,
            "date_published": format!("2026-12-{day:02}T00:00:00Z")
        })
    }

    #[test]
    fn a_release_comes_before_a_newer_beta_and_a_beta_before_an_alpha() {
        for (list, want) in [
            (
                vec![("b", "beta", 9), ("r1", "release", 1), ("r2", "release", 2)],
                Some(("r2", false)),
            ),
            (
                vec![("a", "alpha", 9), ("b1", "beta", 1), ("b2", "beta", 3)],
                Some(("b2", true)),
            ),
            (vec![("a", "alpha", 9)], Some(("a", true))),
            // A kind Modrinth may add later is not taken for a release.
            (vec![("x", "draft", 9), ("b", "beta", 1)], Some(("b", true))),
            (vec![], None),
        ] {
            let parsed = list
                .iter()
                .map(|(id, kind, day)| serde_json::from_value(listed(id, kind, *day)).unwrap())
                .collect();
            let got = newest(parsed);
            assert_eq!(
                got.as_ref().map(|b| (b.version_id.as_str(), b.beta)),
                want,
                "{list:?}"
            );
        }
    }

    #[tokio::test]
    async fn no_build_is_told_apart_from_no_answer() {
        let _seam =
            crate::test_seam::scope(&[("LUCERNA_EXTRA_ALLOWED_HOSTS", "127.0.0.1, localhost")]);
        let server = crate::mods::modpack::friend::test_site().await;
        for (project, answer) in [
            (
                "has",
                ResponseTemplate::new(200).set_body_json([listed("v", "beta", 1)]),
            ),
            (
                "none",
                ResponseTemplate::new(200).set_body_json(serde_json::json!([])),
            ),
            ("down", ResponseTemplate::new(500)),
        ] {
            Mock::given(method("GET"))
                .and(path(format!("/v2/project/{project}/version")))
                .and(query_param("game_versions", r#"["26.2"]"#))
                .and(query_param("loaders", r#"["fabric"]"#))
                .respond_with(answer)
                .mount(&server)
                .await;
        }
        let ask = |p: &'static str| {
            let base = server.uri();
            async move { build_for(&base, p, "26.2", LoaderKind::Fabric).await }
        };
        assert_eq!(
            ask("has").await.unwrap(),
            Some(ConnectBuild {
                version_id: "v".into(),
                version_number: "n-v".into(),
                beta: true,
            })
        );
        assert_eq!(ask("none").await.unwrap(), None);
        assert!(ask("down").await.is_err());
    }
}
