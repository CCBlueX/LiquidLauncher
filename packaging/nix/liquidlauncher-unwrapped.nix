{
  lib,
  stdenv,
  rustPlatform,
  cargo-tauri,
  bun,
  nodejs,
  pkg-config,
  wrapGAppsHook3,
  writableTmpDirAsHomeHook,
  glib-networking,
  openssl,
  webkitgtk_4_1,
}:

rustPlatform.buildRustPackage (finalAttrs: {
  pname = "liquidlauncher-unwrapped";
  version = (lib.importJSON ../../ui/package.json).version;

  src = lib.fileset.toSource {
    root = ../..;
    fileset = lib.fileset.difference (lib.fileset.unions [
      ../../ui
      ../../Cargo.toml
      ../../Cargo.lock
      ../../crates
      ../linux/net.ccbluex.liquidlauncher.metainfo.xml
    ]) (lib.fileset.unions [
      (lib.fileset.maybeMissing ../../target)
      (lib.fileset.maybeMissing ../../ui/node_modules)
      (lib.fileset.maybeMissing ../../ui/dist)
    ]);
  };

  # Refresh outputHash whenever bun.lock changes
  node_modules = stdenv.mkDerivation {
    pname = "${finalAttrs.pname}-node_modules";
    inherit (finalAttrs) src version;

    nativeBuildInputs = [
      bun
      writableTmpDirAsHomeHook
    ];

    dontConfigure = true;
    dontFixup = true;

    buildPhase = ''
      runHook preBuild

      cd ui
      bun install \
        --cpu="*" \
        --frozen-lockfile \
        --ignore-scripts \
        --no-progress \
        --os="*"

      runHook postBuild
    '';

    installPhase = ''
      runHook preInstall

      mkdir -p $out
      cp -r node_modules $out/node_modules

      runHook postInstall
    '';

    outputHash = "sha256-tPPiPDS+m7qb4VsJUcxuBxFNQipZz6lE4cnvfyX/eIA=";
    outputHashAlgo = "sha256";
    outputHashMode = "recursive";
  };

  buildAndTestSubdir = "crates/launcher";
  cargoLock = {
    lockFile = ../../Cargo.lock;
    allowBuiltinFetchGit = true;
  };

  postPatch = ''
    cp -r ${finalAttrs.node_modules}/node_modules ui/
    chmod -R +w ui/node_modules
    patchShebangs --build ui/node_modules
  '';

  # Updater artifacts need upstream's signing key
  tauriBuildFlags = [
    "--config"
    ''{"bundle":{"createUpdaterArtifacts":false}}''
  ];

  nativeBuildInputs = [
    bun
    cargo-tauri.hook
    nodejs
    pkg-config
    wrapGAppsHook3
  ];

  buildInputs = [
    glib-networking
    openssl
    webkitgtk_4_1
  ];

  meta = {
    description = "A custom Minecraft launcher for LiquidBounce";
    homepage = "https://liquidbounce.net";
    license = lib.licenses.gpl3Plus;
    mainProgram = "liquidlauncher";
    platforms = lib.platforms.linux;
  };
})
