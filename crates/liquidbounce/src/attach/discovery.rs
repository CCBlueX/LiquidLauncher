use std::path::Path;

use modloader::Jvm;

use crate::client_api::Build;
use crate::instance::{Instance, InstanceState};

const OLDEST: [u32; 2] = [26, 3];

impl Instance {
    pub fn all(root: &Path, build: Option<&Build>) -> Vec<Instance> {
        Self::among(&Jvm::all(), root, build)
    }

    fn among(jvms: &[Jvm], root: &Path, build: Option<&Build>) -> Vec<Instance> {
        let mut instances: Vec<_> = jvms
            .iter()
            .filter(|jvm| jvm.is_minecraft())
            .map(|jvm| {
                let directory = jvm.argument("--gameDir").map(Path::new);
                let profile = directory.or_else(|| {
                    jvm.command
                        .iter()
                        .find_map(|arg| arg.strip_prefix("-Djava.library.path="))
                        .map(Path::new)
                        .filter(|path| path.ends_with("natives"))
                });
                let profile = profile.and_then(|path| match path.file_name()?.to_str()? {
                    "minecraft" | ".minecraft" | "natives" => {
                        let parent = path.parent()?;
                        parent.parent()?.ends_with("instances").then_some(parent)
                    }
                    _ => Some(path),
                });
                let version = minecraft_version(jvm);

                Instance {
                    pid: Some(jvm.pid),
                    version: version.map(str::to_owned),
                    directory: directory.map(Path::to_path_buf),
                    profile: profile
                        .and_then(Path::file_name)
                        .and_then(|name| name.to_str())
                        .map(str::to_owned),
                    username: jvm.argument("--username").map(str::to_owned),
                    state: if jvm.is_attachable() {
                        InstanceState::Running
                    } else {
                        InstanceState::Blocked
                    },
                    unsupported: version
                        .zip(build)
                        .and_then(|(version, build)| unsupported(version, build)),
                    ..Default::default()
                }
            })
            .filter(|instance| {
                let directory = instance.directory.as_deref();
                !directory.is_some_and(|directory| directory.starts_with(root))
            })
            .collect();
        instances.sort_by_key(|instance| instance.pid);
        instances
    }
}

fn minecraft_version(jvm: &Jvm) -> Option<&str> {
    if let Some(version) = jvm.argument("--fml.mcVersion") {
        return Some(version);
    }
    let classpath = jvm
        .argument("-cp")
        .or_else(|| jvm.argument("-classpath"))
        .or_else(|| jvm.argument("--class-path"));
    let game_jar = classpath.and_then(|classpath| {
        classpath
            .split(if cfg!(windows) { ';' } else { ':' })
            .find_map(|entry| {
                let path = Path::new(entry);
                let folder = path.parent()?;
                let layout = folder.parent()?;
                let jar = path.file_name()?.to_str()?.strip_suffix(".jar")?;
                if layout.ends_with("com/mojang/minecraft") {
                    jar.strip_prefix("minecraft-")?.strip_suffix("-client")
                } else if layout.ends_with("versions") && folder.ends_with(jar) {
                    Some(jar)
                } else {
                    None
                }
            })
    });
    let id = game_jar.or_else(|| jvm.argument("--version"))?;
    Some(
        id.strip_prefix("fabric-loader-")
            .and_then(|rest| rest.split_once('-'))
            .map_or(id, |(_, version)| version),
    )
}

