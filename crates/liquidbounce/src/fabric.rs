/*
 * This file is part of LiquidLauncher (https://github.com/CCBlueX/LiquidLauncher)
 *
 * Copyright (c) 2015 - 2026 CCBlueX
 *
 * LiquidLauncher is free software: you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * LiquidLauncher is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with LiquidLauncher. If not, see <https://www.gnu.org/licenses/>.
 */

//! Resolves compatible Fabric Loader and Fabric API versions from mod `fabric.mod.json`
//! constraints and the Fabric Meta / Modrinth APIs.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use reqwest::Url;
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::fs;
use tracing::{debug, warn};

use liquidlauncher_minecraft::utils::zip_entry;
use liquidlauncher_minecraft::HTTP_CLIENT;

const FABRIC_META_LOADER_URL: &str = "https://meta.fabricmc.net/v2/versions/loader";
const MODRINTH_FABRIC_API_VERSIONS_URL: &str =
    "https://api.modrinth.com/v2/project/P7dR8mSH/version";

/// A Fabric Loader version returned by Fabric Meta.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FabricLoaderVersion {
    pub version: String,
    pub stable: bool,
}

/// A Fabric API version returned by Modrinth.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FabricApiVersion {
    #[serde(rename = "id")]
    pub version_id: String,
    pub version_number: String,
    pub version_type: String,
}

#[derive(Deserialize)]
struct FabricMetaLoaderEntry {
    loader: FabricLoaderVersion,
}

/// A dependency predicate specification in `fabric.mod.json`: either a single string or an array
/// of alternative predicate strings (OR'd for `depends`, all forbidden for `breaks`).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum DependencySpec {
    Single(String),
    Multiple(Vec<String>),
}

impl DependencySpec {
    fn into_vec(self) -> Vec<String> {
        match self {
            DependencySpec::Single(s) => vec![s],
            DependencySpec::Multiple(v) => v,
        }
    }
}

#[derive(Debug, Deserialize, Default)]
struct FabricModJson {
    #[serde(default)]
    depends: HashMap<String, DependencySpec>,
    #[serde(default)]
    breaks: HashMap<String, DependencySpec>,
}

/// Collected `fabricloader` and Fabric API (`fabric-api` / `fabric`) constraints from mods.
#[derive(Debug, Default, Clone)]
pub struct FabricConstraints {
    pub loader_depends: Vec<Vec<String>>,
    pub loader_breaks: Vec<Vec<String>>,
    pub api_depends: Vec<Vec<String>>,
    pub api_breaks: Vec<Vec<String>>,
}

impl FabricConstraints {
    pub fn merge(&mut self, other: FabricConstraints) {
        self.loader_depends.extend(other.loader_depends);
        self.loader_breaks.extend(other.loader_breaks);
        self.api_depends.extend(other.api_depends);
        self.api_breaks.extend(other.api_breaks);
    }

    pub fn satisfies_loader(&self, version: &str) -> bool {
        satisfies(version, &self.loader_depends, &self.loader_breaks)
    }

    pub fn satisfies_api(&self, version: &str) -> bool {
        satisfies(version, &self.api_depends, &self.api_breaks)
    }
}

/// Parses `depends` and `breaks` constraints for `fabricloader` and Fabric API from a
/// `fabric.mod.json` byte slice.
pub fn parse_mod_json(bytes: &[u8]) -> Result<FabricConstraints> {
    let mod_json: FabricModJson = serde_json::from_slice(bytes)?;
    let mut constraints = FabricConstraints::default();

    for (id, spec) in mod_json.depends {
        match id.as_str() {
            "fabricloader" => constraints.loader_depends.push(spec.into_vec()),
            "fabric-api" | "fabric" => constraints.api_depends.push(spec.into_vec()),
            _ => {}
        }
    }

    for (id, spec) in mod_json.breaks {
        match id.as_str() {
            "fabricloader" => constraints.loader_breaks.push(spec.into_vec()),
            "fabric-api" | "fabric" => constraints.api_breaks.push(spec.into_vec()),
            _ => {}
        }
    }

    Ok(constraints)
}

