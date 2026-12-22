//! Signed registry index and registry HTTP transport.

mod client;
mod config;
pub mod pinned;
pub mod state;
mod transport;
mod verify;

pub use client::{ClientError, RegistryClient, Verified};
pub use config::{RegistryConfig, RegistryConfigError};
pub use transport::{GetRequest, PostRequest, Response, Transport, TransportError, UreqTransport};

#[doc(hidden)]
pub mod test_support {
    use super::{GetRequest, PostRequest, Response, Transport, TransportError};

    /// Adapt in-process service handlers to the registry client transport.
    pub struct FakeTransport<G, P> {
        pub get: G,
        pub post: P,
    }

    impl<G, P> Transport for FakeTransport<G, P>
    where
        G: Fn(GetRequest<'_>) -> Result<Response, TransportError>,
        P: Fn(PostRequest<'_>) -> Result<Response, TransportError>,
    {
        fn get(&self, req: GetRequest<'_>) -> Result<Response, TransportError> {
            (self.get)(req)
        }

        fn post(&self, req: PostRequest<'_>) -> Result<Response, TransportError> {
            (self.post)(req)
        }
    }
}

mod auth;
#[cfg(test)]
pub(crate) mod client_tests;
#[cfg(test)]
mod foundation_tests;
#[cfg(test)]
#[test]
fn embedded_pins_report_placeholder_status() {
    assert_eq!(
        pinned::is_placeholder(),
        pinned::URL == "https://registry.invalid/not-configured" && pinned::ROOT_KEYS.is_empty()
    );
}
#[cfg(test)]
mod proof_tests;
pub(crate) mod publish;