fn unsupported(version: &str, build: &Build) -> Option<String> {
    let release: Vec<u32> = version
        .split('-')
        .next()?
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;

    if version != build.mc_version {
        Some(format!(
            "LiquidBounce {} is made for Minecraft {}",
            build.lb_version, build.mc_version
        ))
    } else if release.as_slice() < OLDEST.as_slice() {
        Some(format!(
            "LiquidBounce {} is too old to attach",
            build.lb_version
        ))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json};
    use std::path::PathBuf;

    fn build(mc_version: &str) -> Build {
        from_value(json!({
            "id": 1,
            "commitId": "adfddc0",
            "edition": "nextgen",
            "subsystem": "fabric",
            "lbVersion": "0.43.0",
            "mcVersion": mc_version,
            "release": true,
            "committedAt": "2026-11-20T13:24:01Z",
            "message": "",
            "downloadUrl": "",
            "jreVersion": 25,
        }))
        .unwrap()
    }

    #[test]
    fn lists_the_instances_of_other_launchers() {
        let jvm = |pid, command: &[&str]| Jvm {
            pid,
            command: command
                .iter()
                .map(|argument| argument.to_string())
                .collect(),
        };
        let root = Path::new("data").join("instances");
        let own = root.join("nextgen");
        let classpath = [
            "libs/net/fabricmc/fabric-loader/0.19.5/fabric-loader-0.19.5.jar",
            "libs/com/mojang/minecraft/1.21.11/minecraft-1.21.11-client.jar",
        ]
        .join(if cfg!(windows) { ";" } else { ":" });

        let instances = Instance::among(
            &[
                jvm(
                    30,
                    &[
                        "java",
                        "-Djava.library.path=instances/Survival with friends/natives",
                        "-cp",
                        &classpath,
                        "org.prismlauncher.EntryPoint",
                    ],
                ),
                jvm(20, &["java", "-jar", "gradle-wrapper.jar", "build"]),
                jvm(
                    10,
                    &[
                        "java",
                        "net.minecraft.client.main.Main",
                        "--username",
                        "Steve",
                        "--version",
                        "26.3",
                        "--gameDir",
                        "games",
                    ],
                ),
                jvm(
                    40,
                    &[
                        "java",
                        "net.minecraft.client.main.Main",
                        "--gameDir",
                        own.to_str().unwrap(),
                    ],
                ),
                jvm(
                    50,
                    &[
                        "java",
                        "-XX:+DisableAttachMechanism",
                        "net.minecraft.client.main.Main",
                    ],
                ),
            ],
            &root,
            Some(&build("26.3")),
        );

        assert_eq!(
            instances,
            [
                Instance {
                    pid: Some(10),
                    version: Some("26.3".to_owned()),
                    directory: Some(PathBuf::from("games")),
                    profile: Some("games".to_owned()),
                    username: Some("Steve".to_owned()),
                    ..Default::default()
                },
                Instance {
                    pid: Some(30),
                    version: Some("1.21.11".to_owned()),
                    profile: Some("Survival with friends".to_owned()),
                    unsupported: Some("LiquidBounce 0.43.0 is made for Minecraft 26.3".to_owned()),
                    ..Default::default()
                },
                Instance {
                    pid: Some(50),
                    ..Default::default()
                },
            ]
        );
    }

    #[test]
    fn shows_the_game_version_instead_of_the_launch_profile() {
        for (classpath, id, expected) in [
            ("versions/1.21.11/1.21.11.jar", "Survival", "1.21.11"),
            (
                "libs/fabric-api-1.2.jar",
                "fabric-loader-0.19.5-26.3",
                "26.3",
            ),
        ] {
            let jvm = Jvm {
                pid: 1,
                command: ["java", "-cp", classpath, "--version", id]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            };
            assert_eq!(minecraft_version(&jvm), Some(expected));
        }
    }

    #[test]
    fn tells_which_games_a_build_cannot_attach_to() {
        let made_for = |version| {
            Some(format!(
                "LiquidBounce 0.43.0 is made for Minecraft {version}"
            ))
        };
        let too_old = Some("LiquidBounce 0.43.0 is too old to attach".to_owned());

        assert_eq!(unsupported("26.3", &build("26.3")), None);
        assert_eq!(unsupported("26.10", &build("26.3")), made_for("26.3"));
        assert_eq!(unsupported("26.3", &build("1.21.11")), made_for("1.21.11"));
        assert_eq!(unsupported("1.21.11", &build("1.21.11")), too_old);
        assert_eq!(unsupported("26.4-pre-1", &build("26.3")), made_for("26.3"));
        assert_eq!(unsupported("26.3-rc-1", &build("26.3")), made_for("26.3"));
        assert_eq!(unsupported("26.4-pre-1", &build("26.4-pre-1")), None);
        assert_eq!(unsupported("1.21-pre1", &build("26.3")), made_for("26.3"));
        assert_eq!(unsupported("26w14a", &build("26.3")), None);
        assert_eq!(unsupported("Survival", &build("26.3")), None);
    }
}