/// Reads `fabric.mod.json` constraints from a single mod `.jar`, if present.
pub async fn read_jar_constraints(jar: &Path) -> Result<Option<FabricConstraints>> {
    let file = fs::File::open(jar).await?;
    let Some(bytes) = zip_entry(file, |name| name == "fabric.mod.json").await? else {
        return Ok(None);
    };
    Ok(Some(parse_mod_json(&bytes)?))
}

/// Reads `fabric.mod.json` constraints from all `.jar` files in `dir`.
/// Unreadable or non-Fabric jars are skipped with a log message.
pub async fn read_dir_constraints(dir: &Path) -> FabricConstraints {
    let mut constraints = FabricConstraints::default();
    let mut entries = match fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return constraints,
        Err(err) => {
            warn!("Failed to read mod directory {}: {:?}", dir.display(), err);
            return constraints;
        }
    };

    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("jar") {
            continue;
        }
        if !entry
            .file_type()
            .await
            .map(|ft| ft.is_file())
            .unwrap_or(false)
        {
            continue;
        }
        match read_jar_constraints(&path).await {
            Ok(Some(jar_constraints)) => constraints.merge(jar_constraints),
            Ok(None) => {}
            Err(err) => {
                debug!(
                    "Skipping fabric.mod.json in {}: {:?}",
                    path.display(),
                    err
                );
            }
        }
    }

    constraints
}

/// Fetches available Fabric Loader versions for a Minecraft version from Fabric Meta.
pub async fn fetch_loader_versions(mc_version: &str) -> Result<Vec<FabricLoaderVersion>> {
    let mut url = Url::parse(FABRIC_META_LOADER_URL)?;
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("Invalid Fabric Meta URL"))?
        .push(mc_version);
    let entries: Vec<FabricMetaLoaderEntry> = HTTP_CLIENT
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(entries.into_iter().map(|entry| entry.loader).collect())
}

/// Fetches available Fabric API versions for a Minecraft version from Modrinth.
pub async fn fetch_api_versions(mc_version: &str) -> Result<Vec<FabricApiVersion>> {
    let url = Url::parse_with_params(
        MODRINTH_FABRIC_API_VERSIONS_URL,
        &[
            ("loaders", &json!(["fabric"]).to_string()),
            ("game_versions", &json!([mc_version]).to_string()),
        ],
    )?;
    let versions: Vec<FabricApiVersion> = HTTP_CLIENT
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(versions)
}

/// Resolves a compatible Fabric API version from `available`.
///
/// When `build_api_version` already satisfies `constraints`, it is kept (if present in `available`)
/// so mods that mixin into Fabric API internals are not broken by newer releases. Otherwise, picks
/// the newest compatible version (preferring `release` versions) that is `>= build_api_version`.
pub fn resolve_fabric_api<'a>(
    build_api_version: &str,
    constraints: &FabricConstraints,
    available: &'a [FabricApiVersion],
) -> Option<&'a FabricApiVersion> {
    let min_version = parse_fabric_version(build_api_version);

    if let Some(min) = &min_version {
        if constraints.satisfies_api(build_api_version) {
            if let Some(current) = available.iter().find(|v| {
                parse_fabric_version(&v.version_number)
                    .is_some_and(|parsed| parsed.cmp_precedence(min) == Ordering::Equal)
            }) {
                return Some(current);
            }
        }
    }

    let pick = |releases_only: bool| -> Option<&'a FabricApiVersion> {
        available
            .iter()
            .filter(|v| !releases_only || v.version_type == "release")
            .filter_map(|v| {
                let parsed = parse_fabric_version(&v.version_number)?;
                if let Some(min) = &min_version {
                    if parsed.cmp_precedence(min) == Ordering::Less {
                        return None;
                    }
                }
                if !constraints.satisfies_api(&v.version_number) {
                    return None;
                }
                Some((v, parsed))
            })
            .max_by(|(_, a), (_, b)| a.cmp_precedence(b))
            .map(|(v, _)| v)
    };

    pick(true).or_else(|| pick(false))
}

