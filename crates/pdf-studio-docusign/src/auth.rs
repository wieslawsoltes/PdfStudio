use crate::{invalid, AccessToken, HttpRequest, Method, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    #[default]
    Demo,
    Production,
}
impl Environment {
    pub fn oauth_origin(self) -> &'static str {
        match self {
            Self::Demo => "https://account-d.docusign.com",
            Self::Production => "https://account.docusign.com",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthConfig {
    pub client_id: String,
    pub redirect_uri: String,
    pub environment: Environment,
}
impl OAuthConfig {
    pub fn validate(&self) -> Result<()> {
        if self.client_id.trim().is_empty() {
            return Err(invalid("A public integration client ID is required"));
        }
        let redirect =
            Url::parse(&self.redirect_uri).map_err(|_| invalid("Invalid OAuth redirect URI"))?;
        if (redirect.scheme() != "https"
            && !(redirect.scheme() == "http"
                && matches!(
                    redirect.host_str(),
                    Some("localhost" | "127.0.0.1" | "[::1]")
                )))
            || redirect.fragment().is_some()
            || redirect.query().is_some()
            || !redirect.username().is_empty()
            || redirect.password().is_some()
        {
            return Err(invalid("OAuth callback must use HTTPS (or loopback HTTP), with no credentials, query or fragment"));
        }
        Ok(())
    }
    /// Caller supplies unpredictable state and an RFC 7636 verifier from a CSPRNG.
    pub fn authorization_url(&self, state: &str, verifier: &str) -> Result<Url> {
        self.validate()?;
        if state.len() < 32 || state.len() > 512 || state.chars().any(char::is_control) {
            return Err(invalid(
                "OAuth state must be unpredictable and at least 32 characters",
            ));
        }
        validate_verifier(verifier)?;
        let mut url =
            Url::parse(&format!("{}/oauth/auth", self.environment.oauth_origin())).unwrap();
        url.query_pairs_mut().extend_pairs([
            ("response_type", "code"),
            ("client_id", self.client_id.as_str()),
            ("redirect_uri", self.redirect_uri.as_str()),
            ("scope", "signature cors"),
            ("state", state),
            ("code_challenge_method", "S256"),
            ("code_challenge", &pkce_challenge(verifier)?),
        ]);
        Ok(url)
    }
    /// Exchange only after the caller has matched origin, window and one-use state.
    pub fn exchange_code(&self, code: &str, verifier: &str) -> Result<HttpRequest> {
        self.validate()?;
        validate_verifier(verifier)?;
        if code.is_empty() {
            return Err(invalid("An authorization code is required"));
        }
        Ok(self.form(&[
            ("grant_type", "authorization_code"),
            ("client_id", &self.client_id),
            ("redirect_uri", &self.redirect_uri),
            ("code", code),
            ("code_verifier", verifier),
        ]))
    }
    pub fn refresh(&self, refresh_token: &str) -> Result<HttpRequest> {
        self.validate()?;
        if refresh_token.is_empty() {
            return Err(invalid("A refresh token is required"));
        }
        Ok(self.form(&[
            ("grant_type", "refresh_token"),
            ("client_id", &self.client_id),
            ("refresh_token", refresh_token),
        ]))
    }
    pub fn user_info(&self, token: &AccessToken) -> HttpRequest {
        HttpRequest::new(
            Method::Get,
            format!("{}/oauth/userinfo", self.environment.oauth_origin()),
        )
        .bearer(token)
    }
    fn form(&self, values: &[(&str, &str)]) -> HttpRequest {
        let mut request = HttpRequest::new(
            Method::Post,
            format!("{}/oauth/token", self.environment.oauth_origin()),
        );
        request.headers.insert(
            "Content-Type".into(),
            "application/x-www-form-urlencoded".into(),
        );
        request.body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(values.iter().copied())
            .finish()
            .into_bytes();
        request
    }
}
pub fn pkce_challenge(verifier: &str) -> Result<String> {
    validate_verifier(verifier)?;
    Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())))
}
fn validate_verifier(value: &str) -> Result<()> {
    if !(43..=128).contains(&value.len())
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    {
        return Err(invalid(
            "PKCE verifier must be 43–128 unreserved ASCII characters",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Account {
    pub account_id: String,
    pub account_name: String,
    pub base_uri: String,
    #[serde(default)]
    pub is_default: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserInfo {
    pub sub: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
    pub accounts: Vec<Account>,
}
