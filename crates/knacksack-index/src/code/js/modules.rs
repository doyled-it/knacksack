use super::calls;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Module {
    Table,
    Pure,
    Unknown,
}

use Module::*;

macro_rules! classified_modules {
    ($table:ident; $($test:ident => ($name:literal, $class:ident)),* $(,)?) => {
        const $table: &[(&str, Module)] = &[$(($name, $class)),*];

        $(
            #[cfg(test)]
            #[test]
            fn $test() {
                assert_eq!(classify($name), $class);
            }
        )*
    };
}

// Node's module.builtinModules, with node:-only names kept distinct from npm
// specifiers. New built-ins default to unknown until they have a reading.
classified_modules! {
    BUILTINS;
    builtin_http_agent => ("_http_agent", Unknown),
    builtin_http_client => ("_http_client", Unknown),
    builtin_http_common => ("_http_common", Unknown),
    builtin_http_incoming => ("_http_incoming", Unknown),
    builtin_http_outgoing => ("_http_outgoing", Unknown),
    builtin_http_server => ("_http_server", Unknown),
    builtin_stream_duplex => ("_stream_duplex", Pure),
    builtin_stream_passthrough => ("_stream_passthrough", Pure),
    builtin_stream_readable => ("_stream_readable", Pure),
    builtin_stream_transform => ("_stream_transform", Pure),
    builtin_stream_wrap => ("_stream_wrap", Pure),
    builtin_stream_writable => ("_stream_writable", Pure),
    builtin_tls_common => ("_tls_common", Unknown),
    builtin_tls_wrap => ("_tls_wrap", Unknown),
    builtin_assert => ("assert", Pure),
    builtin_assert_strict => ("assert/strict", Pure),
    builtin_async_hooks => ("async_hooks", Pure),
    builtin_buffer => ("buffer", Pure),
    builtin_child_process => ("child_process", Table),
    builtin_cluster => ("cluster", Unknown),
    builtin_console => ("console", Pure),
    builtin_constants => ("constants", Pure),
    builtin_crypto => ("crypto", Table),
    builtin_dgram => ("dgram", Table),
    builtin_diagnostics_channel => ("diagnostics_channel", Pure),
    builtin_dns => ("dns", Table),
    builtin_dns_promises => ("dns/promises", Table),
    builtin_domain => ("domain", Pure),
    builtin_events => ("events", Pure),
    builtin_fs => ("fs", Table),
    builtin_fs_promises => ("fs/promises", Table),
    builtin_http => ("http", Table),
    builtin_http_ => ("http2", Table),
    builtin_https => ("https", Table),
    builtin_inspector => ("inspector", Unknown),
    builtin_inspector_promises => ("inspector/promises", Unknown),
    builtin_module => ("module", Table),
    builtin_net => ("net", Table),
    builtin_node_ffi => ("node:ffi", Unknown),
    builtin_node_quic => ("node:quic", Unknown),
    builtin_node_sea => ("node:sea", Unknown),
    builtin_node_sqlite => ("node:sqlite", Table),
    builtin_node_test => ("node:test", Unknown),
    builtin_node_test_reporters => ("node:test/reporters", Unknown),
    builtin_node_vfs => ("node:vfs", Unknown),
    builtin_os => ("os", Pure),
    builtin_path => ("path", Pure),
    builtin_path_posix => ("path/posix", Pure),
    builtin_path_win__ => ("path/win32", Pure),
    builtin_perf_hooks => ("perf_hooks", Pure),
    builtin_process => ("process", Table),
    builtin_punycode => ("punycode", Pure),
    builtin_querystring => ("querystring", Pure),
    builtin_readline => ("readline", Unknown),
    builtin_readline_promises => ("readline/promises", Unknown),
    builtin_repl => ("repl", Unknown),
    builtin_stream => ("stream", Pure),
    builtin_stream_consumers => ("stream/consumers", Pure),
    builtin_stream_promises => ("stream/promises", Pure),
    builtin_stream_web => ("stream/web", Pure),
    builtin_string_decoder => ("string_decoder", Pure),
    builtin_sys => ("sys", Pure),
    builtin_timers => ("timers", Pure),
    builtin_timers_promises => ("timers/promises", Pure),
    builtin_tls => ("tls", Table),
    builtin_trace_events => ("trace_events", Unknown),
    builtin_tty => ("tty", Pure),
    builtin_url => ("url", Pure),
    builtin_util => ("util", Pure),
    builtin_util_types => ("util/types", Pure),
    builtin_v_ => ("v8", Unknown),
    builtin_vm => ("vm", Table),
    builtin_wasi => ("wasi", Unknown),
    builtin_worker_threads => ("worker_threads", Table),
    builtin_zlib => ("zlib", Pure),
}

