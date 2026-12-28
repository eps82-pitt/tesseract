//! One small HTTP client for the services with free models and for updates.
use crate::Later;
use serde_json::Value;
use std::io::Read;
use std::rc::Rc;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// Has no `Debug`, because a header can hold a key.
pub struct Request {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    /// For the whole answer, not only its start.
    pub timeout: Duration,
    /// It holds the user's key, so no redirect may take it anywhere else.
    pub private: bool,
}
pub struct Response {
    pub status: u16,
    /// Read it outside the engine's thread, see `off_thread`.
    pub body: Box<dyn Read + Send>,
}
impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub async fn json(self) -> Result<Value, String> {
        let read = move || serde_json::from_reader(self.body.take(16 * 1024 * 1024)).map_err(|e| e.to_string());
        off_thread(read).await?
    }
}
pub type Fetch = Rc<dyn Fn(Request) -> Later<Result<Response, String>>>;

/// Runs blocking work on its own thread. Unlike tokio's, it never holds up quitting.
pub async fn off_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    std::thread::Builder::new().spawn(move || {
        let _ = send.send(work());
    }).map_err(|e| e.to_string())?;
    receive.await.map_err(|_| "Stopped".to_string())
}

pub fn fetch() -> Fetch {
    Rc::new(|request| Box::pin(async move { off_thread(move || get(request)).await? }))
}

pub(crate) fn get(request: Request) -> Result<Response, String> {
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    let mut config = ureq::Agent::config_builder().tls_config(tls).timeout_global(Some(request.timeout)).http_status_as_error(false);
    if request.private {
        config = config.max_redirects(0);
    }
    let mut call = config.build().new_agent().get(&request.url);
    for (name, value) in request.headers {
        call = call.header(name, value);
    }
    let answer = call.call().map_err(|e| e.to_string())?;
    Ok(Response { status: answer.status().as_u16(), body: Box::new(answer.into_body().into_reader()) })
}