/// Picks the newest `stable` Fabric Loader version from `available` that satisfies `constraints`
/// and is `>= build_loader_version`.
pub fn resolve_fabric_loader<'a>(
    build_loader_version: &str,
    constraints: &FabricConstraints,
    available: &'a [FabricLoaderVersion],
) -> Option<&'a FabricLoaderVersion> {
    let min_version = parse_fabric_version(build_loader_version);

    available
        .iter()
        .filter(|v| v.stable)
        .filter_map(|v| {
            let parsed = parse_fabric_version(&v.version)?;
            if let Some(min) = &min_version {
                if parsed.cmp_precedence(min) == Ordering::Less {
                    return None;
                }
            }
            if !constraints.satisfies_loader(&v.version) {
                return None;
            }
            Some((v, parsed))
        })
        .max_by(|(_, a), (_, b)| a.cmp_precedence(b))
        .map(|(v, _)| v)
}

fn satisfies(version: &str, depends: &[Vec<String>], breaks: &[Vec<String>]) -> bool {
    let Some(parsed) = parse_fabric_version(version) else {
        return false;
    };

    let deps_ok = depends.iter().all(|group| {
        group.is_empty() || group.iter().any(|pred| matches_predicate(&parsed, pred))
    });
    if !deps_ok {
        return false;
    }

    let breaks_hit = breaks
        .iter()
        .any(|group| group.iter().any(|pred| matches_predicate(&parsed, pred)));
    !breaks_hit
}

/// Parses a Fabric SemVer version string, normalizing 1- or 2-part cores (e.g. `0.19` -> `0.19.0`)
/// while preserving any `-pre` and `+build` suffixes.
pub fn parse_fabric_version(raw: &str) -> Option<Version> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = normalize_version_core(trimmed);
    Version::parse(&normalized).ok()
}

/// Evaluates a single Fabric SemVer predicate string (space-separated AND clauses) against a
/// parsed version.
pub fn matches_predicate(version: &Version, predicate: &str) -> bool {
    parse_fabric_predicate(predicate).is_some_and(|req| req.matches(version))
}

/// Normalizes a Fabric SemVer predicate string into a `semver::VersionReq`.
pub fn parse_fabric_predicate(predicate: &str) -> Option<VersionReq> {
    let trimmed = predicate.trim();
    if trimmed.is_empty() || matches!(trimmed, "*" | "x" | "X") {
        return Some(VersionReq::STAR);
    }

    let mut clauses = Vec::new();
    let mut pending_op: Option<&str> = None;

    for token in trimmed.split_whitespace() {
        if matches!(token, ">=" | "<=" | ">" | "<" | "=" | "^" | "~") {
            pending_op = Some(token);
            continue;
        }
        let combined = match pending_op.take() {
            Some(op) => format!("{op}{token}"),
            None => token.to_owned(),
        };
        clauses.push(normalize_clause(&combined)?);
    }

    if clauses.is_empty() {
        return Some(VersionReq::STAR);
    }

    VersionReq::parse(&clauses.join(", ")).ok()
}

fn normalize_clause(clause: &str) -> Option<String> {
    let (op, rest) = split_operator(clause);
    // Strip +build metadata: SemVer predicates ignore build metadata and semver::VersionReq
    // rejects `+...` in comparators.
    let without_build = rest.split_once('+').map_or(rest, |(left, _)| left);
    if without_build.is_empty() {
        return None;
    }

    if matches!(without_build, "*" | "x" | "X") {
        return Some("*".to_owned());
    }

    let has_wildcard = without_build
        .split('.')
        .any(|seg| matches!(seg, "*" | "x" | "X"));
    if has_wildcard {
        let normalized = without_build
            .split('.')
            .map(|seg| if matches!(seg, "x" | "X") { "*" } else { seg })
            .collect::<Vec<_>>()
            .join(".");
        return if op.is_empty() || op == "=" {
            Some(normalized)
        } else {
            Some(format!("{op}{}", normalized.replace('*', "0")))
        };
    }

    let normalized_ver = normalize_version_core(without_build);
    if op.is_empty() {
        // Bare versions in Fabric SemVer mean exact match, not caret.
        Some(format!("={normalized_ver}"))
    } else {
        Some(format!("{op}{normalized_ver}"))
    }
}

