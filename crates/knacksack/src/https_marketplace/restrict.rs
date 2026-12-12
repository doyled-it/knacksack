use crate::ExitCode;
use crate::marketplace::{Marketplace, PluginEntry};
use crate::output::diagnostic::Diagnostic;

pub fn restrict_to_https_sources(marketplace: &mut Marketplace) {
    for entry in &mut marketplace.plugins {
        let PluginEntry::Supported(plugin) = entry else {
            continue;
        };
        let name = plugin.name.clone();
        if plugin.fetch.is_https() {
            if !private_host(plugin.repo.as_str()) {
                continue;
            }
            let reason = Diagnostic::new(
                format!("marketplace plugin {name:?} uses a Git host on a private address"),
                ExitCode::Failure,
            )
            .cause("a marketplace read from a URL may not point plugins at loopback, private or link-local addresses")
            .help("ask the marketplace owner for a public Git source, or add the plugin yourself");
            *entry = PluginEntry::Unsupported {
                name,
                kind: "private-git-host".to_owned(),
                reason,
            };
            continue;
        }
        let reason = Diagnostic::new(
            format!("marketplace plugin {name:?} uses a Git transport other than https"),
            ExitCode::Failure,
        )
        .cause("a marketplace read from a URL may only list plugins on https Git sources, because its list comes from a web host and must not drive ssh keys or credential helpers")
        .help("ask the marketplace owner for an https Git source, or add the plugin yourself");
        *entry = PluginEntry::Unsupported {
            name,
            kind: "non-https-git".to_owned(),
            reason,
        };
    }
}

fn private_host(identity: &str) -> bool {
    let rest = identity.strip_prefix("git+https://").unwrap_or(identity);
    let authority = rest.split('/').next().unwrap_or_default();
    let host = match authority.rfind(']') {
        Some(end) => &authority[..=end],
        None => authority.split(':').next().unwrap_or_default(),
    };
    super::url::check_host(host).is_err()
}
