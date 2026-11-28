use crate::{
    Error, ErrorKind, HttpRequest, HttpResponse, HttpTransport, Result, TransferProgress,
    TransportFuture, MAX_TRANSFER_BYTES,
};
use std::{collections::BTreeMap, time::Duration};
/// Native HTTPS transport with redirects and persistent cookie storage disabled.
/// Dropping its request future cancels the in-flight request.
pub struct ReqwestTransport {
    client: reqwest::Client,
    max_response_bytes: u64,
}
impl ReqwestTransport {
    pub fn new(timeout: Duration) -> Result<Self> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(true)
            .timeout(timeout)
            .build()
            .map_err(|_| Error::new(ErrorKind::Network, "Could not create HTTPS client"))?;
        Ok(Self {
            client,
            max_response_bytes: MAX_TRANSFER_BYTES,
        })
    }
    fn transfer<'a>(
        &'a self,
        request: HttpRequest,
        progress: Option<&'a dyn Fn(TransferProgress)>,
    ) -> TransportFuture<'a, HttpResponse> {
        Box::pin(async move {
            let method = reqwest::Method::from_bytes(request.method.as_str().as_bytes())
                .map_err(|_| Error::invalid("Invalid HTTP method"))?;
            let mut builder = self.client.request(method, &request.url);
            for (key, value) in request.headers {
                builder = builder.header(key, value);
            }
            let mut response = builder
                .body(request.body)
                .send()
                .await
                .map_err(|_| Error::new(ErrorKind::Network, "HTTPS storage request failed"))?;
            if response
                .content_length()
                .is_some_and(|length| length > self.max_response_bytes)
            {
                return Err(Error::invalid(
                    "Provider response exceeds the transfer limit",
                ));
            }
            let status = response.status().as_u16();
            let total = response.content_length().unwrap_or(0);
            let headers: BTreeMap<_, _> = response
                .headers()
                .iter()
                .filter_map(|(key, value)| {
                    value
                        .to_str()
                        .ok()
                        .map(|value| (key.to_string(), value.to_owned()))
                })
                .collect();
            let mut body = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| Error::new(ErrorKind::Network, "Storage response stream failed"))?
            {
                if body.len() as u64 + chunk.len() as u64 > self.max_response_bytes {
                    return Err(Error::invalid(
                        "Provider response exceeds the transfer limit",
                    ));
                }
                body.extend_from_slice(&chunk);
                if let Some(progress) = progress {
                    progress(TransferProgress {
                        transferred: body.len() as u64,
                        total,
                    });
                }
            }
            Ok(HttpResponse {
                status,
                headers,
                body,
            })
        })
    }
}
impl HttpTransport for ReqwestTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_, HttpResponse> {
        self.transfer(request, None)
    }
    fn send_with_progress<'a>(
        &'a self,
        request: HttpRequest,
        progress: &'a dyn Fn(TransferProgress),
    ) -> TransportFuture<'a, HttpResponse> {
        self.transfer(request, Some(progress))
    }
}
