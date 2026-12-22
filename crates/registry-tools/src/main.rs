mod key_files;

use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use clap::{Args, Parser, Subcommand, ValueEnum};
use ed25519_dalek::Signer;
use knacksack_index::registry::{KeysFile, OnlineKey, Timestamp, decode_public_key};
use registry_service::operator::{
    OperatorRequest, OperatorSignature, supported_action, valid_nonce,
};
use serde_json::json;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const DAY: i64 = 86_400;

#[derive(Parser)]
#[command(about = "Generate and sign registry keys and operator requests offline")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate a private seed and its public key.
    GenKey {
        #[arg(long, value_enum)]
        kind: KeyKind,
        #[arg(long, value_parser = key_id)]
        id: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Sign a new keys.json with an offline root seed.
    SignKeys {
        #[arg(long)]
        root_seed: PathBuf,
        #[arg(long, value_parser = key_id)]
        root_id: String,
        #[arg(long)]
        serial: u64,
        #[arg(long)]
        expires_at: Timestamp,
        #[arg(long, required = true, value_name = "ID:PUBFILE:NOT_BEFORE:NOT_AFTER")]
        online: Vec<String>,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        now: Option<Timestamp>,
    },
    /// Verify keys.json against explicit pinned roots.
    VerifyKeys {
        #[arg(long, required = true, value_name = "ID:PUBLIC_BASE64")]
        root: Vec<String>,
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        now: Option<Timestamp>,
    },
    /// Sign the exact operator action and body for one deployment.
    OperatorSign {
        #[arg(long)]
        seed: PathBuf,
        #[arg(long, value_parser = key_id)]
        key_id: String,
        #[arg(long, value_parser = key_id)]
        deployment_id: String,
        #[command(flatten)]
        request: RequestArgs,
    },
    /// Assemble signatures into a service operator request.
    OperatorAssemble {
        #[command(flatten)]
        request: RequestArgs,
        #[arg(long, required = true)]
        sig: Vec<PathBuf>,
    },
    /// Print separate service configuration and client pin fragments.
    ConfigFragment {
        #[arg(long, value_enum)]
        env: Environment,
        #[arg(long, value_name = "ID:PUBFILE")]
        root: String,
        #[arg(long, required = true, value_name = "ID:PUBFILE")]
        operator: Vec<String>,
        #[arg(long, value_parser = key_id)]
        deployment_id: String,
    },
    #[command(hide = true)]
    CheckKeyDir {
        #[arg(long)]
        out: PathBuf,
    },
    #[command(hide = true)]
    CheckKeyPair {
        #[arg(long)]
        seed: PathBuf,
        #[arg(long)]
        public: PathBuf,
    },
}

#[derive(Clone, ValueEnum)]
enum KeyKind {
    Root,
    Online,
    Operator,
}

#[derive(Clone, ValueEnum)]
enum Environment {
    Staging,
    Production,
}

#[derive(Args)]
struct RequestArgs {
    #[arg(long)]
    action: String,
    #[arg(long)]
    issued_at: Timestamp,
    #[arg(long)]
    nonce: String,
    #[arg(long)]
    body: PathBuf,
    #[arg(long)]
    out: PathBuf,
}

