use crate::cli::{CacheCommand, Command, MarketplaceCommand, SelfCommand};
use crate::{ExitCode, Globals};

pub(crate) fn dispatch(command: Command, _globals: &Globals) -> ExitCode {
    match command {
        Command::Init => not_implemented("init"),
        Command::Add { .. } => not_implemented("add"),
        Command::Remove { .. } => not_implemented("remove"),
        Command::Sync => not_implemented("sync"),
        Command::Lock => not_implemented("lock"),
        Command::Update { .. } => not_implemented("update"),
        Command::Outdated => not_implemented("outdated"),
        Command::Tree => not_implemented("tree"),
        Command::Why { .. } => not_implemented("why"),
        Command::List => not_implemented("list"),
        Command::Search { .. } => not_implemented("search"),
        Command::Info { .. } => not_implemented("info"),
        Command::Doctor => not_implemented("doctor"),
        Command::Adopt => not_implemented("adopt"),
        Command::New { .. } => not_implemented("new"),
        Command::Check => not_implemented("check"),
        Command::Version { .. } => not_implemented("version"),
        Command::Release => not_implemented("release"),
        Command::Publish => not_implemented("publish"),
        Command::Marketplace(MarketplaceCommand::Build) => not_implemented("marketplace build"),
        Command::SelfManagement(SelfCommand::Update) => not_implemented("self update"),
        Command::Cache(CacheCommand::Clean) => not_implemented("cache clean"),
        Command::Completions { .. } => not_implemented("completions"),
    }
}

pub(crate) fn not_implemented(path: &str) -> ExitCode {
    eprintln!("error: `ks {path}` is not implemented yet");
    ExitCode::NotImplemented
}
