use super::{BTreeMap, Entry, EntryKind, Reader, fold_package_path, normalize};

const JS_EXTENSIONS: &[&str] = &[
    ".js", ".json", ".node", ".mjs", ".cjs", ".ts", ".mts", ".cts",
];

pub(super) type PackageCache<'a> = BTreeMap<String, BTreeMap<String, Resolution<'a>>>;
type Resolution<'a> = Result<Option<&'a Entry>, JsPackageError>;

impl<'a> Reader<'a, '_, '_> {
    pub(super) fn javascript(&self, path: &str) -> Option<(&str, Option<&'a Entry>)> {
        self.javascript_file(path).or_else(|| {
            self.lookup(&format!("{path}/package.json"))
                .or_else(|| self.javascript_file(&format!("{path}/index")))
        })
    }

    fn javascript_file(&self, path: &str) -> Option<(&str, Option<&'a Entry>)> {
        self.lookup(path).or_else(|| {
            JS_EXTENSIONS
                .iter()
                .map(|ext| format!("{path}{ext}"))
                .find_map(|candidate| self.lookup(&candidate))
        })
    }

    pub(super) fn javascript_package(&mut self, importer: &str, specifier: &str) -> Resolution<'a> {
        if let Some(&result) = self
            .javascript_packages
            .get(importer)
            .and_then(|items| items.get(specifier))
        {
            return result;
        }
        let result = self.find_javascript_package(importer, specifier);
        if !matches!(result, Err(JsPackageError::Limit)) {
            self.javascript_packages
                .entry(importer.to_owned())
                .or_default()
                .insert(specifier.to_owned(), result);
        }
        result
    }

    fn find_javascript_package(&mut self, importer: &str, specifier: &str) -> Resolution<'a> {
        let Some((name, subpath)) = js_package_name(specifier) else {
            return Err(JsPackageError::Unread);
        };
        let mut directory = importer;
        loop {
            self.package
                .spend(directory.len().saturating_add(specifier.len()).max(1))
                .map_err(|_| JsPackageError::Limit)?;
            if directory.rsplit('/').next() != Some("node_modules") {
                let root = if directory.is_empty() {
                    format!("node_modules/{name}")
                } else {
                    format!("{directory}/node_modules/{name}")
                };
                if let Some(entry) = self.javascript_package_at(&root, subpath)? {
                    return Ok(Some(entry));
                }
            }
            if directory.is_empty() {
                break;
            }
            directory = directory.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
        let local = normalize(importer, specifier).ok_or(JsPackageError::Unread)?;
        self.javascript_file(&local)
            .or_else(|| {
                (!importer.is_empty())
                    .then(|| self.javascript_file(specifier))
                    .flatten()
            })
            .map(|(_, entry)| entry.ok_or(JsPackageError::Unread))
            .transpose()
    }

    fn javascript_package_at(
        &mut self,
        root: &str,
        subpath: Option<&str>,
    ) -> Result<Option<&'a Entry>, JsPackageError> {
        let mut main = None;
        let mut exports = false;
        let metadata = format!("{root}/package.json");
        if let Some((key, entry)) = self.lookup(&metadata) {
            let entry = entry
                .filter(|entry| entry.kind != EntryKind::Symlink && self.reach.contains(key))
                .ok_or(JsPackageError::Unread)?;
            let bytes = entry.bytes.len();
            self.admit(bytes)
                .and_then(|()| self.package.admit(bytes))
                .and_then(|()| self.package.spend(bytes.max(1)))
                .map_err(|_| JsPackageError::Limit)?;
            let contents = crate::executable::read_json_strict(&entry.bytes)
                .map_err(|_| JsPackageError::Unread)?;
            let manifest = contents.as_object().ok_or(JsPackageError::Unread)?;
            if let Some(target) = manifest.get("exports") {
                // Conditional exports can depend on the loader and runtime.
                let export = match subpath {
                    Some(path) => target
                        .get(format!("./{path}"))
                        .and_then(serde_json::Value::as_str),
                    None => target
                        .as_str()
                        .or_else(|| target.get(".").and_then(serde_json::Value::as_str)),
                };
                main = Some(
                    export
                        .filter(|path| {
                            path.starts_with("./")
                                && !path.contains('%')
                                && !path
                                    .split('/')
                                    .any(|part| matches!(part, ".." | "node_modules"))
                        })
                        .ok_or(JsPackageError::Unread)?
                        .to_owned(),
                );
                exports = true;
            } else if let Some(target) = manifest.get("main").filter(|_| subpath.is_none()) {
                main = Some(target.as_str().ok_or(JsPackageError::Unread)?.to_owned());
            }
        }
        let target = if let Some(suffix) = main.as_deref().or(subpath) {
            let relative = normalize("", suffix).ok_or(JsPackageError::Unread)?;
            format!("{root}/{relative}")
        } else {
            root.to_owned()
        };
        let mut candidate = if exports {
            self.lookup(&target)
        } else if target == root {
            self.javascript_file(root)
                .or_else(|| self.javascript_file(&format!("{root}/index")))
        } else {
            self.javascript(&target)
        };
        if candidate.is_none() && !exports && main.is_some() {
            candidate = self.javascript_file(&format!("{root}/index"));
        }
        if let Some((_, entry)) = candidate {
            return entry.map(Some).ok_or(JsPackageError::Unread);
        }
        let prefix = format!("{}/", fold_package_path(root));
        if self
            .package
            .files
            .range(prefix.clone()..)
            .next()
            .is_some_and(|(key, _)| key.starts_with(&prefix))
        {
            return Err(JsPackageError::Unread);
        }
        Ok(None)
    }
}

#[derive(Clone, Copy)]
pub(super) enum JsPackageError {
    Unread,
    Limit,
}

fn js_package_name(specifier: &str) -> Option<(&str, Option<&str>)> {
    if specifier.starts_with(['.', '#']) || specifier.contains(['\\', ':', '\0']) {
        return None;
    }
    let mut components = specifier.split('/');
    let first = components.next()?;
    let length = first.len()
        + if first.starts_with('@') {
            1 + components.next()?.len()
        } else {
            0
        };
    if specifier
        .split('/')
        .any(|component| matches!(component, "" | "." | ".."))
    {
        return None;
    }
    let (name, tail) = specifier.split_at(length);
    Some((name, tail.strip_prefix('/')))
}
