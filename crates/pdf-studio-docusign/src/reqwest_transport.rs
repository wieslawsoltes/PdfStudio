use crate::{
    Error, HttpRequest, HttpResponse, HttpTransport, Result, TransportFuture, MAX_RESPONSE_BYTES,
};
use std::{collections::BTreeMap, time::Duration};

/// HTTPS-only transport with no redirects, cookies, automatic retries, or token logs.
pub struct ReqwestTransport {
    client: reqwest::Client,
}
impl ReqwestTransport {
    pub fn new(timeout: Duration) -> Result<Self> {
        Ok(Self {
            client: reqwest::Client::builder()
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .timeout(timeout)
                .build()
                .map_err(|_| Error::Network("Could not create DocuSign HTTPS transport".into()))?,
        })
    }
}
impl HttpTransport for ReqwestTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_, HttpResponse> {
        Box::pin(async move {
            let method = reqwest::Method::from_bytes(request.method.as_str().as_bytes())
                .map_err(|_| Error::Network("Invalid HTTP method".into()))?;
            let mut builder = self.client.request(method, &request.url);
            for (key, value) in request.headers {
                builder = builder.header(key, value);
            }
            let mut response = builder
                .body(request.body)
                .send()
                .await
                .map_err(|_| Error::Network("DocuSign HTTPS request failed".into()))?;
            if response
                .content_length()
                .is_some_and(|n| n > MAX_RESPONSE_BYTES as u64)
            {
                return Err(Error::Network(
                    "DocuSign response exceeds transfer limit".into(),
                ));
            }
            let status = response.status().as_u16();
            let headers: BTreeMap<_, _> = response
                .headers()
                .iter()
                .filter_map(|(name, value)| {
                    value
                        .to_str()
                        .ok()
                        .map(|value| (name.to_string(), value.to_owned()))
                })
                .collect();
            let mut body = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| Error::Network("DocuSign response stream failed".into()))?
            {
                if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                    return Err(Error::Network(
                        "DocuSign response exceeds transfer limit".into(),
                    ));
                }
                body.extend_from_slice(&chunk);
            }
            Ok(HttpResponse {
                status,
                headers,
                body,
            })
        })
    }
}