classified_modules! {
    PURE_PACKAGES;
    pure_mcp_0 => ("@modelcontextprotocol/sdk/client", Pure),
    pure_mcp_1 => ("@modelcontextprotocol/sdk/client/index.js", Pure),
    pure_mcp_2 => ("@modelcontextprotocol/sdk/server", Pure),
    pure_mcp_3 => ("@modelcontextprotocol/sdk/server/index.js", Pure),
    pure_mcp_4 => ("@modelcontextprotocol/sdk/server/mcp.js", Pure),
    pure_mcp_5 => ("@modelcontextprotocol/sdk/server/stdio.js", Pure),
    pure_mcp_6 => ("@modelcontextprotocol/sdk/types.js", Pure),
    pure_chalk => ("chalk", Pure),
    pure_clsx => ("clsx", Pure),
    pure_date_fns => ("date-fns", Pure),
    pure_deepmerge => ("deepmerge", Pure),
    pure_fast_deep_equal => ("fast-deep-equal", Pure),
    pure_minimist => ("minimist", Pure),
    pure_nanoid => ("nanoid", Pure),
    pure_picocolors => ("picocolors", Pure),
    pure_semver => ("semver", Pure),
    pure_tslib => ("tslib", Pure),
    pure_type_fest => ("type-fest", Pure),
    pure_uuid => ("uuid", Pure),
    pure_valibot => ("valibot", Pure),
    pure_zod => ("zod", Pure),
    pure_zod_v3 => ("zod/v3", Pure),
    pure_zod_v4 => ("zod/v4", Pure),
}

fn classified(table: &[(&str, Module)], name: &str) -> Option<Module> {
    let index = table.binary_search_by_key(&name, |row| row.0).ok()?;
    Some(table[index].1)
}

pub(super) fn builtin(name: &str) -> Option<Module> {
    classified(BUILTINS, name).or_else(|| {
        let bare = name.strip_prefix("node:")?;
        classified(BUILTINS, bare).or(Some(Unknown))
    })
}

pub(super) fn classify(name: &str) -> Module {
    builtin(name)
        .or_else(|| classified(PURE_PACKAGES, name))
        .unwrap_or_else(|| {
            if calls::has_module(name) {
                Table
            } else {
                Unknown
            }
        })
}

pub(super) fn opaque_calls(name: &str) -> bool {
    matches!(name, "@client" | "@git")
        || !name.is_empty()
            && (!name.starts_with('@') || name.contains('/'))
            && builtin(name).is_none()
            && name != "sqlite"
            && calls::has_module(name)
}

#[test]
fn module_tables_are_sorted_and_unique() {
    for table in [BUILTINS, PURE_PACKAGES] {
        assert!(table.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}

#[test]
fn pure_modules_have_no_call_table() {
    for &(name, class) in BUILTINS.iter().chain(PURE_PACKAGES) {
        if class == Pure {
            assert!(!calls::has_module(name), "{name}");
        }
    }
}

#[test]
fn packages_removed_from_the_pure_allowlist_are_unknown() {
    for name in ["commander", "lodash", "lodash-es", "yargs", "yargs/helpers"] {
        assert_eq!(classify(name), Unknown, "{name}");
    }
}
