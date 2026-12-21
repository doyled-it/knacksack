use crate::{ExitCode, output::diagnostic::Diagnostic};

pub use knacksack_index::marketplace_url::{MarketplaceUrl, UrlError};
pub(crate) use knacksack_index::marketplace_url::{
    authority_with_port, check_characters, check_host, parse_authority, split_absolute,
};

impl From<UrlError> for Diagnostic {
    fn from(error: UrlError) -> Self {
        Self::new(UrlError::HEADLINE, ExitCode::Failure)
            .cause(error.cause())
            .help(error.help())
    }
}
