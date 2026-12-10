# Pinned model files. They are separate derivations so the CLI package stays
# small; the `transcriber-full` wrapper and the NixOS module pull in the set.
{ ... }: {
  perSystem = { pkgs, ... }: {
    packages = {
      whisper-large-v3-turbo-q5_0 = pkgs.fetchurl {
        name = "ggml-large-v3-turbo-q5_0.bin";
        url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin";
        hash = "sha256-OUIhcJzVrR9AxG5gMcphvOiJMebgiMGIKUxtWlX/p+I=";
      };

      whisper-small-en-q5_1 = pkgs.fetchurl {
        name = "ggml-small.en-q5_1.bin";
        url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin";
        hash = "sha256-v9/0iU3Ldrv2R9ViY+oqlmRUI/FmkXb0hEob+OR4rTA=";
      };

      whisper-vad = pkgs.fetchurl {
        name = "ggml-silero-v5.1.2.bin";
        url = "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v5.1.2.bin";
        hash = "sha256-KZQNmNQrkfvQXOSJ8+z3xy8KQvAn5IdZGaKPtMBOos8=";
      };

      sherpa-pyannote-segmentation =
        pkgs.runCommand "sherpa-onnx-pyannote-segmentation-3-0"
          {
            src = pkgs.fetchurl {
              name = "sherpa-onnx-pyannote-segmentation-3-0.tar.bz2";
              url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2";
              hash = "sha256-JGFe6ITIl9nSugm7TTDaa7GxXmhQZZYttbAuduSZZIg=";
            };
            nativeBuildInputs = [
              pkgs.bzip2
              pkgs.gnutar
            ];
          }
          ''
            mkdir -p $out
            tar xf $src -C $out --strip-components=1
          '';

      sherpa-speaker-embedding-en = pkgs.fetchurl {
        name = "nemo_en_speakerverification_speakernet.onnx";
        url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/nemo_en_speakerverification_speakernet.onnx";
        hash = "sha256-0gTciqwAFLhUPwX8jjEFEMcCK8ZbZFLCA+wgXvemayM=";
      };

      sherpa-speaker-embedding-en-eres2net = pkgs.fetchurl {
        name = "3dspeaker_speech_eres2net_sv_en_voxceleb_16k.onnx";
        url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_eres2net_sv_en_voxceleb_16k.onnx";
        hash = "sha256-xJR8rxULhQL911u+QIm5casexC6Q7julR/rKLN5E2e4=";
      };
    };
  };
}
