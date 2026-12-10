{ ... }: {
  perSystem =
    {
      config,
      pkgs,
      lib,
      ...
    }:
    let
      toolchain = pkgs.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;
      rustPlatform = pkgs.makeRustPlatform {
        cargo = toolchain;
        rustc = toolchain;
      };
      models = config.packages.models;
      sherpa = config.packages."sherpa-onnx-2.0.3";

      transcriber = pkgs.callPackage ./_package.nix {
        inherit rustPlatform;
        bindgenHook = pkgs.rustPlatform.bindgenHook;
        sherpa-onnx = sherpa;
      };

      # The service with the production model set. The CLI alone stays small;
      # this wrapper is what `nix run .#server` and the NixOS module use.
      transcriber-full = pkgs.writeShellScriptBin "transcriber-full" ''
        export TRANSCRIBER_MODEL=${config.packages.whisper-large-v3-turbo-q5_0}
        export TRANSCRIBER_MODEL_LABEL=large-v3-turbo-q5_0
        export TRANSCRIBER_VAD_MODEL=${config.packages.whisper-vad}
        export TRANSCRIBER_SEGMENTATION_MODEL=${config.packages.sherpa-pyannote-segmentation}/model.onnx
        export TRANSCRIBER_EMBEDDING_MODEL=${config.packages.sherpa-speaker-embedding-en}
        exec ${transcriber}/bin/transcriber "$@"
      '';

      server = pkgs.writeShellScriptBin "transcriber-server" ''
        exec ${transcriber-full}/bin/transcriber-full serve "$@"
      '';
    in
    {
      packages = {
        inherit transcriber transcriber-full;
        default = transcriber;
      };

      apps = {
        default = {
          type = "app";
          program = lib.getExe transcriber;
          meta.description = "Self-hosted Whisper transcription CLI";
        };
        server = {
          type = "app";
          program = "${server}/bin/transcriber-server";
          meta.description = "Transcriber service with the large-v3-turbo model set";
        };
      };

      checks.transcriber-cli =
        pkgs.runCommand "transcriber-cli-starts"
          {
            nativeBuildInputs = [ transcriber ];
            meta.description = "The CLI runs and serves its bundled skill";
          }
          ''
            transcriber --help > /dev/null
            transcriber instructions | head -1 | grep -q '^---$'
            touch $out
          '';
    };
}
