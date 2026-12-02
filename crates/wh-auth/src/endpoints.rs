//! All Windesheim hosts and identifiers (spec §3). Tests point everything at one mock server.

use url::Url;

/// An Entra ID public client used with auth code + PKCE.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntraClient {
    pub client_id: String,
    pub redirect_uri: Url,
    pub scope: String,
    /// Sent as `Origin` on the token request (required for SPA clients).
    pub origin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// The Windesheim ADFS host (sts.windesheim.nl); its `MSISAuth*` cookies are the SSO session.
    pub adfs: Url,
    pub ans: Url,
    /// SURFconext single-sign-on URL for the Windesheim IdP, as Ans uses it.
    pub surf_idp: String,
    pub brightspace: Url,
    pub entra: Url,
    pub tenant: String,
    pub mijn: EntraClient,
    /// mijn.windesheim.nl's GraphQL API (`/api/graphql` on its own host).
    pub mijn_api: Url,
}

fn url(s: &str) -> Url {
    Url::parse(s).unwrap_or_else(|e| panic!("invalid static URL {s}: {e}"))
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            adfs: url("https://sts.windesheim.nl/"),
            ans: url("https://ans.app/"),
            surf_idp: "https://engine.surfconext.nl/authentication/idp/single-sign-on/key:20230503/7c588283e83a906442b0591b722db36b".into(),
            brightspace: url("https://leren.windesheim.nl/"),
            entra: url("https://login.microsoftonline.com/"),
            tenant: "e36377b7-70c4-4493-a338-095918d327e9".into(),
            mijn: EntraClient {
                client_id: "65c5ba5a-cc2d-4778-bdbe-5ea6c96383b2".into(),
                redirect_uri: url("https://mijn.windesheim.nl/auth"),
                scope: "api://65c5ba5a-cc2d-4778-bdbe-5ea6c96383b2/Studenten_Role_Test openid profile offline_access".into(),
                origin: Some("https://mijn.windesheim.nl".into()),
            },
            mijn_api: url("https://graph-windesheim.azurewebsites.net/api/graphql"),
        }
    }
}

impl Endpoints {
    /// Every site on one base URL (a wiremock server in tests).
    pub fn for_base(base: &Url) -> Self {
        let join = |p: &str| base.join(p).unwrap_or_else(|e| panic!("join {p}: {e}"));
        Self {
            adfs: base.clone(),
            ans: base.clone(),
            surf_idp: join("/surf/sso").to_string(),
            brightspace: base.clone(),
            entra: base.clone(),
            tenant: "tenant".into(),
            mijn: EntraClient {
                client_id: "client".into(),
                redirect_uri: join("/auth"),
                scope: "api://client/scope offline_access".into(),
                origin: Some(base.as_str().trim_end_matches('/').to_owned()),
            },
            mijn_api: join("/api/graphql"),
        }
    }

    /// Ans' SURFconext entry for Windesheim (skips the school picker).
    pub fn ans_login_url(&self) -> Url {
        let mut u = self
            .ans
            .join("/saml/surf/index")
            .unwrap_or_else(|e| panic!("static path: {e}"));
        u.query_pairs_mut()
            .append_pair("idp_sso_target_url", &self.surf_idp);
        u
    }

    /// `{entra}/{tenant}/oauth2/v2.0/{tail}`
    pub fn entra_path(&self, tail: &str) -> Url {
        self.entra
            .join(&format!("/{}/oauth2/v2.0/{tail}", self.tenant))
            .unwrap_or_else(|e| panic!("static path: {e}"))
    }
}

/// ADFS pages all live under `/adfs/` (production host sts.windesheim.nl).
pub fn is_adfs(url: &Url) -> bool {
    url.path().starts_with("/adfs/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ans_login_url_carries_idp() {
        let u = Endpoints::default().ans_login_url();
        assert_eq!(u.path(), "/saml/surf/index");
        assert!(
            u.query()
                .unwrap()
                .contains("idp_sso_target_url=https%3A%2F%2Fengine.surfconext.nl")
        );
    }

    #[test]
    fn entra_path_and_adfs_detection() {
        let ep = Endpoints::default();
        assert_eq!(
            ep.entra_path("token").as_str(),
            "https://login.microsoftonline.com/e36377b7-70c4-4493-a338-095918d327e9/oauth2/v2.0/token"
        );
        assert!(is_adfs(&url("https://sts.windesheim.nl/adfs/ls/?x")));
        assert!(!is_adfs(&url("https://ans.app/adfsx")));
    }

    #[test]
    fn the_mijn_api_is_on_its_own_host_and_on_the_mock_base() {
        assert_eq!(
            Endpoints::default().mijn_api.as_str(),
            "https://graph-windesheim.azurewebsites.net/api/graphql"
        );
        let base = url("http://127.0.0.1:9/");
        assert_eq!(
            Endpoints::for_base(&base).mijn_api.as_str(),
            "http://127.0.0.1:9/api/graphql"
        );
    }
}
