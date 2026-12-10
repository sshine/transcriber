{ inputs, ... }: {
  imports = [ inputs.devshell.flakeModule ];

  perSystem = { config, pkgs, ... }: {
    devshells.default = {
      name = "transcriber";

      packages = [
        (pkgs.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml)
        pkgs.cmake
        pkgs.gnumake
        pkgs.gcc
        pkgs.pkg-config
        pkgs.ffmpeg
        pkgs.jq
        pkgs.just
        pkgs.llvmPackages.libclang.lib
        config.packages."sherpa-onnx-2.0.3"
        config.hk-nix.package
      ];

      env = [
        {
          name = "SHERPA_ONNX_LIB_DIR";
          value = "${config.packages."sherpa-onnx-2.0.3"}/lib";
        }
        {
          name = "LD_LIBRARY_PATH";
          value = "${config.packages."sherpa-onnx-2.0.3"}/lib";
        }
        {
          name = "LIBCLANG_PATH";
          value = "${pkgs.llvmPackages.libclang.lib}/lib";
        }
        # The devshell uses small.en for fast iteration; transcriber-full and
        # the NixOS module use large-v3-turbo.
        {
          name = "TRANSCRIBER_MODEL";
          value = config.packages.whisper-small-en-q5_1;
        }
        {
          name = "TRANSCRIBER_MODEL_LABEL";
          value = "small.en-q5_1";
        }
        {
          name = "TRANSCRIBER_VAD_MODEL";
          value = config.packages.whisper-vad;
        }
        {
          name = "TRANSCRIBER_SEGMENTATION_MODEL";
          value = "${config.packages.sherpa-pyannote-segmentation}/model.onnx";
        }
        {
          name = "TRANSCRIBER_EMBEDDING_MODEL";
          value = config.packages.sherpa-speaker-embedding-en;
        }
      ];

      devshell.startup.hk.text = config.hk-nix.shellHook;
    };
  };
}
