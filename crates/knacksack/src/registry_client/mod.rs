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
fn compiled_registry_pins_match_client_configuration() {
    let temp = tempfile::tempdir().unwrap();
    let scope = crate::scope::ScopeEnv {
        knacksack_config_dir: Some(temp.path().into()),
        ..Default::default()
    };
    let config = RegistryConfig::load_with(&scope, None, None).unwrap();
    assert_eq!(config.oidc_audience.as_deref(), Some(pinned::OIDC_AUDIENCE));
    assert_eq!(config.oauth_client_id.as_deref(), pinned::OAUTH_CLIENT_ID);
    if pinned::is_placeholder() {
        assert!(
            std::env::var_os("KS_REQUIRE_RELEASE_PINS").is_none(),
            "tagged releases require compiled registry pins",
        );
        assert!(config.require_configured().is_err());
    } else {
        config.require_trusted_for_write().unwrap();
        assert!(pinned::ROOT_KEYS.len() >= 2);
        let mut keys = std::collections::BTreeSet::new();
        for (id, _) in pinned::ROOT_KEYS {
            assert!(keys.insert(config.root_key(id).unwrap().to_bytes()));
        }
        assert_eq!(config.oidc_audience.as_deref(), Some("knacksack-registry"));
        assert!(
            config
                .oauth_client_id
                .is_some_and(|id| !id.trim().is_empty())
        );
    }
}
#[cfg(test)]
mod proof_tests;
pub(crate) mod publish;
