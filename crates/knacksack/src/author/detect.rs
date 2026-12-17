use std::{fs, io, path::Path};

use crate::manifest;

use super::{HOOKS, MCP, claude, codex, invalid, mcp_servers, optional, read_object};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Marketplace,
    Plugin,
    Skill,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Marketplace => "marketplace",
            Self::Plugin => "plugin",
            Self::Skill => "skill",
        }
    }
}

pub fn detect(root: &Path) -> io::Result<Kind> {
    let path = root.join("ks.toml");
    let marketplace = match optional(fs::read_to_string(&path))? {
        Some(text) => manifest::parse(&text)
            .map_err(|error| invalid(&path, error))?
            .marketplace
            .is_some(),
        None => false,
    };
    detect_kind(root, marketplace)
}

pub(super) fn detect_kind(root: &Path, marketplace: bool) -> io::Result<Kind> {
    find_kind(root, marketplace)?.ok_or_else(|| {
        invalid(
            root,
            "nothing to check; expected a marketplace, plugin, or SKILL.md",
        )
    })
}

pub(super) fn find_kind(root: &Path, marketplace: bool) -> io::Result<Option<Kind>> {
    let claude_plugin = if marketplace {
        root.join(claude::PLUGIN_FILE).exists()
    } else {
        root.join(".claude-plugin").is_dir()
    };
    let plugin = claude_plugin
        || root.join(codex::PLUGIN_DIR).is_dir()
        || ["skills", "agents", "commands"]
            .into_iter()
            .any(|dir| root.join(dir).is_dir())
        || [HOOKS, MCP]
            .into_iter()
            .any(|file| root.join(file).is_file());
    match (marketplace, plugin) {
        (true, true) => Err(invalid(
            root,
            "both marketplace and plugin markers are present",
        )),
        (true, false) => Ok(Some(Kind::Marketplace)),
        (false, true) => Ok(Some(Kind::Plugin)),
        (false, false) => crate::agents::build::root_skill_file(root)
            .map(|file| file.map(|_| Kind::Skill))
            .map_err(|error| {
                if error.is_symlink() {
                    io::Error::new(io::ErrorKind::InvalidData, error)
                } else {
                    invalid(root, error)
                }
            }),
    }
}

#[derive(Debug, Default, Eq, PartialEq)]
pub struct Components {
    pub skills: Vec<String>,
    pub commands: Vec<String>,
    pub agents: Vec<String>,
    pub hooks: Vec<String>,
    pub mcp_servers: Vec<String>,
}

pub fn scan_components(root: &Path) -> io::Result<Components> {
    let hooks_path = root.join(HOOKS);
    let hooks = match read_object(&hooks_path)? {
        Some(document) => crate::executable::hook_file_events(&document)
            .map_err(|error| {
                let message = match error.as_str() {
                    "missing hooks object" | "hooks must be a JSON object" => {
                        "expected an object at hooks"
                    }
                    other => other,
                };
                invalid(&hooks_path, message)
            })?
            .map_or_else(Vec::new, keys),
        None => Vec::new(),
    };
    let mcp_path = root.join(MCP);
    let mcp = read_object(&mcp_path)?;
    let mcp_servers = match &mcp {
        Some(document) => keys(mcp_servers(&mcp_path, document)?),
        None => Vec::new(),
    };
    Ok(Components {
        skills: component_names(&root.join("skills"), |path| {
            path.join("SKILL.md")
                .is_file()
                .then(|| path.file_name())
                .flatten()
        })?,
        commands: component_names(&root.join("commands"), markdown_name)?,
        agents: component_names(&root.join("agents"), markdown_name)?,
        hooks,
        mcp_servers,
    })
}

fn keys(map: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    let mut keys: Vec<_> = map.keys().cloned().collect();
    keys.sort_unstable();
    keys
}

fn markdown_name(path: &Path) -> Option<&std::ffi::OsStr> {
    if path.extension().is_some_and(|ext| ext == "md") && path.is_file() {
        return path.file_stem();
    }
    None
}

fn component_names(
    directory: &Path,
    name: impl Fn(&Path) -> Option<&std::ffi::OsStr>,
) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    if let Some(entries) = optional(fs::read_dir(directory))? {
        for entry in entries {
            let path = entry?.path();
            if let Some(name) = name(&path) {
                names.push(
                    name.to_str()
                        .ok_or_else(|| invalid(&path, "expected a UTF-8 name"))?
                        .to_owned(),
                );
            }
        }
    }
    names.sort_unstable();
    Ok(names)
}

#[derive(Debug, Eq, PartialEq)]
pub struct Skill {
    pub name: String,
    pub description: String,
}

pub fn read_skill(path: &Path) -> io::Result<Skill> {
    let text = fs::read_to_string(path)?;
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next() != Some("---") {
        return Err(invalid(path, "expected frontmatter starting with ---"));
    }
    let (mut name, mut description) = (None, None);
    let mut reading_field = false;
    for line in lines {
        if line == "---" {
            return Ok(Skill {
                name: name.ok_or_else(|| invalid(path, "frontmatter is missing name"))?,
                description: description
                    .ok_or_else(|| invalid(path, "frontmatter is missing description"))?,
            });
        }
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            if reading_field {
                return Err(invalid(path, "name and description must be on one line"));
            }
            continue;
        }
        reading_field = false;
        if let Some((key, value)) = line.split_once(':') {
            let field = match key.trim_end() {
                "name" => &mut name,
                "description" => &mut description,
                _ => continue,
            };
            if field.is_some() {
                return Err(invalid(path, format!("duplicate {key} in frontmatter")));
            }
            let value = scalar(value.trim())
                .ok_or_else(|| invalid(path, format!("expected a non-empty, single-line {key}")))?;
            *field = Some(value);
            reading_field = true;
        }
    }
    Err(invalid(path, "expected closing --- after frontmatter"))
}

fn scalar(value: &str) -> Option<String> {
    let value = match value.as_bytes().first()? {
        b'|' | b'>' => return None,
        b'\'' => value
            .strip_prefix('\'')?
            .strip_suffix('\'')?
            .replace("''", "'"),
        b'"' => serde_json::from_str(value).ok()?,
        _ => value.to_owned(),
    };
    (!value.trim().is_empty() && !value.contains(['\r', '\n'])).then_some(value)
}
