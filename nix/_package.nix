# The binary. Built with buildRustPackage rather than crate2nix: the workspace
# has one member and the two native engines are the expensive part anyway.
{
  lib,
  stdenv,
  rustPlatform,
  bindgenHook,
  cmake,
  pkg-config,
  makeWrapper,
  sherpa-onnx,
  ffmpeg,
  openssl,
  sqlite,
  zlib,
  zstd,
}:
let
  workspace = lib.importTOML ../Cargo.toml;
in
rustPlatform.buildRustPackage {
  pname = "transcriber";
  version = workspace.package.version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../src
      ../skills
    ];
  };

  cargoLock.lockFile = ../Cargo.lock;

  nativeBuildInputs = [
    cmake
    pkg-config
    makeWrapper
    bindgenHook
  ];

  buildInputs = [
    sherpa-onnx
    openssl
    sqlite
    zstd
  ];

  # The sherpa-onnx Rust crate links the shared C API from this directory.
  # whisper-rs builds its own ggml backend through cmake.
  SHERPA_ONNX_LIB_DIR = "${sherpa-onnx}/lib";

  doCheck = true;

  postInstall = ''
    wrapProgram $out/bin/transcriber \
      --prefix PATH : ${lib.makeBinPath [ ffmpeg ]} \
      --prefix LD_LIBRARY_PATH : ${
        lib.makeLibraryPath [
          sherpa-onnx
          zlib
          stdenv.cc.cc.lib
        ]
      }:${sherpa-onnx}/lib
  '';

  meta = {
    inherit (workspace.package) description;
    homepage = workspace.package.repository;
    license = with lib.licenses; [
      mit
      asl20
    ];
    mainProgram = "transcriber";
    platforms = [ "x86_64-linux" ];
  };
}