impl RequestArgs {
    fn envelope(self) -> Result<(OperatorRequest, PathBuf)> {
        if !supported_action(&self.action) {
            return Err("unsupported operator action".into());
        }
        if !valid_nonce(&self.nonce) {
            return Err("invalid operator nonce".into());
        }
        let body = fs::read_to_string(&self.body)?;
        let _: serde_json::Value = serde_json::from_str(&body)?;
        Ok((
            OperatorRequest {
                action: self.action,
                issued_at: self.issued_at,
                nonce: self.nonce,
                body,
                signatures: Vec::new(),
            },
            self.out,
        ))
    }
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<u8> {
    match command {
        Command::GenKey {
            kind: _kind,
            id,
            out,
        } => {
            let directory = key_files::check_directory(&out)?;
            key_files::create_directory(&directory)?;
            let directory = key_files::check_directory(&directory)?;
            let public = key_files::write_key_pair(&directory, &id)?;
            println!("{id} {public}");
        }
        Command::SignKeys {
            root_seed,
            root_id,
            serial,
            expires_at,
            online,
            out,
            now,
        } => {
            sign_keys(
                &root_seed,
                &root_id,
                serial,
                expires_at,
                &online,
                &out,
                clock(now)?,
            )?;
        }
        Command::VerifyKeys { root, file, now } => return verify_keys(&root, &file, clock(now)?),
        Command::OperatorSign {
            seed,
            key_id,
            deployment_id,
            request,
        } => {
            let (request, out) = request.envelope()?;
            let key = key_files::read_seed(&seed)?;
            let value = STANDARD.encode(
                key.sign(request.signed_message(&deployment_id).as_bytes())
                    .to_bytes(),
            );
            write_json(&out, &json!(OperatorSignature { key_id, value }))?;
        }
        Command::OperatorAssemble { request, sig } => {
            let (mut request, out) = request.envelope()?;
            let mut ids = BTreeSet::new();
            for path in sig {
                let signature: OperatorSignature =
                    serde_json::from_str(&fs::read_to_string(path)?)?;
                key_id(&signature.key_id)?;
                if !ids.insert(signature.key_id.clone()) {
                    return Err("duplicate operator signature key id".into());
                }
                if STANDARD
                    .decode(&signature.value)
                    .ok()
                    .filter(|bytes| bytes.len() == 64)
                    .is_none()
                {
                    return Err("invalid operator signature encoding".into());
                }
                request.signatures.push(signature);
            }
            write_json(&out, &json!(request))?;
        }
        Command::ConfigFragment {
            env,
            root,
            operator,
            deployment_id,
        } => {
            config_fragment(&env, &root, &operator, &deployment_id)?;
        }
        Command::CheckKeyDir { out } => {
            key_files::check_directory(&out)?;
        }
        Command::CheckKeyPair { seed, public } => {
            let key = key_files::read_seed(&seed)?;
            if read_public(&public)? != STANDARD.encode(key.verifying_key().as_bytes()) {
                return Err("existing public key does not match the private seed".into());
            }
        }
    }
    Ok(0)
}

fn key_id(value: &str) -> std::result::Result<String, &'static str> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("use 1 to 128 ASCII letters, digits, hyphens or underscores");
    }
    Ok(value.to_owned())
}

fn pair(value: &str) -> Result<(String, &str)> {
    let (id, tail) = value
        .split_once(':')
        .ok_or("expected an id followed by ':' and a value")?;
    Ok((key_id(id)?, tail))
}

fn online_key(value: &str) -> Result<OnlineKey> {
    let (key_id, rest) = pair(value)?;
    // UTC timestamps each have 20 bytes and contain colons themselves.
    let (file, times) = rest
        .len()
        .checked_sub(42)
        .and_then(|split| rest.split_at_checked(split))
        .ok_or("expected ID:PUBFILE:NOT_BEFORE:NOT_AFTER")?;
    let times = times
        .strip_prefix(':')
        .ok_or("expected ':' before not_before")?;
    let (not_before, not_after) = times
        .split_at_checked(20)
        .ok_or("invalid not_before timestamp")?;
    let not_after = not_after
        .strip_prefix(':')
        .ok_or("expected ':' before not_after")?;
    Ok(OnlineKey {
        key_id,
        public: read_public(Path::new(file))?,
        not_before: not_before.parse()?,
        not_after: not_after.parse()?,
    })
}

fn read_public(path: &Path) -> Result<String> {
    if path.extension().is_some_and(|ext| ext == "seed") {
        return Err("expected a public key file".into());
    }
    let value = fs::read_to_string(path)?.trim().to_owned();
    if decode_public_key(&value).is_none() {
        return Err("invalid public key file".into());
    }
    Ok(value)
}

