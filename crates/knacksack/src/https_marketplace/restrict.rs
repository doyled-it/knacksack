use crate::ExitCode;
use crate::marketplace::{Marketplace, PluginEntry};
use crate::output::diagnostic::Diagnostic;

pub fn restrict_to_https_sources(marketplace: &mut Marketplace) {
    for entry in &mut marketplace.plugins {
        let PluginEntry::Supported(plugin) = entry else {
            continue;
        };
        if plugin.fetch.is_https() {
            continue;
        }
        let name = plugin.name.clone();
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
