# sherpa-onnx 2.0.3 from the upstream Linux x64 shared release.
#
# The Rust crate is pinned to the same version; the Nix package is only the
# native library and the CLI the crate links against. aarch64 would need a
# source build, which is deliberately out of scope for the first release.
{ ... }: {
  perSystem = { pkgs, ... }: {
    packages."sherpa-onnx-2.0.3" = pkgs.stdenv.mkDerivation {
      pname = "sherpa-onnx";
      version = "2.0.3";

      src = pkgs.fetchurl {
        url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-linux-x64-shared.tar.bz2";
        hash = "sha256-YVsb8BQL8JBRwV/eZXnkhUNpY1Lr1HchfS5ptJ2a7BM=";
      };

      nativeBuildInputs = [
        pkgs.autoPatchelfHook
        pkgs.bzip2
      ];

      buildInputs = [
        pkgs.stdenv.cc.cc.lib
        pkgs.zlib
        pkgs.alsa-lib
      ];

      installPhase = ''
        runHook preInstall
        mkdir -p $out
        cp -r ./* $out/
        runHook postInstall
      '';

      meta = {
        description = "sherpa-onnx 2.0.3 shared libraries and CLI, pinned for the Rust crate";
        homepage = "https://github.com/k2-fsa/sherpa-onnx";
        license = pkgs.lib.licenses.asl20;
        platforms = [ "x86_64-linux" ];
      };
    };
  };
}
