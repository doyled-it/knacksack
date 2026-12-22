mod key_files;
mod meta;

use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use clap::{Args, Parser, Subcommand, ValueEnum};
use ed25519_dalek::{Signer, VerifyingKey};
use knacksack_index::registry::{
    KeysFile, OnlineKey, Timestamp, decode_public_key, verifies_signature,
};
use registry_service::operator::{
    OperatorRequest, OperatorSignature, supported_action, valid_nonce,
};
use serde_json::json;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const DAY: i64 = 86_400;
const MAX_SERIAL: u64 = 9_007_199_254_740_991;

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
        #[arg(long, value_parser = key_id)]
        id: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Sign a new keys.json with an offline root seed.
    SignKeys(SignKeysArgs),
    /// Verify keys.json against explicit pinned roots.
    VerifyKeys {
        #[arg(long, required = true, value_name = "ID:PUBLIC_BASE64")]
        root: Vec<String>,
        #[arg(long)]
        file: PathBuf,
        #[arg(long, hide = true)]
        now: Option<Timestamp>,
        /// Require every pinned root to match the Worker's TOML overlay.
        #[arg(long)]
        root_overlay: Option<PathBuf>,
        /// Verify an expired list for recovery.
        #[arg(long)]
        allow_expired: bool,
    },
    /// Verify signed metadata and report mirror alerts.
    VerifyMeta(meta::VerifyMetaArgs),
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
        #[arg(long, requires = "deployment_id", value_name = "ID:PUBFILE")]
        operator_key: Vec<String>,
        #[arg(long, value_parser = key_id)]
        deployment_id: Option<String>,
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

