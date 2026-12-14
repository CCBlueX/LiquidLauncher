use std::path::{Path, PathBuf};

use anyhow::Result;
use liquidlauncher_minecraft::utils::zip_entry;
use tokio::fs;

use crate::client_api::LoaderMod;
use crate::marketplace::ADDON_PREFIX;

pub(super) async fn has_runtime_mod(jars: &[PathBuf]) -> bool {
    for jar in jars {
        let Ok(file) = fs::File::open(jar).await else {
            continue;
        };
        let service = zip_entry(file, |name| {
            name == "META-INF/services/net.ccbluex.modloader.api.RuntimeMod"
        });
        if service.await.is_ok_and(|entry| entry.is_some()) {
            return true;
        }
    }
    false
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Jars {
    pub(super) optional: Vec<PathBuf>,
    pub(super) required: Vec<PathBuf>,
    pub(super) addons: Vec<PathBuf>,
}

pub(super) fn grouped(jars: Vec<PathBuf>, mods: &[LoaderMod]) -> Jars {
    let mut grouped = Jars::default();
    for jar in jars {
        let name = jar
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let is_required = |listed: &LoaderMod| {
            listed.required && name.strip_suffix(".jar") == Some(listed.name.as_str())
        };

        let group = if name.starts_with(ADDON_PREFIX) {
            &mut grouped.addons
        } else if mods.iter().any(is_required) {
            &mut grouped.required
        } else {
            &mut grouped.optional
        };
        group.push(jar);
    }
    grouped
}

pub(super) async fn jars_in(mods: &Path) -> Result<Vec<PathBuf>> {
    let mut jars = Vec::new();
    let mut entries = fs::read_dir(mods).await?;
    while let Some(entry) = entries.next_entry().await? {
        let path = entry.path();
        let is_jar = path.extension().is_some_and(|extension| extension == "jar");
        if is_jar && entry.file_type().await?.is_file() {
            jars.push(path);
        }
    }
    jars.sort();
    Ok(jars)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client_api::ModSource;
    use tempfile::tempdir;

    #[tokio::test]
    async fn hands_over_the_jar_files_in_name_order() -> Result<()> {
        let mods = tempdir()?;
        for name in ["b.jar", "notes.txt", "a.jar"] {
            fs::write(mods.path().join(name), b"").await?;
        }
        fs::create_dir(mods.path().join("folder.jar")).await?;

        let jars = jars_in(mods.path()).await?;

        assert_eq!(jars, [mods.path().join("a.jar"), mods.path().join("b.jar")]);
        Ok(())
    }

    #[test]
    fn groups_the_jars_by_how_they_load() {
        let listed = |name: &str, required| LoaderMod {
            required,
            enabled: true,
            name: name.to_owned(),
            source: ModSource::Local {
                file_name: String::new(),
            },
        };
        let jars = |names: &[&str]| -> Vec<PathBuf> {
            names
                .iter()
                .map(|name| Path::new("mods").join(name))
                .collect()
        };

        let grouped = grouped(
            jars(&[
                "Fabric API.jar",
                "LiquidBounce.jar",
                "Sodium.jar",
                "liquidbounce-addon-12-34.jar",
                "own-mod.jar",
            ]),
            &[
                listed("LiquidBounce", true),
                listed("Fabric API", true),
                listed("Sodium", false),
            ],
        );

        assert_eq!(
            grouped,
            Jars {
                optional: jars(&["Sodium.jar", "own-mod.jar"]),
                required: jars(&["Fabric API.jar", "LiquidBounce.jar"]),
                addons: jars(&["liquidbounce-addon-12-34.jar"]),
            }
        );
    }
}
