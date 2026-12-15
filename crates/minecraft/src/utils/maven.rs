/*
 * This file is part of LiquidLauncher (https://github.com/CCBlueX/LiquidLauncher)
 *
 * Copyright (c) 2015 - 2024 CCBlueX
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

use std::io::Cursor;

use anyhow::{ensure, Result};
use async_zip::base::read1::{seek::ZipArchiveReader, ZipOptions};
use quick_xml::de::from_str;
use serde::Deserialize;
use tokio::io::BufReader;
use tokio_util::compat::TokioAsyncReadCompatExt;

use crate::error::LauncherError;
use crate::utils::is_safe_filename;

pub fn get_maven_artifact_path(artifact_id: &str) -> Result<String> {
    let split = artifact_id.splitn(4, ':').collect::<Vec<_>>();

    if split.len() != 3
        || split[0].len() > 255
        || split[1].len() + split[2].len() + "-.jar.sha512".len() > 255
        || !split[0].split('.').all(is_safe_filename)
        || !split[1..].iter().all(|part| is_safe_filename(part))
        || !split.iter().all(|part| {
            part.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_+".contains(&b))
        })
    {
        return Err(LauncherError::InvalidVersionProfile(format!(
            "Invalid artifact name: {}",
            artifact_id
        ))
        .into());
    }

    Ok(format!(
        "{}/{name}/{ver}/{name}-{ver}.jar",
        split[0].replace('.', "/"),
        name = split[1],
        ver = split[2]
    ))
}

#[derive(Deserialize)]
struct Metadata {
    versioning: Versioning,
}

#[derive(Deserialize)]
struct Versioning {
    versions: Versions,
}

#[derive(Deserialize)]
struct Versions {
    #[serde(default)]
    version: Vec<String>,
}

pub fn maven_versions(metadata: &str) -> Result<Vec<String>> {
    let metadata: Metadata = from_str(metadata)?;
    Ok(metadata.versioning.versions.version)
}

pub async fn validate_jar(bytes: &[u8]) -> Result<()> {
    let reader = BufReader::new(Cursor::new(bytes)).compat();
    let archive = ZipArchiveReader::open_with_options(reader, ZipOptions::untrusted()).await?;
    ensure!(
        archive.cdrs().iter().any(
            |entry| entry.insecure_file_name.as_str().is_some_and(|name| {
                matches!(name, "META-INF/MANIFEST.MF" | "fabric.mod.json")
                    || name.ends_with(".class")
            })
        ),
        "Archive has no JAR metadata or classes"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordinates_stay_inside_the_repository() {
        assert_eq!(
            get_maven_artifact_path("net.example:sample-mod:1.0+build.2").unwrap(),
            "net/example/sample-mod/1.0+build.2/sample-mod-1.0+build.2.jar"
        );
        for artifact in [
            "net.example:sample",
            "net.example:sample:1.0:extra",
            ":name:1",
            "group::1",
            "group:name:",
            ".group:name:1",
            "a..b:name:1",
            "group:..:1",
            "group:name:../1",
            r"group:..\other:1",
            "/tmp:name:1",
            "group:name:1?query",
            "group:name:1#hash",
            "group:name:%2f",
            "group:CON:1",
        ] {
            assert!(get_maven_artifact_path(artifact).is_err(), "{artifact}");
        }
    }

    #[test]
    fn lists_the_versions_of_an_artifact() -> Result<()> {
        let versions = maven_versions(
            r#"<?xml version="1.0" encoding="UTF-8"?>
            <metadata>
              <groupId>net.ccbluex</groupId>
              <artifactId>modloader</artifactId>
              <versioning>
                <latest>0.2.0</latest>
                <release>0.2.0</release>
                <versions>
                  <version>0.1.0</version>
                  <version>0.2.0</version>
                </versions>
                <lastUpdated>20261125101112</lastUpdated>
              </versioning>
            </metadata>"#,
        )?;

        assert_eq!(versions, ["0.1.0", "0.2.0"]);
        Ok(())
    }
}
