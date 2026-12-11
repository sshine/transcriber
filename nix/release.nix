# Prebuilt release binary from GitHub Releases.
#
# This is the "poor man's binary cache" from
# https://simonshine.dk/articles/github-releases-poor-mans-nix-binary-cache/:
# the release publishes one tarball per platform, and this package pins it with
# `fetchurl`. Nix then patches the ELF against the consumer's libraries, so a
# NixOS deployment does not compile Whisper, sherpa-onnx or the Rust workspace.
#
# `version` deliberately trails Cargo.toml: it names the last tag whose
# tarball is published, not what the working tree claims.
{ ... }: {
  perSystem =
    {
      config,
      lib,
      pkgs,
      system,
      ...
    }:
    let
      release = {
        version = "0.1.0";
        tag = "v0.1.0";
        hashes = {
          x86_64-linux = "sha256-yKczxEwMrPs0PNqXWSBXt8N37wfa0ZZ71Hx4AK03e+A=";
        };
      };

      tarball = pkgs.fetchurl {
        url = "https://github.com/sshine/transcriber/releases/download/${release.tag}/transcriber-${release.tag}-${system}.tar.gz";
        hash = release.hashes.${system};
      };
    in
    lib.optionalAttrs (release.hashes ? ${system}) {
      packages.transcriber-bin = pkgs.stdenv.mkDerivation {
        pname = "transcriber-bin";
        version = release.version;

        src = tarball;

        nativeBuildInputs = [
          pkgs.autoPatchelfHook
          pkgs.makeWrapper
        ];

        buildInputs = [
          config.packages."sherpa-onnx-2.0.3"
          pkgs.glibc
          pkgs.openssl
          pkgs.sqlite
          pkgs.zlib
          pkgs.zstd
          pkgs.stdenv.cc.cc.lib
        ];

        dontBuild = true;
        dontUnpack = true;

        installPhase = ''
          runHook preInstall
          mkdir -p $out/bin
          tar -xzf $src -C $out/bin
          chmod +x $out/bin/transcriber
          wrapProgram $out/bin/transcriber \
            --prefix PATH : ${lib.makeBinPath [ pkgs.ffmpeg ]}
          runHook postInstall
        '';

        meta = {
          description = "Self-hosted Whisper transcription service (prebuilt)";
          homepage = "https://github.com/sshine/transcriber";
          license = with lib.licenses; [
            mit
            asl20
          ];
          mainProgram = "transcriber";
          platforms = lib.attrNames release.hashes;
          sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
        };
      };

      # The service wrapper: same model environment as the source-built
      # transcriber-full, but the executable comes from the release tarball.
      packages.transcriber-full-bin = pkgs.writeShellScriptBin "transcriber-full" ''
        export TRANSCRIBER_MODEL=${config.packages.whisper-large-v3-turbo-q5_0}
        export TRANSCRIBER_MODEL_LABEL=large-v3-turbo-q5_0
        export TRANSCRIBER_VAD_MODEL=${config.packages.whisper-vad}
        export TRANSCRIBER_SEGMENTATION_MODEL=${config.packages.sherpa-pyannote-segmentation}/model.onnx
        export TRANSCRIBER_EMBEDDING_MODEL=${config.packages.sherpa-speaker-embedding-en}
        exec ${config.packages.transcriber-bin}/bin/transcriber "$@"
      '';
    };
}