fn clock(now: Option<Timestamp>) -> Result<Timestamp> {
    if let Some(now) = now {
        return Ok(now);
    }
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    Timestamp::from_unix_seconds(i64::try_from(seconds)?)
        .ok_or_else(|| "invalid system time".into())
}

fn sign_keys(
    root_seed: &Path,
    root_id: &str,
    serial: u64,
    expires_at: Timestamp,
    online: &[String],
    out: &Path,
    now: Timestamp,
) -> Result<()> {
    let seconds_left = expires_at.unix_seconds() - now.unix_seconds();
    if !(1..=200 * DAY).contains(&seconds_left) {
        return Err("keys.json expiry must be in the future and at most 200 days away".into());
    }
    let mut keys = online
        .iter()
        .map(|value| online_key(value))
        .collect::<Result<Vec<_>>>()?;
    if keys.iter().any(|key| key.not_after > expires_at) {
        return Err("an online key expires after keys.json".into());
    }
    keys.sort_by(|left, right| left.key_id.cmp(&right.key_id));
    let mut file = json!({
        "v": 1,
        "serial": serial,
        "expires_at": expires_at,
        "keys": keys,
        "signature": { "key_id": root_id, "value": "" },
    });
    let unsigned = KeysFile::parse(&file.to_string())?;
    let root = key_files::read_seed(root_seed)?;
    file["signature"]["value"] = STANDARD
        .encode(root.sign(unsigned.signed_message().as_bytes()).to_bytes())
        .into();
    write_json(out, &file)
}

fn verify_keys(roots: &[String], file: &Path, now: Timestamp) -> Result<u8> {
    let mut pins = BTreeMap::new();
    for root in roots {
        let (id, public) = pair(root)?;
        let key = decode_public_key(public).ok_or("invalid pinned root public key")?;
        if pins.insert(id, key).is_some() {
            return Err("duplicate pinned root key id".into());
        }
    }
    let keys = KeysFile::parse(&fs::read_to_string(file)?)?;
    keys.verify(pins.get(&keys.signature.key_id), now, None)?;
    let days = (keys.expires_at.unix_seconds() - now.unix_seconds()) / DAY;
    println!("{days} days left until keys.json expires");
    if days < 21 {
        eprintln!("warning: keys.json expires in less than 21 days");
        return Ok(3);
    }
    Ok(0)
}

fn config_fragment(
    env: &Environment,
    root: &str,
    operators: &[String],
    deployment: &str,
) -> Result<()> {
    let (root_id, path) = pair(root)?;
    let root = read_public(Path::new(path))?;
    let mut distinct = BTreeSet::from([root.clone()]);
    let mut operator_keys = BTreeMap::new();
    for operator in operators {
        let (id, path) = pair(operator)?;
        let public = read_public(Path::new(path))?;
        if id == root_id
            || !distinct.insert(public.clone())
            || operator_keys.insert(id, public).is_some()
        {
            return Err("root and operator keys must have distinct ids and public keys".into());
        }
    }
    let service = toml::to_string(&json!({
        "deployment_id": deployment,
        "transfer_threshold": 2,
        "root_keys": { root_id.clone(): root.clone() },
        "operator_keys": operator_keys,
    }))?;
    let client = toml::to_string(&json!({"root_keys": [{"key_id": root_id, "public": root}]}))?;
    let name = env
        .to_possible_value()
        .expect("environment is a value enum");
    println!(
        "# ServiceConfig ({})\n{service}\n# Client registry.toml\n{client}",
        name.get_name()
    );
    Ok(())
}

fn write_json(path: &Path, value: &serde_json::Value) -> Result<()> {
    key_files::write_new(path, &serde_json::to_string_pretty(value)?)?;
    Ok(())
}