#[derive(Args)]
struct SignKeysArgs {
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
    #[arg(long, hide = true)]
    now: Option<Timestamp>,
    #[command(flatten)]
    serial_base: SerialBase,
    /// Additional pinned root for verifying the current list during root rotation.
    #[arg(long, requires = "current", value_name = "ID:PUBLIC_BASE64")]
    root: Vec<String>,
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct SerialBase {
    /// Start a new registry key list at serial 1.
    #[arg(long)]
    initial: bool,
    /// Verify the current list and advance its serial.
    #[arg(long)]
    current: Option<PathBuf>,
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
        Command::GenKey { id, out } => {
            let directory = key_files::check_directory(&out)?;
            key_files::create_directory(&directory)?;
            let directory = key_files::check_directory(&directory)?;
            let public = key_files::write_key_pair(&directory, &id)?;
            println!("{id} {public}");
        }
        Command::SignKeys(args) => sign_keys(args)?,
        Command::VerifyKeys {
            root,
            file,
            now,
            allow_expired,
            root_overlay,
        } => {
            if let Some(overlay) = root_overlay {
                check_root_overlay(&root, &overlay)?;
            }
            return verify_keys(&root, &file, clock(now)?, allow_expired);
        }
        Command::VerifyMeta(args) => return meta::verify(args),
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
            eprintln!(
                "Action: {}\nDeployment ID: {deployment_id}\nIssued at: {}\nNonce: {}\nbody SHA-256: {}",
                request.action,
                request.issued_at,
                request.nonce,
                request.body_sha256()
            );
        }
        Command::OperatorAssemble {
            request,
            sig,
            operator_key,
            deployment_id,
        } => {
            assemble(request, &sig, &operator_key, deployment_id.as_deref())?;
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
            if read_public(&public, None)? != STANDARD.encode(key.verifying_key().as_bytes()) {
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

fn online_key(value: &str, root_seed: &[u8; 32]) -> Result<OnlineKey> {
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
        public: read_public(Path::new(file), Some(root_seed))?,
        not_before: not_before.parse()?,
        not_after: not_after.parse()?,
    })
}

fn read_public(path: &Path, root_seed: Option<&[u8; 32]>) -> Result<String> {
    const SEED_LIKE: &str = "the file looks like a seed; use a tagged ed25519-public file";
    if path.extension().is_some_and(|ext| ext == "seed") {
        return Err(SEED_LIKE.into());
    }
    let text = Zeroizing::new(fs::read_to_string(path)?);
    let value = text
        .trim()
        .strip_prefix(key_files::PUBLIC_PREFIX)
        .ok_or("this is either a seed or a public key file from an older version of the tool without the ed25519-public: marker; public keys must start with ed25519-public:")?;
    if let Some(root_seed) = root_seed
        && let Some(bytes) = key_files::decode_seed(value)
    {
        if root_seed == &*bytes {
            return Err(SEED_LIKE.into());
        }
        let file = path.canonicalize()?;
        let resolved = file
            .parent()
            .ok_or("could not locate the public key directory")?;
        let supplied = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .canonicalize()?;
        let directories = [resolved, supplied.as_path()];
        let directories = if resolved == supplied {
            &directories[..1]
        } else {
            &directories[..]
        };
        key_files::reject_seed_match(directories, &bytes)?;
    }
    if decode_public_key(value).is_none() {
        return Err("invalid public key file".into());
    }
    Ok(value.to_owned())
}

fn clock(now: Option<Timestamp>) -> Result<Timestamp> {
    if let Some(now) = now {
        if env::var_os("KS_REGISTRY_TOOLS_TEST_CLOCK").as_deref() != Some("1".as_ref()) {
            return Err("--now requires KS_REGISTRY_TOOLS_TEST_CLOCK=1".into());
        }
        return Ok(now);
    }
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    Timestamp::from_unix_seconds(i64::try_from(seconds)?)
        .ok_or_else(|| "invalid system time".into())
}

fn sign_keys(args: SignKeysArgs) -> Result<()> {
    let now = clock(args.now)?;
    let seconds_left = args.expires_at.unix_seconds() - now.unix_seconds();
    if !(1..=180 * DAY).contains(&seconds_left) {
        return Err("keys.json expiry must be in the future and at most 180 days away".into());
    }
    let root = key_files::read_seed(&args.root_seed)?;
    check_serial(&args, root.verifying_key(), now)?;
    let mut keys = args
        .online
        .iter()
        .map(|value| online_key(value, root.as_bytes()))
        .collect::<Result<Vec<_>>>()?;
    for key in &keys {
        if key.not_after > args.expires_at {
            return Err("an online key expires after keys.json".into());
        }
        if key.not_after.unix_seconds() - key.not_before.unix_seconds() > 120 * DAY {
            return Err("an online key window exceeds 120 days".into());
        }
        if key.not_before.unix_seconds() - now.unix_seconds() > 300 {
            return Err("an online key starts more than 5 minutes in the future".into());
        }
    }
    keys.sort_by(|left, right| left.key_id.cmp(&right.key_id));
    let mut file = json!({
        "v": 1,
        "serial": args.serial,
        "expires_at": args.expires_at,
        "keys": keys,
        "signature": { "key_id": args.root_id, "value": "" },
    });
    let unsigned = KeysFile::parse(&file.to_string())?;
    file["signature"]["value"] = STANDARD
        .encode(root.sign(unsigned.signed_message().as_bytes()).to_bytes())
        .into();
    write_json(&args.out, &file)?;
    println!("keys.json expires at {}", args.expires_at);
    for key in &keys {
        println!("Online key {} expires at {}", key.key_id, key.not_after);
    }
    Ok(())
}

fn check_serial(args: &SignKeysArgs, root: VerifyingKey, now: Timestamp) -> Result<()> {
    if !(1..=MAX_SERIAL).contains(&args.serial) {
        return Err("serial must be between 1 and 9007199254740991".into());
    }
    if let Some(path) = &args.serial_base.current {
        let mut pins = parse_roots(&args.root)?;
        if pins
            .insert(args.root_id.clone(), root)
            .is_some_and(|previous| previous != root)
        {
            return Err("the supplied root pin conflicts with the signing root id".into());
        }
        let current = KeysFile::parse(&fs::read_to_string(path)?)?;
        // An expired signed list still establishes the serial to advance.
        current.verify(
            pins.get(&current.signature.key_id),
            now.min(current.expires_at),
            None,
        )?;
        if args.serial <= current.serial {
            return Err("the new serial must exceed the verified current serial".into());
        }
    } else if args.serial != 1 {
        return Err("the initial list must use serial 1".into());
    }
    Ok(())
}

fn parse_roots(roots: &[String]) -> Result<BTreeMap<String, VerifyingKey>> {
    let mut pins = BTreeMap::new();
    for root in roots {
        let (id, public) = pair(root)?;
        let key = decode_public_key(public).ok_or("invalid pinned root public key")?;
        if pins.insert(id, key).is_some() {
            return Err("duplicate pinned root key id".into());
        }
    }
    Ok(pins)
}

fn check_root_overlay(roots: &[String], path: &Path) -> Result<()> {
    let overlay: toml::Table = toml::from_str(&fs::read_to_string(path)?)?;
    let configured = overlay
        .get("root_keys")
        .and_then(toml::Value::as_table)
        .filter(|table| !table.is_empty())
        .ok_or("configure root_keys in the Worker overlay before publishing keys")?;
    for root in roots {
        let (id, public) = pair(root)?;
        if configured.get(&id).and_then(toml::Value::as_str) != Some(public) {
            return Err(format!("{id} is not in root_keys with the requested public key").into());
        }
    }
    Ok(())
}

fn verify_keys(roots: &[String], file: &Path, now: Timestamp, allow_expired: bool) -> Result<u8> {
    let pins = parse_roots(roots)?;
    let keys = KeysFile::parse(&fs::read_to_string(file)?)?;
    // Use the shared verifier, relaxing its clock only for the explicit recovery path.
    let verify_at = if allow_expired {
        now.min(keys.expires_at)
    } else {
        now
    };
    keys.verify(pins.get(&keys.signature.key_id), verify_at, None)?;
    if now > keys.expires_at {
        println!("keys.json expired at {}", keys.expires_at);
        return Ok(0);
    }
    let days = (keys.expires_at.unix_seconds() - now.unix_seconds()) / DAY;
    println!("{days} days left until keys.json expires");
    if days < 21 {
        eprintln!("warning: keys.json expires in less than 21 days");
        return Ok(3);
    }
    Ok(0)
}

fn assemble(
    args: RequestArgs,
    paths: &[PathBuf],
    operator_keys: &[String],
    deployment: Option<&str>,
) -> Result<()> {
    let (mut request, out) = args.envelope()?;
    let mut ids = BTreeSet::new();
    for path in paths {
        let signature: OperatorSignature = serde_json::from_str(&fs::read_to_string(path)?)?;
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
    if !operator_keys.is_empty() {
        let deployment = deployment.ok_or("--operator-key requires --deployment-id")?;
        verify_operator_signatures(&request, operator_keys, deployment)?;
    }
    write_json(&out, &json!(request))
}

fn verify_operator_signatures(
    request: &OperatorRequest,
    specs: &[String],
    deployment: &str,
) -> Result<()> {
    let mut pins = BTreeMap::new();
    let mut distinct = BTreeSet::new();
    for spec in specs {
        let (id, path) = pair(spec)?;
        let public = read_public(Path::new(path), None)?;
        if !distinct.insert(public.clone()) {
            return Err("repeated operator public key".into());
        }
        let key = decode_public_key(&public).ok_or("invalid operator public key")?;
        if pins.insert(id, key).is_some() {
            return Err("duplicate operator public key id".into());
        }
    }
    let message = request.signed_message(deployment);
    for signature in &request.signatures {
        let key = pins
            .get(&signature.key_id)
            .ok_or("no public key for the operator signature")?;
        if !verifies_signature(key, &signature.value, &message) {
            return Err("invalid operator signature".into());
        }
    }
    Ok(())
}

fn config_fragment(
    env: &Environment,
    root: &str,
    operators: &[String],
    deployment: &str,
) -> Result<()> {
    let (root_id, path) = pair(root)?;
    let root = read_public(Path::new(path), None)?;
    let mut distinct = BTreeSet::from([root.clone()]);
    let mut operator_keys = BTreeMap::new();
    for operator in operators {
        let (id, path) = pair(operator)?;
        let public = read_public(Path::new(path), None)?;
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
