use std::collections::BTreeMap;

use serde::Serialize;

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct PluginRef {
    pub name: String,
    pub source: String,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct ChangedPlugin {
    pub name: String,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct PluginDiff {
    pub added: Vec<PluginRef>,
    pub removed: Vec<PluginRef>,
    pub changed: Vec<ChangedPlugin>,
}

impl PluginDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

pub fn diff_plugins(old: &[(String, String)], new: &[(String, String)]) -> PluginDiff {
    let old: BTreeMap<_, _> = old.iter().map(|(name, source)| (name, source)).collect();
    let new: BTreeMap<_, _> = new.iter().map(|(name, source)| (name, source)).collect();
    let mut diff = PluginDiff::default();
    for (&name, &source) in &new {
        match old.get(name) {
            None => diff.added.push(PluginRef {
                name: name.clone(),
                source: source.clone(),
            }),
            Some(&from) if from != source => diff.changed.push(ChangedPlugin {
                name: name.clone(),
                from: from.clone(),
                to: source.clone(),
            }),
            _ => {}
        }
    }
    for (name, source) in old {
        if !new.contains_key(name) {
            diff.removed.push(PluginRef {
                name: name.clone(),
                source: source.clone(),
            });
        }
    }
    diff
}