fn split_operator(clause: &str) -> (&str, &str) {
    for op in [">=", "<=", ">", "<", "=", "^", "~"] {
        if let Some(rest) = clause.strip_prefix(op) {
            return (op, rest);
        }
    }
    ("", clause)
}

fn normalize_version_core(ver: &str) -> String {
    let (before_build, build) = match ver.split_once('+') {
        Some((left, right)) => (left, Some(right)),
        None => (ver, None),
    };
    let (core, pre) = match before_build.split_once('-') {
        Some((left, right)) => (left, Some(right)),
        None => (before_build, None),
    };

    let dot_count = core.bytes().filter(|&b| b == b'.').count();
    let mut out = match dot_count {
        0 => format!("{core}.0.0"),
        1 => format!("{core}.0"),
        _ => core.to_owned(),
    };
    if let Some(pre) = pre {
        out.push('-');
        out.push_str(pre);
    }
    if let Some(build) = build {
        out.push('+');
        out.push_str(build);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api_ver(id: &str, number: &str, version_type: &str) -> FabricApiVersion {
        FabricApiVersion {
            version_id: id.to_owned(),
            version_number: number.to_owned(),
            version_type: version_type.to_owned(),
        }
    }

    fn loader_ver(version: &str, stable: bool) -> FabricLoaderVersion {
        FabricLoaderVersion {
            version: version.to_owned(),
            stable,
        }
    }

    #[test]
    fn parses_depends_and_breaks_string_and_array_forms() {
        let json = br#"{
            "schemaVersion": 1,
            "id": "example",
            "version": "1.0.0",
            "depends": {
                "fabricloader": ">=0.16.0",
                "fabric-api": [">=0.160.0", ">=0.150.0 <0.155.0"],
                "minecraft": "26.3"
            },
            "breaks": {
                "fabric-api": "<0.168.0+26.3",
                "fabric": ["<0.160.0", ">=0.200.0"]
            }
        }"#;

        let constraints = parse_mod_json(json).unwrap();
        assert_eq!(constraints.loader_depends, vec![vec![">=0.16.0"]]);
        assert_eq!(
            constraints.api_depends,
            vec![vec![">=0.160.0", ">=0.150.0 <0.155.0"]]
        );
        assert_eq!(constraints.api_breaks.len(), 2);
        assert!(constraints.satisfies_loader("0.16.10"));
        assert!(!constraints.satisfies_loader("0.15.11"));
        assert!(constraints.satisfies_api("0.168.0+26.3"));
        assert!(!constraints.satisfies_api("0.165.0+26.3"));
        assert!(!constraints.satisfies_api("0.200.0+26.3"));
    }

    #[test]
    fn exploit_preventer_breaks_raises_fabric_api_version() {
        let json = br#"{
            "id": "exploitpreventer",
            "breaks": {
                "fabric-api": "<0.168.0+26.3"
            }
        }"#;
        let constraints = parse_mod_json(json).unwrap();
        let available = vec![
            api_ver("v1", "0.165.0+26.3", "release"),
            api_ver("v2", "0.168.0+26.3", "release"),
            api_ver("v3", "0.170.0+26.3", "release"),
            api_ver("v4", "0.171.0+26.3", "beta"),
        ];

        let resolved = resolve_fabric_api("0.165.0+26.3", &constraints, &available).unwrap();
        assert_eq!(resolved.version_id, "v3");
        assert_eq!(resolved.version_number, "0.170.0+26.3");
    }

    #[test]
    fn keeps_build_fabric_api_when_constraints_already_satisfied() {
        let json = br#"{
            "id": "exploitpreventer",
            "breaks": {
                "fabric-api": "<0.160.5+26.3"
            }
        }"#;
        let constraints = parse_mod_json(json).unwrap();
        let available = vec![
            api_ver("v1", "0.165.0+26.3", "release"),
            api_ver("v2", "0.169.4+26.3", "release"),
        ];

        let resolved = resolve_fabric_api("0.165.0+26.3", &constraints, &available).unwrap();
        assert_eq!(resolved.version_id, "v1");
        assert_eq!(resolved.version_number, "0.165.0+26.3");
    }

    #[test]
    fn predicate_syntax_variants() {
        let v = |s: &str| parse_fabric_version(s).unwrap();

        // Space-separated AND predicates
        assert!(matches_predicate(&v("0.18.4"), ">=0.16.0 <0.20.0"));
        assert!(!matches_predicate(&v("0.20.0"), ">=0.16.0 <0.20.0"));
        assert!(!matches_predicate(&v("0.15.9"), ">=0.16.0 <0.20.0"));

        // Bare exact version
        assert!(matches_predicate(&v("0.16.0"), "0.16.0"));
        assert!(!matches_predicate(&v("0.16.1"), "0.16.0"));

        // Two-part version
        assert!(matches_predicate(&v("0.19.0"), "0.19"));
        assert!(!matches_predicate(&v("0.19.1"), "0.19"));
        assert!(matches_predicate(&v("0.19.5"), ">=0.19"));

        // Tilde and caret
        assert!(matches_predicate(&v("0.16.5"), "~0.16.0"));
        assert!(!matches_predicate(&v("0.17.0"), "~0.16.0"));
        assert!(matches_predicate(&v("1.5.0"), "^1.2.0"));
        assert!(!matches_predicate(&v("2.0.0"), "^1.2.0"));

        // Wildcards
        assert!(matches_predicate(&v("0.16.9"), "0.16.x"));
        assert!(!matches_predicate(&v("0.17.0"), "0.16.x"));
        assert!(matches_predicate(&v("0.16.9"), "*"));

        // Array OR predicates
        let mut constraints = FabricConstraints::default();
        constraints
            .loader_depends
            .push(vec!["0.15.11".to_owned(), ">=0.18.0".to_owned()]);
        assert!(constraints.satisfies_loader("0.15.11"));
        assert!(!constraints.satisfies_loader("0.16.0"));
        assert!(constraints.satisfies_loader("0.19.3"));
    }

    #[test]
    fn selects_newest_compatible_respecting_upper_bounds_and_stable() {
        let mut constraints = FabricConstraints::default();
        constraints
            .loader_depends
            .push(vec![">=0.16.0 <0.20.0".to_owned()]);

        let available = vec![
            loader_ver("0.21.0", true),
            loader_ver("0.19.9", false),
            loader_ver("0.19.5", true),
            loader_ver("0.18.4", true),
            loader_ver("0.16.10", true),
        ];

        let resolved = resolve_fabric_loader("0.16.10", &constraints, &available).unwrap();
        assert_eq!(resolved.version, "0.19.5");
    }

    #[test]
    fn returns_none_when_no_candidate_matches() {
        let mut constraints = FabricConstraints::default();
        constraints
            .loader_depends
            .push(vec![">=0.25.0".to_owned()]);

        let available = vec![
            loader_ver("0.20.1", true),
            loader_ver("0.19.5", true),
        ];
        assert!(resolve_fabric_loader("0.19.3", &constraints, &available).is_none());

        let mut api_constraints = FabricConstraints::default();
        api_constraints
            .api_breaks
            .push(vec![">=0.100.0".to_owned()]);
        let available_api = vec![api_ver("v1", "0.165.0+26.3", "release")];
        assert!(resolve_fabric_api("0.165.0+26.3", &api_constraints, &available_api).is_none());
    }
}
