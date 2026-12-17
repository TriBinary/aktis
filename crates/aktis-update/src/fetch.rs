//! Fetching URLs: over HTTPS with `ureq`, or a stand-in in tests.

use std::io::{Read, Write};
use std::time::Duration;

/// Time allowed to connect and for each read; a slow download may take as long as it needs.
const TIMEOUT: Duration = Duration::from_secs(20);

/// Fetching a URL's bytes.
pub trait Fetch: Sync {
    /// The body of a successful `GET url`, at most `limit` bytes.
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, String>;

    /// Streams the body of `GET url` (at most `limit` bytes) into `out`, calling `progress`
    /// with the bytes written so far.
    fn get_to(
        &self,
        url: &str,
        limit: u64,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(), String> {
        let body = self.get(url, limit)?;
        out.write_all(&body).map_err(|e| e.to_string())?;
        progress(body.len() as u64);
        Ok(())
    }
}

/// Fetching over HTTPS with `ureq` (rustls, no OpenSSL).
pub struct Http(ureq::Agent);

impl Http {
    /// An agent with connect and read timeouts.
    pub fn new() -> Self {
        Self(
            ureq::Agent::config_builder()
                .timeout_connect(Some(TIMEOUT))
                .timeout_per_read(Some(TIMEOUT))
                .user_agent(concat!("aktis/", env!("CARGO_PKG_VERSION")))
                .build()
                .into(),
        )
    }
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

impl Fetch for Http {
    fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
        let mut response = self.0.get(url).call().map_err(|e| e.to_string())?;
        response
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()
            .map_err(|e| e.to_string())
    }

    fn get_to(
        &self,
        url: &str,
        limit: u64,
        out: &mut dyn Write,
        progress: &mut dyn FnMut(u64),
    ) -> Result<(), String> {
        let mut response = self.0.get(url).call().map_err(|e| e.to_string())?;
        let mut reader = response.body_mut().with_config().limit(limit).reader();
        let mut buf = vec![0; 256 * 1024];
        let mut done = 0;
        loop {
            let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(());
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n as u64;
            progress(done);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::Fetch;

    /// Answers from a table; records what was asked.
    #[derive(Default)]
    pub(crate) struct Fake {
        pub(crate) files: HashMap<String, Vec<u8>>,
        pub(crate) asked: Mutex<Vec<String>>,
    }

    impl Fake {
        pub(crate) fn with(mut self, url: &str, body: impl Into<Vec<u8>>) -> Self {
            self.files.insert(url.to_owned(), body.into());
            self
        }
    }

    impl Fetch for Fake {
        fn get(&self, url: &str, limit: u64) -> Result<Vec<u8>, String> {
            self.asked.lock().unwrap().push(url.to_owned());
            match self.files.get(url) {
                Some(body) if body.len() as u64 <= limit => Ok(body.clone()),
                Some(_) => Err("too big".to_owned()),
                None => Err("404".to_owned()),
            }
        }
    }
}
